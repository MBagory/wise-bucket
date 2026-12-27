//! Events and phases (ADR 0040): what the files record (modes, arming, landing) and the
//! ranges marked with `note`. A phase runs from an event to the next event of its kind.

use std::path::Path;

use datafusion::arrow::array::{Array, AsArray, RecordBatch};
use datafusion::arrow::compute::cast;
use datafusion::arrow::datatypes::{DataType, Int64Type};
use num_traits::FromPrimitive;
use serde::{Deserialize, Serialize};
use wb_core::context::{At, Marked};
use wb_core::roots::RecordingKind;

use crate::sink::StreamMeta;
use crate::store::RecordingMeta;

/// An event a recording's files state: the first value of a mode, arming or landing state,
/// then each change.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Event {
    /// `mode`, `armed` or `landed`.
    pub kind: String,
    /// `POSCTL`, `armed`, `airborne`…
    pub name: String,
    pub start_ns: i64,
    /// The stream it comes from.
    pub source: String,
}

/// A row of the `events` table: an event and the phase it starts.
#[derive(Debug, Clone, PartialEq)]
pub struct Phase {
    pub kind: String,
    pub event: String,
    pub start_ns: i64,
    pub end_ns: i64,
    pub source: String,
    pub notes: Option<String>,
}

/// Names one value of a column as `(kind, name)`, or `None` to skip it.
type Namer = fn(i64, &str) -> Option<(&'static str, String)>;

/// `(stream, column, namer)` per recording kind. The namer also gets the `firmware` property.
fn rules(kind: RecordingKind) -> &'static [(&'static str, &'static str, Namer)] {
    match kind {
        RecordingKind::Ulog => &[
            ("vehicle_status", "nav_state", |v, _| {
                Some(("mode", px4_mode(v)))
            }),
            // 2 is armed in the old and the new `arming_state` enums.
            ("vehicle_status", "arming_state", |v, _| {
                Some(("armed", if v == 2 { "armed" } else { "disarmed" }.into()))
            }),
            ("vehicle_land_detected", "landed", |v, _| {
                Some(("landed", if v != 0 { "landed" } else { "airborne" }.into()))
            }),
        ],
        RecordingKind::ArdupilotBin => &[
            ("MODE", "Mode", |v, firmware| {
                Some(("mode", ardupilot_mode(v, firmware)))
            }),
            ("ARM", "ArmState", |v, _| {
                Some(("armed", if v != 0 { "armed" } else { "disarmed" }.into()))
            }),
            // Log events: ARMED, DISARMED, AUTO_ARMED, LAND_COMPLETE, NOT_LANDED.
            ("EV", "Id", |v, _| match v {
                10 | 15 => Some(("armed", "armed".into())),
                11 => Some(("armed", "disarmed".into())),
                18 => Some(("landed", "landed".into())),
                28 => Some(("landed", "airborne".into())),
                _ => None,
            }),
        ],
        _ => &[],
    }
}

/// PX4 `vehicle_status.nav_state`: the values that kept their meaning across versions.
fn px4_mode(v: i64) -> String {
    let name = match v {
        0 => "MANUAL",
        1 => "ALTCTL",
        2 => "POSCTL",
        3 => "AUTO_MISSION",
        4 => "AUTO_LOITER",
        5 => "AUTO_RTL",
        10 => "ACRO",
        12 => "DESCEND",
        13 => "TERMINATION",
        14 => "OFFBOARD",
        15 => "STAB",
        17 => "AUTO_TAKEOFF",
        18 => "AUTO_LAND",
        19 => "AUTO_FOLLOW_TARGET",
        20 => "AUTO_PRECLAND",
        21 => "ORBIT",
        22 => "AUTO_VTOL_TAKEOFF",
        _ => return format!("mode {v}"),
    };
    name.into()
}

/// An ArduPilot mode number, named for the vehicle its `firmware` names.
fn ardupilot_mode(v: i64, firmware: &str) -> String {
    use mavlink::dialects::ardupilotmega::{CopterMode, PlaneMode, RoverMode, SubMode};
    let named = |debug: Option<String>, prefix: &str| {
        debug.map(|d| d.trim_start_matches(prefix).to_string())
    };
    let n = u32::try_from(v).ok();
    let name = n.and_then(|n| {
        if firmware.starts_with("ArduPlane") {
            named(
                PlaneMode::from_u32(n).map(|m| format!("{m:?}")),
                "PLANE_MODE_",
            )
        } else if firmware.starts_with("ArduCopter") {
            named(
                CopterMode::from_u32(n).map(|m| format!("{m:?}")),
                "COPTER_MODE_",
            )
        } else if firmware.starts_with("ArduRover") || firmware.starts_with("APMrover") {
            named(
                RoverMode::from_u32(n).map(|m| format!("{m:?}")),
                "ROVER_MODE_",
            )
        } else if firmware.starts_with("ArduSub") {
            named(SubMode::from_u32(n).map(|m| format!("{m:?}")), "SUB_MODE_")
        } else {
            None
        }
    });
    name.unwrap_or_else(|| format!("mode {v}"))
}

/// `t` (nanoseconds) and one column as integers, from a stream's Parquet file.
fn read_column(path: &Path, column: &str) -> Vec<(i64, i64)> {
    let Ok(file) = std::fs::File::open(path) else {
        return Vec::new();
    };
    let Ok(reader) = parquet::arrow::arrow_reader::ParquetRecordBatchReader::try_new(file, 8192)
    else {
        return Vec::new();
    };
    let ints = |b: &RecordBatch, name: &str| {
        b.column_by_name(name)
            .and_then(|c| cast(c, &DataType::Int64).ok())
    };
    let mut out = Vec::new();
    for batch in reader.flatten() {
        let (Some(t), Some(v)) = (ints(&batch, "t"), ints(&batch, column)) else {
            return out;
        };
        let (t, v) = (t.as_primitive::<Int64Type>(), v.as_primitive::<Int64Type>());
        for i in 0..t.len() {
            if !t.is_null(i) && !v.is_null(i) {
                out.push((t.value(i), v.value(i)));
            }
        }
    }
    out
}

/// The events of an extracted recording, read from its streams in `dir`.
pub(crate) fn from_streams(
    kind: RecordingKind,
    dir: &Path,
    streams: &[StreamMeta],
    properties: &[(String, String)],
) -> Vec<Event> {
    let firmware = properties
        .iter()
        .find(|(k, _)| k == "firmware")
        .map_or("", |(_, v)| v.as_str());
    let mut events = Vec::new();
    for (stream, column, namer) in rules(kind) {
        let Some(meta) = streams.iter().find(|s| s.name == *stream) else {
            continue;
        };
        // The last name of each kind, to keep changes only.
        let mut last: Vec<(&str, String)> = Vec::new();
        for (t, v) in read_column(&dir.join(&meta.dataset), column) {
            let Some((kind, name)) = namer(v, firmware) else {
                continue;
            };
            match last.iter_mut().find(|(k, _)| *k == kind) {
                Some((_, n)) if *n == name => continue,
                Some((_, n)) => *n = name.clone(),
                None => last.push((kind, name.clone())),
            }
            events.push(Event {
                kind: kind.into(),
                name,
                start_ns: t,
                source: (*stream).into(),
            });
        }
    }
    events.sort_by_key(|e| e.start_ns);
    events
}

/// A marked time in nanoseconds: seconds from `start_ns`, or a timestamp in the `t` clock.
pub fn resolve(at: &At, start_ns: i64) -> Option<i64> {
    match at {
        At::Seconds(s) if s.is_finite() => Some(start_ns + (s * 1e9).round() as i64),
        At::Seconds(_) => None,
        At::Timestamp(text) => parse_timestamp(text),
    }
}

/// `2026-10-29T01:47:10.5` (or with a space), read in the `t` clock (UTC).
pub fn parse_timestamp(text: &str) -> Option<i64> {
    let text = text.trim().trim_end_matches('Z');
    ["%Y-%m-%dT%H:%M:%S%.f", "%Y-%m-%d %H:%M:%S%.f"]
        .iter()
        .find_map(|f| chrono::NaiveDateTime::parse_from_str(text, f).ok())
        .and_then(|d| d.and_utc().timestamp_nanos_opt())
}

/// The phases of a recording: its file events and marked ranges, each until the next
/// event of its kind (a marked range: its end, else the next range of its name), else the
/// recording's end.
pub fn phases(meta: &RecordingMeta, marked: &[Marked]) -> Vec<Phase> {
    let (Some(start), Some(end)) = (meta.start_ns(), meta.end_ns()) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for (i, e) in meta.events.iter().enumerate() {
        let next = meta.events[i + 1..]
            .iter()
            .find(|n| n.kind == e.kind)
            .map_or(end, |n| n.start_ns);
        out.push(Phase {
            kind: e.kind.clone(),
            event: e.name.clone(),
            start_ns: e.start_ns,
            end_ns: next,
            source: e.source.clone(),
            notes: None,
        });
    }
    let mut ranges: Vec<(&Marked, i64)> = marked
        .iter()
        .filter_map(|m| resolve(&m.start, start).map(|s| (m, s)))
        .collect();
    ranges.sort_by_key(|(_, s)| *s);
    for (i, (m, s)) in ranges.iter().enumerate() {
        let until = m
            .end
            .as_ref()
            .and_then(|e| resolve(e, start))
            .or_else(|| {
                ranges[i + 1..]
                    .iter()
                    .find(|(n, _)| n.name == m.name)
                    .map(|(_, s)| *s)
            })
            .unwrap_or(end);
        out.push(Phase {
            kind: "marked".into(),
            event: m.name.clone(),
            start_ns: *s,
            end_ns: until,
            source: "note".into(),
            notes: m.notes.clone(),
        });
    }
    out.sort_by(|a, b| (a.start_ns, &a.kind).cmp(&(b.start_ns, &b.kind)));
    out
}

/// `events (table events): 9 mode (MANUAL, POSCTL, AUTO_LOITER…), 2 armed (armed,
/// disarmed), 1 marked (gust)`: the count per kind and up to 3 names; none without events.
pub fn note(phases: &[Phase]) -> Option<String> {
    let mut kinds: Vec<(&str, usize, Vec<&str>)> = Vec::new();
    for p in phases {
        let i = match kinds.iter().position(|(k, ..)| *k == p.kind) {
            Some(i) => i,
            None => {
                kinds.push((&p.kind, 0, Vec::new()));
                kinds.len() - 1
            }
        };
        kinds[i].1 += 1;
        if !kinds[i].2.contains(&p.event.as_str()) {
            kinds[i].2.push(&p.event);
        }
    }
    if kinds.is_empty() {
        return None;
    }
    let parts: Vec<String> = kinds
        .iter()
        .map(|(kind, n, names)| {
            let more = if names.len() > 3 { "…" } else { "" };
            let shown: Vec<&str> = names.iter().take(3).copied().collect();
            format!("{n} {kind} ({}{more})", shown.join(", "))
        })
        .collect();
    Some(format!("events (table events): {}", parts.join(", ")))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn meta(events: Vec<Event>) -> RecordingMeta {
        let stream = StreamMeta {
            name: "s".into(),
            type_: "ulog".into(),
            encoding: "ulog".into(),
            rows: 2,
            start_ns: Some(0),
            end_ns: Some(100_000_000_000),
            decoded: true,
            columns: Vec::new(),
            dataset: String::new(),
            notes: Vec::new(),
            qos: None,
            checks: Default::default(),
            timing: None,
        };
        RecordingMeta {
            recording: "r:a.ulg".into(),
            root: "r".into(),
            path: "a.ulg".into(),
            kind: RecordingKind::Ulog,
            size_bytes: 0,
            mtime_ns: 0,
            extractor_version: crate::EXTRACTOR_VERSION,
            streams: vec![stream],
            notes: Vec::new(),
            properties: Vec::new(),
            declared_start_ns: None,
            events,
            log_kinds: Vec::new(),
            holes: Vec::new(),
            busiest: Vec::new(),
        }
    }

    fn event(kind: &str, name: &str, s: i64) -> Event {
        Event {
            kind: kind.into(),
            name: name.into(),
            start_ns: s * 1_000_000_000,
            source: "vehicle_status".into(),
        }
    }

    #[test]
    fn a_phase_ends_at_the_next_event_of_its_kind() {
        let m = meta(vec![
            event("mode", "MANUAL", 0),
            event("armed", "armed", 5),
            event("mode", "POSCTL", 10),
            event("armed", "disarmed", 90),
        ]);
        let marked = vec![
            Marked {
                name: "gust".into(),
                start: At::Seconds(20.0),
                end: Some(At::Seconds(25.5)),
                notes: Some("8 m/s".into()),
            },
            Marked {
                name: "test".into(),
                start: At::Seconds(30.0),
                end: None,
                notes: None,
            },
            Marked {
                name: "test".into(),
                start: At::Seconds(60.0),
                end: None,
                notes: None,
            },
        ];
        let p = phases(&m, &marked);
        let s = |x: i64| x * 1_000_000_000;
        let spans: Vec<(&str, &str, i64, i64)> = p
            .iter()
            .map(|p| (p.kind.as_str(), p.event.as_str(), p.start_ns, p.end_ns))
            .collect();
        assert_eq!(
            spans,
            vec![
                ("mode", "MANUAL", 0, s(10)),
                ("armed", "armed", s(5), s(90)),
                ("mode", "POSCTL", s(10), s(100)),
                ("marked", "gust", s(20), s(25) + 500_000_000),
                ("marked", "test", s(30), s(60)),
                ("marked", "test", s(60), s(100)),
                ("armed", "disarmed", s(90), s(100)),
            ]
        );
        assert_eq!(p[3].notes.as_deref(), Some("8 m/s"));
        assert_eq!(
            note(&p).unwrap(),
            "events (table events): 2 mode (MANUAL, POSCTL), 2 armed (armed, disarmed), 3 marked (gust, test)"
        );
        assert_eq!(note(&[]), None);
    }

    #[test]
    fn modes_are_named() {
        assert_eq!(px4_mode(2), "POSCTL");
        assert_eq!(px4_mode(7), "mode 7");
        assert_eq!(
            ardupilot_mode(0, "ArduPlane V3.8.2-dev (8178ab40)"),
            "MANUAL"
        );
        assert_eq!(ardupilot_mode(5, "ArduCopter V4.5.1"), "LOITER");
        assert_eq!(ardupilot_mode(5, ""), "mode 5");
        assert_eq!(
            parse_timestamp("2026-10-29T01:47:10.5"),
            Some(1_793_238_430_500_000_000)
        );
        assert_eq!(parse_timestamp("soon"), None);
    }
}
