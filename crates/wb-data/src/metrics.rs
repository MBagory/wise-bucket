//! Metrics precomputed per recording and per phase (ADR 0041): statistics of every numeric
//! field of every stream, for the whole log and each phase, plus the 22 catch22 features
//! where the field is evenly sampled. Computed in the background from the store's Parquet
//! files; the `metrics` table reads them.
//!
//! ```text
//! <recording dir>/
//!   metrics-<hash>.parquet     one row per stream, field and scope
//!   metrics-<hash>.json        written last: the summary for `recordings.notes`
//!   metrics-<hash>.error.txt   instead, when the computation failed
//! ```
//!
//! `<hash>` covers [`METRICS_VERSION`] and the phases: a marked range changes it, and the
//! metrics are computed again without extracting the recording again.

use std::collections::BTreeMap;
use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use datafusion::arrow::array::{
    Array, ArrayRef, AsArray, BooleanArray, Float64Array, Int64Array, RecordBatch, StringArray,
    TimestampNanosecondArray,
};
use datafusion::arrow::compute::cast;
use datafusion::arrow::datatypes::{DataType, Field, Float64Type, Int64Type, Schema, SchemaRef};
use parquet::arrow::ArrowWriter;
use parquet::arrow::ProjectionMask;
use parquet::arrow::arrow_reader::ParquetRecordBatchReaderBuilder;
use parquet::basic::{Compression, ZstdLevel};
use parquet::file::properties::WriterProperties;
use serde::{Deserialize, Serialize};
use wb_core::error::{ErrorKind, Result, err};
use wb_core::fsutil;

use crate::columns::{FlatColumn, MESSAGE_BYTES, T, T_SENSOR, flat_columns, time_type};
use crate::events::Phase;
use crate::raw::RAW;
use crate::sink::io_err;
use crate::store::RecordingMeta;

/// Version of the metrics. Bump it whenever their content changes: every recording's
/// metrics are then computed again (its streams are not extracted again).
pub const METRICS_VERSION: u32 = 1;
/// Fewest values for catch22.
const MIN_SAMPLES: usize = 100;
/// Evenly sampled: this share of the intervals within [`TOLERANCE`] of the median…
const EVEN_SHARE: f64 = 0.99;
const TOLERANCE: f64 = 0.1;
/// …and none longer than this many median intervals.
const MAX_GAP: f64 = 5.0;
const SEC: f64 = 1e9;

/// What `recordings.notes` says about a recording's metrics (`metrics-<hash>.json`).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Summary {
    /// Fields with metrics (stream and field).
    pub fields: usize,
    pub phases: usize,
    /// Fields with catch22 over the whole log.
    pub catch22: usize,
    /// Fields without catch22 over the whole log, per reason.
    pub skipped: BTreeMap<String, usize>,
}

impl Summary {
    /// `metrics (table metrics): 2014 fields, whole log and 15 phases; catch22 on 312
    /// (skipped: 1650 uneven sampling, 52 integer values)`.
    pub fn note(&self) -> String {
        let skipped: Vec<String> = self
            .skipped
            .iter()
            .map(|(why, n)| format!("{n} {why}"))
            .collect();
        let skipped = if skipped.is_empty() {
            String::new()
        } else {
            format!(" (skipped: {})", skipped.join(", "))
        };
        format!(
            "metrics (table metrics): {} fields, whole log and {} phase{}; catch22 on {}{skipped}",
            self.fields,
            self.phases,
            if self.phases == 1 { "" } else { "s" },
            self.catch22
        )
    }
}

/// Where a recording's metrics stand.
#[derive(Debug, Clone, PartialEq)]
pub enum State {
    /// Computed: the summary and the Parquet file.
    Done(Summary, PathBuf),
    Failed(String),
    Pending,
}

impl State {
    /// The `recordings.notes` line.
    pub fn note(&self) -> String {
        match self {
            Self::Done(s, _) => s.note(),
            Self::Failed(e) => format!("metrics failed: {e}"),
            Self::Pending => "metrics pending".into(),
        }
    }
}

/// The hash naming the metrics files of a recording with these phases.
pub fn hash(phases: &[Phase]) -> String {
    let version = METRICS_VERSION.to_le_bytes();
    let mut parts: Vec<Vec<u8>> = vec![version.to_vec()];
    for p in phases {
        parts.push(p.kind.as_bytes().to_vec());
        parts.push(p.event.as_bytes().to_vec());
        parts.push(p.start_ns.to_le_bytes().to_vec());
        parts.push(p.end_ns.to_le_bytes().to_vec());
    }
    let refs: Vec<&[u8]> = parts.iter().map(Vec::as_slice).collect();
    crate::store::short_hash(&refs)
}

fn file(dir: &Path, hash: &str, ext: &str) -> PathBuf {
    dir.join(format!("metrics-{hash}.{ext}"))
}

/// The state of the metrics in a recording's directory, for these phases.
pub fn state(dir: &Path, phases: &[Phase]) -> State {
    let h = hash(phases);
    if let Some(s) = std::fs::read(file(dir, &h, "json"))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
    {
        return State::Done(s, file(dir, &h, "parquet"));
    }
    match std::fs::read_to_string(file(dir, &h, "error.txt")) {
        Ok(e) => State::Failed(e.trim().to_string()),
        Err(_) => State::Pending,
    }
}

/// Records a failure (the computing process crashed or was stopped).
pub fn record_failure(dir: &Path, phases: &[Phase], message: &str) -> Result<()> {
    fsutil::write_atomic(&file(dir, &hash(phases), "error.txt"), message.as_bytes())
}

/// What [`run`] did.
#[derive(Debug, Clone, PartialEq)]
pub enum Outcome {
    Computed(Summary),
    /// Already computed (or failed) for the current phases.
    UpToDate,
    /// Its extraction or metrics are being written by another process.
    Busy,
}

/// Computes the metrics of one extracted recording (`root:path`), unless they are current.
pub fn run(store: &crate::store::Store, recording: &str) -> Result<Outcome> {
    let context = store.context()?;
    let row = store
        .rows()
        .into_iter()
        .find(|r| r.recording == recording)
        .ok_or_else(|| {
            err(
                ErrorKind::TargetNotFound,
                format!("{recording} is not in the store"),
            )
        })?;
    let (Some(meta), Some(dir)) = (row.meta, row.dir) else {
        return Err(err(
            ErrorKind::RecordingUnreadable,
            format!("{recording} is not extracted"),
        ));
    };
    let Some(lock) = store.lock_of(&dir) else {
        return Ok(Outcome::Busy);
    };
    let Some(_lock) = fsutil::FileLock::try_acquire(&lock)? else {
        return Ok(Outcome::Busy);
    };
    let phases = crate::events::phases(&meta, context.events_of(recording));
    if !dir.exists() || state(&dir, &phases) != State::Pending {
        return Ok(Outcome::UpToDate);
    }
    compute(recording, &meta, &dir, &phases).map(Outcome::Computed)
}

/// Computes and writes a recording's metrics. A failure is recorded in the directory too.
pub fn compute(
    recording: &str,
    meta: &RecordingMeta,
    dir: &Path,
    phases: &[Phase],
) -> Result<Summary> {
    let h = hash(phases);
    let result = write(recording, meta, dir, phases, &h);
    if let Err(e) = &result {
        fsutil::write_atomic(&file(dir, &h, "error.txt"), e.message().as_bytes())?;
    }
    // Metrics of other phases or versions are superseded.
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let name = e.file_name().to_string_lossy().to_string();
        if name.starts_with("metrics-") && !name.starts_with(&format!("metrics-{h}.")) {
            let _ = std::fs::remove_file(e.path());
        }
    }
    result
}

fn write(
    recording: &str,
    meta: &RecordingMeta,
    dir: &Path,
    phases: &[Phase],
    h: &str,
) -> Result<Summary> {
    let (Some(start), Some(end)) = (meta.start_ns(), meta.end_ns()) else {
        return Ok(Summary::default());
    };
    // The whole log first, then the phases by kind and start.
    let mut scopes: Vec<Scope> = vec![Scope {
        phase: None,
        start,
        end,
    }];
    let mut sorted: Vec<&Phase> = phases.iter().collect();
    sorted.sort_by(|a, b| (&a.kind, a.start_ns).cmp(&(&b.kind, b.start_ns)));
    scopes.extend(sorted.into_iter().map(|p| Scope {
        phase: Some(p),
        start: p.start_ns,
        end: p.end_ns,
    }));
    let mut rows = Rows::default();
    let mut summary = Summary {
        phases: phases.len(),
        ..Summary::default()
    };
    let mut streams: Vec<_> = meta.streams.iter().filter(|s| s.name != RAW).collect();
    streams.sort_by(|a, b| a.name.cmp(&b.name));
    for s in streams {
        let path = dir.join(&s.dataset);
        for (field, series) in read_fields(&path)? {
            summary.fields += 1;
            for scope in &scopes {
                // Half-open, except the last instant of the recording.
                let lo = series.t.partition_point(|&t| t < scope.start);
                let hi = if scope.end >= end {
                    series.t.len()
                } else {
                    series.t.partition_point(|&t| t < scope.end)
                };
                if lo >= hi {
                    continue;
                }
                let m = Metrics::of(&series.t[lo..hi], &series.v[lo..hi], series.integer);
                if scope.phase.is_none() {
                    match &m.catch22 {
                        Ok(_) => summary.catch22 += 1,
                        Err(why) => {
                            let reason = why.split(':').next().unwrap_or(why).to_string();
                            *summary.skipped.entry(reason).or_default() += 1;
                        }
                    }
                }
                rows.push(recording, &s.name, &field, scope, m);
            }
        }
    }
    let batch = rows.batch()?;
    let target = file(dir, h, "parquet");
    let tmp = dir.join(format!(".metrics-{h}.parquet.tmp-{}", std::process::id()));
    let props = WriterProperties::builder()
        .set_compression(Compression::ZSTD(ZstdLevel::default()))
        .build();
    let out = File::create(&tmp).map_err(io_err(tmp.display()))?;
    let mut w = ArrowWriter::try_new(out, schema(), Some(props)).map_err(parquet_err)?;
    w.write(&batch).map_err(parquet_err)?;
    let out = w.into_inner().map_err(parquet_err)?;
    // On the disk before the summary says it is there.
    out.sync_all().map_err(io_err(tmp.display()))?;
    std::fs::rename(&tmp, &target).map_err(io_err(target.display()))?;
    let json = serde_json::to_vec(&summary).map_err(|e| err(ErrorKind::Internal, e.to_string()))?;
    fsutil::write_atomic(&file(dir, h, "json"), &json)?;
    Ok(summary)
}

fn parquet_err(e: impl std::fmt::Display) -> wb_core::error::WbError {
    err(ErrorKind::Internal, format!("writing the metrics: {e}"))
}

struct Scope<'a> {
    phase: Option<&'a Phase>,
    start: i64,
    end: i64,
}

/// One field's finite values, sorted by `t`.
struct Series {
    t: Vec<i64>,
    v: Vec<f64>,
    integer: bool,
}

/// Whether a column gets metrics: numbers, not times, sizes or the raw records.
fn measured(c: &FlatColumn) -> bool {
    c.data_type.is_numeric()
        && ![T, T_SENSOR, MESSAGE_BYTES, RAW].contains(&c.name.as_str())
        && !c.path.iter().any(|p| p.contains("stamp"))
}

/// Every measured field of a stream's Parquet file, read one at a time.
fn read_fields(path: &Path) -> Result<Vec<(String, Series)>> {
    let open = || -> Result<ParquetRecordBatchReaderBuilder<File>> {
        let f = File::open(path).map_err(io_err(path.display()))?;
        ParquetRecordBatchReaderBuilder::try_new(f).map_err(|e| {
            err(
                ErrorKind::Internal,
                format!("reading {}: {e}", path.display()),
            )
        })
    };
    let builder = open()?;
    let leaves = builder.parquet_schema().columns().to_vec();
    let leaf = |p: &[String]| leaves.iter().position(|c| c.path().parts() == p);
    let Some(t_leaf) = leaf(&[T.to_string()]) else {
        return Ok(Vec::new());
    };
    let mut out = Vec::new();
    for c in flat_columns(builder.schema()).into_iter().filter(measured) {
        let Some(l) = leaf(&c.path) else { continue };
        let b = open()?;
        let mask = ProjectionMask::leaves(b.parquet_schema(), [t_leaf, l]);
        let reader = b
            .with_projection(mask)
            .with_batch_size(65_536)
            .build()
            .map_err(|e| err(ErrorKind::Internal, e.to_string()))?;
        let mut pairs: Vec<(i64, f64)> = Vec::new();
        for batch in reader {
            let batch = batch.map_err(|e| err(ErrorKind::Internal, e.to_string()))?;
            let (Some(t), Some(v)) = (column(&batch, &[T.to_string()]), column(&batch, &c.path))
            else {
                continue;
            };
            let (Ok(t), Ok(v)) = (cast(&t, &DataType::Int64), cast(&v, &DataType::Float64)) else {
                continue;
            };
            let (t, v) = (
                t.as_primitive::<Int64Type>(),
                v.as_primitive::<Float64Type>(),
            );
            for i in 0..t.len() {
                if t.is_valid(i) && v.is_valid(i) && v.value(i).is_finite() {
                    pairs.push((t.value(i), v.value(i)));
                }
            }
        }
        if pairs.is_empty() {
            continue;
        }
        pairs.sort_by_key(|p| p.0);
        let (t, v) = pairs.into_iter().unzip();
        out.push((
            c.name,
            Series {
                t,
                v,
                integer: c.data_type.is_integer(),
            },
        ));
    }
    Ok(out)
}

/// The column at `path` (struct fields followed).
fn column(batch: &RecordBatch, path: &[String]) -> Option<ArrayRef> {
    let mut a = batch.column_by_name(&path[0])?.clone();
    for p in &path[1..] {
        a = a.as_struct_opt()?.column_by_name(p)?.clone();
    }
    Some(a)
}

/// The metrics of one field over one scope.
#[derive(Debug)]
struct Metrics {
    n: usize,
    rate_hz: Option<f64>,
    dt_median: Option<f64>,
    gap_max: Option<f64>,
    min: f64,
    max: f64,
    mean: f64,
    std: Option<f64>,
    /// p05, p25, p50, p75, p95, p99.
    quantiles: [f64; 6],
    evenly_sampled: bool,
    /// The features, or why they were not computed.
    catch22: std::result::Result<[f64; 22], String>,
}

const QUANTILES: [f64; 6] = [0.05, 0.25, 0.5, 0.75, 0.95, 0.99];

impl Metrics {
    fn of(t: &[i64], v: &[f64], integer: bool) -> Self {
        let n = v.len();
        let mut dt: Vec<i64> = t.windows(2).map(|w| w[1] - w[0]).collect();
        dt.sort_unstable();
        let median = (!dt.is_empty()).then(|| dt[dt.len() / 2]);
        let span = (t[n - 1] - t[0]) as f64 / SEC;
        let mean = v.iter().sum::<f64>() / n as f64;
        let std = (n > 1).then(|| {
            (v.iter().map(|x| (x - mean) * (x - mean)).sum::<f64>() / (n - 1) as f64).sqrt()
        });
        let mut sorted = v.to_vec();
        sorted.sort_by(f64::total_cmp);
        let unevenness = median.map(|m| uneven(&dt, m));
        let evenly_sampled = unevenness.as_ref().is_some_and(Option::is_none);
        #[allow(clippy::float_cmp)]
        let catch22 = if integer {
            Err("integer values".to_string())
        } else if n < MIN_SAMPLES {
            Err(format!("fewer than {MIN_SAMPLES} values"))
        } else if sorted[0] == sorted[n - 1] {
            Err("constant".to_string())
        } else if let Some(Some(why)) = unevenness {
            Err(format!("uneven sampling: {why}"))
        } else {
            Ok(catch22::compute(v).as_array())
        };
        Self {
            n,
            rate_hz: (span > 0.0).then(|| (n - 1) as f64 / span),
            dt_median: median.map(|m| m as f64 / SEC),
            gap_max: dt.last().map(|&d| d as f64 / SEC),
            min: sorted[0],
            max: sorted[n - 1],
            mean,
            std,
            quantiles: QUANTILES.map(|p| quantile(&sorted, p)),
            evenly_sampled,
            catch22,
        }
    }
}

/// Why intervals (sorted) around their median `m` are not even, `None` when they are.
fn uneven(dt: &[i64], m: i64) -> Option<String> {
    if m <= 0 {
        return Some("several values share a time".into());
    }
    let m = m as f64;
    let off = dt
        .iter()
        .filter(|&&d| (d as f64 - m).abs() > TOLERANCE * m)
        .count() as f64
        / dt.len() as f64;
    let longest = dt[dt.len() - 1] as f64 / m;
    if off > 1.0 - EVEN_SHARE {
        Some(format!(
            "{:.1}% of intervals off the median by more than {:.0}%",
            off * 100.0,
            TOLERANCE * 100.0
        ))
    } else if longest > MAX_GAP {
        Some(format!("a gap of {longest:.0} median intervals"))
    } else {
        None
    }
}

/// Quantile of sorted values, linear between the closest ranks.
fn quantile(sorted: &[f64], p: f64) -> f64 {
    let r = p * (sorted.len() - 1) as f64;
    let (lo, hi) = (r.floor() as usize, r.ceil() as usize);
    sorted[lo] + (r - lo as f64) * (sorted[hi] - sorted[lo])
}

/// The columns of the metrics files and of the `metrics` table.
pub fn schema() -> SchemaRef {
    let mut fields = vec![
        Field::new("recording", DataType::Utf8, false),
        Field::new("stream", DataType::Utf8, false),
        Field::new("field", DataType::Utf8, false),
        Field::new("kind", DataType::Utf8, true),
        Field::new("event", DataType::Utf8, true),
        Field::new("start", time_type(), false),
        Field::new("end", time_type(), false),
        Field::new("n", DataType::Int64, false),
    ];
    for name in [
        "rate_hz",
        "dt_median",
        "gap_max",
        "min",
        "max",
        "mean",
        "std",
        "p05",
        "p25",
        "p50",
        "p75",
        "p95",
        "p99",
    ] {
        fields.push(Field::new(name, DataType::Float64, true));
    }
    fields.push(Field::new("evenly_sampled", DataType::Boolean, false));
    for name in catch22::NAMES {
        fields.push(Field::new(name, DataType::Float64, true));
    }
    fields.push(Field::new("catch22_skipped", DataType::Utf8, true));
    Arc::new(Schema::new(fields))
}

/// The rows of a metrics file, column by column.
#[derive(Default)]
struct Rows {
    text: [Vec<Option<String>>; 5],
    times: [Vec<i64>; 2],
    n: Vec<i64>,
    floats: Vec<Vec<Option<f64>>>,
    even: Vec<bool>,
    skipped: Vec<Option<String>>,
}

impl Rows {
    fn push(&mut self, recording: &str, stream: &str, field: &str, scope: &Scope, m: Metrics) {
        let phase = scope.phase;
        let text = [
            Some(recording.to_string()),
            Some(stream.to_string()),
            Some(field.to_string()),
            phase.map(|p| p.kind.clone()),
            phase.map(|p| p.event.clone()),
        ];
        for (col, v) in self.text.iter_mut().zip(text) {
            col.push(v);
        }
        self.times[0].push(scope.start);
        self.times[1].push(scope.end);
        self.n.push(m.n as i64);
        let mut floats = vec![
            m.rate_hz,
            m.dt_median,
            m.gap_max,
            Some(m.min),
            Some(m.max),
            Some(m.mean),
            m.std,
        ];
        floats.extend(m.quantiles.map(Some));
        let (features, skipped) = match m.catch22 {
            Ok(f) => (f.map(|x| x.is_finite().then_some(x)), None),
            Err(why) => ([None; 22], Some(why)),
        };
        floats.extend(features);
        if self.floats.is_empty() {
            self.floats = vec![Vec::new(); floats.len()];
        }
        for (col, v) in self.floats.iter_mut().zip(floats) {
            col.push(v);
        }
        self.even.push(m.evenly_sampled);
        self.skipped.push(skipped);
    }

    fn batch(self) -> Result<RecordBatch> {
        let schema = schema();
        let floats = if self.floats.is_empty() {
            vec![Vec::new(); 13 + 22]
        } else {
            self.floats
        };
        let [recording, stream, field, kind, event] = self.text;
        let mut columns: Vec<ArrayRef> = [recording, stream, field, kind, event]
            .into_iter()
            .map(|c| Arc::new(StringArray::from(c)) as ArrayRef)
            .collect();
        for t in self.times {
            columns.push(Arc::new(TimestampNanosecondArray::from(t)));
        }
        columns.push(Arc::new(Int64Array::from(self.n)));
        let mut floats = floats.into_iter();
        columns.extend(
            floats
                .by_ref()
                .take(13)
                .map(|c| Arc::new(Float64Array::from(c)) as ArrayRef),
        );
        columns.push(Arc::new(BooleanArray::from(self.even)));
        columns.extend(floats.map(|c| Arc::new(Float64Array::from(c)) as ArrayRef));
        columns.push(Arc::new(StringArray::from(self.skipped)));
        RecordBatch::try_new(schema, columns).map_err(parquet_err)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn regular(n: usize, dt: i64) -> Vec<i64> {
        (0..n as i64).map(|i| i * dt).collect()
    }

    #[test]
    fn exact_statistics() {
        let t = regular(5, 10);
        let m = Metrics::of(&t, &[1.0, 2.0, 3.0, 4.0, 5.0], false);
        assert_eq!((m.n, m.min, m.max, m.mean), (5, 1.0, 5.0, 3.0));
        assert!((m.std.unwrap() - 2.5_f64.sqrt()).abs() < 1e-12);
        assert_eq!(m.quantiles[2], 3.0);
        assert!((m.quantiles[0] - 1.2).abs() < 1e-12);
        assert_eq!(m.dt_median, Some(10.0 / SEC));
        assert!((m.rate_hz.unwrap() - 1e8).abs() < 1e-3);
        assert_eq!(m.catch22, Err("fewer than 100 values".into()));
    }

    #[test]
    fn even_sampling() {
        let v: Vec<f64> = (0..200).map(|i| f64::from(i).sin()).collect();
        let t = regular(200, 1_000_000);
        let m = Metrics::of(&t, &v, false);
        assert!(m.evenly_sampled);
        assert!(m.catch22.is_ok());

        // Every other interval 30% off.
        let jittered: Vec<i64> = t
            .iter()
            .enumerate()
            .map(|(i, x)| x + if i % 2 == 1 { 300_000 } else { 0 })
            .collect();
        let m = Metrics::of(&jittered, &v, false);
        assert!(!m.evenly_sampled);
        assert!(m.catch22.unwrap_err().starts_with("uneven sampling: "));

        // One long gap.
        let mut gap = t.clone();
        for x in &mut gap[100..] {
            *x += 10_000_000;
        }
        let m = Metrics::of(&gap, &v, false);
        assert_eq!(
            m.catch22,
            Err("uneven sampling: a gap of 11 median intervals".into())
        );

        assert_eq!(
            Metrics::of(&t, &vec![1.0; 200], false).catch22,
            Err("constant".into())
        );
        assert_eq!(
            Metrics::of(&t, &v, true).catch22,
            Err("integer values".into())
        );
    }

    #[test]
    fn notes() {
        let mut s = Summary {
            fields: 20,
            phases: 3,
            catch22: 4,
            skipped: BTreeMap::new(),
        };
        assert_eq!(
            s.note(),
            "metrics (table metrics): 20 fields, whole log and 3 phases; catch22 on 4"
        );
        s.skipped.insert("integer values".into(), 2);
        assert!(
            s.note()
                .ends_with("catch22 on 4 (skipped: 2 integer values)")
        );
        assert_eq!(State::Pending.note(), "metrics pending");
    }
}
