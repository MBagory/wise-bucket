//! What the engineer said about recordings, beyond what their files say: key/values per
//! target, kept in `context.toml` next to the user configuration.
//!
//! ```toml
//! ["flights:"]                       # every recording of the root `flights`
//! hardware = "drone-2"
//!
//! ["flights:2026-10/"]               # every recording under this folder
//! propellers = "9x4.5 carbon"
//!
//! ["flights:2026-10/flight3.ulg"]    # one recording
//! wind = "gusts 8 m/s"
//!
//! [["flights:2026-10/flight3.ulg".events]]   # a marked range of that recording
//! name = "gust"
//! start = 154                        # seconds from the recording's start
//! end = 158
//! ```
//!
//! For each key, the most specific target wins. Marked ranges belong to one recording.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::config::EffectiveConfig;
use crate::error::{ErrorKind, Result, WbError, err};
use crate::fsutil::{self, FileLock};

const HEADER: &str = "# What the engineer said about recordings (`wisebucket note`, the agent's `note` tool).\n\
# One table per target: a recording (\"root:path\"), a folder (\"root:folder/\") or a root (\"root:\").\n\
# For each key, the most specific target wins. `events` lists a recording's marked ranges.\n";

/// The reserved key holding a recording's marked ranges.
const EVENTS: &str = "events";

/// When a marked range starts or ends: seconds from the recording's start, or a timestamp
/// in its `t` clock (`2026-10-29T01:47:10.5`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum At {
    Seconds(f64),
    Timestamp(String),
}

/// A range of a recording the engineer or agent marked (`note`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Marked {
    pub name: String,
    pub start: At,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end: Option<At>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes: Option<String>,
}

/// A change to a recording's marked ranges.
#[derive(Debug, Clone, PartialEq, Deserialize, JsonSchema)]
pub struct EventChange {
    /// Name of the range (`gust`, `test 3`).
    pub name: String,
    /// Seconds from the recording's start, or a timestamp in its `t` clock; with `remove`, omit it to remove every range of that name.
    pub start: Option<At>,
    /// Same form as `start`; without it, the range lasts until the next range of the same name, else the recording's end.
    pub end: Option<At>,
    pub notes: Option<String>,
    /// Remove the range (`name`, `start`) instead.
    #[serde(default)]
    pub remove: bool,
}

/// Whether `target` names one recording (not a folder or a root).
fn is_recording(target: &str) -> bool {
    !target.ends_with('/') && !target.ends_with(':')
}

/// Where the context is kept: `context.toml`, next to the user configuration.
pub fn path(cfg: &EffectiveConfig) -> PathBuf {
    cfg.user_config_path.value.with_file_name("context.toml")
}

/// Whether `target` covers `recording` (`root:path`): the recording itself, a folder
/// above it (`root:folder/`) or its root (`root:`).
pub fn covers(target: &str, recording: &str) -> bool {
    target == recording
        || ((target.ends_with('/') || target.ends_with(':'))
            && format!("{recording}/").starts_with(target))
}

fn invalid(path: &Path, message: impl std::fmt::Display) -> WbError {
    err(
        ErrorKind::ContextInvalid,
        format!("{}: {message}", path.display()),
    )
}

/// The context of every target: target → key → value, and recording → marked ranges.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Context {
    pub keys: BTreeMap<String, BTreeMap<String, String>>,
    pub events: BTreeMap<String, Vec<Marked>>,
}

impl Context {
    /// Reads `path`; a missing file is an empty context.
    pub fn load(path: &Path) -> Result<Self> {
        let text = match std::fs::read_to_string(path) {
            Ok(text) => text,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(e) => return Err(invalid(path, e)),
        };
        let doc: toml::Table = toml::from_str(&text).map_err(|e| invalid(path, e.message()))?;
        let mut out = Self::default();
        for (target, keys) in doc {
            let toml::Value::Table(keys) = keys else {
                return Err(invalid(
                    path,
                    format!(
                        "{target:?} must be a table: [\"{target}\"], then key = \"value\" lines"
                    ),
                ));
            };
            let mut keys = keys;
            if let Some(events) = keys.remove(EVENTS) {
                if !is_recording(&target) {
                    return Err(invalid(
                        path,
                        format!(
                            "{target:?}: marked ranges (`events`) belong to one recording, not a folder or a root"
                        ),
                    ));
                }
                let events: Vec<Marked> = events.try_into().map_err(|e: toml::de::Error| {
                    invalid(
                        path,
                        format!("{target:?}: `events` must be [[\"{target}\".events]] tables with name and start: {}", e.message()),
                    )
                })?;
                out.events.insert(target.clone(), events);
            }
            let values = keys
                .into_iter()
                .map(|(k, v)| {
                    let v = match v {
                        toml::Value::String(s) => s,
                        other => other.to_string(),
                    };
                    (k, v)
                })
                .collect();
            out.keys.insert(target, values);
        }
        Ok(out)
    }

    /// The marked ranges of one recording.
    pub fn events_of(&self, recording: &str) -> &[Marked] {
        self.events.get(recording).map_or(&[], Vec::as_slice)
    }

    /// The context of one recording (`root:path`): for each key, the value of the most
    /// specific target covering it.
    pub fn of(&self, recording: &str) -> BTreeMap<String, String> {
        let mut covering: Vec<_> = self
            .keys
            .iter()
            .filter(|(target, _)| covers(target, recording))
            .collect();
        covering.sort_by_key(|(target, _)| target.len());
        let mut out = BTreeMap::new();
        for (_, keys) in covering {
            out.extend(keys.iter().map(|(k, v)| (k.clone(), v.clone())));
        }
        out
    }
}

/// What a target holds after [`update`].
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Target {
    pub keys: BTreeMap<String, String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub events: Vec<Marked>,
}

/// Sets the keys of `target` in the context file at `path` (comments and formatting are
/// kept); an empty or missing value removes the key. Adds, replaces (same name and start) or
/// removes the marked ranges of a recording target. Returns what the target holds.
pub fn update(
    path: &Path,
    target: &str,
    changes: &BTreeMap<String, Option<String>>,
    events: &[EventChange],
) -> Result<Target> {
    for key in changes.keys() {
        if key.trim().is_empty() || key.chars().any(char::is_control) || key.trim() == EVENTS {
            return Err(invalid(path, format!("invalid key {key:?}")));
        }
    }
    if !events.is_empty() && !is_recording(target) {
        return Err(invalid(
            path,
            format!(
                "{target:?}: marked ranges (`events`) belong to one recording, not a folder or a root"
            ),
        ));
    }
    // Two agent windows may write at the same time.
    let _lock = FileLock::acquire(&path.with_extension("lock"))?;
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(invalid(path, e)),
    };
    let mut doc: toml_edit::DocumentMut = text.parse().map_err(|e| invalid(path, e))?;
    if !changes.is_empty() || !events.is_empty() {
        let mut marked = Context::load(path)?
            .events
            .remove(target)
            .unwrap_or_default();
        for change in events {
            apply(&mut marked, change).map_err(|m| invalid(path, m))?;
        }
        let table = doc
            .entry(target)
            .or_insert(toml_edit::table())
            .as_table_mut()
            .ok_or_else(|| invalid(path, format!("{target:?} must be a table")))?;
        for (key, value) in changes {
            match value.as_deref().map(str::trim) {
                Some(v) if !v.is_empty() => table[key.trim()] = toml_edit::value(v),
                _ => {
                    table.remove(key.trim());
                }
            }
        }
        if !events.is_empty() {
            table.remove(EVENTS);
            if !marked.is_empty() {
                let mut array = toml_edit::ArrayOfTables::new();
                for m in &marked {
                    array.push(marked_table(m));
                }
                table.insert(EVENTS, toml_edit::Item::ArrayOfTables(array));
            }
        }
        if table.is_empty() {
            doc.remove(target);
        }
        let mut out = doc.to_string();
        if !out.starts_with('#') {
            out = format!("{HEADER}\n{out}");
        }
        fsutil::write_atomic(path, out.as_bytes())?;
    }
    let mut context = Context::load(path)?;
    Ok(Target {
        keys: context.keys.remove(target).unwrap_or_default(),
        events: context.events.remove(target).unwrap_or_default(),
    })
}

/// Applies one change to a recording's marked ranges.
fn apply(marked: &mut Vec<Marked>, change: &EventChange) -> std::result::Result<(), String> {
    let name = change.name.trim();
    if name.is_empty() {
        return Err("a marked range needs a name".into());
    }
    let same = |m: &Marked| m.name == name && change.start.as_ref().is_none_or(|s| *s == m.start);
    if change.remove {
        marked.retain(|m| !same(m));
        return Ok(());
    }
    let Some(start) = change.start.clone() else {
        return Err(format!("the range {name:?} needs a start"));
    };
    let new = Marked {
        name: name.to_string(),
        start,
        end: change.end.clone(),
        notes: change.notes.clone().filter(|n| !n.trim().is_empty()),
    };
    match marked.iter_mut().find(|m| same(m)) {
        Some(m) => *m = new,
        None => marked.push(new),
    }
    Ok(())
}

fn at_value(at: &At) -> toml_edit::Value {
    match at {
        // Whole seconds read better without `.0`.
        At::Seconds(s) if s.fract() == 0.0 && s.abs() < 1e15 => (*s as i64).into(),
        At::Seconds(s) => (*s).into(),
        At::Timestamp(t) => t.as_str().into(),
    }
}

fn marked_table(m: &Marked) -> toml_edit::Table {
    let mut t = toml_edit::Table::new();
    t.insert("name", toml_edit::value(m.name.as_str()));
    t.insert("start", toml_edit::Item::Value(at_value(&m.start)));
    if let Some(end) = &m.end {
        t.insert("end", toml_edit::Item::Value(at_value(end)));
    }
    if let Some(notes) = &m.notes {
        t.insert("notes", toml_edit::value(notes.as_str()));
    }
    t
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_most_specific_target_wins() {
        assert!(covers("flights:", "flights:a/b.ulg"));
        assert!(covers("flights:a/", "flights:a/b.ulg"));
        assert!(covers("flights:a/b.ulg", "flights:a/b.ulg"));
        // A rosbag2 recording is a folder: its folder target covers it.
        assert!(covers("bags:run3/", "bags:run3"));
        assert!(!covers("flights:", "flights2:a.ulg"));
        assert!(!covers("flights:a/", "flights:ab/c.ulg"));
        assert!(!covers("flights:a", "flights:a/b.ulg"));

        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("context.toml");
        let set = |target: &str, k: &str, v: &str| {
            update(
                &p,
                target,
                &BTreeMap::from([(k.into(), Some(v.into()))]),
                &[],
            )
            .unwrap()
            .keys
        };
        set("flights:", "hardware", "drone-1");
        set("flights:", "site", "field B");
        set("flights:2026-10/", "hardware", "drone-2");
        let own = set("flights:2026-10/f3.ulg", "wind", "gusts 8 m/s");
        assert_eq!(own, BTreeMap::from([("wind".into(), "gusts 8 m/s".into())]));
        let ctx = Context::load(&p).unwrap();
        assert_eq!(
            ctx.of("flights:2026-10/f3.ulg"),
            BTreeMap::from([
                ("hardware".into(), "drone-2".into()),
                ("site".into(), "field B".into()),
                ("wind".into(), "gusts 8 m/s".into()),
            ])
        );
        assert_eq!(ctx.of("flights:2025/f1.ulg")["hardware"], "drone-1");
        assert!(ctx.of("bags:run3").is_empty());

        // An empty value removes the key, and an empty target disappears.
        update(
            &p,
            "flights:2026-10/f3.ulg",
            &BTreeMap::from([("wind".into(), Some(String::new()))]),
            &[],
        )
        .unwrap();
        let text = std::fs::read_to_string(&p).unwrap();
        assert!(text.starts_with("# What the engineer said"), "{text}");
        assert!(!text.contains("f3.ulg"), "{text}");
    }

    #[test]
    fn hand_edits_are_read_and_kept() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("context.toml");
        std::fs::write(
            &p,
            "# my notes\n[\"bench:\"]\npayload_kg = 1.2\ncalibrated = true\n",
        )
        .unwrap();
        assert_eq!(
            Context::load(&p).unwrap().of("bench:run.csv"),
            BTreeMap::from([
                ("calibrated".into(), "true".into()),
                ("payload_kg".into(), "1.2".into()),
            ])
        );
        update(
            &p,
            "bench:",
            &BTreeMap::from([("rig".into(), Some("R-17".into()))]),
            &[],
        )
        .unwrap();
        assert!(std::fs::read_to_string(&p).unwrap().contains("# my notes"));

        std::fs::write(&p, "hardware = \"drone-2\"\n").unwrap();
        assert_eq!(
            Context::load(&p).unwrap_err().kind(),
            ErrorKind::ContextInvalid
        );
        std::fs::write(&p, "[oops\n").unwrap();
        assert_eq!(
            Context::load(&p).unwrap_err().kind(),
            ErrorKind::ContextInvalid
        );
    }

    #[test]
    fn marked_ranges_are_added_replaced_and_removed() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("context.toml");
        let change = |name: &str, start: Option<At>, end: Option<At>, remove: bool| EventChange {
            name: name.into(),
            start,
            end,
            notes: None,
            remove,
        };
        let rec = "flights:f3.ulg";
        let none = BTreeMap::new();
        let gust = change(
            "gust",
            Some(At::Seconds(154.0)),
            Some(At::Seconds(158.5)),
            false,
        );
        let wind = BTreeMap::from([("wind".into(), Some("gusty".into()))]);
        let t = update(&p, rec, &wind, &[gust]).unwrap();
        assert_eq!(t.keys["wind"], "gusty");
        assert_eq!(t.events.len(), 1);
        let text = std::fs::read_to_string(&p).unwrap();
        assert!(
            text.contains("start = 154\n") && text.contains("end = 158.5"),
            "{text}"
        );

        // Same name and start: replaced. Another start or a timestamp: added.
        let again = change("gust", Some(At::Seconds(154.0)), None, false);
        let at = At::Timestamp("2026-10-29T01:47:10.5".into());
        let takeoff = change("takeoff", Some(at.clone()), None, false);
        let t = update(&p, rec, &none, &[again, takeoff]).unwrap();
        assert_eq!(t.events.len(), 2);
        assert_eq!(t.events[0].end, None);
        assert_eq!(t.events[1].start, at);
        assert_eq!(
            Context::load(&p).unwrap().events_of(rec),
            t.events.as_slice()
        );
        assert!(!Context::load(&p).unwrap().of(rec).contains_key("events"));

        // Removed by name (every start), then the empty target disappears.
        let t = update(&p, rec, &none, &[change("gust", None, None, true)]).unwrap();
        assert_eq!(t.events.len(), 1);
        let unwind = BTreeMap::from([("wind".into(), None)]);
        update(&p, rec, &unwind, &[change("takeoff", None, None, true)]).unwrap();
        assert!(!std::fs::read_to_string(&p).unwrap().contains("f3.ulg"));

        // Only a recording has marked ranges; a start is required.
        let e = update(
            &p,
            "flights:",
            &none,
            &[change("x", Some(At::Seconds(1.0)), None, false)],
        );
        assert_eq!(e.unwrap_err().kind(), ErrorKind::ContextInvalid);
        let e = update(&p, rec, &none, &[change("x", None, None, false)]);
        assert_eq!(e.unwrap_err().kind(), ErrorKind::ContextInvalid);
        std::fs::write(
            &p,
            "[\"flights:\"]\n[[\"flights:\".events]]\nname = \"x\"\nstart = 1\n",
        )
        .unwrap();
        assert_eq!(
            Context::load(&p).unwrap_err().kind(),
            ErrorKind::ContextInvalid
        );
    }
}
