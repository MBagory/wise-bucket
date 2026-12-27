//! Checks run while a stream is written, to point the agent at what to look at first:
//! silences in continuous streams (on the sensor's time when there is one), or until the end, `t` going backwards,
//! `t_sensor` drifting from `t`, and float columns that are constant or empty.
//! Thresholds are heuristics ([ADR 0032](../../../docs/decisions/0032-extraction-checks-in-notes.md)).

use chrono::DateTime;
use datafusion::arrow::array::{Array, ArrayRef, AsArray, RecordBatch};
use datafusion::arrow::compute::cast;
use datafusion::arrow::datatypes::{DataType, Float64Type, Int64Type};
use serde::{Deserialize, Serialize};

use crate::activity::{Activity, Moves};
use crate::columns::{T, T_SENSOR};
use crate::sink::StreamMeta;
use crate::states::{State, States};

const SEC: i64 = 1_000_000_000;
/// A silence is an interval longer than this many usual intervals…
const GAP_FACTOR: i64 = 5;
/// …and longer than this.
const MIN_GAP: i64 = SEC;
/// A stream is continuous when it spends this share of its time in intervals within ±50% of
/// its usual one. Arrivals at random spend half of it there.
const CONTINUOUS_SHARE: f64 = 2.0 / 3.0;
/// A stream is regular while it records when this share of its intervals, by number, is
/// within ±50% of the median.
const REGULAR_SHARE: f64 = 0.8;
/// Fewest intervals to judge a stream's rhythm.
const MIN_INTERVALS: usize = 5;
/// Silences of a stream compared with the other streams, at most: the longest.
const COMPARED: usize = 20;
/// `t - t_sensor` varying by more than this is a drift or a jump.
const MAX_OFFSET_RANGE: i64 = SEC;
/// The delay of a stream's messages is the smallest over this time: a late one says
/// nothing about the clocks.
const DELAY_OVER: i64 = 10 * SEC;
/// Intervals kept to find the median, at most.
const SAMPLE: u64 = 200_000;
/// Column names quoted in a note, at most.
const NAMES: usize = 10;
/// Times before 2000 count from boot (PX4 ULog).
const Y2000: i64 = 946_684_800 * SEC;

/// A silence of one stream while others recorded.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Silence {
    pub at_ns: i64,
    pub ns: i64,
    /// The other continuous streams recording around it, and how many recorded through it.
    pub others: usize,
    pub kept: usize,
    /// How many times this stream alone, or with few others, fell silent.
    pub times: usize,
}

/// What the checks found in one stream, for the recording's notes.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Checks {
    /// Usual interval, when the stream is continuous.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub period_ns: Option<i64>,
    /// Regular while it records, but silent for much of the time, several times.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub on_off: bool,
    /// Longest silence that at least half of the other streams recorded through.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub silence: Option<Silence>,
    /// Longest silence most other streams share: (start, duration).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shared: Option<(i64, i64)>,
    /// A silence that lasts until most other continuous streams have ended.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ended: Option<Silence>,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub backwards: u64,
    /// Every float column is constant or without values.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub flat: bool,
    /// The fields that hold a state and changed.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub states: Vec<State>,
    /// The [`crate::states::id`] of every field that is not constant.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub varies: Vec<u32>,
}

/// The intervals of one stream, kept until all streams of the recording are written.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Timing {
    /// The times of the first and last rows. Not the smallest and largest: one wrong time
    /// would move the end of the recording.
    span: Option<(i64, i64)>,
    /// One interval in `stride`.
    sample: Vec<i64>,
    stride: i64,
    /// Every interval of at least [`MIN_GAP`]: (start, duration).
    long: Vec<(i64, i64)>,
    backwards: u64,
    first_backwards: Option<i64>,
    /// How much its fields move, second by second.
    pub moves: Option<Moves>,
    /// The same on `t_sensor`, for a stream that keeps its rhythm on it. Only its intervals:
    /// when a stream ends and when the recorder pauses is seen on `t`.
    sensor: Option<Box<Timing>>,
}

/// The intervals between the times the samples were made (`t_sensor`): the network and the
/// recorder can hide a silence in those between arrivals, or make one up.
#[derive(Default)]
struct Stamps {
    /// A row had no such time.
    missing: bool,
    /// `(t, t_sensor)`
    last: Option<(i64, i64)>,
    sample: Vec<i64>,
    /// Where the time jumps by at least [`MIN_GAP`], between two runs.
    jumps: Vec<Jump>,
    runs: Vec<Run>,
}

struct Jump {
    /// `(t, t_sensor)` of the row before, and the interval on both clocks.
    from: (i64, i64),
    by: (i64, i64),
}

/// The smallest `t - t_sensor` of the rows between two jumps: all of them, and the last ones.
struct Run {
    all: i64,
    block: i64,
    before: i64,
    now: i64,
}

impl Run {
    fn new(stamp: i64, delay: i64) -> Self {
        Self {
            all: delay,
            block: stamp,
            before: delay,
            now: delay,
        }
    }

    fn add(&mut self, stamp: i64, delay: i64) {
        self.all = self.all.min(delay);
        if 2 * (stamp - self.block) >= DELAY_OVER {
            (self.block, self.before, self.now) = (stamp, self.now, delay);
        }
        self.now = self.now.min(delay);
    }

    fn recent(&self) -> i64 {
        self.before.min(self.now)
    }
}

impl Stamps {
    fn add(&mut self, t: i64, stamp: i64, stride: i64, index: u64) {
        let delay = t - stamp;
        if let Some((last_t, last)) = self.last.replace((t, stamp)) {
            let d = stamp - last;
            if index.is_multiple_of(stride as u64) {
                self.sample.push(d);
            }
            if d.abs() >= MIN_GAP {
                self.jumps.push(Jump {
                    from: (last_t, last),
                    by: (t - last_t, d),
                });
                self.runs.push(Run::new(stamp, delay));
                return;
            }
        }
        match self.runs.last_mut() {
            Some(run) => run.add(stamp, delay),
            None => self.runs.push(Run::new(stamp, delay)),
        }
    }

    /// The timing on the clock of `t`, for a stream with a rhythm on its own.
    fn timing(self, arrivals: &Timing) -> Option<Timing> {
        if self.missing {
            return None;
        }
        // The smallest delay since the sensor's clock was last set.
        let mut smallest = self.runs.first()?.all;
        let mut long = Vec::new();
        for (jump, runs) in self.jumps.iter().zip(self.runs.windows(2)) {
            let (arrivals, d) = jump.by;
            let (before, after) = (&runs[0], &runs[1]);
            // Set forward: messages then seem to arrive earlier than any did before. A delay
            // that only falls back to a usual one is a late burst that ends. Messages keep
            // coming while a clock is set, so all but one usual interval is the clock's: less
            // than a fifth of what would be a silence.
            let drop = smallest - after.all;
            let set = d < 0 || drop.saturating_mul(GAP_FACTOR) >= d * (GAP_FACTOR - 1);
            if !set {
                long.push((jump.from.1 + before.recent(), d));
                smallest = smallest.min(after.all);
                continue;
            }
            if arrivals >= MIN_GAP {
                long.push((jump.from.0, arrivals));
            }
            smallest = after.all;
        }
        let timing = Timing {
            stride: arrivals.stride,
            sample: self.sample,
            long,
            ..Timing::default()
        };
        timing.regular().is_some().then_some(timing)
    }
}

fn is_zero(n: &u64) -> bool {
    *n == 0
}

impl Checks {
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }
}

/// Values of one float column: min, max and how many there are (nulls and NaN left out).
struct Floats {
    name: String,
    min: f64,
    max: f64,
    count: u64,
}

/// Accumulates one stream's batches.
pub struct Scan {
    index: u64,
    last: Option<i64>,
    timing: Timing,
    stamps: Stamps,
    offset: Option<(i64, i64)>,
    floats: Vec<Floats>,
    states: States,
    activity: Activity,
}

impl Scan {
    pub fn new(rows: u64, start: Option<i64>, end: Option<i64>) -> Self {
        Self {
            index: 0,
            last: None,
            timing: Timing {
                stride: rows.div_ceil(SAMPLE).max(1) as i64,
                ..Timing::default()
            },
            stamps: Stamps::default(),
            offset: None,
            floats: Vec::new(),
            states: States::default(),
            activity: Activity::new(start, end),
        }
    }

    pub fn observe(&mut self, batch: &RecordBatch) {
        self.states.observe(batch);
        self.activity.observe(batch);
        let int = |name: &str| {
            batch
                .column_by_name(name)
                .and_then(|c| cast(c, &DataType::Int64).ok())
        };
        let (t, stamps) = (int(T), int(T_SENSOR));
        let from = self.index + u64::from(self.last.is_some());
        if let Some(t) = &t {
            let k = &mut self.timing;
            for v in t.as_primitive::<Int64Type>().iter().flatten() {
                if let Some(last) = self.last {
                    let d = v - last;
                    if d < 0 {
                        k.backwards += 1;
                        k.first_backwards.get_or_insert(last);
                        k.back_to(v);
                    }
                    if self.index.is_multiple_of(k.stride as u64) {
                        k.sample.push(d);
                    }
                    if d >= MIN_GAP {
                        k.long.push((last, d));
                    }
                    self.index += 1;
                }
                self.last = Some(v);
                k.span = Some((k.span.map_or(v, |(first, _)| first), v));
            }
        }
        self.stamps.missing |= stamps.is_none();
        if let (Some(t), Some(s)) = (&t, stamps) {
            let (t, s) = (t.as_primitive::<Int64Type>(), s.as_primitive::<Int64Type>());
            for i in 0..t.len() {
                // An unset header stamp (0) says nothing about the clocks.
                if t.is_null(i) || s.is_null(i) || s.value(i) <= 0 {
                    self.stamps.missing = true;
                    continue;
                }
                let index = (from + i as u64).saturating_sub(1);
                let stride = self.timing.stride;
                self.stamps.add(t.value(i), s.value(i), stride, index);
                let o = t.value(i) - s.value(i);
                self.offset = Some(self.offset.map_or((o, o), |(a, b)| (a.min(o), b.max(o))));
            }
        }
        for (i, field) in batch.schema().fields().iter().enumerate() {
            self.floats_in(field.name(), batch.column(i));
        }
    }

    /// Float columns, nested fields included (`linear_acceleration.x`).
    fn floats_in(&mut self, name: &str, column: &ArrayRef) {
        match column.data_type() {
            DataType::Struct(fields) => {
                let s = column.as_struct();
                for (field, child) in fields.iter().zip(s.columns()) {
                    self.floats_in(&format!("{name}.{}", field.name()), child);
                }
            }
            DataType::Float16 | DataType::Float32 | DataType::Float64 => {
                let Ok(values) = cast(column, &DataType::Float64) else {
                    return;
                };
                let f = match self.floats.iter().position(|f| f.name == name) {
                    Some(p) => &mut self.floats[p],
                    None => {
                        self.floats.push(Floats {
                            name: name.to_string(),
                            min: f64::INFINITY,
                            max: f64::NEG_INFINITY,
                            count: 0,
                        });
                        self.floats.last_mut().expect("just pushed")
                    }
                };
                for v in values.as_primitive::<Float64Type>().iter().flatten() {
                    if !v.is_nan() {
                        f.min = f.min.min(v);
                        f.max = f.max.max(v);
                        f.count += 1;
                    }
                }
            }
            _ => {}
        }
    }

    /// The checks and notes that need this stream alone, and its intervals for [`judge`].
    pub fn finish(mut self, rows: u64) -> (Checks, Vec<String>, Timing) {
        let (states, varies) = self.states.finish();
        let is_state = |field: &str| states.iter().any(|s| s.field == field);
        self.timing.moves = self.activity.finish(is_state);
        let mut checks = Checks {
            states,
            varies,
            ..Checks::default()
        };
        let mut notes = Vec::new();
        if let Some((a, b)) = self.offset
            && b - a > MAX_OFFSET_RANGE
        {
            notes.push(format!(
                "t - t_sensor varies from {} to {}",
                signed(a),
                signed(b)
            ));
        }
        // Many fields are constant by design; a stream whose every float column is
        // constant or empty looks like a sensor that does not work.
        let flat = |f: &Floats| f.count == 0 || f.min == f.max;
        if rows > MIN_INTERVALS as u64 && !self.floats.is_empty() && self.floats.iter().all(flat) {
            checks.flat = true;
            let values: Vec<String> = self
                .floats
                .iter()
                .map(|f| match f.count {
                    0 => format!("{} = null", f.name),
                    _ => format!("{} = {}", f.name, f.min),
                })
                .collect();
            notes.push(format!(
                "every float column is constant or without values: {}",
                names(&values)
            ));
        }
        self.timing.sensor = self.stamps.timing(&self.timing).map(Box::new);
        (checks, notes, self.timing)
    }
}

impl Timing {
    /// `t` went back to `v`: the jumps past it were the clock's, not silences.
    fn back_to(&mut self, v: i64) {
        let mut from = None;
        while let Some((at, _)) = self.long.pop_if(|(at, d)| *at + *d > v) {
            from = Some(at);
        }
        if let Some(at) = from.filter(|at| v - at >= MIN_GAP) {
            self.long.push((at, v - at));
        }
    }

    /// The median interval.
    fn median(&self) -> Option<i64> {
        if self.sample.len() < MIN_INTERVALS {
            return None;
        }
        let mut s = self.sample.clone();
        let mid = s.len() / 2;
        Some(*s.select_nth_unstable(mid).1).filter(|m| *m > 0)
    }

    /// The median interval, and those near it, when most are.
    fn regular(&self) -> Option<(i64, Vec<i64>)> {
        let usual = self.median()?;
        let close = self.sample.iter().copied().filter(|d| near(*d, usual));
        let close: Vec<i64> = close.collect();
        let most = close.len() as f64 >= REGULAR_SHARE * self.sample.len() as f64;
        most.then_some((usual, close))
    }

    /// The median interval of a stream that keeps to it while it records, and whether it
    /// records most of the time.
    fn rhythm(&self, holes: &[(i64, i64)]) -> Option<(i64, bool)> {
        let (usual, close) = self.regular()?;
        let stride = self.stride as f64;
        let sum = |of: &mut dyn Iterator<Item = i64>| of.map(|d| d as f64).sum::<f64>();
        let regular = sum(&mut close.into_iter()) * stride;
        // Many rows in one short burst show no rhythm.
        if regular <= MIN_GAP as f64 {
            return None;
        }
        let short = self.sample.iter().copied();
        let short = sum(&mut short.filter(|d| (1..MIN_GAP).contains(d))) * stride;
        // The longest interval is left out: a silence is no evidence that silences are usual.
        let long = self.long.iter().map(|(at, d)| net(holes, *at, at + d));
        let long: Vec<i64> = long.collect();
        let longest = long.iter().max().copied().unwrap_or_default();
        let total = short + sum(&mut long.into_iter()) - longest as f64;
        Some((usual, regular >= CONTINUOUS_SHARE * total))
    }
}

/// Within ±50% of `usual`.
fn near(d: i64, usual: i64) -> bool {
    (d - usual).abs().saturating_mul(2) <= usual
}

/// The time from `a` to `b` without the recording's holes.
fn net(holes: &[(i64, i64)], a: i64, b: i64) -> i64 {
    let first = holes.partition_point(|(at, d)| at + d <= a);
    let lost: i64 = holes[first..]
        .iter()
        .take_while(|(at, _)| *at < b)
        .map(|(at, d)| (at + d).min(b) - (*at).max(a))
        .sum();
    b - a - lost
}

/// The times when no stream recorded, in order: `(start, duration)`. Longer than a silence of
/// the fastest stream would be.
fn holes(streams: &[(i64, i64, &Timing)]) -> Vec<(i64, i64)> {
    let Some(fastest) = streams.iter().filter_map(|(_, _, t)| t.median()).min() else {
        return Vec::new();
    };
    // +1 when a stream falls silent, -1 when it records again; a sample inside ends a hole.
    let mut turns: Vec<(i64, i64)> = Vec::new();
    for (start, end, t) in streams {
        turns.push((*start, -1));
        turns.push((*end, 1));
        turns.extend(t.long.iter().flat_map(|(at, d)| [(*at, 1), (at + d, -1)]));
    }
    turns.sort_unstable();
    let all = streams.len() as i64;
    let mut silent = all;
    let mut out = Vec::new();
    for pair in turns.windows(2) {
        silent += pair[0].1;
        let d = pair[1].0 - pair[0].0;
        if silent >= all && d > MIN_GAP.max(GAP_FACTOR * fastest) {
            out.push((pair[0].0, d));
        }
    }
    out
}

/// Judges the rhythm of each stream against its own and the other streams', once all are
/// written. A time without any sample says nothing about one stream, so it is left out of
/// everything else. Returns those the recording paused for.
pub fn judge(streams: &mut [StreamMeta]) -> Vec<(i64, i64)> {
    let timings: Vec<Option<(i64, i64, Timing)>> = streams
        .iter_mut()
        .map(|s| {
            let t = s.timing.take()?;
            let (start, end) = t.span?;
            Some((start, end, t))
        })
        .collect();
    let holes = holes(
        &timings
            .iter()
            .flatten()
            .map(|(a, b, t)| (*a, *b, t))
            .collect::<Vec<_>>(),
    );

    /// A continuous stream: its first and last sample, and its silences, the longest first.
    struct Continuous {
        index: usize,
        start: i64,
        end: i64,
        usual: i64,
        /// `(start, end, duration without the holes)`
        silences: Vec<(i64, i64, i64)>,
    }
    let mut continuous = Vec::new();
    for (index, (s, t)) in streams.iter_mut().zip(&timings).enumerate() {
        let Some((start, end, t)) = t else { continue };
        // Samples are missing when none was made: the delay of the messages plays no part.
        let made = t.sensor.as_deref().unwrap_or(t);
        let rhythm = made.rhythm(&holes);
        let usual = rhythm.filter(|(_, most)| *most).map(|(usual, _)| usual);
        s.checks.period_ns = usual;
        if t.backwards > 0 && rhythm.is_some() {
            s.checks.backwards = t.backwards;
            s.notes.push(format!(
                "t goes backwards {} time(s), first after {}",
                t.backwards,
                time(t.first_backwards.unwrap_or_default())
            ));
        }
        let Some((pace, _)) = rhythm else {
            continue;
        };
        let mut silences: Vec<(i64, i64, i64)> = made
            .long
            .iter()
            .map(|(at, d)| (*at, at + d, net(&holes, *at, at + d)))
            .filter(|(_, _, d)| *d > MIN_GAP.max(GAP_FACTOR * pace))
            .collect();
        silences.sort_by_key(|(_, _, d)| std::cmp::Reverse(*d));
        s.checks.on_off = usual.is_none() && silences.len() > 1;
        if let Some((at, _, d)) = silences.first() {
            let (n, d, at) = (silences.len(), duration(*d), time(*at));
            let pace = duration(pace);
            let by = if t.sensor.is_some() {
                " by t_sensor"
            } else {
                ""
            };
            s.notes.push(match usual {
                Some(_) => format!(
                    "silent {n} time(s){by} longer than {GAP_FACTOR}× its usual interval ({pace}), longest {d} at {at}"
                ),
                None => format!(
                    "on and off{by}: every {pace} while it records, silent {n} time(s), longest {d} at {at}"
                ),
            });
        }
        if let Some(usual) = usual {
            continuous.push(Continuous {
                index,
                start: *start,
                end: *end,
                usual,
                silences,
            });
        }
    }

    // Most streams have ended by then: one that lingers doesn't make the others early.
    let mut ends: Vec<i64> = continuous.iter().map(|c| c.end).collect();
    ends.sort_unstable();
    let end = ends.get(ends.len() / 2).copied().unwrap_or_default();
    let last = ends.last().copied().unwrap_or_default();
    for c in &continuous {
        let checks = &mut streams[c.index].checks;
        for (a, b, d) in c.silences.iter().take(COMPARED) {
            let around = continuous
                .iter()
                .filter(|o| o.index != c.index && o.start <= *a && o.end >= *b);
            let (others, kept) = around.fold((0, 0), |(all, kept), o| {
                let mut longest = o.silences.iter().take(COMPARED);
                let hit = longest.any(|(x, y, _)| 2 * ((*b).min(*y) - (*a).max(*x)) > b - a);
                (all + 1, kept + usize::from(!hit))
            });
            if 2 * kept >= others {
                let s = checks.silence.get_or_insert(Silence {
                    at_ns: *a,
                    ns: *d,
                    others,
                    kept,
                    times: 0,
                });
                s.times += 1;
            } else {
                checks.shared.get_or_insert((*a, *d));
            }
        }
        let long = |d: &i64| *d > MIN_GAP.max(GAP_FACTOR * c.usual);
        if let Some(d) = Some(net(&holes, c.end, end)).filter(long) {
            let others = continuous
                .iter()
                .filter(|o| o.index != c.index && o.start <= c.end);
            let (others, kept) = others.fold((0, 0), |(all, kept), o| {
                let mut longest = o.silences.iter().take(COMPARED);
                let hit = 2 * (o.end - c.end) < end - c.end
                    || longest.any(|(x, y, _)| 2 * (end.min(*y) - c.end.max(*x)) > end - c.end);
                (all + 1, kept + usize::from(!hit))
            });
            checks.ended = Some(Silence {
                at_ns: c.end,
                ns: d,
                others,
                kept,
                times: 1,
            });
            let (at, d) = (time(c.end), duration(d));
            streams[c.index]
                .notes
                .push(format!("silent after {at} until the end ({d})"));
        } else if let Some(d) = Some(net(&holes, c.end, last)).filter(long) {
            checks.shared.get_or_insert((c.end, d));
        }
    }
    // A pause needs something that was recording, before and after.
    let around = |(at, d): &(i64, i64)| {
        let mut c = continuous.iter();
        c.any(|c| c.start <= *at && c.end >= at + d)
    };
    holes.iter().copied().filter(around).collect()
}

fn names(items: &[String]) -> String {
    let shown = items[..items.len().min(NAMES)].join(", ");
    match items.len().saturating_sub(NAMES) {
        0 => shown,
        more => format!("{shown} and {more} more"),
    }
}

pub fn duration(ns: i64) -> String {
    let s = ns as f64 / SEC as f64;
    match s {
        s if s < 1.0 => format!("{} ms", trim(s * 1e3)),
        s if s < 120.0 => format!("{} s", trim(s)),
        s if s < 7200.0 => format!("{} min", trim(s / 60.0)),
        s => format!("{} h", trim(s / 3600.0)),
    }
}

fn signed(ns: i64) -> String {
    if ns < 0 {
        format!("-{}", duration(-ns))
    } else {
        duration(ns)
    }
}

/// Up to 3 significant decimals, without trailing zeros.
fn trim(v: f64) -> String {
    let s = format!("{v:.3}");
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

/// A UTC time, or seconds since boot before 2000.
pub fn time(ns: i64) -> String {
    if ns < Y2000 {
        return format!("{} s", trim(ns as f64 / SEC as f64));
    }
    DateTime::from_timestamp_nanos(ns)
        .format("%Y-%m-%d %H:%M:%S%.3f")
        .to_string()
        .trim_end_matches(".000")
        .to_string()
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use datafusion::arrow::array::{Float64Array, TimestampNanosecondArray};
    use datafusion::arrow::datatypes::{Field, Schema, TimeUnit};

    use super::*;

    fn batch(t: &[i64], x: &[f64]) -> RecordBatch {
        let schema = Schema::new(vec![
            Field::new(T, DataType::Timestamp(TimeUnit::Nanosecond, None), false),
            Field::new("x", DataType::Float64, true),
        ]);
        RecordBatch::try_new(
            Arc::new(schema),
            vec![
                Arc::new(TimestampNanosecondArray::from(t.to_vec())),
                Arc::new(Float64Array::from(x.to_vec())),
            ],
        )
        .unwrap()
    }

    /// A stream of one float column, checked alone; `judge` does the rest.
    fn stream(name: &str, t: &[i64], x: &[f64]) -> StreamMeta {
        let mut s = Scan::new(t.len() as u64, t.first().copied(), t.last().copied());
        // Two batches, so intervals across batches count.
        let mid = t.len() / 2;
        s.observe(&batch(&t[..mid], &x[..mid]));
        s.observe(&batch(&t[mid..], &x[mid..]));
        let (checks, notes, timing) = s.finish(t.len() as u64);
        StreamMeta {
            name: name.into(),
            type_: String::new(),
            encoding: String::new(),
            rows: t.len() as u64,
            start_ns: t.iter().min().copied(),
            end_ns: t.iter().max().copied(),
            decoded: true,
            columns: Vec::new(),
            dataset: String::new(),
            notes,
            qos: None,
            checks,
            timing: Some(timing),
        }
    }

    /// A stream whose rows carry the time they were made, `(t, t_sensor)` in ms, beside one
    /// that records every second; returns its checks and notes.
    fn stamped(rows: &[(i64, i64)]) -> (Checks, Vec<String>) {
        let ms = |of: fn(&(i64, i64)) -> i64| {
            let v = rows.iter().map(|r| of(r) * 1_000_000);
            Arc::new(TimestampNanosecondArray::from(v.collect::<Vec<_>>())) as ArrayRef
        };
        let batch = RecordBatch::try_from_iter([(T, ms(|r| r.0)), (T_SENSOR, ms(|r| r.1))]);
        let batch = batch.unwrap();
        let mut scan = Scan::new(rows.len() as u64, None, None);
        let mid = rows.len() / 2;
        scan.observe(&batch.slice(0, mid));
        scan.observe(&batch.slice(mid, rows.len() - mid));
        let (checks, notes, timing) = scan.finish(rows.len() as u64);
        let mut s = stream("s", &[0], &[0.0]);
        (s.checks, s.notes, s.timing) = (checks, notes, Some(timing));
        let mut streams = [s, stream("other", &seconds(0..60), &[1.0; 60])];
        judge(&mut streams);
        let [s, _] = streams;
        (s.checks, s.notes)
    }

    fn seconds(t: impl IntoIterator<Item = i64>) -> Vec<i64> {
        t.into_iter().map(|s| s * SEC).collect()
    }

    /// Judges streams given by their times, in seconds.
    fn judged<const N: usize>(times: [Vec<i64>; N]) -> ([StreamMeta; N], Vec<(i64, i64)>) {
        let mut i = 0;
        let mut streams = times.map(|t| {
            i += 1;
            let x: Vec<f64> = (0..t.len()).map(|i| i as f64).collect();
            stream(&format!("s{i}"), &seconds(t), &x)
        });
        let holes = judge(&mut streams);
        (streams, holes)
    }

    #[test]
    fn a_silence_while_another_stream_records() {
        // Every 2 s, then 16 s.
        let t = vec![0, 2, 4, 6, 8, 10, 26];
        let ([s, other], holes) = judged([t, (0..30).collect()]);
        assert_eq!(s.checks.period_ns, Some(2 * SEC));
        let silence = Silence {
            at_ns: 10 * SEC,
            ns: 16 * SEC,
            others: 1,
            kept: 1,
            times: 1,
        };
        assert_eq!(s.checks.silence, Some(silence));
        assert_eq!(
            s.notes,
            ["silent 1 time(s) longer than 5× its usual interval (2 s), longest 16 s at 10 s"]
        );
        assert_eq!(other.checks.silence, None);
        assert_eq!(holes, []);
    }

    /// Nothing else recorded: the recorder paused, and no stream is to blame.
    #[test]
    fn a_silence_without_a_witness_is_a_hole() {
        let t: Vec<i64> = (0..20).chain(120..140).collect();
        let ([a, b], holes) = judged([t.clone(), t]);
        assert_eq!(holes, [(19 * SEC, 101 * SEC)]);
        for s in [a, b] {
            assert_eq!(s.checks.period_ns, Some(SEC));
            assert_eq!((s.checks.silence, s.checks.ended), (None, None));
            assert_eq!(s.notes, [""; 0]);
        }
    }

    /// Late messages arrive in bursts and fill the hole: the sensor's own times show it.
    #[test]
    fn a_silence_is_judged_on_the_sensor_s_time() {
        // Every 100 ms, every other message late by 90 ms, and nothing made between 30 and
        // 33 s. In the second case all are late by 1.9 s from 15 s on, until the silence.
        for (late, at) in [(0, 30_095), (1_900, 31_995)] {
            let made = (1..600).map(|i| i * 100);
            let made = made.filter(|s| !(30_100..33_000).contains(s));
            let rows = made.map(|s| match s {
                15_000..=30_000 => (s + 5 + 90 * (s / 100 % 2) + late, s),
                s => (s + 5 + 90 * (s / 100 % 2), s),
            });
            let (checks, notes) = stamped(&rows.collect::<Vec<_>>());
            let silence = checks.silence.unwrap();
            assert!((at * 1_000_000 - silence.at_ns).abs() <= 90_000_000);
            assert_eq!(silence.ns, 3 * SEC);
            let by = "silent 1 time(s) by t_sensor longer than 5× its usual interval (100 ms), longest 3 s";
            assert!(notes.last().unwrap().starts_with(by));
        }
        // Late, not missing.
        let late = (1..600).map(|i| i * 100).map(|s| match s {
            20_000..24_000 => (23_700 + s / 100, s),
            s => (s + 5, s),
        });
        let (checks, notes) = stamped(&late.collect::<Vec<_>>());
        assert_eq!((checks.period_ns, checks.silence), (Some(SEC / 10), None));
        assert_eq!(notes, ["t - t_sensor varies from 5 ms to 3.9 s"]);
    }

    /// Late from the first message on, by 60% of a silence that then catches up.
    #[test]
    fn a_silence_that_ends_a_delay() {
        let made = (1..600).map(|i| i * 100);
        let made = made.filter(|s| !(30_100..32_500).contains(s));
        let rows = made.map(|s| (s + if s <= 30_000 { 1_800 } else { 300 }, s));
        let (checks, _) = stamped(&rows.collect::<Vec<_>>());
        assert_eq!(checks.silence.unwrap().ns, 5 * SEC / 2);
    }

    /// The sensor's clock is set, forward or back: nothing is missing.
    #[test]
    fn a_sensor_clock_set_is_not_a_silence() {
        for by in [1_700_000_000_000, 1_500, -20_000] {
            let rows = (0..600).map(|i| i * 100);
            let rows = rows.map(|t| (t, 50_000 + t + if t < 30_000 { 0 } else { by }));
            let (checks, _) = stamped(&rows.collect::<Vec<_>>());
            assert_eq!(checks.period_ns, Some(SEC / 10));
            assert_eq!((checks.silence, checks.ended), (None, None));
        }
    }

    /// The recorder falls behind: the last message was made seconds before it arrived.
    #[test]
    fn a_late_recorder_is_not_an_end() {
        let rows = (1..500).map(|i| i * 100);
        let rows = rows.map(|s| (s + 5 + (s - 40_000).max(0), s));
        let (checks, _) = stamped(&rows.collect::<Vec<_>>());
        assert_eq!(checks.period_ns, Some(SEC / 10));
        assert_eq!(
            (checks.silence, checks.shared, checks.ended),
            (None, None, None)
        );
    }

    /// One stream that lingers doesn't make the others end early.
    #[test]
    fn a_silence_until_the_end() {
        let ([dies, a, b, lingers], _) = judged([
            (0..90).collect(),
            (0..100).collect(),
            (0..100).collect(),
            (0..130).collect(),
        ]);
        let ended = Silence {
            at_ns: 89 * SEC,
            ns: 10 * SEC,
            others: 3,
            kept: 3,
            times: 1,
        };
        assert_eq!(dies.checks.ended, Some(ended));
        assert_eq!(dies.notes, ["silent after 89 s until the end (10 s)"]);
        for s in [&a, &b] {
            assert_eq!(s.checks.ended, None);
            assert_eq!(s.checks.shared, Some((99 * SEC, 30 * SEC)));
        }
        assert_eq!(lingers.checks.shared, None);
    }

    /// A topic sent during tasks is not silent between them; one that dies once is.
    #[test]
    fn a_habit_is_not_a_silence() {
        let tasks = (0..5)
            .flat_map(|k| (0..10).map(move |i| 40 * k + i))
            .collect();
        let dies = (0..10).chain(180..200).collect();
        let ([tasks, dies, _], _) = judged([tasks, dies, (0..200).collect()]);
        assert!(tasks.checks.on_off);
        assert_eq!(tasks.checks.silence, None);
        assert_eq!(
            tasks.notes,
            ["on and off: every 1 s while it records, silent 4 time(s), longest 31 s at 9 s"]
        );
        assert_eq!(dies.checks.silence.unwrap().ns, 171 * SEC);
    }

    /// One wrong time is the clock's: neither a silence, nor the end of the recording.
    #[test]
    fn a_jump_forward_and_back_is_not_a_silence() {
        let t = (0..20).chain([9000]).chain(21..60).collect();
        let ([bad, good], holes) = judged([t, (0..60).collect()]);
        assert_eq!((bad.checks.silence, bad.checks.backwards), (None, 1));
        assert_eq!(good.checks.ended, None);
        assert_eq!(holes, []);
    }

    #[test]
    fn no_rhythm_in_bursts_or_at_random() {
        let ([s], _) = judged([vec![0, 1, 7, 8, 30, 31, 90]]);
        assert_eq!(s.checks.period_ns, None);
        let ([s], _) = judged([vec![5; 8]]);
        assert_eq!(s.checks.period_ns, None);
        // A header of 30 rows 5 µs apart, then one row.
        let mut t: Vec<i64> = (0..30).map(|i| i * 5_000).collect();
        t.push(100 * SEC);
        let mut s = [stream("header", &t, &[1.0; 31])];
        judge(&mut s);
        assert_eq!((s[0].checks.period_ns, s[0].checks.on_off), (None, false));
    }

    #[test]
    fn backwards_time_and_flat_columns() {
        let t = seconds([0, 1, 2, 3, 4, 5, 6, 5, 7, 8, 9, 10, 11]);
        let mut s = [stream("s", &t, &[0.0; 13])];
        judge(&mut s);
        assert_eq!((s[0].checks.backwards, s[0].checks.flat), (1, true));
        assert_eq!(
            s[0].notes,
            [
                "every float column is constant or without values: x = 0",
                "t goes backwards 1 time(s), first after 6 s"
            ]
        );
        let s = stream("s", &t, &[f64::NAN; 13]);
        assert!(s.checks.flat);
        assert_eq!(
            s.notes,
            ["every float column is constant or without values: x = null"]
        );
        // No rhythm: no backward step reported.
        let ([s], _) = judged([vec![0, 9, 2, 30, 31, 70]]);
        assert_eq!(s.checks.backwards, 0);
    }

    #[test]
    fn times_read_as_dates_or_seconds() {
        assert_eq!(time(112_500_000_000), "112.5 s");
        assert_eq!(time(991_867_998 * SEC), "2001-06-06 22:53:18");
        assert_eq!(duration(16 * SEC), "16 s");
        assert_eq!(duration(SEC / 50), "20 ms");
        assert_eq!(duration(600 * SEC), "10 min");
    }
}
