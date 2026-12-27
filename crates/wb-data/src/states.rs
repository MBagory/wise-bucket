//! Fields that hold a state: a few values in a whole recording, like a health flag or a
//! mode. A state that changes here and in few similar recordings is worth a look, whatever
//! it means ([ADR 0046](../../../docs/decisions/0046-notes-lead-with-what-few-peers-share.md)).

use std::collections::BTreeMap;

use datafusion::arrow::array::{Array, ArrayRef, AsArray, RecordBatch};
use datafusion::arrow::compute::cast;
use datafusion::arrow::compute::kernels::cmp::distinct;
use datafusion::arrow::datatypes::{DataType, Int64Type};
use datafusion::arrow::util::display::{ArrayFormatter, FormatOptions};
use serde::{Deserialize, Serialize};

use crate::columns::{T, T_SENSOR};

/// More values than this in one recording: a measure, a counter or a time, not a state.
const VALUES: usize = 5;
/// Characters kept of a value.
const LENGTH: usize = 24;

/// A state that changed in the recording: where it first did.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct State {
    pub field: String,
    pub at_ns: i64,
    pub from: String,
    pub to: String,
    /// How many times it changed.
    pub n: u64,
}

/// A number for a field of a stream, to store thousands of them in little room.
pub fn id(field: &str) -> u32 {
    // FNV-1a.
    field.bytes().fold(0x811c_9dc5, |h, b| {
        (h ^ u32::from(b)).wrapping_mul(0x0100_0193)
    })
}

/// One field while its stream is read.
#[derive(Default)]
struct Track {
    /// Its last value, as an array and in words.
    last: Option<ArrayRef>,
    value: String,
    values: Vec<String>,
    first: Option<(i64, String, String)>,
    n: u64,
    /// Too many values to be a state.
    measure: bool,
}

/// Follows every field of a stream but its times, lists and bytes.
#[derive(Default)]
pub struct States(BTreeMap<String, Track>);

impl States {
    pub fn observe(&mut self, batch: &RecordBatch) {
        let t = batch
            .column_by_name(T)
            .and_then(|c| cast(c, &DataType::Int64).ok());
        let Some(t) = t else { return };
        for (field, column) in batch.schema().fields().iter().zip(batch.columns()) {
            if ![T, T_SENSOR].contains(&field.name().as_str()) {
                self.field(field.name(), column, &t);
            }
        }
    }

    fn field(&mut self, name: &str, column: &ArrayRef, t: &ArrayRef) {
        match column.data_type() {
            DataType::Struct(fields) => {
                for (f, child) in fields.iter().zip(column.as_struct().columns()) {
                    self.field(&format!("{name}.{}", f.name()), child, t);
                }
            }
            d if d.is_numeric()
                || d.is_temporal()
                || matches!(
                    d,
                    DataType::Boolean | DataType::Utf8 | DataType::LargeUtf8 | DataType::Utf8View
                ) =>
            {
                if !self.0.contains_key(name) {
                    self.0.insert(name.to_string(), Track::default());
                }
                let track = self.0.get_mut(name).expect("just inserted");
                if !track.measure && track.follow(column, t).is_none() {
                    track.measure = true;
                }
            }
            _ => {}
        }
    }

    /// The states that changed, and the [`id`] of every field that did, state or not.
    pub fn finish(self) -> (Vec<State>, Vec<u32>) {
        let mut states = Vec::new();
        let mut varies = Vec::new();
        for (field, track) in self.0 {
            if !track.measure && track.first.is_none() {
                continue;
            }
            varies.push(id(&field));
            if let (false, Some((at_ns, from, to))) = (track.measure, track.first) {
                states.push(State {
                    field,
                    at_ns,
                    from,
                    to,
                    n: track.n,
                });
            }
        }
        (states, varies)
    }
}

impl Track {
    /// `None` when the field takes too many values.
    fn follow(&mut self, column: &ArrayRef, t: &ArrayRef) -> Option<()> {
        let n = column.len();
        if n == 0 {
            return Some(());
        }
        let options = FormatOptions::default().with_null("null");
        let format = ArrayFormatter::try_new(column, &options).ok()?;
        let value = |i: usize| match format.value(i).to_string().as_str() {
            "-0.0" => "0.0".to_string(),
            v => v.chars().take(LENGTH).collect(),
        };
        let starts = match &self.last {
            None => {
                self.value = value(0);
                self.values.push(self.value.clone());
                false
            }
            Some(last) => *last != column.slice(0, 1),
        };
        let changes = distinct(&column.slice(0, n - 1), &column.slice(1, n - 1)).ok()?;
        let changes = changes.values().set_indices().map(|i| i + 1);
        let times = t.as_primitive::<Int64Type>();
        for i in starts.then_some(0).into_iter().chain(changes) {
            let v = value(i);
            if v == self.value {
                continue;
            }
            if !self.values.contains(&v) {
                if self.values.len() == VALUES {
                    return None;
                }
                self.values.push(v.clone());
            }
            if self.first.is_none() && times.is_valid(i) {
                self.first = Some((times.value(i), self.value.clone(), v.clone()));
            }
            self.n += 1;
            self.value = v;
        }
        // A copy: a slice would keep the whole batch.
        self.last = Some(datafusion::arrow::compute::concat(&[&column.slice(n - 1, 1)]).ok()?);
        Some(())
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use datafusion::arrow::array::{
        BooleanArray, Float64Array, StringArray, StructArray, TimestampNanosecondArray,
    };
    use datafusion::arrow::datatypes::Field;

    use super::*;

    fn batch(t: std::ops::Range<i64>, ok: &[bool], mode: &[Option<&str>]) -> RecordBatch {
        let x: Vec<f64> = t.clone().map(|t| t as f64).collect();
        let zeros: Vec<f64> = t
            .clone()
            .map(|t| if t % 2 == 0 { 0.0 } else { -0.0 })
            .collect();
        let status = StructArray::from(vec![(
            Arc::new(Field::new("mode", DataType::Utf8, true)),
            Arc::new(StringArray::from(mode.to_vec())) as ArrayRef,
        )]);
        RecordBatch::try_from_iter([
            (
                T,
                Arc::new(TimestampNanosecondArray::from_iter_values(t)) as ArrayRef,
            ),
            ("ok", Arc::new(BooleanArray::from(ok.to_vec()))),
            ("x", Arc::new(Float64Array::from(x))),
            ("zero", Arc::new(Float64Array::from(zeros))),
            ("status", Arc::new(status)),
        ])
        .unwrap()
    }

    #[test]
    fn a_state_takes_a_few_values_and_a_measure_many() {
        let mut s = States::default();
        s.observe(&batch(0..4, &[true; 4], &[Some("a"); 4]));
        // Changes on the first row of a batch, back, and to nothing.
        s.observe(&batch(
            4..8,
            &[false, false, true, true],
            &[Some("a"), Some("a"), None, None],
        ));
        let (states, varies) = s.finish();
        let state = |field: &str, at_ns, from: &str, to: &str, n| State {
            field: field.into(),
            at_ns,
            from: from.into(),
            to: to.into(),
            n,
        };
        assert_eq!(
            states,
            [
                state("ok", 4, "true", "false", 2),
                state("status.mode", 6, "a", "null", 1)
            ]
        );
        assert_eq!(varies, ["ok", "status.mode", "x"].map(id));
    }
}
