//! Writing one stream into the store: batches are spilled to a temporary Arrow IPC
//! file (memory stays bounded whatever the interleaving of streams in a recording),
//! then written in one go as a Parquet file whose page statistics let a time range
//! skip the rest of the stream.

use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use datafusion::arrow::array::{
    Array, ArrayRef, AsArray, ListArray, RecordBatch, StringArray, StructArray, new_null_array,
};
use datafusion::arrow::compute::cast;
use datafusion::arrow::datatypes::{DataType, Field, SchemaRef, TimestampNanosecondType};
use datafusion::arrow::error::ArrowError;
use datafusion::arrow::ipc::reader::FileReader;
use datafusion::arrow::ipc::writer::FileWriter;
use datafusion::arrow::json::writer::{EncoderOptions, make_encoder};
use parquet::arrow::ArrowWriter;
use parquet::basic::{Compression, ZstdLevel};
use parquet::file::properties::{EnabledStatistics, WriterProperties};
use serde::{Deserialize, Serialize};
use wb_core::error::{ErrorKind, Result, WbError, err};

use crate::checks::{Checks, Scan};
use crate::columns::T;

/// Stream note for a time that never changes.
pub const FROZEN_T: &str = "t is the same on every row";

/// Bytes a row group may reach before the next one starts; most streams have a single one.
const ROW_GROUP_BYTES: usize = if cfg!(test) { 1 << 20 } else { 128 << 20 };

/// What the store knows about one extracted stream.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StreamMeta {
    /// Topic, ULog message name, or `table` for table-like files.
    pub name: String,
    /// Message type (`sensor_msgs/msg/Imu`) or file format.
    #[serde(rename = "type")]
    pub type_: String,
    pub encoding: String,
    pub rows: u64,
    pub start_ns: Option<i64>,
    pub end_ns: Option<i64>,
    /// `false` when only the timing (and size) of messages was kept.
    pub decoded: bool,
    pub columns: Vec<String>,
    /// Parquet file, relative to the recording's directory.
    pub dataset: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<String>,
    /// The publishers' QoS in short (ROS 2 bags): `reliable, volatile, depth 10`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub qos: Option<String>,
    /// What the extraction checks found, for the recording's notes.
    #[serde(default, skip_serializing_if = "Checks::is_empty")]
    pub checks: Checks,
}

pub fn io_err(what: impl std::fmt::Display) -> impl FnOnce(std::io::Error) -> WbError {
    move |e| err(ErrorKind::Io, format!("{what}: {e}"))
}

fn arrow_err(e: impl std::fmt::Display) -> WbError {
    err(ErrorKind::Internal, format!("arrow: {e}"))
}

fn parquet_err(e: impl std::fmt::Display) -> WbError {
    err(ErrorKind::Io, format!("writing the store: {e}"))
}

/// `batch` with the columns of `schema`: those it lacks are null.
fn widen(batch: &RecordBatch, schema: &SchemaRef) -> Result<RecordBatch, ArrowError> {
    let columns = schema
        .fields()
        .iter()
        .map(|f| {
            widen_column(
                batch.column_by_name(f.name()),
                f.data_type(),
                batch.num_rows(),
            )
        })
        .collect::<Result<_, _>>()?;
    RecordBatch::try_new(schema.clone(), columns)
}

/// `column` as `to`, whose structs may hold more fields, inside lists too.
fn widen_column(
    column: Option<&ArrayRef>,
    to: &DataType,
    rows: usize,
) -> Result<ArrayRef, ArrowError> {
    let Some(column) = column else {
        return Ok(new_null_array(to, rows));
    };
    match (column.data_type(), to) {
        (from, to) if from == to => Ok(column.clone()),
        (DataType::Struct(_), DataType::Struct(fields)) => {
            let s = column.as_struct();
            let columns = fields
                .iter()
                .map(|f| widen_column(s.column_by_name(f.name()), f.data_type(), rows))
                .collect::<Result<_, _>>()?;
            Ok(Arc::new(StructArray::try_new(
                fields.clone(),
                columns,
                s.nulls().cloned(),
            )?))
        }
        (DataType::List(_), DataType::List(item)) => {
            let l = column.as_list::<i32>();
            let values = widen_column(Some(l.values()), item.data_type(), l.values().len())?;
            Ok(Arc::new(ListArray::try_new(
                item.clone(),
                l.offsets().clone(),
                values,
                l.nulls().cloned(),
            )?))
        }
        (DataType::Null, _) => Ok(new_null_array(to, rows)),
        (DataType::Struct(_) | DataType::List(_), DataType::Utf8) => json_text(column),
        _ => cast(column, to),
    }
}

/// Structs or lists as texts, in JSON.
fn json_text(column: &ArrayRef) -> Result<ArrayRef, ArrowError> {
    let encoder = EncoderOptions::default();
    let field = Arc::new(Field::new("v", column.data_type().clone(), true));
    let mut encoder = make_encoder(&field, column, &encoder)?;
    let texts: StringArray = (0..column.len())
        .map(|i| {
            (!column.is_null(i)).then(|| {
                let mut out = Vec::new();
                encoder.encode(i, &mut out);
                String::from_utf8_lossy(&out).into_owned()
            })
        })
        .collect();
    Ok(Arc::new(texts))
}

/// A stream being extracted.
pub struct StreamSink {
    pub meta: StreamMeta,
    /// Whether the extraction checks run on it.
    pub checked: bool,
    /// Whether a batch may bring new columns, or widen a column's type: its schema must
    /// then hold every column of the batches before it.
    pub grows: bool,
    spill: PathBuf,
    /// The spill files already closed, each with its own schema.
    parts: Vec<PathBuf>,
    writer: Option<FileWriter<File>>,
    schema: Option<SchemaRef>,
}

impl StreamSink {
    /// `dir` is the recording's temporary directory; `index` numbers the dataset.
    pub fn new(dir: &Path, index: usize, name: &str, type_: &str, encoding: &str) -> Self {
        Self {
            meta: StreamMeta {
                name: name.to_string(),
                type_: type_.to_string(),
                encoding: encoding.to_string(),
                rows: 0,
                start_ns: None,
                end_ns: None,
                decoded: false,
                columns: Vec::new(),
                dataset: format!("data/{index:04}.parquet"),
                notes: Vec::new(),
                qos: None,
                checks: Checks::default(),
            },
            checked: true,
            grows: false,
            parts: Vec::new(),
            spill: dir.join(format!("spill-{index:04}.arrow")),
            writer: None,
            schema: None,
        }
    }

    pub fn note(&mut self, note: impl Into<String>) {
        let note = note.into();
        if !self.meta.notes.contains(&note) {
            self.meta.notes.push(note);
        }
    }

    /// Appends a batch (all batches of a stream share one schema, unless it `grows`).
    pub fn append(&mut self, batch: RecordBatch) -> Result<()> {
        if batch.num_rows() == 0 {
            return Ok(());
        }
        if self.grows
            && self.schema.as_ref() != Some(&batch.schema())
            && let Some(mut writer) = self.writer.take()
        {
            writer.finish().map_err(arrow_err)?;
            let part = self
                .spill
                .with_extension(format!("{}.arrow", self.parts.len()));
            std::fs::rename(&self.spill, &part).map_err(io_err(part.display()))?;
            self.parts.push(part);
        }
        if self.writer.is_none() {
            let file = File::create(&self.spill).map_err(io_err(self.spill.display()))?;
            self.writer = Some(FileWriter::try_new(file, &batch.schema()).map_err(arrow_err)?);
            self.schema = Some(batch.schema());
        }
        if self.schema.as_ref() != Some(&batch.schema()) {
            return Err(err(
                ErrorKind::RecordingUnreadable,
                format!("stream {:?} changes its columns midway", self.meta.name),
            ));
        }
        if let Some(t) = batch.column_by_name(T) {
            let t = t.as_primitive::<TimestampNanosecondType>();
            for v in t.iter().flatten() {
                self.meta.start_ns = Some(self.meta.start_ns.map_or(v, |s| s.min(v)));
                self.meta.end_ns = Some(self.meta.end_ns.map_or(v, |e| e.max(v)));
            }
        }
        self.meta.rows += batch.num_rows() as u64;
        self.writer
            .as_mut()
            .expect("writer created above")
            .write(&batch)
            .map_err(arrow_err)
    }

    /// Writes the stream's Parquet file under `dir` and returns its metadata. A stream
    /// without rows produces no file.
    pub fn finish(mut self, dir: &Path) -> Result<Option<StreamMeta>> {
        let Some(mut writer) = self.writer.take() else {
            return Ok(None);
        };
        // A reader may already have said why (ULog: "timestamp 0 (not set) on every row").
        let explained = self.meta.notes.iter().any(|n| n.ends_with("on every row"));
        if self.meta.rows > 1
            && self.meta.start_ns.is_some()
            && self.meta.start_ns == self.meta.end_ns
            && !explained
        {
            self.note(FROZEN_T);
        }
        writer.finish().map_err(arrow_err)?;
        drop(writer);
        // The last batch's schema holds every column.
        let schema = self.schema.take().expect("set with the writer");
        self.parts.push(self.spill.clone());
        self.meta.columns = crate::columns::flat_columns(&schema)
            .into_iter()
            .map(|c| c.name)
            .collect();
        let path = dir.join(&self.meta.dataset);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(io_err(parent.display()))?;
        }
        let props = WriterProperties::builder()
            .set_compression(Compression::ZSTD(ZstdLevel::default()))
            // Min and max per page: a narrow `WHERE t BETWEEN …` skips most of a long stream.
            .set_statistics_enabled(EnabledStatistics::Page)
            .set_data_page_row_count_limit(8192)
            // A row group is held in memory until it is complete.
            .set_max_row_group_bytes(Some(ROW_GROUP_BYTES))
            .build();
        let file = File::create(&path).map_err(io_err(path.display()))?;
        let mut out =
            ArrowWriter::try_new(file, schema.clone(), Some(props)).map_err(parquet_err)?;
        let mut scan = self.checked.then(|| Scan::new(self.meta.rows));
        for part in &self.parts {
            let file = File::open(part).map_err(io_err(part.display()))?;
            for batch in FileReader::try_new(file, None).map_err(arrow_err)? {
                let mut batch = batch.map_err(arrow_err)?;
                if batch.schema() != schema {
                    batch = widen(&batch, &schema).map_err(arrow_err)?;
                }
                if let Some(scan) = scan.as_mut() {
                    scan.observe(&batch);
                }
                out.write(&batch).map_err(parquet_err)?;
            }
        }
        out.close().map_err(parquet_err)?;
        if let Some(scan) = scan {
            let (checks, notes) = scan.finish(self.meta.rows);
            self.meta.checks = checks;
            for n in notes {
                self.note(n);
            }
        }
        for part in &self.parts {
            std::fs::remove_file(part).map_err(io_err(part.display()))?;
        }
        Ok(Some(self.meta))
    }
}

#[cfg(test)]
mod tests {
    use datafusion::arrow::array::Float64Array;
    use datafusion::arrow::datatypes::Schema;
    use parquet::file::reader::{FileReader as _, SerializedFileReader};

    use super::*;

    #[test]
    fn large_rows_make_several_row_groups() {
        let dir = tempfile::tempdir().unwrap();
        let mut sink = StreamSink::new(dir.path(), 0, "s", "t", "e");
        let field = Field::new("v", DataType::Float64, true);
        let schema = Arc::new(Schema::new(vec![field]));
        // 3.2 MB that do not compress: well over one test-sized row group.
        let mut x = 1u64;
        for _ in 0..50 {
            let values = Float64Array::from_iter_values((0..8000).map(|_| {
                x = x.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
                (x >> 11) as f64
            }));
            let batch = RecordBatch::try_new(schema.clone(), vec![Arc::new(values)]).unwrap();
            sink.append(batch).unwrap();
        }
        let meta = sink.finish(dir.path()).unwrap().unwrap();
        let file = File::open(dir.path().join(&meta.dataset)).unwrap();
        let written = SerializedFileReader::new(file).unwrap();
        let groups = written.metadata().row_groups();
        assert!(groups.len() >= 3, "{} row group(s)", groups.len());
        assert_eq!(groups.iter().map(|g| g.num_rows()).sum::<i64>(), 400_000);
    }
}
