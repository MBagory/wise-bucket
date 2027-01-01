//! Streams built from JSON-like rows (MAVLink messages…): each stream's columns are
//! inferred batch after batch: a field first set, or first a text, late in a recording
//! still gets its column. Arrays stay arrays; a field that is an array or an object in some
//! rows only is a text, where those are written as JSON.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use datafusion::arrow::array::{LargeBinaryArray, RecordBatch};
use datafusion::arrow::datatypes::{DataType, Field, FieldRef, Fields, Schema};
use datafusion::arrow::error::ArrowError;
use datafusion::arrow::json::reader::{Decoder, ReaderBuilder};
use serde_json::{Map, Value};
use wb_core::error::{ErrorKind, Result, err};

use crate::columns::{T, time_type};
use crate::extract::{BATCH, Extraction};
use crate::raw::{RAW, with_raw};
use crate::sink::StreamSink;

struct Stream {
    sink: StreamSink,
    rows: Vec<Value>,
    /// Each row's record as the file holds it, when the reader gives it.
    records: Vec<Vec<u8>>,
    columns: JsonColumns,
}

pub(crate) struct Rows {
    dir: PathBuf,
    /// Number of the first stream's file (`data/NNNN.parquet`), after the recording's
    /// other streams.
    first_index: usize,
    streams: Vec<Stream>,
    by_name: HashMap<String, usize>,
}

/// An object holding only `type` (how `serde` tags a unit enum) becomes its name.
fn simplify(v: Value) -> Value {
    match v {
        Value::Object(mut m) if m.len() == 1 && m.get("type").is_some_and(Value::is_string) => {
            m.remove("type").expect("checked above")
        }
        Value::Array(a) => Value::Array(a.into_iter().map(simplify).collect()),
        v => v,
    }
}

impl Rows {
    pub fn new(dir: &Path, first_index: usize) -> Self {
        Self {
            dir: dir.to_path_buf(),
            first_index,
            streams: Vec::new(),
            by_name: HashMap::new(),
        }
    }

    /// The dataset number of a stream created after these.
    pub fn next_index(&self) -> usize {
        self.first_index + self.streams.len()
    }

    /// Adds a row to stream `name` (created with `type_` and `encoding` on first use).
    pub fn push(
        &mut self,
        name: &str,
        type_: &str,
        encoding: &str,
        t_ns: i64,
        fields: Map<String, Value>,
    ) -> Result<()> {
        self.push_record(name, type_, encoding, t_ns, fields, None)
    }

    /// [`Rows::push`], with the row's record as the file holds it, for the column `raw`.
    pub fn push_record(
        &mut self,
        name: &str,
        type_: &str,
        encoding: &str,
        t_ns: i64,
        fields: Map<String, Value>,
        record: Option<&[u8]>,
    ) -> Result<()> {
        let index = match self.by_name.get(name) {
            Some(&i) => i,
            None => {
                let i = self.streams.len();
                let mut sink =
                    StreamSink::new(&self.dir, self.first_index + i, name, type_, encoding);
                sink.meta.decoded = true;
                sink.grows = true;
                self.streams.push(Stream {
                    sink,
                    rows: Vec::new(),
                    records: Vec::new(),
                    columns: JsonColumns::default(),
                });
                self.by_name.insert(name.to_string(), i);
                i
            }
        };
        let mut row: Map<String, Value> = fields
            .into_iter()
            .filter(|(k, _)| k != T)
            .map(|(k, v)| match k.as_str() {
                RAW if record.is_some() => (format!("{RAW}_field"), simplify(v)),
                _ => (k, simplify(v)),
            })
            .collect();
        row.insert(T.into(), t_ns.into());
        let stream = &mut self.streams[index];
        stream.rows.push(Value::Object(row));
        if let Some(r) = record {
            stream.records.push(r.to_vec());
        }
        if stream.rows.len() >= BATCH {
            flush(stream)?;
        }
        Ok(())
    }

    pub async fn finish(self, out: &Path) -> Result<Extraction> {
        let mut extraction = Extraction::default();
        for mut stream in self.streams {
            flush(&mut stream)?;
            if let Some(meta) = stream.sink.finish(out)? {
                extraction.streams.push(meta);
            }
        }
        Ok(extraction)
    }
}

/// The fields of `a`, then those only `b` has, each with a type that holds both.
fn merge_fields(a: &Fields, b: &Fields) -> Fields {
    let mut fields: Vec<FieldRef> = a.iter().cloned().collect();
    for f in b {
        match fields.iter_mut().find(|m| m.name() == f.name()) {
            Some(m) => {
                let merged = merge_types(m.data_type(), f.data_type());
                *m = Arc::new(Field::new(m.name(), merged, true));
            }
            None => fields.push(f.clone()),
        }
    }
    fields.into()
}

fn merge_types(a: &DataType, b: &DataType) -> DataType {
    match (a, b) {
        (a, b) if a == b => a.clone(),
        (DataType::Null, t) | (t, DataType::Null) => t.clone(),
        (DataType::Int64, DataType::Float64) | (DataType::Float64, DataType::Int64) => {
            DataType::Float64
        }
        (DataType::Struct(a), DataType::Struct(b)) => DataType::Struct(merge_fields(a, b)),
        (DataType::List(a), DataType::List(b)) => DataType::List(Arc::new(Field::new(
            a.name(),
            merge_types(a.data_type(), b.data_type()),
            true,
        ))),
        _ => DataType::Utf8,
    }
}

/// The type of a JSON value; an empty object says nothing about its fields.
fn type_of(v: &Value) -> DataType {
    match v {
        Value::Null => DataType::Null,
        Value::Bool(_) => DataType::Boolean,
        Value::Number(n) if n.is_i64() => DataType::Int64,
        Value::Number(_) => DataType::Float64,
        Value::String(_) => DataType::Utf8,
        Value::Array(items) => {
            let item = items
                .iter()
                .fold(DataType::Null, |t, v| merge_types(&t, &type_of(v)));
            DataType::List(Arc::new(Field::new("item", item, true)))
        }
        Value::Object(m) if m.is_empty() => DataType::Null,
        Value::Object(m) => DataType::Struct(
            m.iter()
                .map(|(k, v)| Arc::new(Field::new(k, type_of(v), true)))
                .collect(),
        ),
    }
}

/// Makes `v` readable as `to`: an object or a list in a column of texts becomes its JSON, and
/// an empty object nothing, as in a batch where no other row says what its fields are.
fn fit(v: &mut Value, to: &DataType) {
    match (&mut *v, to) {
        (Value::Object(m), _) if m.is_empty() => *v = Value::Null,
        (Value::Object(m), DataType::Struct(fields)) => {
            for f in fields {
                if let Some(v) = m.get_mut(f.name()) {
                    fit(v, f.data_type());
                }
            }
        }
        (Value::Array(items), DataType::List(item)) => {
            for v in items {
                fit(v, item.data_type());
            }
        }
        (Value::Object(_) | Value::Array(_), _) => *v = Value::String(v.to_string()),
        _ => {}
    }
}

/// The columns of rows given a batch at a time: those seen so far, and their decoder. A
/// batch may add columns or widen their types, so its stream's sink must `grow`.
#[derive(Default)]
pub(crate) struct JsonColumns {
    fields: Fields,
    decoder: Option<Decoder>,
}

impl JsonColumns {
    /// The rows (JSON objects, at most [`BATCH`]) as columns, `time` being the one that
    /// holds times, if any, and comes first. `None` without a row or a column.
    pub fn decode(
        &mut self,
        mut rows: Vec<Value>,
        time: Option<&str>,
    ) -> std::result::Result<Option<RecordBatch>, ArrowError> {
        let seen = rows.iter().fold(DataType::Null, |t, row| {
            // One row at a time: most bring nothing new.
            merge_types(&t, &type_of(row))
        });
        let merged = match seen {
            DataType::Struct(fields) => merge_fields(&self.fields, &fields),
            _ => self.fields.clone(),
        };
        if self.decoder.is_none() || merged != self.fields {
            self.fields = merged;
            let mut fields: Vec<FieldRef> = time
                .map(|t| Arc::new(Field::new(t, time_type(), true)))
                .into_iter()
                .collect();
            // Fields that were always null have no type to store.
            fields.extend(
                self.fields
                    .iter()
                    .filter(|f| Some(f.name().as_str()) != time && *f.data_type() != DataType::Null)
                    .cloned(),
            );
            if fields.is_empty() {
                return Ok(None);
            }
            self.decoder = Some(
                ReaderBuilder::new(Arc::new(Schema::new(fields)))
                    .with_batch_size(BATCH)
                    // A field that is a number in one row and a text in another is a text.
                    .with_coerce_primitive(true)
                    .build_decoder()?,
            );
        }
        let Some(decoder) = self.decoder.as_mut() else {
            return Ok(None);
        };
        let all = DataType::Struct(self.fields.clone());
        for row in &mut rows {
            if !matches!(row, Value::Object(m) if m.is_empty()) {
                fit(row, &all);
            }
        }
        decoder.serialize(&rows)?;
        decoder.flush()
    }
}

fn flush(stream: &mut Stream) -> Result<()> {
    if stream.rows.is_empty() {
        return Ok(());
    }
    let batch = stream
        .columns
        .decode(std::mem::take(&mut stream.rows), Some(T))
        .map_err(|e| {
            err(
                ErrorKind::RecordingUnreadable,
                format!("{}: {e}", stream.sink.meta.name),
            )
        })?;
    if let Some(mut batch) = batch {
        if !stream.records.is_empty() {
            let records = std::mem::take(&mut stream.records);
            batch = with_raw(batch, Arc::new(LargeBinaryArray::from_iter_values(records)))?;
        }
        stream.sink.append(batch)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use datafusion::arrow::array::{Array, AsArray};
    use datafusion::arrow::datatypes::Float64Type;

    /// Fields first set after the first batch, or of another type there, lose nothing.
    #[tokio::test]
    async fn columns_that_appear_or_change_late() {
        let dir = tempfile::tempdir().unwrap();
        let mut rows = Rows::new(dir.path(), 0);
        let n = BATCH as i64 + 2;
        for i in 0..n {
            let late = i >= BATCH as i64;
            let row = if late {
                serde_json::json!({"a": 0.5, "value": "on", "late": 7.5,
                    "list": [{"x": 1, "y": "new"}]})
            } else {
                serde_json::json!({"a": 1, "value": 3, "late": null, "list": [{"x": 1}]})
            };
            let Value::Object(row) = row else {
                unreachable!()
            };
            rows.push("s", "t", "json", i, row).unwrap();
        }
        let x = rows.finish(dir.path()).await.unwrap();
        let file = std::fs::File::open(dir.path().join(&x.streams[0].dataset)).unwrap();
        let batches: Vec<_> =
            parquet::arrow::arrow_reader::ParquetRecordBatchReader::try_new(file, 1 << 20)
                .unwrap()
                .map(|b| b.unwrap())
                .collect();
        let b = datafusion::arrow::compute::concat_batches(&batches[0].schema(), &batches).unwrap();
        let (first, last) = (0, n as usize - 1);
        let a = b.column_by_name("a").unwrap().as_primitive::<Float64Type>();
        assert_eq!((a.value(first), a.value(last)), (1.0, 0.5));
        let value = b.column_by_name("value").unwrap().as_string::<i32>();
        assert_eq!((value.value(first), value.value(last)), ("3", "on"));
        let late = b
            .column_by_name("late")
            .unwrap()
            .as_primitive::<Float64Type>();
        assert_eq!((late.is_null(first), late.value(last)), (true, 7.5));
        let list = b.column_by_name("list").unwrap().as_list::<i32>();
        let y = |row: usize| {
            let l = list.value(row);
            let y = l.as_struct().column_by_name("y").unwrap().clone();
            (!y.is_null(0)).then(|| y.as_string::<i32>().value(0).to_string())
        };
        assert_eq!((y(first), y(last)), (None, Some("new".into())));
        let left: Vec<_> = std::fs::read_dir(dir.path()).unwrap().flatten().collect();
        assert_eq!(left.len(), 1, "only data/ is left: {left:?}");
    }

    use proptest::prelude::*;

    fn scalar() -> impl Strategy<Value = Value> {
        prop_oneof![
            Just(Value::Null),
            any::<bool>().prop_map(Value::from),
            (-5i64..5).prop_map(Value::from),
            (-5i64..5).prop_map(|i| Value::from(i as f64 + 0.5)),
            "[a-c]{0,2}".prop_map(Value::from),
        ]
    }

    fn any_value() -> impl Strategy<Value = Value> {
        scalar().prop_recursive(2, 8, 3, |inner| {
            prop_oneof![
                prop::collection::vec(inner.clone(), 0..3).prop_map(Value::from),
                prop::collection::btree_map("[xy]", inner, 0..3)
                    .prop_map(|m| Value::Object(m.into_iter().collect())),
            ]
        })
    }

    /// What a stream of these rows holds, flushed before row `cut`: its columns with their
    /// types and how many values each has.
    fn stored(rows: &[Map<String, Value>], cut: usize) -> Vec<(String, DataType, usize)> {
        let dir = tempfile::tempdir().unwrap();
        let mut r = Rows::new(dir.path(), 0);
        for (i, row) in rows.iter().enumerate() {
            if i > 0 && i == cut {
                flush(&mut r.streams[0]).unwrap();
            }
            r.push("s", "t", "json", i as i64, row.clone()).unwrap();
        }
        let mut s = r.streams.remove(0);
        flush(&mut s).unwrap();
        let meta = s.sink.finish(dir.path()).unwrap().unwrap();
        let file = std::fs::File::open(dir.path().join(&meta.dataset)).unwrap();
        let mut columns: Vec<(String, DataType, usize)> = Vec::new();
        for b in
            parquet::arrow::arrow_reader::ParquetRecordBatchReader::try_new(file, 1 << 20).unwrap()
        {
            let b = b.unwrap();
            for (f, c) in b.schema().fields().iter().zip(b.columns()) {
                columns.push((
                    f.name().clone(),
                    sorted(f.data_type()),
                    c.len() - c.null_count(),
                ));
            }
        }
        columns.sort_by(|a, b| a.0.cmp(&b.0));
        columns
    }

    /// A type with its structs' fields by name: their order is the order they were seen in.
    fn sorted(t: &DataType) -> DataType {
        let field = |f: &FieldRef| Arc::new(Field::new(f.name(), sorted(f.data_type()), true));
        match t {
            DataType::Struct(fields) => {
                let mut fields: Vec<FieldRef> = fields.iter().map(field).collect();
                fields.sort_by(|a, b| a.name().cmp(b.name()));
                DataType::Struct(fields.into())
            }
            DataType::List(f) => DataType::List(field(f)),
            t => t.clone(),
        }
    }

    proptest! {
        #![proptest_config(ProptestConfig { failure_persistence: None, ..Default::default() })]
        /// Where a batch is cut changes nothing, whatever a field holds from row to row.
        #[test]
        fn a_cut_changes_nothing(
            rows in prop::collection::vec(
                prop::collection::btree_map("[a-c]", any_value(), 0..4)
                    .prop_map(|m| m.into_iter().collect::<Map<_, _>>()),
                1..6,
            ),
            cut in 1usize..6,
        ) {
            prop_assert_eq!(stored(&rows, 0), stored(&rows, cut));
        }
    }

    /// A field that is an object, a list and a number: its JSON as a text, across batches too.
    #[test]
    fn mixed_shapes_are_json_texts() {
        let dir = tempfile::tempdir().unwrap();
        let mut rows = Rows::new(dir.path(), 0);
        for (i, v) in [
            serde_json::json!({"x": 1}),
            serde_json::json!([1, 2]),
            serde_json::json!(3),
        ]
        .into_iter()
        .enumerate()
        {
            rows.push(
                "s",
                "t",
                "json",
                i as i64,
                Map::from_iter([("v".into(), v)]),
            )
            .unwrap();
            flush(&mut rows.streams[0]).unwrap();
        }
        let meta = rows.streams.remove(0).sink.finish(dir.path()).unwrap();
        let file = std::fs::File::open(dir.path().join(meta.unwrap().dataset)).unwrap();
        let b = parquet::arrow::arrow_reader::ParquetRecordBatchReader::try_new(file, 8)
            .unwrap()
            .next()
            .unwrap()
            .unwrap();
        let v = b.column_by_name("v").unwrap().as_string::<i32>();
        assert_eq!(
            v.iter().flatten().collect::<Vec<_>>(),
            [r#"{"x":1}"#, "[1,2]", "3"]
        );
    }
}
