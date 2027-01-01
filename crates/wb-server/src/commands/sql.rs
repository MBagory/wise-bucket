//! `sql`: read-only queries over the store. `rerun`: send a query result to the Rerun
//! viewer. `note`: record what the engineer said about recordings. `ingest` and `metrics`
//! (hidden): extract one recording, or compute its metrics, run by agent sessions in a
//! child process.

use std::process::ExitCode;

use serde_json::{Value, json};
use wb_core::config;
use wb_core::error::{ErrorKind, Result, err};
use wb_data::metrics;
use wb_data::store::{self, Outcome, Store};

use crate::cli::GlobalArgs;
use crate::ui;

const MAX_WIDTH: usize = 40;

fn cell(v: &Value) -> String {
    let s = match v {
        Value::Null => String::new(),
        Value::String(s) => s.clone(),
        other => other.to_string(),
    };
    if s.chars().count() > MAX_WIDTH {
        format!("{}…", s.chars().take(MAX_WIDTH - 1).collect::<String>())
    } else {
        s
    }
}

pub async fn run(global: &GlobalArgs, query: &str, limit: Option<usize>) -> Result<()> {
    let cfg = config::load(&global.overrides())?;
    let result = wb_data::sql::query(&Store::for_config(&cfg), query, limit).await?;
    if global.json {
        ui::json(&json!(result));
        return Ok(());
    }
    let cells: Vec<Vec<String>> = result
        .rows
        .iter()
        .map(|r| r.iter().map(cell).collect())
        .collect();
    let widths: Vec<usize> = result
        .columns
        .iter()
        .enumerate()
        .map(|(i, c)| {
            cells
                .iter()
                .map(|r| r[i].chars().count())
                .chain([c.chars().count()])
                .max()
                .unwrap_or(0)
        })
        .collect();
    let line = |values: Vec<&str>| {
        values
            .iter()
            .zip(&widths)
            .map(|(v, w)| format!("{v:<w$}"))
            .collect::<Vec<_>>()
            .join("  ")
            .trim_end()
            .to_string()
    };
    println!(
        "{}",
        line(result.columns.iter().map(String::as_str).collect())
    );
    for r in &cells {
        println!("{}", line(r.iter().map(String::as_str).collect()));
    }
    ui::info(format!("{} row(s)", result.row_count));
    if let Some(hint) = &result.hint {
        ui::info(hint);
    }
    Ok(())
}

/// `note <target> key=value…`: records what the engineer said about recordings.
/// `154`, `154.5` (seconds from the recording's start) or a timestamp.
fn at(text: &str) -> wb_core::context::At {
    use wb_core::context::At;
    text.trim()
        .parse()
        .map_or_else(|_| At::Timestamp(text.trim().to_string()), At::Seconds)
}

/// `name=START[..END]`, or for a removal `name[=START]`.
fn event_change(text: &str, remove: bool) -> Result<wb_core::context::EventChange> {
    let (name, range) = match text.split_once('=') {
        Some((n, r)) => (n, Some(r)),
        None if remove => (text, None),
        None => {
            return Err(err(
                ErrorKind::ContextInvalid,
                format!("{text:?}: expected name=START or name=START..END"),
            ));
        }
    };
    let (start, end) = match range.map(|r| r.split_once("..").unwrap_or((r, ""))) {
        Some((s, e)) => (Some(at(s)), (!e.trim().is_empty()).then(|| at(e))),
        None => (None, None),
    };
    Ok(wb_core::context::EventChange {
        name: name.trim().to_string(),
        start,
        end,
        notes: None,
        remove,
    })
}

pub fn note(
    global: &GlobalArgs,
    target: &str,
    values: &[String],
    events: &[String],
    remove_events: &[String],
) -> Result<()> {
    let cfg = config::load(&global.overrides())?;
    let mut changes = std::collections::BTreeMap::new();
    for kv in values {
        let (k, v) = kv.split_once('=').ok_or_else(|| {
            err(
                ErrorKind::ContextInvalid,
                format!("{kv:?}: expected key=value (an empty value removes the key)"),
            )
        })?;
        changes.insert(k.trim().to_string(), Some(v.to_string()));
    }
    let mut marks = Vec::new();
    for e in events {
        marks.push(event_change(e, false)?);
    }
    for e in remove_events {
        marks.push(event_change(e, true)?);
    }
    let noted = store::note(&cfg, target, &changes, &marks)?;
    if global.json {
        ui::json(&json!(noted));
        return Ok(());
    }
    let keys: Vec<String> = noted
        .context
        .iter()
        .map(|(k, v)| format!("{k}={v}"))
        .collect();
    ui::ok(format!(
        "{} ({} recording(s)): {}",
        noted.target,
        noted.recordings,
        if keys.is_empty() {
            "no context".to_string()
        } else {
            keys.join(", ")
        }
    ));
    for m in &noted.events {
        let show = |a: &wb_core::context::At| match a {
            wb_core::context::At::Seconds(s) => format!("{s} s"),
            wb_core::context::At::Timestamp(t) => t.clone(),
        };
        println!(
            "  range {}: {}{}",
            m.name,
            show(&m.start),
            m.end
                .as_ref()
                .map(|e| format!(" .. {}", show(e)))
                .unwrap_or_default()
        );
    }
    Ok(())
}

pub async fn rerun(
    global: &GlobalArgs,
    query: &str,
    entity: Option<&str>,
    url: &str,
) -> Result<()> {
    let cfg = config::load(&global.overrides())?;
    let sent = wb_data::rerun::send(&Store::for_config(&cfg), query, entity, url).await?;
    if global.json {
        ui::json(&json!(sent));
        return Ok(());
    }
    ui::ok(format!(
        "{} row(s) sent to {}: {} on timeline(s) {}",
        sent.rows,
        sent.url,
        sent.entities.join(", "),
        sent.timelines.join(", ")
    ));
    if !sent.skipped.is_empty() {
        ui::info(format!(
            "not sent (not numbers): {}",
            sent.skipped.join(", ")
        ));
    }
    Ok(())
}

pub async fn ingest(global: &GlobalArgs, recording: &str) -> Result<ExitCode> {
    let cfg = config::load(&global.overrides())?;
    let (root, candidate) = store::locate(&cfg, recording)?;
    match store::ingest(&Store::for_config(&cfg), &root, &candidate).await? {
        Outcome::Extracted { streams } => {
            ui::ok(format!("{recording}: {streams} stream(s) extracted"));
            tracing::info!(recording, streams, "extracted");
        }
        Outcome::UpToDate => ui::ok(format!("{recording}: already in the store")),
        Outcome::Busy => ui::ok(format!("{recording}: another session is extracting it")),
        Outcome::Newer => {
            return Err(err(
                ErrorKind::RecordingUnreadable,
                format!("{recording}: {}", store::newer_message()),
            ));
        }
        Outcome::Failed(message) => {
            return Err(err(
                ErrorKind::RecordingUnreadable,
                format!("{recording}: {message}"),
            ));
        }
    }
    Ok(ExitCode::SUCCESS)
}

pub fn metrics(global: &GlobalArgs, recording: &str) -> Result<()> {
    let cfg = config::load(&global.overrides())?;
    match metrics::run(&Store::for_config(&cfg), recording)? {
        metrics::Outcome::Computed(s) => ui::ok(format!("{recording}: {}", s.note())),
        metrics::Outcome::UpToDate => ui::ok(format!("{recording}: metrics already computed")),
        metrics::Outcome::Busy => ui::ok(format!("{recording}: another session is writing it")),
    }
    Ok(())
}
