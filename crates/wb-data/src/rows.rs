//! Streams built from JSON-like rows (MAVLink messages…): each stream's columns are
//! inferred by Arrow's JSON decoder, batch after batch: a field first set, or first a text,
//! late in a recording still gets its column. Arrays stay arrays.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use datafusion::arrow::array::LargeBinaryArray;
use datafusion::arrow::datatypes::{DataType, Field, FieldRef, Fields, Schema};
use datafusion::arrow::json::reader::{Decoder, ReaderBuilder, infer_json_schema_from_iterator};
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
    /// The columns seen so far, and their decoder.
    fields: Fields,
    decoder: Option<Decoder>,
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
                    fields: Fields::empty(),
                    decoder: None,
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

fn flush(stream: &mut Stream) -> Result<()> {
    if stream.rows.is_empty() {
        return Ok(());
    }
    let unreadable = |e: &dyn std::fmt::Display| {
        err(
            ErrorKind::RecordingUnreadable,
            format!("{}: {e}", stream.sink.meta.name),
        )
    };
    let inferred =
        infer_json_schema_from_iterator(stream.rows.iter().map(Ok)).map_err(|e| unreadable(&e))?;
    let merged = merge_fields(&stream.fields, inferred.fields());
    if stream.decoder.is_none() || merged != stream.fields {
        stream.fields = merged;
        // `t` first; fields that were always null have no type to store.
        let mut fields = vec![Arc::new(Field::new(T, time_type(), true))];
        fields.extend(
            stream
                .fields
                .iter()
                .filter(|f| f.name() != T && *f.data_type() != DataType::Null)
                .cloned(),
        );
        let schema = Arc::new(Schema::new(fields));
        stream.decoder = Some(
            ReaderBuilder::new(schema)
                .with_batch_size(BATCH)
                // A field that is a number in one row and a text in another is a text.
                .with_coerce_primitive(true)
                .build_decoder()
                .map_err(|e| unreadable(&e))?,
        );
    }
    let decoder = stream.decoder.as_mut().expect("built above");
    decoder
        .serialize(&std::mem::take(&mut stream.rows))
        .map_err(|e| unreadable(&e))?;
    if let Some(mut batch) = decoder.flush().map_err(|e| unreadable(&e))? {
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
}

#[cfg(test)]
#[path = "explore_rows.rs"]
mod explore_rows;
