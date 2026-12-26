//! Do the notes still point to the problems known in real recordings, and stay quiet
//! on ordinary ones? (docs/truth.md)
//!
//! Each `truth/<dataset>.json` lists recordings and their known problems, which never come
//! from Wise Bucket; `truth/<dataset>.expected.json` says how well the notes point to each
//! today. Any difference fails the test, so a problem once found cannot be lost silently.
//!
//! ```text
//! cargo test -p wisebucket --test truth -- --ignored
//! WB_TRUTH_UPDATE=1 cargo test -p wisebucket --test truth -- --ignored   # accept the changes
//! ```

mod common;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use common::TestEnv;
use serde::{Deserialize, Serialize};
use wb_core::fsutil;

/// A note points to a problem when it gives a time in its first seconds, give or take a second.
/// A long problem is only reached by its beginning: a time anywhere in it would be luck.
const FIRST_S: f64 = 10.0;
const MARGIN_S: f64 = 1.0;
/// Longest wait for a dataset: about 2 minutes in a debug build on 4 cores.
const EXTRACTION: Duration = Duration::from_secs(20 * 60);
/// Characters of a logged message a note must quote.
const QUOTED: usize = 60;

#[derive(Deserialize)]
struct Dataset {
    /// Where the files are downloaded from one by one, unless they come in archives.
    base: Option<String>,
    #[serde(default)]
    archives: BTreeMap<String, Archive>,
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

/// Times quoted by a note after "at" or "after", in the clock of the problems: `162.7 s`, or a
/// UTC date and time when that clock's origin is known. A duration is not a time.
fn times(note: &str, origin: Option<f64>) -> Vec<f64> {
    let clean = |w: &str| w.trim_end_matches([';', ',', '.', ')']).to_string();
    let words: Vec<String> = note.split_whitespace().map(clean).collect();
    words
        .windows(3)
        .filter(|w| matches!(w[0].as_str(), "at" | "after"))
        .filter_map(|w| match (w[2].as_str(), origin) {
            ("s", _) => w[1].parse().ok(),
            (time, Some(origin)) if w[1].len() == 10 => {
                Some((day_seconds(time)? - origin).rem_euclid(86_400.0))
            }
            _ => None,
        })
        .collect()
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

fn points_to(note: &str, p: &Problem, origin: Option<f64>) -> bool {
    let until = p.end.min(p.start + FIRST_S) + MARGIN_S;
    let quoted = |m: &String| note.contains(&m.chars().take(QUOTED).collect::<String>());
    p.messages.iter().any(quoted)
        || times(note, origin)
            .iter()
            .any(|t| (p.start - MARGIN_S..=until).contains(t))
}

fn outcome(
    rec: &Recording,
    summary: &str,
    streams: &[(String, String)],
    origin: Option<f64>,
) -> Outcome {
    if rec.problems.is_empty() {
        let named = streams.iter().filter(|(s, _)| names(summary, s)).count();
        return Outcome::Ordinary {
            pointers: named + times(summary, origin).len(),
        };
    }
    let found = |p: &Problem| {
        let is = |s: &str| p.stream.as_ref().is_none_or(|want| want == s);
        let named = p.stream.as_ref().is_none_or(|s| names(summary, s));
        if named && points_to(summary, p, origin) {
            Found::Summary
        } else if streams
            .iter()
            .any(|(s, note)| is(s) && points_to(note, p, origin))
        {
            Found::Stream
        } else {
            Found::Missed
        }
    };
    Outcome::Problems(
        rec.problems
            .iter()
            .map(|p| (format!("{} at {} s", p.what, p.start), found(p)))
            .collect(),
    )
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

/// Puts the dataset's recordings in `cache`, each with the content its truth was read from.
fn fetch(data: &Dataset, cache: &Path) {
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
    let s = env.session("truth").await;
    let total = data.recordings.len() as u64;
    s.wait_within(EXTRACTION, "extraction", |i| {
        i["store"]["recordings"]["done"].as_u64() == Some(total)
    })
    .await;

    let mut got = BTreeMap::new();
    for r in &data.recordings {
        let id = format!("t:{}", r.path);
        let text = |v: &serde_json::Value| v.as_str().unwrap_or_default().to_string();
        let q = s
            .sql(&format!(
                "SELECT notes, start FROM recordings WHERE recording = '{id}'"
            ))
            .await;
        assert_eq!(q["row_count"], 1, "{id}: {q:#}");
        let summary = text(&q["rows"][0]["notes"]);
        let start = text(&q["rows"][0]["start"]);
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
        let origin = q["rows"][0]["value"].as_str().unwrap_or(&start);
        let origin = origin
            .split_once('T')
            .and_then(|(_, time)| day_seconds(time.trim_end_matches('Z')));
        got.insert(r.path.clone(), outcome(r, &summary, &streams, origin));
    }
    s.close().await;

    let file = format!("{name}.expected.json");
    if std::env::var_os("WB_TRUTH_UPDATE").is_some() {
        let json = serde_json::to_string_pretty(&got).unwrap();
        std::fs::write(dir.join(file), json + "\n").unwrap();
        return;
    }
    let expected = serde_json::from_str(&read(file).unwrap()).unwrap();
    let diff = differences(&expected, &got);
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

#[test]
fn a_note_points_by_time_and_stream() {
    let p = Problem {
        what: "attitude estimate stops".into(),
        start: 162.7,
        end: 176.9,
        stream: Some("vehicle_attitude".into()),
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
    let level =
        |summary: &str, streams: &[(String, String)]| match outcome(&rec, summary, streams, None) {
            Outcome::Problems(m) => *m.values().next().unwrap(),
            o => panic!("{o:?}"),
        };
    assert_eq!(level(gap, &[]), Found::Summary);
    assert_eq!(level(other, &[]), Found::Missed);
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
    assert_eq!(times("after 3.5 s, at 20 ms, at 7 s;", None), [3.5, 7.0]);
    let utc = "in PSCE at 2022-07-27 00:00:09.5; 3 more";
    assert_eq!(times(utc, day_seconds("23:59:59")), [10.5]);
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
}
