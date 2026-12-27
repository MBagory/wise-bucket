//! Do the notes still point to the problems known in real recordings, and stay quiet
//! on ordinary ones? (docs/truth.md)
//!
//! Each `truth/<dataset>.json` lists recordings and their known problems, which never come
//! from Wise Bucket; `truth/<dataset>.expected.json` says how well the notes point to each
//! today. Any difference fails the test, so a problem once found cannot be lost silently.
//! `truth/compare.py` shows what changed since another branch.
//!
//! ```text
//! cargo test -p wisebucket --test truth -- --ignored
//! WB_TRUTH_UPDATE=1 cargo test -p wisebucket --test truth -- --ignored   # accept the changes
//! ```

mod common;

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::time::Duration;

use common::TestEnv;
use serde::{Deserialize, Serialize};
use wb_core::fsutil;

/// A note points to a problem when it gives a time in its first seconds, give or take a second.
/// A long problem is only reached by its beginning: a time anywhere in it would be luck.
const FIRST_S: f64 = 10.0;
const MARGIN_S: f64 = 1.0;
/// Longest wait for a dataset: about 5 minutes in a debug build on 4 cores.
const EXTRACTION: Duration = Duration::from_secs(20 * 60);
/// Moments tried in a recording to measure luck.
const MOMENTS: u32 = 200;
/// Characters of a logged message a note must quote.
const QUOTED: usize = 60;

#[derive(Deserialize)]
struct Dataset {
    /// Where the files are downloaded from one by one, unless they come in archives.
    base: Option<String>,
    #[serde(default)]
    archives: BTreeMap<String, Archive>,
    /// The DBC of CAN logs, among the files of each recording.
    dbc: Option<String>,
    recordings: Vec<Recording>,
}

/// An archive bsdtar can read.
#[derive(Deserialize)]
struct Archive {
    url: String,
    sha256: String,
    /// The folder that holds the recordings; empty at the top.
    folder: String,
}

#[derive(Deserialize)]
struct Recording {
    /// Its path in the store: a file, or a folder for a ROS 2 bag.
    path: String,
    /// Its files and their SHA-256.
    files: BTreeMap<String, String>,
    /// The archive that holds it.
    archive: Option<String>,
    /// Empty for an ordinary recording.
    problems: Vec<Problem>,
}

#[derive(Deserialize)]
struct Problem {
    what: String,
    /// Seconds since boot for drone logs, since the recording started for bags.
    start: f64,
    end: f64,
    /// The stream where it shows, when the truth says so: the note must name it too.
    stream: Option<String>,
    /// Streams of the same input: naming one is as good.
    #[serde(default)]
    also: Vec<String>,
    /// Warnings and errors the log holds for the first time in the problem's first seconds:
    /// a note quoting one points to it.
    #[serde(default)]
    messages: Vec<String>,
}

/// Where an agent meets the pointer: better first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Found {
    /// In `recordings.notes`, read first.
    Summary,
    /// Only in `streams.notes`.
    Stream,
    Missed,
}

#[derive(Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
enum Outcome {
    Problems(BTreeMap<String, Found>),
    /// Ordinary recording: how many streams and times its summary sends the agent to.
    Ordinary {
        pointers: usize,
    },
}

/// A dataset's result: the outcomes, and what they add up to.
#[derive(Debug, PartialEq, Serialize, Deserialize)]
struct Report {
    events: Score,
    ordinary: Ordinary,
    recordings: BTreeMap<String, Outcome>,
}

impl Report {
    /// One line per recording, so that a change to one shows as one line.
    fn to_json(&self) -> String {
        let recordings: Vec<_> = self
            .recordings
            .iter()
            .map(|(path, outcome)| format!("  {}: {}", json(path), json(outcome)))
            .collect();
        format!(
            "{{\n \"events\": {},\n \"ordinary\": {},\n \"recordings\": {{\n{}\n }}\n}}\n",
            json(&self.events),
            json(&self.ordinary),
            recordings.join(",\n")
        )
    }
}

fn json(value: &impl Serialize) -> String {
    serde_json::to_string(value).unwrap()
}

#[derive(Debug, Default, PartialEq, Serialize, Deserialize)]
struct Score {
    problems: usize,
    found: usize,
    /// How many the times in the notes would hit if each problem were at a random moment.
    by_luck: f64,
}

#[derive(Debug, Default, PartialEq, Serialize, Deserialize)]
struct Ordinary {
    recordings: usize,
    pointers: usize,
}

/// What the notes of a recording say, and when it was recorded.
struct Notes {
    summary: String,
    /// Each stream and its notes.
    streams: Vec<(String, String)>,
    clock: Clock,
}

/// The clock of the problems.
#[derive(Clone, Copy)]
struct Clock {
    /// Where it starts, in seconds since midnight UTC.
    origin: Option<f64>,
    /// First and last second of the recording.
    first: f64,
    last: f64,
}

/// Times quoted by a note, in the clock of the problems: `at 162.7 s`, `after` a UTC date and
/// time when that clock's origin is known, or `(19.1 s before)` and `by 19.1 s` for a stream that
/// ends before the recording. Another duration is not a time.
fn times(note: &str, clock: Clock) -> Vec<f64> {
    let clean = |w: &str| w.trim_matches([';', ',', '.', '(', ')']).to_string();
    let words: Vec<String> = note.split_whitespace().map(clean).collect();
    words
        .windows(3)
        .filter_map(|w| match [&*w[0], &*w[1], &*w[2]] {
            ["at" | "after", n, "s"] => n.parse().ok(),
            ["at" | "after", date, time] if date.len() == 10 => {
                Some((day_seconds(time)? - clock.origin?).rem_euclid(86_400.0))
            }
            [n, unit, "before"] | ["by", n, unit] => Some(clock.last - seconds(n, unit)?),
            _ => None,
        })
        .collect()
}

fn seconds(n: &str, unit: &str) -> Option<f64> {
    let scale = match unit {
        "ms" => 0.001,
        "s" => 1.0,
        "min" => 60.0,
        "h" => 3600.0,
        _ => return None,
    };
    Some(n.parse::<f64>().ok()? * scale)
}

/// Seconds since midnight of `01:48:34.999`.
fn day_seconds(time: &str) -> Option<f64> {
    let parts: Vec<f64> = time
        .split(':')
        .map(str::parse)
        .collect::<Result<_, _>>()
        .ok()?;
    let [h, m, s] = parts[..] else { return None };
    Some(h * 3600.0 + m * 60.0 + s)
}

/// Whether a note names a stream, as a whole word.
fn names(note: &str, stream: &str) -> bool {
    let part = |c: char| c.is_alphanumeric() || matches!(c, '_' | '/' | '.');
    note.match_indices(stream)
        .any(|(i, _)| !note[..i].ends_with(part) && !note[i + stream.len()..].starts_with(part))
}

/// Whether a time in the note falls in the first seconds of a problem that starts at `start`.
fn gives_time(note: &str, p: &Problem, start: f64, clock: Clock) -> bool {
    let until = start + (p.end - p.start).min(FIRST_S) + MARGIN_S;
    times(note, clock)
        .iter()
        .any(|t| (start - MARGIN_S..=until).contains(t))
}

fn quotes(note: &str, p: &Problem) -> bool {
    p.messages
        .iter()
        .any(|m| note.contains(&m.chars().take(QUOTED).collect::<String>()))
}

/// Where a note passes `points`, among those that name the problem's stream when it is known.
fn found(n: &Notes, p: &Problem, points: impl Fn(&str) -> bool) -> Found {
    let wanted: Vec<_> = p.stream.iter().chain(&p.also).collect();
    let is = |s: &str| wanted.is_empty() || wanted.iter().any(|want| *want == s);
    let named = wanted.is_empty() || wanted.iter().any(|s| names(&n.summary, s));
    if named && points(&n.summary) {
        Found::Summary
    } else if n.streams.iter().any(|(s, note)| is(s) && points(note)) {
        Found::Stream
    } else {
        Found::Missed
    }
}

fn outcome(rec: &Recording, n: &Notes) -> Outcome {
    if rec.problems.is_empty() {
        let named = n.streams.iter().filter(|(s, _)| names(&n.summary, s));
        return Outcome::Ordinary {
            pointers: named.count() + times(&n.summary, n.clock).len(),
        };
    }
    let points = |p: &Problem, note: &str| quotes(note, p) || gives_time(note, p, p.start, n.clock);
    Outcome::Problems(
        rec.problems
            .iter()
            .map(|p| {
                let level = found(n, p, |note| points(p, note));
                (format!("{} at {} s", p.what, p.start), level)
            })
            .collect(),
    )
}

/// The share of the recording's moments where the notes would point to the problem by their
/// times alone.
fn luck(n: &Notes, p: &Problem) -> f64 {
    let hits = (0..MOMENTS).filter(|i| {
        let start = n.clock.first
            + (n.clock.last - n.clock.first) * (f64::from(*i) + 0.5) / f64::from(MOMENTS);
        found(n, p, |note| gives_time(note, p, start, n.clock)) != Found::Missed
    });
    hits.count() as f64 / f64::from(MOMENTS)
}

fn report(notes: &[(&Recording, Notes)]) -> Report {
    let mut recordings = BTreeMap::new();
    let mut ordinary = Ordinary::default();
    let mut events = Score::default();
    for (rec, n) in notes {
        let outcome = outcome(rec, n);
        match &outcome {
            Outcome::Ordinary { pointers } => {
                ordinary.recordings += 1;
                ordinary.pointers += pointers;
            }
            Outcome::Problems(levels) => {
                for p in &rec.problems {
                    let level = levels[&format!("{} at {} s", p.what, p.start)];
                    events.problems += 1;
                    events.found += usize::from(level != Found::Missed);
                    events.by_luck += luck(n, p);
                }
            }
        }
        recordings.insert(rec.path.clone(), outcome);
    }
    events.by_luck = (events.by_luck * 10.0).round() / 10.0;
    Report {
        events,
        ordinary,
        recordings,
    }
}

/// One line per difference, the losses first.
fn differences(
    expected: &BTreeMap<String, Outcome>,
    got: &BTreeMap<String, Outcome>,
) -> Vec<String> {
    let (mut worse, mut other) = (Vec::new(), Vec::new());
    for (path, now) in got {
        match (expected.get(path), now) {
            (Some(Outcome::Problems(before)), Outcome::Problems(now)) => {
                for (what, n) in now {
                    match before.get(what) {
                        Some(b) if b == n => {}
                        Some(b) if n > b => {
                            worse.push(format!("WORSE {path}: {what}: {b:?} -> {n:?}"))
                        }
                        b => other.push(format!("better or new {path}: {what}: {b:?} -> {n:?}")),
                    }
                }
                let gone = before.keys().filter(|k| !now.contains_key(*k));
                other.extend(gone.map(|k| format!("no longer tested: {path}: {k}")));
            }
            (Some(Outcome::Ordinary { pointers: b }), Outcome::Ordinary { pointers: n }) => {
                if n > b {
                    worse.push(format!("NOISIER {path}: {b} -> {n} pointers"));
                } else if n < b {
                    other.push(format!("quieter {path}: {b} -> {n} pointers"));
                }
            }
            _ => other.push(format!("new {path}: {now:?}")),
        }
    }
    let gone = expected.keys().filter(|k| !got.contains_key(*k));
    other.extend(gone.map(|k| format!("no longer tested: {k}")));
    worse.append(&mut other);
    worse
}

/// Puts the dataset's recordings in `cache`, each with the content its truth was read from, and
/// nothing else: a cache may hold recordings that the dataset no longer has.
fn fetch(data: &Dataset, cache: &Path) {
    let wanted: BTreeSet<_> = data
        .recordings
        .iter()
        .flat_map(|r| r.files.keys())
        .collect();
    remove_others(cache, &wanted.into_iter().map(|f| cache.join(f)).collect());
    let progress = |m: &str| eprintln!("{m}");
    let ready = |r: &Recording| {
        r.files.iter().all(|(path, sha256)| {
            let file = cache.join(path);
            file.is_file() && fsutil::file_sha256(&file).unwrap() == *sha256
        })
    };
    for (name, a) in &data.archives {
        let held: Vec<_> = data
            .recordings
            .iter()
            .filter(|r| r.archive.as_ref() == Some(name))
            .collect();
        if !held.iter().all(|r| ready(r)) {
            unpack(a, &held, cache);
        }
    }
    for r in &data.recordings {
        if let Some(base) = &data.base {
            for (path, sha256) in &r.files {
                let url = format!("{base}{path}");
                fsutil::download_verified(&url, &cache.join(path), sha256, &progress).unwrap();
            }
        }
        assert!(ready(r), "{}: not the content expected", r.path);
    }
}

fn remove_others(folder: &Path, wanted: &BTreeSet<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return;
    };
    for path in entries.map(|e| e.unwrap().path()) {
        if path.is_dir() {
            remove_others(&path, wanted);
        } else if !wanted.contains(&path) {
            std::fs::remove_file(path).unwrap();
        }
    }
}

fn unpack(a: &Archive, recordings: &[&Recording], cache: &Path) {
    let file = cache.with_extension("archive");
    fsutil::download_verified(&a.url, &file, &a.sha256, &|m| eprintln!("{m}")).unwrap();
    std::fs::create_dir_all(cache).unwrap();
    // Through a list: names may hold spaces and parentheses.
    let list = cache.with_extension("list");
    let names: Vec<_> = recordings
        .iter()
        .flat_map(|r| r.files.keys())
        .map(|f| match a.folder.as_str() {
            "" => f.clone(),
            folder => format!("{folder}/{f}"),
        })
        .collect();
    std::fs::write(&list, names.join("\n")).unwrap();
    let depth = a.folder.split('/').filter(|f| !f.is_empty()).count();
    let status = std::process::Command::new("bsdtar")
        .args(["--strip-components", &depth.to_string(), "-C"])
        .arg(cache)
        .arg("-T")
        .arg(&list)
        .arg("-xf")
        .arg(&file)
        .status()
        .expect("bsdtar (libarchive-tools on Debian and Ubuntu, included in macOS)");
    assert!(status.success(), "bsdtar: {status}");
    // Not needed again, and a CI cache keeps the whole folder.
    std::fs::remove_file(&file).unwrap();
}

async fn check(name: &str) {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/truth");
    let read = |file: String| std::fs::read_to_string(dir.join(file));
    let data: Dataset = serde_json::from_str(&read(format!("{name}.json")).unwrap()).unwrap();

    let cache = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("truth")
        .join(name);
    fetch(&data, &cache);

    let env = TestEnv::new();
    env.setup();
    env.ok(&["roots", "add", "t", &cache.to_string_lossy()]);
    if let Some(dbc) = &data.dbc {
        env.ok(&["note", "t:", &format!("dbc=t:{dbc}")]);
    }
    let s = env.session("truth").await;
    let total = data.recordings.len() as u64;
    s.wait_within(EXTRACTION, "extraction", |i| {
        i["store"]["recordings"]["done"].as_u64() == Some(total)
    })
    .await;

    let mut notes = Vec::new();
    for r in &data.recordings {
        let id = format!("t:{}", r.path);
        let text = |v: &serde_json::Value| v.as_str().unwrap_or_default().to_string();
        let q = s
            .sql(&format!(
                "SELECT notes, start, extract(epoch FROM start) AS since_1970, \
                 extract(epoch FROM \"end\") - extract(epoch FROM start) AS duration \
                 FROM recordings WHERE recording = '{id}'"
            ))
            .await;
        assert_eq!(q["row_count"], 1, "{id}: {q:#}");
        let summary = text(&q["rows"][0]["notes"]);
        let start = text(&q["rows"][0]["start"]);
        let since_1970 = q["rows"][0]["since_1970"].as_f64().unwrap();
        let duration = q["rows"][0]["duration"].as_f64().unwrap();
        let q = s
            .sql(&format!(
                "SELECT stream, notes FROM streams WHERE recording = '{id}'"
            ))
            .await;
        let rows = q["rows"].as_array().unwrap();
        assert_eq!(q["truncated"], false, "{id}: cut");
        let streams: Vec<_> = rows
            .iter()
            .map(|r| (text(&r["stream"]), text(&r["notes"])))
            .collect();
        assert!(!streams.is_empty(), "{id}: no streams");
        let q = s
            .sql(&format!(
                "SELECT value FROM properties WHERE recording = '{id}' AND key = 'boot_utc'"
            ))
            .await;
        let boot = q["rows"][0]["value"].as_str().unwrap_or(&start);
        let clock = |at: &str| {
            at.split_once('T')
                .and_then(|(_, time)| day_seconds(time.trim_end_matches('Z')))
        };
        let origin = clock(boot);
        let first = match (clock(&start), origin) {
            // A log without a date counts from boot, stored as 1970.
            _ if since_1970 < 86_400.0 * 365.0 => since_1970,
            (Some(start), Some(origin)) => (start - origin).rem_euclid(86_400.0),
            _ => panic!("{id}: no start"),
        };
        let n = Notes {
            summary,
            streams,
            clock: Clock {
                origin,
                first,
                last: first + duration,
            },
        };
        notes.push((r, n));
    }
    s.close().await;

    let got = report(&notes);
    eprintln!("{name}: {:?} {:?}", got.events, got.ordinary);
    let file = format!("{name}.expected.json");
    if std::env::var_os("WB_TRUTH_UPDATE").is_some() {
        std::fs::write(dir.join(file), got.to_json()).unwrap();
        return;
    }
    let expected: Report = serde_json::from_str(&read(file).unwrap()).unwrap();
    let diff = differences(&expected.recordings, &got.recordings);
    assert!(
        diff.is_empty(),
        "{name}: the notes changed on {} known case(s). If every change is wanted, run again \
         with WB_TRUTH_UPDATE=1 and commit the file.\n{}",
        diff.len(),
        diff.join("\n")
    );
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "network: fetches public recordings"]
async fn uav_sead() {
    check("uav-sead").await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "network: fetches public recordings"]
async fn basic() {
    check("basic").await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "network: fetches public recordings"]
async fn coresense() {
    check("coresense").await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "network: fetches public recordings"]
async fn alfa() {
    check("alfa").await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "network: fetches public recordings"]
async fn road() {
    check("road").await;
}

#[test]
fn a_note_points_by_time_and_stream() {
    let p = Problem {
        what: "attitude estimate stops".into(),
        start: 162.7,
        end: 176.9,
        stream: Some("vehicle_attitude".into()),
        also: vec!["estimator_attitude".into()],
        messages: vec!["Attitude lost".into()],
    };
    let rec = Recording {
        path: "a.ulg".into(),
        files: BTreeMap::new(),
        archive: None,
        problems: vec![p],
    };
    let gap = "1 gap(s), largest 14.2 s in vehicle_attitude at 162.682 s; 3 event(s)";
    let other = "1 gap(s), largest 14.2 s in vehicle_attitude_setpoint at 162.682 s";
    let detail = |note: &str| vec![("vehicle_attitude".to_string(), note.to_string())];
    let clock = Clock {
        origin: None,
        first: 100.0,
        last: 200.0,
    };
    let notes = |summary: &str, streams: &[(String, String)]| Notes {
        summary: summary.into(),
        streams: streams.to_vec(),
        clock,
    };
    let level =
        |summary: &str, streams: &[(String, String)]| match outcome(&rec, &notes(summary, streams))
        {
            Outcome::Problems(m) => *m.values().next().unwrap(),
            o => panic!("{o:?}"),
        };
    assert_eq!(level(gap, &[]), Found::Summary);
    assert_eq!(level(other, &[]), Found::Missed);
    let twin = gap.replace("vehicle_attitude", "estimator_attitude");
    assert_eq!(level(&twin, &[]), Found::Summary);
    assert_eq!(
        level(other, &detail("largest 14.2 s at 162.682 s")),
        Found::Stream
    );
    assert_eq!(
        level(other, &detail("largest 162.7 s at 20 s")),
        Found::Missed
    );
    assert_eq!(level(gap.split(" at ").next().unwrap(), &[]), Found::Missed);
    assert_eq!(
        level("vehicle_attitude, first: \"Attitude lost\"", &[]),
        Found::Summary
    );
    // Within 12 s of the only time given, in a recording of 100 s.
    assert_eq!(luck(&notes(gap, &[]), &rec.problems[0]), 0.12);
    assert_eq!(luck(&notes(other, &[]), &rec.problems[0]), 0.0);
    assert_eq!(times("after 3.5 s, at 20 ms, at 7 s;", clock), [3.5, 7.0]);
    let early = "earliest b (0.5 min before); ended early: c by 19.5 s, 7 s in total";
    assert_eq!(times(early, clock), [170.0, 180.5]);
    let utc_clock = Clock {
        origin: day_seconds("23:59:59"),
        ..clock
    };
    let utc = "in PSCE at 2022-07-27 00:00:09.5; 3 more";
    assert_eq!(times(utc, utc_clock), [10.5]);
}

#[test]
fn a_lost_problem_and_a_noisier_recording_come_first() {
    let of = |found, pointers| {
        BTreeMap::from([
            (
                "a".to_string(),
                Outcome::Problems(BTreeMap::from([("gap".to_string(), found)])),
            ),
            ("b".to_string(), Outcome::Ordinary { pointers }),
        ])
    };
    let d = differences(&of(Found::Summary, 2), &of(Found::Stream, 3));
    assert!(d[0].starts_with("WORSE a: gap"), "{d:?}");
    assert!(d[1].starts_with("NOISIER b: 2 -> 3"), "{d:?}");
    let d = differences(&of(Found::Missed, 2), &of(Found::Summary, 1));
    assert!(
        d.iter()
            .all(|l| !l.contains("WORSE") && !l.contains("NOISIER")),
        "{d:?}"
    );
    assert!(differences(&of(Found::Missed, 2), &of(Found::Missed, 2)).is_empty());
    let mut fewer = of(Found::Missed, 2);
    fewer.insert("a".to_string(), Outcome::Problems(BTreeMap::new()));
    let d = differences(&of(Found::Missed, 2), &fewer);
    assert_eq!(d, ["no longer tested: a: gap"]);
}
