//! What is unusual in a recording, against its peers: the recordings of the same machine.
//!
//! Each recording gives a set of yes/no facts, from what extraction already keeps in
//! `recording.json`: a stream that stopped while the others kept recording, one that ended
//! early, is missing or flat, a kind of log message, a mode. A fact is rare when few peers
//! share it. Nothing here knows a format or a stream by name, and nothing is stored: the
//! counts are made per query, so they follow the recordings and `note` at once.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use serde::{Deserialize, Serialize};
use wb_core::context::Context;

use crate::checks::{self, duration, time};
use crate::sink::StreamMeta;
use crate::store::{RecordingMeta, Row};

/// Fewest recordings (this one included) to call anything rare.
pub const MIN_PEERS: usize = 20;
/// A fact is rare when at most this share of the peers has it, or this recording alone.
const RARE: f64 = 0.02;
/// A fact is named, after the rare ones, when at most this share of the peers has it; the
/// others are only counted.
const NAMED: f64 = 0.5;
/// Facts quoted in a note, at most.
const SHOWN: usize = 5;
/// Less rare facts quoted after them, at most.
const SHOWN_LESS: usize = 3;
/// Streams or messages named in one fact, at most.
const NAMES: usize = 4;
/// Fewest other streams alive during a gap to tell a stopped stream from a paused recorder.
const MIN_WITNESSES: usize = 3;
/// Properties that identify the machine, the most specific first.
const IDENTITY: [&str; 2] = ["sys_uuid", "ver_hw"];

/// A kind of warning or error a recording logged: its text without the numbers.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LogKind {
    pub stream: String,
    pub level: String,
    /// An error or worse, not a warning.
    pub error: bool,
    pub template: String,
    /// The first message of this kind.
    pub first: String,
    pub n: u64,
}

/// A log message without its numbers: `RTT too high: 12 ms` → `RTT too high: # ms`.
pub fn template(message: &str) -> String {
    let mut out = String::with_capacity(message.len());
    let mut chars = message.chars().peekable();
    while let Some(c) = chars.next() {
        if !c.is_ascii_digit() {
            out.push(c);
            continue;
        }
        // Digits, then hexadecimal digits or decimals of the same number.
        while chars
            .peek()
            .is_some_and(|c| c.is_ascii_digit() || *c == '.')
        {
            let dot = chars.next() == Some('.');
            if dot && !chars.peek().is_some_and(char::is_ascii_digit) {
                out.push_str("#.");
                break;
            }
        }
        if !out.ends_with("#.") {
            out.push('#');
        }
    }
    out
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
enum Fact {
    Stopped(String),
    /// A gap with too few other streams recording to tell a stop from a pause.
    Unwitnessed(String),
    Paused,
    Early(String),
    Backwards(String),
    Missing(String),
    Flat(String),
    Log(String, String),
    Event(String, String),
}

/// Whether two gaps `(start, duration)` cover mostly the same time as the first.
fn overlaps(a: (i64, i64), b: (i64, i64)) -> bool {
    2 * ((a.0 + a.1).min(b.0 + b.1) - a.0.max(b.0)) > a.1
}

/// The other periodic streams recording around a gap: `(all, those without the gap)`.
fn witnesses(streams: &[StreamMeta], of: &StreamMeta, gap: (i64, i64)) -> (usize, usize) {
    let alive = streams.iter().filter(|s| {
        s.name != of.name
            && s.checks.period_ns.is_some()
            && s.start_ns.is_some_and(|t| t <= gap.0)
            && s.end_ns.is_some_and(|t| t >= gap.0 + gap.1)
    });
    alive.fold((0, 0), |(all, kept), s| {
        let hit = s.checks.max_gap.is_some_and(|g| overlaps(gap, g));
        (all + 1, kept + usize::from(!hit))
    })
}

fn facts(m: &RecordingMeta) -> BTreeSet<Fact> {
    let mut out = BTreeSet::new();
    for s in &m.streams {
        if let Some(gap) = s.checks.max_gap {
            let (all, kept) = witnesses(&m.streams, s, gap);
            out.insert(if all < MIN_WITNESSES {
                Fact::Unwitnessed(s.name.clone())
            } else if 2 * kept >= all {
                Fact::Stopped(s.name.clone())
            } else {
                Fact::Paused
            });
        }
        if s.checks.backwards > 0 {
            out.insert(Fact::Backwards(s.name.clone()));
        }
        if s.checks.flat {
            out.insert(Fact::Flat(s.name.clone()));
        }
    }
    for (name, _) in checks::early(&m.streams) {
        out.insert(Fact::Early(name.to_string()));
    }
    for l in &m.log_kinds {
        out.insert(Fact::Log(l.stream.clone(), l.template.clone()));
    }
    for e in &m.events {
        out.insert(Fact::Event(e.kind.clone(), e.name.clone()));
    }
    out
}

/// What makes recordings peers: the same format, and the same machine or root.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct Peers {
    kind: String,
    key: &'static str,
    value: String,
}

impl Peers {
    fn label(&self) -> String {
        let Self { kind, key, value } = self;
        if IDENTITY.contains(key) {
            // The value is in `properties`; a serial number says nothing here.
            format!("{kind} recordings of the same {key}")
        } else {
            format!("{kind} recordings of {key} {value}")
        }
    }
}

/// Recordings compared together, and how many have each fact and stream.
struct Group {
    label: String,
    n: usize,
    facts: HashMap<Fact, usize>,
    streams: HashMap<String, usize>,
}

impl Group {
    fn is_rare(&self, count: usize) -> bool {
        count <= ((self.n as f64 * RARE) as usize).max(1)
    }

    fn is_named(&self, count: usize) -> bool {
        self.is_rare(count) || count as f64 <= self.n as f64 * NAMED
    }
}

/// The peers a recording could be compared with, the closest first.
fn peers_of(r: &Row, m: &RecordingMeta, context: &Context) -> Vec<Peers> {
    let kind = serde_json::to_value(r.kind)
        .ok()
        .and_then(|v| v.as_str().map(str::to_string))
        .unwrap_or_default();
    let peers = |key, value: &str| Peers {
        kind: kind.clone(),
        key,
        value: value.to_string(),
    };
    let mut out = Vec::new();
    if let Some(h) = context.of(&r.recording).get("hardware") {
        out.push(peers("hardware", h));
    }
    for key in IDENTITY {
        if let Some((_, v)) = m.properties.iter().find(|(k, _)| k == key) {
            out.push(peers(key, v));
        }
    }
    out.push(peers("root", &r.root));
    out
}

/// The first part of each recording's notes: what it has that few peers have, or, with
/// too few peers to tell, everything the checks found.
pub fn notes(rows: &[Row], context: &Context) -> Vec<Vec<String>> {
    let of_row: Vec<Option<(BTreeSet<Fact>, Vec<Peers>)>> = rows
        .iter()
        .map(|r| {
            let m = r.meta.as_ref()?;
            Some((facts(m), peers_of(r, m, context)))
        })
        .collect();
    let mut sizes: HashMap<&Peers, usize> = HashMap::new();
    for g in of_row.iter().flatten().flat_map(|(_, g)| g) {
        *sizes.entry(g).or_default() += 1;
    }
    // The closest group that is large enough, with every recording that belongs to it.
    let chosen: Vec<Option<&Peers>> = of_row
        .iter()
        .map(|x| {
            let (_, g) = x.as_ref()?;
            g.iter().find(|g| sizes[g] >= MIN_PEERS)
        })
        .collect();
    let mut groups: HashMap<&Peers, Group> = HashMap::new();
    for g in chosen.iter().flatten() {
        groups.entry(g).or_insert_with(|| Group {
            label: g.label(),
            n: sizes[g],
            facts: HashMap::new(),
            streams: HashMap::new(),
        });
    }
    for (r, x) in rows.iter().zip(&of_row) {
        let (Some(m), Some((facts, names))) = (&r.meta, x) else {
            continue;
        };
        for name in names {
            let Some(g) = groups.get_mut(name) else {
                continue;
            };
            for f in facts {
                *g.facts.entry(f.clone()).or_default() += 1;
            }
            for s in &m.streams {
                *g.streams.entry(s.name.clone()).or_default() += 1;
            }
        }
    }
    rows.iter()
        .zip(&of_row)
        .zip(&chosen)
        .map(|((r, x), g)| match (&r.meta, x, g) {
            (Some(m), Some((facts, _)), Some(g)) => compared(m, facts, &groups[g]),
            (Some(m), Some((facts, _)), None) => listed(m, facts),
            _ => Vec::new(),
        })
        .collect()
}

/// With peers: the least shared facts first, with how many peers have each, then the
/// facts most peers share, only counted.
fn compared(m: &RecordingMeta, facts: &BTreeSet<Fact>, g: &Group) -> Vec<String> {
    let (named, common): (Vec<_>, Vec<_>) = facts
        .iter()
        // The events have a note of their own: only the rare ones are repeated here.
        .filter(|f| !matches!(f, Fact::Event(..)) || g.is_rare(g.facts[*f]))
        .partition(|f| g.is_named(g.facts[*f]));
    let missing: Vec<(usize, Fact)> = g
        .streams
        .iter()
        .filter(|(s, n)| {
            g.is_rare(g.n - **n) && **n < g.n && !m.streams.iter().any(|x| x.name == **s)
        })
        .map(|(s, n)| (g.n - n, Fact::Missing(s.clone())))
        .collect();
    let mut named: Vec<(usize, &Fact)> = named.into_iter().map(|f| (g.facts[f], f)).collect();
    named.extend(missing.iter().map(|(n, f)| (*n, f)));
    // Described apart: a rare stop is not hidden in a common one.
    let (rare, less): (Vec<_>, Vec<_>) = named.into_iter().partition(|(n, _)| g.is_rare(*n));
    let (rare, less) = (describe(m, &rare, true), describe(m, &less, true));
    let quote = |items: &[(usize, String)], most: usize| {
        let shown: Vec<&str> = items.iter().take(most).map(|(_, t)| t.as_str()).collect();
        format!("{}{}", shown.join("; "), more(items.len(), most))
    };
    let mut out = vec![if rare.is_empty() {
        format!("nothing rare among {} {}", g.n, g.label)
    } else {
        format!("rare among {} {}: {}", g.n, g.label, quote(&rare, SHOWN))
    }];
    if !less.is_empty() {
        let room = SHOWN.saturating_sub(rare.len()).clamp(1, SHOWN_LESS);
        out.push(format!("less rare: {}", quote(&less, room)));
    }
    let count = |f: fn(&Fact) -> bool| common.iter().filter(|x| f(x)).count();
    let usual: Vec<String> = [
        (count(|f| matches!(f, Fact::Log(..))), "log message(s)"),
        (
            count(|f| matches!(f, Fact::Stopped(_) | Fact::Unwitnessed(_))),
            "gap(s)",
        ),
        (
            count(|f| matches!(f, Fact::Paused)),
            "pause of most streams",
        ),
        (count(|f| matches!(f, Fact::Early(_))), "early end(s)"),
        (count(|f| matches!(f, Fact::Backwards(_))), "backward t"),
        (count(|f| matches!(f, Fact::Flat(_))), "constant stream(s)"),
    ]
    .into_iter()
    .filter(|(n, _)| *n > 0)
    .map(|(n, what)| format!("{n} {what}"))
    .collect();
    if !usual.is_empty() {
        let logs: BTreeSet<&str> = m.log_kinds.iter().map(|l| l.stream.as_str()).collect();
        let places: Vec<&str> = std::iter::once("streams.notes").chain(logs).collect();
        out.push(format!(
            "as in most: {} (see {})",
            usual.join(", "),
            places.join(", ")
        ));
    }
    out
}

/// Without enough peers: every fact but the events (counted in their own note).
fn listed(m: &RecordingMeta, facts: &BTreeSet<Fact>) -> Vec<String> {
    let all: Vec<(usize, &Fact)> = facts
        .iter()
        .filter(|f| !matches!(f, Fact::Event(..)))
        .map(|f| (rank(m, f), f))
        .collect();
    let items = describe(m, &all, false);
    if items.is_empty() {
        return Vec::new();
    }
    let shown: Vec<&str> = items.iter().take(SHOWN).map(|(_, t)| t.as_str()).collect();
    vec![format!("{}{}", shown.join("; "), more(items.len(), SHOWN))]
}

/// Order of a fact in a list without counts.
fn rank(m: &RecordingMeta, f: &Fact) -> usize {
    match f {
        Fact::Stopped(_) => 0,
        Fact::Unwitnessed(_) => 1,
        Fact::Log(_, t) => {
            let error = m.log_kinds.iter().any(|l| l.template == *t && l.error);
            if error { 2 } else { 3 }
        }
        Fact::Paused => 4,
        Fact::Backwards(_) => 5,
        Fact::Early(_) => 6,
        _ => 7,
    }
}

fn more(n: usize, shown: usize) -> String {
    match n.saturating_sub(shown) {
        0 => String::new(),
        n => format!("; and {n} more"),
    }
}

/// Facts in words, by the number each comes with; streams that stopped together make one.
/// `counted` writes that number after each name.
fn describe(m: &RecordingMeta, facts: &[(usize, &Fact)], counted: bool) -> Vec<(usize, String)> {
    let with = |n: usize| {
        if counted {
            format!(" (in {n})")
        } else {
            String::new()
        }
    };
    // Counted notes name the log streams once, at the end.
    let place = |stream: &str| {
        if counted {
            String::new()
        } else {
            format!(" in {stream}")
        }
    };
    let mut out: Vec<(usize, String)> = Vec::new();
    let mut together: BTreeMap<&str, Vec<(usize, String)>> = BTreeMap::new();
    let mut stops: Vec<(usize, &StreamMeta, (i64, i64))> = Vec::new();
    for (n, f) in facts {
        let mut add = |what: &'static str, name: String| {
            together.entry(what).or_default().push((*n, name));
        };
        match f {
            Fact::Stopped(name) => {
                if let Some(s) = m.streams.iter().find(|s| s.name == *name)
                    && let Some(gap) = s.checks.max_gap
                {
                    stops.push((*n, s, gap));
                }
            }
            Fact::Paused => {
                if let Some((at, d)) = pause(m) {
                    out.push((
                        *n,
                        format!(
                            "most streams stopped together for {} at {}{}",
                            duration(d),
                            time(at),
                            with(*n)
                        ),
                    ));
                }
            }
            Fact::Unwitnessed(name) => {
                let gap = m.streams.iter().find(|s| s.name == *name);
                if let Some((at, d)) = gap.and_then(|s| s.checks.max_gap) {
                    out.push((
                        *n,
                        format!(
                            "{name}{} has a gap of {} at {}",
                            with(*n),
                            duration(d),
                            time(at)
                        ),
                    ));
                }
            }
            Fact::Early(name) => {
                let before = checks::early(&m.streams)
                    .into_iter()
                    .find(|(s, _)| s == name)
                    .map(|(_, d)| d);
                add(
                    "ended early",
                    format!("{name} by {}", duration(before.unwrap_or_default())),
                );
            }
            Fact::Backwards(s) => add("t goes backwards in", s.clone()),
            Fact::Missing(s) => add("stream missing", s.clone()),
            Fact::Flat(s) => add("constant or empty", s.clone()),
            Fact::Event(_, name) => add("event", name.clone()),
            Fact::Log(stream, template) => {
                if let Some(l) = m
                    .log_kinds
                    .iter()
                    .find(|l| l.stream == *stream && l.template == *template)
                {
                    let times = if l.n > 1 {
                        format!(" ×{}", l.n)
                    } else {
                        String::new()
                    };
                    out.push((
                        *n,
                        format!(
                            "{} \"{}\"{times}{}{}",
                            l.level,
                            l.first,
                            place(&l.stream),
                            with(*n)
                        ),
                    ));
                }
            }
        }
    }
    let list = |mut of: Vec<(usize, String)>| {
        of.sort_unstable();
        let of: Vec<String> = of
            .into_iter()
            .map(|(n, name)| format!("{name}{}", with(n)))
            .collect();
        names(&of)
    };
    // Rarest stop first; each takes along the streams that stopped at the same time.
    stops.sort_by_key(|(n, _, g)| (*n, std::cmp::Reverse(g.1)));
    let mut stopped_together = Vec::new();
    while !stops.is_empty() {
        let (n, s, gap) = stops.remove(0);
        let (same, rest): (Vec<_>, Vec<_>) = stops
            .into_iter()
            .partition(|(_, _, g)| overlaps(gap, *g) && overlaps(*g, gap));
        stops = rest;
        let stopped = std::iter::once((n, s.name.clone()))
            .chain(same.iter().map(|(n, s, _)| (*n, s.name.clone())))
            .collect();
        let (all, kept) = witnesses(&m.streams, s, gap);
        stopped_together.push((
            n,
            format!(
                "{} stopped for {} at {} while {kept} of {all} other streams kept recording",
                list(stopped),
                duration(gap.1),
                time(gap.0)
            ),
        ));
    }
    out.splice(0..0, stopped_together);
    out.extend(together.into_iter().map(|(what, of)| {
        let n = of.iter().map(|(n, _)| *n).min().unwrap_or_default();
        (n, format!("{what}: {}", list(of)))
    }));
    // Stable: among equals, stopped streams first, the longest stop first.
    out.sort_by_key(|(n, _)| *n);
    out
}

/// The longest gap most streams share.
fn pause(m: &RecordingMeta) -> Option<(i64, i64)> {
    let gaps: Vec<(&StreamMeta, (i64, i64))> = m
        .streams
        .iter()
        .filter_map(|s| s.checks.max_gap.map(|g| (s, g)))
        .collect();
    gaps.iter()
        .filter(|(s, g)| {
            let (all, kept) = witnesses(&m.streams, s, *g);
            all >= MIN_WITNESSES && 2 * kept < all
        })
        .map(|(_, g)| *g)
        .max_by_key(|g| g.1)
}

fn names(list: &[String]) -> String {
    let shown = list[..list.len().min(NAMES)].join(", ");
    match list.len().saturating_sub(NAMES) {
        0 => shown,
        n => format!("{shown} and {n} more"),
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use wb_core::roots::RecordingKind;

    use super::*;
    use crate::checks::Checks;
    use crate::store::Status;

    const SEC: i64 = 1_000_000_000;

    fn stream(name: &str, gap: Option<(i64, i64)>) -> StreamMeta {
        StreamMeta {
            name: name.into(),
            type_: "x".into(),
            encoding: "cdr".into(),
            rows: 1000,
            start_ns: Some(0),
            end_ns: Some(100 * SEC),
            decoded: true,
            columns: Vec::new(),
            dataset: String::new(),
            notes: Vec::new(),
            qos: None,
            checks: Checks {
                period_ns: Some(SEC / 10),
                gaps: u64::from(gap.is_some()),
                max_gap: gap.map(|(at, d)| (at * SEC, d * SEC)),
                ..Checks::default()
            },
        }
    }

    fn row(i: usize, gaps: &[(&str, (i64, i64))], logs: &[&str]) -> Row {
        let gap = |n: &str| gaps.iter().find(|(s, _)| *s == n).map(|(_, g)| *g);
        let recording = format!("bags:run{i}.mcap");
        let meta = RecordingMeta {
            recording: recording.clone(),
            root: "bags".into(),
            path: PathBuf::new(),
            kind: RecordingKind::Mcap,
            size_bytes: 0,
            mtime_ns: 0,
            extractor_version: crate::EXTRACTOR_VERSION,
            streams: ["/imu", "/odom", "/scan", "/joints", "/tf"]
                .map(|n| stream(n, gap(n)))
                .into(),
            notes: Vec::new(),
            properties: Vec::new(),
            declared_start_ns: None,
            events: Vec::new(),
            log_kinds: logs
                .iter()
                .map(|l| LogKind {
                    stream: "/rosout".into(),
                    level: "WARN".into(),
                    error: false,
                    template: template(l),
                    first: (*l).into(),
                    n: 1,
                })
                .collect(),
        };
        Row {
            recording,
            root: "bags".into(),
            path: PathBuf::new(),
            kind: RecordingKind::Mcap,
            status: Status::Done,
            size_bytes: 0,
            mtime_ns: 0,
            error: None,
            meta: Some(meta),
            dir: None,
        }
    }

    #[test]
    fn templates_leave_the_numbers_out() {
        assert_eq!(template("RTT too high: 12.5 ms."), "RTT too high: # ms.");
        assert_eq!(template("bus 3."), "bus #.");
        assert_eq!(template("no numbers"), "no numbers");
    }

    /// Every run has a long gap in `/scan`; run 0 also has a shorter one in two streams.
    #[test]
    fn the_rare_gap_comes_before_the_longest() {
        let usual = [("/scan", (5, 60))];
        let mut rows = vec![row(
            0,
            &[("/scan", (5, 60)), ("/odom", (70, 14)), ("/imu", (70, 14))],
            &["low battery 11 V"],
        )];
        rows.extend((1..30).map(|i| row(i, &usual, &["low battery 9 V"])));
        let notes = notes(&rows, &Context::default());
        assert_eq!(
            notes[0],
            [
                "rare among 30 mcap recordings of root bags: /imu (in 1), /odom (in 1) stopped for 14 s at 70 s while 3 of 4 other streams kept recording",
                "as in most: 1 log message(s), 1 gap(s) (see streams.notes, /rosout)"
            ]
        );
        assert_eq!(
            notes[1][0],
            "nothing rare among 30 mcap recordings of root bags"
        );
    }

    /// A single recording: nothing to compare with, but every stopped stream is named.
    #[test]
    fn without_peers_everything_is_listed() {
        let rows = [row(
            0,
            &[("/scan", (5, 60)), ("/odom", (70, 14))],
            &["low battery 11 V"],
        )];
        assert_eq!(
            notes(&rows, &Context::default())[0],
            [
                "/scan stopped for 60 s at 5 s while 4 of 4 other streams kept recording; \
                 /odom stopped for 14 s at 70 s while 4 of 4 other streams kept recording; \
                 WARN \"low battery 11 V\" in /rosout"
            ]
        );
    }

    /// Everything stopping at once is the recorder's pause, not a stream's.
    #[test]
    fn a_pause_of_the_recorder_is_one_fact() {
        let all = ["/imu", "/odom", "/scan", "/joints", "/tf"].map(|s| (s, (10, 3)));
        assert_eq!(
            notes(&[row(0, &all, &[])], &Context::default())[0],
            ["most streams stopped together for 3 s at 10 s"]
        );
    }
}
