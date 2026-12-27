//! When a recording moves most: the seconds in which its signals vary most against their own
//! habit. It needs no other recording and no knowledge of the signals
//! ([ADR 0046](../../../docs/decisions/0046-notes-lead-with-what-few-peers-share.md)).

use std::collections::BTreeMap;

use datafusion::arrow::array::{Array, ArrayRef, AsArray, RecordBatch};
use datafusion::arrow::compute::cast;
use datafusion::arrow::datatypes::{DataType, Float64Type, Int64Type};

use crate::columns::{T, T_SENSOR};

const SEC: i64 = 1_000_000_000;
/// Seconds looked at together.
const WINDOW: usize = 5;
/// Moments given.
const MOMENTS: usize = 3;
/// A shorter recording has no habit to compare a moment with, in seconds.
const MIN_LENGTH: usize = 20;
/// Memory grows with the length: more seconds than a day are not followed.
const MAX_LENGTH: i64 = 86_400;

/// What a field did in one second, relative to its first value.
#[derive(Clone, Copy, Default)]
struct Second {
    n: f64,
    sum: f64,
    squares: f64,
}

impl Second {
    fn add(&mut self, o: &Self, sign: f64) {
        self.n += sign * o.n;
        self.sum += sign * o.sum;
        self.squares += sign * o.squares;
    }

    fn variance(&self) -> f64 {
        if self.n < 2.0 {
            return 0.0;
        }
        let mean = self.sum / self.n;
        (self.squares / self.n - mean * mean).max(0.0)
    }
}

struct Field {
    first: f64,
    last: f64,
    grows: bool,
    shrinks: bool,
    seconds: Vec<Second>,
}

/// Follows the float fields of a stream.
#[derive(Default)]
pub struct Activity {
    /// The first second, since 1970 or boot, and how many: `None` when they are too many.
    span: Option<(i64, usize)>,
    fields: BTreeMap<String, Field>,
}

/// How much a stream varies in the window that starts at each second.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Moves {
    start: i64,
    windows: Vec<f64>,
}

impl Activity {
    /// For a stream from `start` to `end`, in nanoseconds.
    pub fn new(start: Option<i64>, end: Option<i64>) -> Self {
        let span = start.zip(end).and_then(|(a, b)| {
            let (a, b) = (a.div_euclid(SEC), b.div_euclid(SEC));
            let n = b.checked_sub(a)?;
            (0..MAX_LENGTH).contains(&n).then_some((a, n as usize + 1))
        });
        Self {
            span,
            fields: BTreeMap::new(),
        }
    }

    pub fn observe(&mut self, batch: &RecordBatch) {
        let Some((start, n)) = self.span else { return };
        let t = batch
            .column_by_name(T)
            .and_then(|c| cast(c, &DataType::Int64).ok());
        let Some(t) = t else { return };
        let seconds: Vec<Option<usize>> = t
            .as_primitive::<Int64Type>()
            .iter()
            .map(|t| usize::try_from(t?.div_euclid(SEC) - start).ok())
            .map(|s| s.filter(|s| *s < n))
            .collect();
        for (field, column) in batch.schema().fields().iter().zip(batch.columns()) {
            if ![T, T_SENSOR].contains(&field.name().as_str()) {
                self.field(field.name(), column, &seconds, n);
            }
        }
    }

    fn field(&mut self, name: &str, column: &ArrayRef, seconds: &[Option<usize>], n: usize) {
        match column.data_type() {
            DataType::Struct(fields) => {
                for (f, child) in fields.iter().zip(column.as_struct().columns()) {
                    self.field(&format!("{name}.{}", f.name()), child, seconds, n);
                }
            }
            DataType::Float16 | DataType::Float32 | DataType::Float64 => {
                let Ok(values) = cast(column, &DataType::Float64) else {
                    return;
                };
                let values = values.as_primitive::<Float64Type>().iter();
                for (v, second) in values.zip(seconds) {
                    let (Some(v), Some(second)) = (v.filter(|v| v.is_finite()), second) else {
                        continue;
                    };
                    let f = match self.fields.get_mut(name) {
                        Some(f) => f,
                        None => self.fields.entry(name.to_string()).or_insert(Field {
                            first: v,
                            last: v,
                            grows: true,
                            shrinks: true,
                            seconds: vec![Second::default(); n],
                        }),
                    };
                    f.grows &= v >= f.last;
                    f.shrinks &= v <= f.last;
                    f.last = v;
                    let x = v - f.first;
                    f.seconds[*second].add(
                        &Second {
                            n: 1.0,
                            sum: x,
                            squares: x * x,
                        },
                        1.0,
                    );
                }
            }
            _ => {}
        }
    }

    /// The stream's activity, the mean over its fields: each against its own variance, so
    /// units don't matter. A field that `is_state`, or only grows like a counter, has none.
    pub fn finish(self, is_state: impl Fn(&str) -> bool) -> Option<Moves> {
        let (start, n) = self.span?;
        let mut windows = vec![0.0; n];
        let mut fields = 0;
        for (name, f) in &self.fields {
            if f.grows || f.shrinks || is_state(name) {
                continue;
            }
            let mut all = Second::default();
            for s in &f.seconds {
                all.add(s, 1.0);
            }
            let usual = all.variance();
            if !(usual.is_normal() && usual > 0.0) {
                continue;
            }
            fields += 1;
            for (i, w) in windows.iter_mut().enumerate() {
                let mut here = Second::default();
                for s in f.seconds.iter().skip(i).take(WINDOW) {
                    here.add(s, 1.0);
                }
                *w += here.variance() / usual;
            }
        }
        for w in &mut windows {
            *w /= f64::from(fields.max(1));
        }
        (fields > 0).then_some(Moves { start, windows })
    }
}

/// The middle of the busiest moments of a recording, the busiest first. Every stream weighs
/// the same, whatever its rate and its number of fields.
pub fn busiest<'a>(streams: impl Iterator<Item = &'a Moves>) -> Vec<i64> {
    let moves: Vec<&Moves> = streams.collect();
    let Some(start) = moves.iter().map(|m| m.start).min() else {
        return Vec::new();
    };
    let ends = moves.iter().map(|m| m.start + m.windows.len() as i64);
    let length = ends.max().unwrap_or(start) - start;
    if !(MIN_LENGTH as i64..=MAX_LENGTH).contains(&length) {
        return Vec::new();
    }
    let mut all = vec![0.0; length as usize];
    for m in &moves {
        let from = (m.start - start) as usize;
        for (a, w) in all[from..].iter_mut().zip(&m.windows) {
            *a += w;
        }
    }
    // Only whole windows.
    all.truncate(length as usize + 1 - WINDOW);
    let mut out = Vec::new();
    while out.len() < MOMENTS {
        let best = all.iter().enumerate().max_by(|a, b| a.1.total_cmp(b.1));
        let Some((at, _)) = best.filter(|(_, w)| **w > 0.0) else {
            break;
        };
        out.push((start + at as i64) * SEC + WINDOW as i64 * SEC / 2);
        let to = (at + WINDOW).min(all.len());
        all[at.saturating_sub(WINDOW - 1)..to].fill(0.0);
    }
    out
}

#[cfg(test)]
mod tests {
    /// Whether a time is in the busy moment around `middle`.
    fn in_moment(middle: i64, t: i64) -> bool {
        (t - middle).abs() <= WINDOW as i64 * SEC / 2
    }

    use std::sync::Arc;

    use datafusion::arrow::array::{Float64Array, TimestampNanosecondArray};

    use super::*;

    /// 10 Hz over `seconds`, the value given by the time in seconds.
    fn moves(seconds: i64, x: impl Fn(f64) -> f64) -> Option<Moves> {
        let t: Vec<i64> = (0..seconds * 10).map(|i| i * SEC / 10).collect();
        let x: Vec<f64> = t.iter().map(|t| x(*t as f64 / 1e9)).collect();
        let count: Vec<f64> = t.iter().map(|t| *t as f64).collect();
        let batch = RecordBatch::try_from_iter([
            (
                T,
                Arc::new(TimestampNanosecondArray::from(t.clone())) as ArrayRef,
            ),
            ("x", Arc::new(Float64Array::from(x))),
            ("count", Arc::new(Float64Array::from(count))),
        ])
        .unwrap();
        let mut a = Activity::new(t.first().copied(), t.last().copied());
        a.observe(&batch);
        a.finish(|_| false)
    }

    /// Alternates, `size` from `at` for a second and 0.1 otherwise.
    fn shock(at: f64, size: f64) -> impl Fn(f64) -> f64 {
        move |t| {
            let size = if (at..at + 1.0).contains(&t) {
                size
            } else {
                0.1
            };
            if (t * 10.0).round() as i64 % 2 == 0 {
                size
            } else {
                -size
            }
        }
    }

    #[test]
    fn the_busiest_moment_counts_every_stream_the_same() {
        // A thousand times larger, the second stream weighs no more: two streams that move
        // together win.
        let streams = [
            moves(60, shock(40.0, 5.0)),
            moves(60, shock(12.0, 5000.0)),
            moves(60, shock(40.0, 5.0)),
        ];
        let at = busiest(streams.iter().flatten());
        assert!(in_moment(at[0], 40 * SEC), "{at:?}");
        assert!(in_moment(at[1], 12 * SEC), "{at:?}");
        assert_eq!(at.len(), 3);
        // Counters and short recordings give nothing.
        assert_eq!(moves(60, |t| t), None);
        assert!(busiest(moves(10, shock(4.0, 5.0)).iter()).is_empty());
    }
}
