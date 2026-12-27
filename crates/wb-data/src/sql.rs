//! Read-only SQL over the store, run by DataFusion.
//!
//! The session sees only what is registered here (`recordings`, `streams`,
//! `properties`, `events`, `metrics` and the `stream()` table function); DDL, writes and other statements are refused, and
//! memory, time and result size are capped. Nothing outside the store is readable.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use datafusion::arrow::array::{
    Array, ArrayRef, BooleanArray, Float64Array, Int32Array, Int64Array, MapBuilder, RecordBatch,
    StringArray, StringBuilder, TimestampNanosecondArray,
};
use datafusion::arrow::datatypes::{DataType, Field, Schema, SchemaRef};
use datafusion::catalog::{TableFunctionImpl, TableProvider};
use datafusion::common::{ScalarValue, TableReference, plan_err};
use datafusion::datasource::MemTable;
use datafusion::execution::disk_manager::{DiskManagerBuilder, DiskManagerMode};
use datafusion::execution::runtime_env::RuntimeEnvBuilder;
use datafusion::functions::core::expr_fn::get_field;
use datafusion::logical_expr::{Expr, LogicalPlan, Union, cast, ident, lit};
use datafusion::prelude::{
    DataFrame, ParquetReadOptions, SQLOptions, SessionConfig, SessionContext,
};
use futures::{StreamExt, TryStreamExt};
use serde::Serialize;
use wb_core::error::{ErrorKind, Result, WbError, err};

use crate::columns::{FlatColumn, flat_columns, time_type};
use crate::events::{self, Phase};
use crate::metrics;
use crate::peers::{Compared, Finding};
use crate::store::{Row, Store};
use wb_core::context::Context;

/// Bytes of rows returned at most (about 20k tokens): every row enters the agent's
/// context, and clients cut tool results beyond about 25k tokens.
pub const MAX_BYTES: usize = 60_000;
/// Longest text cell returned, in characters.
const MAX_CELL: usize = 1000;
/// Longest a query may run.
pub const TIMEOUT: Duration = Duration::from_secs(30);
/// Parquet footers `stream()` reads at the same time while planning.
const FOOTERS_AT_ONCE: usize = 16;
/// Memory a query may use (no spilling to disk).
const MEMORY: usize = 1 << 30;

/// The result of a query.
#[derive(Debug, Clone, Serialize)]
pub struct QueryResult {
    pub columns: Vec<String>,
    /// The type of each column (`Float64`, `Boolean`, `Timestamp(ns)`…).
    pub types: Vec<String>,
    /// One array per row, in the order of `columns`.
    pub rows: Vec<Vec<serde_json::Value>>,
    pub row_count: usize,
    pub truncated: bool,
    /// When truncated: why, and how to get the rest.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hint: Option<String>,
}

pub(crate) fn query_err(e: impl std::fmt::Display) -> WbError {
    err(ErrorKind::QueryFailed, e.to_string())
}

enum Cut {
    Limit(usize),
    Size,
}

/// Runs one read-only query over the store, returning at most `limit` rows and
/// [`MAX_BYTES`] of them.
pub async fn query(store: &Store, sql: &str, limit: Option<usize>) -> Result<QueryResult> {
    let (store, sql) = (store.clone(), sql.to_string());
    let run = async move {
        let mut df = dataframe(&store, &sql).await?;
        if let Some(n) = limit {
            // One more row tells whether more exist.
            df = df.limit(0, Some(n + 1)).map_err(query_err)?;
        }
        let fields = df.schema().fields();
        let columns = unique_names(&df);
        let types: Vec<String> = fields.iter().map(|f| f.data_type().to_string()).collect();
        let mut stream = df.execute_stream().await.map_err(query_err)?;
        let mut rows = Vec::new();
        let mut bytes = 0;
        while let Some(batch) = stream.next().await {
            let batch = renamed(batch.map_err(query_err)?, &columns)?;
            for mut obj in to_json(&[batch])? {
                if let Some(n) = limit.filter(|&n| rows.len() == n) {
                    return Ok((columns, types, rows, Some(Cut::Limit(n))));
                }
                shorten(&mut obj);
                let row: Vec<serde_json::Value> = columns
                    .iter()
                    .map(|c| obj.get_mut(c.as_str()).map(serde_json::Value::take))
                    .map(Option::unwrap_or_default)
                    .collect();
                bytes += serde_json::to_vec(&row).map_err(query_err)?.len() + 1;
                if bytes > MAX_BYTES {
                    return Ok((columns, types, rows, Some(Cut::Size)));
                }
                rows.push(row);
            }
        }
        Ok::<_, WbError>((columns, types, rows, None))
    };
    let (columns, types, rows, cut) = within_timeout(run).await?;
    let hint = cut.map(|cut| {
        // The next rows start after the last `t` returned, when the result has one,
        // unless the last rows share it: `t > last` would skip the rest of them.
        let last_ts: Vec<&str> = columns
            .iter()
            .position(|c| c == "t")
            .map(|i| {
                rows.iter()
                    .rev()
                    .take(2)
                    .filter_map(|r| r[i].as_str())
                    .collect()
            })
            .unwrap_or_default();
        let next = match last_ts.as_slice() {
            [last, previous] if last == previous => "a filter, or ORDER BY t and another column \
                 (line, name) with a condition on it: the last rows share the same t"
                .to_string(),
            [last, ..] => format!("WHERE t > TIMESTAMP '{last}' ORDER BY t"),
            [] => "a time window on t (ORDER BY t)".to_string(),
        };
        match cut {
            Cut::Limit(n) => format!(
                "More rows exist beyond limit {n}: raise limit, or fetch the next rows with {next}."
            ),
            Cut::Size => format!(
                "Cut at {} rows to stay under {} KB: every row enters your context. Aggregate \
                 instead (date_bin with min, avg and max per bin: the Plot recipe), filter with \
                 WHERE, select fewer columns, or fetch the next rows with {next}.",
                rows.len(),
                MAX_BYTES / 1000
            ),
        }
    });
    Ok(QueryResult {
        columns,
        types,
        row_count: rows.len(),
        rows,
        truncated: hint.is_some(),
        hint,
    })
}

/// Runs `work` (planning included) for at most [`TIMEOUT`].
///
/// The work runs as a task of its own: planning a query is synchronous (`stream()` reads
/// Parquet footers, the optimizer rewrites the plan) and never yields, so a timer polled
/// in the same task only fired once it was over. Here the timer runs elsewhere, the
/// error comes on time, and the task is dropped at its next await.
pub async fn within_timeout<T: Send + 'static>(
    work: impl Future<Output = Result<T>> + Send + 'static,
) -> Result<T> {
    within(TIMEOUT, work).await
}

async fn within<T: Send + 'static>(
    limit: Duration,
    work: impl Future<Output = Result<T>> + Send + 'static,
) -> Result<T> {
    let mut task = tokio::spawn(work);
    match tokio::time::timeout(limit, &mut task).await {
        Ok(Ok(result)) => result,
        Ok(Err(e)) if e.is_panic() => std::panic::resume_unwind(e.into_panic()),
        Ok(Err(e)) => Err(query_err(e)),
        Err(_) => {
            task.abort();
            Err(query_err(format!(
                "the query ran for more than {} s and was stopped",
                limit.as_secs()
            )))
        }
    }
}

/// Plans one read-only query over the store, in a locked-down session.
pub async fn dataframe(store: &Store, sql: &str) -> Result<DataFrame> {
    let options = SQLOptions::new()
        .with_allow_ddl(false)
        .with_allow_dml(false)
        .with_allow_statements(false);
    let notes = store.context()?;
    context(store, &notes)
        .map_err(query_err)?
        .sql_with_options(sql, options)
        .await
        .map_err(query_err)
}

/// The result's column names, each once: a name twice (`a.t` and `b.t` of a join) takes its
/// qualifier, and one still repeated its position (`n (2)`). Rows are built by name.
pub(crate) fn unique_names(df: &DataFrame) -> Vec<String> {
    let schema = df.schema();
    let twice = |name: &str| schema.fields().iter().filter(|f| f.name() == name).count() > 1;
    let mut names: Vec<String> = schema
        .iter()
        .map(|(q, f)| match q {
            Some(q) if twice(f.name()) => format!("{q}.{}", f.name()),
            _ => f.name().clone(),
        })
        .collect();
    for i in 0..names.len() {
        if names[..i].contains(&names[i]) {
            names[i] = format!("{} ({})", names[i], i + 1);
        }
    }
    names
}

/// `batch` with its columns named `names`.
pub(crate) fn renamed(batch: RecordBatch, names: &[String]) -> Result<RecordBatch> {
    let schema = batch.schema();
    if schema.fields().iter().map(|f| f.name()).eq(names.iter()) {
        return Ok(batch);
    }
    let fields: Vec<Field> = schema
        .fields()
        .iter()
        .zip(names)
        .map(|(f, n)| f.as_ref().clone().with_name(n))
        .collect();
    RecordBatch::try_new(Arc::new(Schema::new(fields)), batch.columns().to_vec()).map_err(query_err)
}

fn to_json(batches: &[RecordBatch]) -> Result<Vec<serde_json::Value>> {
    use datafusion::arrow::json::{WriterBuilder, writer::JsonArray};
    let mut buf = Vec::new();
    {
        let mut w = WriterBuilder::new()
            .with_explicit_nulls(true)
            .build::<_, JsonArray>(&mut buf);
        for b in batches {
            w.write(b).map_err(query_err)?;
        }
        w.finish().map_err(query_err)?;
    }
    if buf.is_empty() {
        return Ok(Vec::new());
    }
    serde_json::from_slice(&buf).map_err(query_err)
}

fn shorten(v: &mut serde_json::Value) {
    match v {
        serde_json::Value::String(s) if s.chars().count() > MAX_CELL => {
            *s = format!("{}…", s.chars().take(MAX_CELL).collect::<String>());
        }
        serde_json::Value::Array(a) => a.iter_mut().for_each(shorten),
        serde_json::Value::Object(o) => o.values_mut().for_each(shorten),
        _ => {}
    }
}

/// A session over the store, locked down. `notes` is what the engineer said about the
/// recordings (`recordings.context`).
pub fn context(store: &Store, notes: &Context) -> datafusion::common::Result<SessionContext> {
    let rows = store.rows();
    let runtime = RuntimeEnvBuilder::new()
        .with_memory_limit(MEMORY, 1.0)
        .with_disk_manager_builder(
            DiskManagerBuilder::default().with_mode(DiskManagerMode::Disabled),
        )
        .build_arc()?;
    let config = SessionConfig::new().with_information_schema(true);
    let ctx = SessionContext::new_with_config_rt(config, runtime);
    let phases: Vec<Vec<Phase>> = rows
        .iter()
        .map(|r| {
            r.meta.as_ref().map_or_else(Vec::new, |m| {
                events::phases(m, notes.events_of(&r.recording))
            })
        })
        .collect();
    let states: Vec<Option<metrics::State>> = rows
        .iter()
        .zip(&phases)
        .map(|(r, p)| r.dir.as_ref().map(|d| metrics::state(d, p)))
        .collect();
    let compared = crate::peers::compare(&rows, notes);
    ctx.register_table(
        "recordings",
        Arc::new(recordings_table(&rows, notes, &phases, &states, &compared)?),
    )?;
    ctx.register_table("findings", Arc::new(findings_table(&rows, &compared)?))?;
    ctx.register_table("metrics", metrics_table(&states)?)?;
    ctx.register_table("streams", Arc::new(streams_table(&rows)?))?;
    ctx.register_table("properties", Arc::new(properties_table(&rows)?))?;
    ctx.register_table("events", Arc::new(events_table(&rows, &phases)?))?;
    let mut index: HashMap<String, Vec<(String, PathBuf)>> = HashMap::new();
    for r in &rows {
        if let (Some(meta), Some(dir)) = (&r.meta, &r.dir) {
            for s in &meta.streams {
                index
                    .entry(s.name.clone())
                    .or_default()
                    .push((r.recording.clone(), dir.join(&s.dataset)));
            }
        }
    }
    ctx.register_udtf(
        "stream",
        Arc::new(StreamFunction {
            index: Arc::new(index),
        }),
    );
    Ok(ctx)
}

fn text(v: Vec<Option<String>>) -> ArrayRef {
    Arc::new(StringArray::from(v))
}

fn times(v: Vec<Option<i64>>) -> ArrayRef {
    Arc::new(TimestampNanosecondArray::from(v))
}

fn json_name(v: impl Serialize) -> Option<String> {
    serde_json::to_value(v)
        .ok()
        .and_then(|v| v.as_str().map(str::to_string))
}

fn table(
    fields: Vec<(&str, DataType)>,
    columns: Vec<ArrayRef>,
) -> datafusion::common::Result<MemTable> {
    let schema: SchemaRef = Arc::new(Schema::new(
        fields
            .into_iter()
            .map(|(n, t)| Field::new(n, t, true))
            .collect::<Vec<_>>(),
    ));
    let batch = RecordBatch::try_new(schema.clone(), columns)?;
    MemTable::try_new(schema, vec![vec![batch]])
}

/// What the engineer said about each recording, as a map (null when nothing).
fn context_map(rows: &[Row], notes: &Context) -> datafusion::common::Result<ArrayRef> {
    let mut b = MapBuilder::new(None, StringBuilder::new(), StringBuilder::new());
    for r in rows {
        let keys = notes.of(&r.recording);
        for (k, v) in &keys {
            b.keys().append_value(k);
            b.values().append_value(v);
        }
        b.append(!keys.is_empty())?;
    }
    Ok(Arc::new(b.finish()))
}

fn recordings_table(
    rows: &[Row],
    notes: &Context,
    phases: &[Vec<Phase>],
    states: &[Option<metrics::State>],
    compared: &[Compared],
) -> datafusion::common::Result<MemTable> {
    let ts = time_type();
    let context = context_map(rows, notes)?;
    table(
        vec![
            ("recording", DataType::Utf8),
            ("root", DataType::Utf8),
            ("path", DataType::Utf8),
            ("kind", DataType::Utf8),
            ("context", context.data_type().clone()),
            ("status", DataType::Utf8),
            ("error", DataType::Utf8),
            ("size_bytes", DataType::Int64),
            ("modified", ts.clone()),
            ("start", ts.clone()),
            ("end", ts),
            ("streams", DataType::Int32),
            ("notes", DataType::Utf8),
        ],
        vec![
            text(rows.iter().map(|r| Some(r.recording.clone())).collect()),
            text(rows.iter().map(|r| Some(r.root.clone())).collect()),
            text(
                rows.iter()
                    .map(|r| Some(r.path.display().to_string()))
                    .collect(),
            ),
            text(rows.iter().map(|r| json_name(r.kind)).collect()),
            context,
            text(rows.iter().map(|r| json_name(r.status)).collect()),
            text(rows.iter().map(|r| r.error.clone()).collect()),
            Arc::new(Int64Array::from(
                rows.iter().map(|r| r.size_bytes as i64).collect::<Vec<_>>(),
            )),
            times(rows.iter().map(|r| Some(r.mtime_ns)).collect()),
            times(
                rows.iter()
                    .map(|r| r.meta.as_ref().and_then(|m| m.start_ns()))
                    .collect(),
            ),
            times(
                rows.iter()
                    .map(|r| r.meta.as_ref().and_then(|m| m.end_ns()))
                    .collect(),
            ),
            Arc::new(Int32Array::from(
                rows.iter()
                    .map(|r| r.meta.as_ref().map(|m| m.streams.len() as i32))
                    .collect::<Vec<_>>(),
            )),
            // The events and metrics notes are made here, so a marked range shows at once.
            text(
                rows.iter()
                    .zip(phases)
                    .zip(states)
                    .zip(compared)
                    .map(|(((r, p), m), c)| {
                        let mut all = c.notes.clone();
                        all.extend(r.meta.iter().flat_map(|m| m.notes.clone()));
                        all.extend(events::note(p));
                        all.extend(m.as_ref().map(metrics::State::note));
                        (!all.is_empty()).then(|| all.join("; "))
                    })
                    .collect(),
            ),
        ],
    )
}

fn events_table(rows: &[Row], phases: &[Vec<Phase>]) -> datafusion::common::Result<MemTable> {
    let all: Vec<(&str, &Phase)> = rows
        .iter()
        .zip(phases)
        .flat_map(|(r, p)| p.iter().map(move |p| (r.recording.as_str(), p)))
        .collect();
    let ts = time_type();
    table(
        vec![
            ("recording", DataType::Utf8),
            ("kind", DataType::Utf8),
            ("event", DataType::Utf8),
            ("start", ts.clone()),
            ("end", ts),
            ("source", DataType::Utf8),
            ("notes", DataType::Utf8),
        ],
        vec![
            text(all.iter().map(|(r, _)| Some(r.to_string())).collect()),
            text(all.iter().map(|(_, p)| Some(p.kind.clone())).collect()),
            text(all.iter().map(|(_, p)| Some(p.event.clone())).collect()),
            times(all.iter().map(|(_, p)| Some(p.start_ns)).collect()),
            times(all.iter().map(|(_, p)| Some(p.end_ns)).collect()),
            text(all.iter().map(|(_, p)| Some(p.source.clone())).collect()),
            text(all.iter().map(|(_, p)| p.notes.clone()).collect()),
        ],
    )
}

/// Every fact the notes choose from, with how many peers have it.
fn findings_table(rows: &[Row], compared: &[Compared]) -> datafusion::common::Result<MemTable> {
    let all: Vec<(&str, &Compared, &Finding)> = rows
        .iter()
        .zip(compared)
        .flat_map(|(r, c)| c.findings.iter().map(move |f| (r.recording.as_str(), c, f)))
        .collect();
    let strings =
        |of: fn(&(&str, &Compared, &Finding)) -> Option<String>| text(all.iter().map(of).collect());
    let ints = |of: fn(&(&str, &Compared, &Finding)) -> Option<i64>| -> ArrayRef {
        Arc::new(all.iter().map(of).collect::<Int64Array>())
    };
    let seconds: Float64Array = all
        .iter()
        .map(|(_, _, f)| f.ns.map(|ns| ns as f64 / 1e9))
        .collect();
    table(
        vec![
            ("recording", DataType::Utf8),
            ("kind", DataType::Utf8),
            ("stream", DataType::Utf8),
            ("what", DataType::Utf8),
            ("detail", DataType::Utf8),
            ("t", time_type()),
            ("seconds", DataType::Float64),
            ("n", DataType::Int64),
            ("in_peers", DataType::Int64),
            ("peers", DataType::Int64),
            ("compared_with", DataType::Utf8),
        ],
        vec![
            strings(|(r, _, _)| Some(r.to_string())),
            strings(|(_, _, f)| Some(f.kind.to_string())),
            strings(|(_, _, f)| f.stream.clone()),
            strings(|(_, _, f)| f.what.clone()),
            strings(|(_, _, f)| f.detail.clone()),
            times(all.iter().map(|(_, _, f)| f.at_ns).collect()),
            Arc::new(seconds),
            ints(|(_, _, f)| f.n.map(|n| n as i64)),
            ints(|(_, _, f)| f.in_peers.map(|n| n as i64)),
            ints(|(_, c, _)| Some(c.peers as i64)),
            strings(|(_, c, _)| Some(c.label.clone())),
        ],
    )
}

/// The computed metrics files, read only when a query scans them.
fn metrics_table(
    states: &[Option<metrics::State>],
) -> datafusion::common::Result<Arc<dyn TableProvider>> {
    use datafusion::datasource::file_format::parquet::ParquetFormat;
    use datafusion::datasource::listing::{
        ListingOptions, ListingTable, ListingTableConfig, ListingTableUrl,
    };
    let schema = metrics::schema();
    let urls = states
        .iter()
        .filter_map(|s| match s {
            Some(metrics::State::Done(_, path)) => {
                Some(ListingTableUrl::parse(path.to_string_lossy()))
            }
            _ => None,
        })
        .collect::<datafusion::common::Result<Vec<_>>>()?;
    if urls.is_empty() {
        return Ok(Arc::new(MemTable::try_new(schema, vec![vec![]])?));
    }
    let config = ListingTableConfig::new_with_multi_paths(urls)
        .with_listing_options(
            ListingOptions::new(Arc::new(ParquetFormat::default())).with_file_extension(".parquet"),
        )
        .with_schema(schema);
    Ok(Arc::new(ListingTable::try_new(config)?))
}

fn streams_table(rows: &[Row]) -> datafusion::common::Result<MemTable> {
    let streams: Vec<(&str, &crate::sink::StreamMeta)> = rows
        .iter()
        .filter_map(|r| r.meta.as_ref().map(|m| (r.recording.as_str(), m)))
        .flat_map(|(rec, m)| m.streams.iter().map(move |s| (rec, s)))
        .collect();
    let ts = time_type();
    table(
        vec![
            ("recording", DataType::Utf8),
            ("stream", DataType::Utf8),
            ("type", DataType::Utf8),
            ("encoding", DataType::Utf8),
            ("rows", DataType::Int64),
            ("start", ts.clone()),
            ("end", ts),
            ("decoded", DataType::Boolean),
            ("columns", DataType::Utf8),
            ("notes", DataType::Utf8),
            ("qos", DataType::Utf8),
        ],
        vec![
            text(streams.iter().map(|(r, _)| Some(r.to_string())).collect()),
            text(streams.iter().map(|(_, s)| Some(s.name.clone())).collect()),
            text(streams.iter().map(|(_, s)| Some(s.type_.clone())).collect()),
            text(
                streams
                    .iter()
                    .map(|(_, s)| Some(s.encoding.clone()))
                    .collect(),
            ),
            Arc::new(Int64Array::from(
                streams
                    .iter()
                    .map(|(_, s)| s.rows as i64)
                    .collect::<Vec<_>>(),
            )),
            times(streams.iter().map(|(_, s)| s.start_ns).collect()),
            times(streams.iter().map(|(_, s)| s.end_ns).collect()),
            Arc::new(BooleanArray::from(
                streams.iter().map(|(_, s)| s.decoded).collect::<Vec<_>>(),
            )),
            text(
                streams
                    .iter()
                    .map(|(_, s)| Some(s.columns.join(", ")))
                    .collect(),
            ),
            text(
                streams
                    .iter()
                    .map(|(_, s)| (!s.notes.is_empty()).then(|| s.notes.join("; ")))
                    .collect(),
            ),
            text(streams.iter().map(|(_, s)| s.qos.clone()).collect()),
        ],
    )
}

fn properties_table(rows: &[Row]) -> datafusion::common::Result<MemTable> {
    let props: Vec<(&str, &(String, String))> = rows
        .iter()
        .filter_map(|r| r.meta.as_ref().map(|m| (r.recording.as_str(), m)))
        .flat_map(|(rec, m)| m.properties.iter().map(move |p| (rec, p)))
        .collect();
    table(
        vec![
            ("recording", DataType::Utf8),
            ("key", DataType::Utf8),
            ("value", DataType::Utf8),
        ],
        vec![
            text(props.iter().map(|(r, _)| Some(r.to_string())).collect()),
            text(props.iter().map(|(_, (k, _))| Some(k.clone())).collect()),
            text(props.iter().map(|(_, (_, v))| Some(v.clone())).collect()),
        ],
    )
}

/// SQL `LIKE`: `%` matches any text, `_` one character.
fn like(pattern: &str, text: &str) -> bool {
    let p: Vec<char> = pattern.chars().collect();
    let t: Vec<char> = text.chars().collect();
    let (mut pi, mut ti) = (0, 0);
    let (mut star, mut mark) = (None, 0);
    while ti < t.len() {
        if pi < p.len() && (p[pi] == '_' || p[pi] == t[ti]) {
            pi += 1;
            ti += 1;
        } else if pi < p.len() && p[pi] == '%' {
            star = Some(pi);
            mark = ti;
            pi += 1;
        } else if let Some(s) = star {
            pi = s + 1;
            mark += 1;
            ti = mark;
        } else {
            return false;
        }
    }
    p[pi..].iter().all(|c| *c == '%')
}

/// `stream('<name>' [, '<recording LIKE pattern>'])`.
#[derive(Debug)]
struct StreamFunction {
    /// Stream name → `(recording, dataset)` of every recording that has it.
    index: Arc<HashMap<String, Vec<(String, PathBuf)>>>,
}

fn string_arg(args: &[Expr], i: usize) -> datafusion::common::Result<Option<String>> {
    match args.get(i) {
        None => Ok(None),
        Some(Expr::Literal(ScalarValue::Utf8(Some(s)), _)) => Ok(Some(s.clone())),
        Some(other) => plan_err!("stream() takes text literals, got {other}"),
    }
}

impl TableFunctionImpl for StreamFunction {
    fn call(&self, args: &[Expr]) -> datafusion::common::Result<Arc<dyn TableProvider>> {
        let Some(name) = string_arg(args, 0)? else {
            return plan_err!("stream() needs a stream name: stream('/imu')");
        };
        let pattern = string_arg(args, 1)?;
        let members: Vec<(String, PathBuf)> = self
            .index
            .get(&name)
            .into_iter()
            .flatten()
            .filter(|(rec, _)| pattern.as_deref().is_none_or(|p| like(p, rec)))
            .cloned()
            .collect();
        if members.is_empty() {
            return plan_err!(
                "no extracted stream named {name:?}{}. List them with: SELECT recording, stream FROM streams. ULog message types defined but never logged are in stream('formats')",
                pattern
                    .map(|p| format!(" in recordings matching {p:?}"))
                    .unwrap_or_default()
            );
        }
        // Reading Parquet footers is async; planning is not.
        tokio::task::block_in_place(|| {
            tokio::runtime::Handle::current().block_on(union_of(&name, members))
        })
    }
}

/// The union of a stream's datasets, each with a `recording` column, over the union
/// of their columns (missing ones are null). Nested structs are flattened into dotted
/// columns (`linear_acceleration.z`).
async fn union_of(
    name: &str,
    members: Vec<(String, PathBuf)>,
) -> datafusion::common::Result<Arc<dyn TableProvider>> {
    let ctx = SessionContext::new();
    let mut parts = Vec::new();
    let mut columns: Vec<FlatColumn> = Vec::new();
    // The footers are read a few at a time: one after the other, a thousand of them took
    // seconds.
    let tables: Vec<(String, DataFrame)> = futures::stream::iter(members)
        .map(|(rec, path)| {
            let ctx = &ctx;
            async move {
                // Each file as a table of its own name: DataFusion compares scans by name, not
                // by source, so two streams read as `?table?` made one query's subqueries the
                // same scan.
                let file = path.to_string_lossy().to_string();
                let table = TableReference::bare(file.clone());
                ctx.register_parquet(table.clone(), &file, ParquetReadOptions::default())
                    .await?;
                Ok::<_, datafusion::error::DataFusionError>((rec, ctx.table(table).await?))
            }
        })
        .buffered(FOOTERS_AT_ONCE)
        .try_collect()
        .await?;
    for (rec, df) in tables {
        let own = flat_columns(df.schema().as_arrow());
        for c in &own {
            match columns.iter_mut().find(|x| x.name == c.name) {
                None => columns.push(c.clone()),
                // Message definitions change between firmware versions: numbers of
                // different types are compared as Float64.
                Some(x)
                    if x.data_type != c.data_type
                        && x.data_type.is_numeric()
                        && c.data_type.is_numeric() =>
                {
                    x.data_type = DataType::Float64;
                }
                Some(x) if x.data_type != c.data_type => {
                    return plan_err!(
                        "column {:?} of stream {name:?} has different types across recordings ({} and {}); restrict the recordings with stream({name:?}, '<recording LIKE pattern>')",
                        c.name,
                        x.data_type,
                        c.data_type
                    );
                }
                Some(_) => {}
            }
        }
        parts.push((rec, df, own));
    }
    let mut inputs = Vec::with_capacity(parts.len());
    for (rec, df, own) in parts {
        let mut exprs = vec![lit(rec).alias("recording")];
        for c in &columns {
            let e = match own.iter().find(|o| o.name == c.name) {
                Some(o) => {
                    let mut e = ident(&o.path[0]);
                    for p in &o.path[1..] {
                        e = get_field(e, p.as_str());
                    }
                    if o.data_type == c.data_type {
                        e
                    } else {
                        cast(e, c.data_type.clone())
                    }
                }
                None => cast(lit(ScalarValue::Null), c.data_type.clone()),
            };
            exprs.push(e.alias(&c.name));
        }
        inputs.push(Arc::new(df.select(exprs)?.into_unoptimized_plan()));
    }
    // One flat union of every member: chaining `DataFrame::union` nests them one level per
    // recording, and the optimizer then flattens them again at every level, which took
    // minutes over a thousand recordings.
    let plan = match inputs.len() {
        1 => Arc::unwrap_or_clone(inputs.pop().expect("one member")),
        _ => LogicalPlan::Union(Union::try_new_with_loose_types(inputs)?),
    };
    Ok(DataFrame::new(ctx.state(), plan).into_view())
}

#[cfg(test)]
mod tests {
    use super::{like, within};
    use std::time::{Duration, Instant};

    /// Planning never yields: the timeout must fire anyway, on time.
    #[tokio::test(flavor = "multi_thread")]
    async fn timeout_stops_work_that_never_yields() {
        let start = Instant::now();
        let r = within(Duration::from_millis(200), async {
            std::thread::sleep(Duration::from_secs(3));
            Ok(())
        })
        .await;
        assert!(r.unwrap_err().to_string().contains("was stopped"));
        assert!(
            start.elapsed() < Duration::from_secs(2),
            "{:?}",
            start.elapsed()
        );
    }

    #[test]
    fn like_patterns() {
        assert!(like("bags:%", "bags:run1/a.mcap"));
        assert!(like("%run_/%", "bags:run1/a.mcap"));
        assert!(!like("demo:%", "bags:run1"));
        assert!(like("%", ""));
        assert!(!like("a_", "a"));
    }
}
