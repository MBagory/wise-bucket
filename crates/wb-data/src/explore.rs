use std::path::Path;

use datafusion::arrow::array::{Array, AsArray, RecordBatch};
use proptest::prelude::*;
use serde_json::{Map, Value, json};
use wb_core::roots::{Candidate, RecordingKind, Root};

use crate::extract::{BATCH, Extraction, Schema, extract};
use crate::payload::JsonRows;

fn rt() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap()
}
fn cfg(cases: u32) -> ProptestConfig {
    ProptestConfig { cases, failure_persistence: None, ..Default::default() }
}

// ---- 1. JSON and protobuf messages of an MCAP: a cut must not lose a field ----

fn scalar() -> impl Strategy<Value = Value> {
    prop_oneof![Just(Value::Null), (-5i64..5).prop_map(Value::from), "[a-c]{0,2}".prop_map(Value::from)]
}
fn names(rows: &[Map<String, Value>], cut: Option<usize>) -> Result<Vec<String>, String> {
    let mut j = JsonRows::json();
    let mut out = std::collections::BTreeSet::new();
    for (i, r) in rows.iter().enumerate() {
        if cut == Some(i) && i > 0 {
            out.extend(j.take()?.column_names().iter().map(|s| s.to_string()));
        }
        j.push(&serde_json::to_vec(r).unwrap())?;
    }
    out.extend(j.take()?.column_names().iter().map(|s| s.to_string()));
    Ok(out.into_iter().collect())
}
proptest! {
    #![proptest_config(cfg(2000))]
    #[test]
    fn mcap_json_cut_loses_no_field(
        rows in prop::collection::vec(prop::collection::btree_map("[a-c]", scalar(), 1..4)
            .prop_map(|m| m.into_iter().collect::<Map<_, _>>()), 1..6), cut in 1usize..6)
    {
        prop_assert_eq!(names(&rows, None), names(&rows, Some(cut)));
    }
}

/// The same through the real path: 8,192 messages, then one with a new field.
#[test]
fn mcap_json_real() {
    for (what, last) in [("late field", json!({"a": 1, "fault": "motor 3"})), ("type change", json!({"a": "off"}))] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("r.mcap");
        let mut w = mcap::Writer::new(std::io::BufWriter::new(std::fs::File::create(&path).unwrap())).unwrap();
        let s = w.add_schema("Status", "jsonschema", b"{}").unwrap();
        let c = w.add_channel(s, "/status", "json", &Default::default()).unwrap();
        for i in 0..=BATCH as u32 {
            let m = if i < BATCH as u32 { json!({"a": 1}) } else { last.clone() };
            let h = mcap::records::MessageHeader { channel_id: c, sequence: i, log_time: u64::from(i) * 1000, publish_time: 0 };
            w.write_to_known_channel(&h, m.to_string().as_bytes()).unwrap();
        }
        w.finish().unwrap();
        let out = dir.path().join("out");
        match rt().block_on(extract(&path, RecordingKind::Mcap, None, &out)) {
            Ok(x) => println!("REAL {what}: columns {:?} notes {:?} stream notes {:?}", x.streams[0].columns, x.notes, x.streams[0].notes),
            Err(e) => println!("REAL {what}: whole recording fails: {}", e.message()),
        }
    }
    let _ = Schema::None;
}

// ---- 2. Damaged files: no panic, and nothing lost ----

fn damage(max: usize) -> impl Strategy<Value = Vec<(prop::sample::Index, u8, u8)>> {
    prop::collection::vec((any::<prop::sample::Index>(), 0u8..3, any::<u8>()), 0..max)
}
fn apply(mut b: Vec<u8>, d: &[(prop::sample::Index, u8, u8)]) -> Vec<u8> {
    for (i, op, v) in d {
        if b.is_empty() { break; }
        let i = i.index(b.len());
        match op {
            0 => b[i] = *v,
            1 => { b.remove(i); }
            _ => b.insert(i, *v),
        }
    }
    b
}
/// The extraction, `Err` with the message; `None` when it panicked.
fn run(bytes: &[u8], file: &str, kind: RecordingKind) -> Option<Result<(tempfile::TempDir, Extraction), String>> {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(file);
    std::fs::write(&path, bytes).unwrap();
    let out = dir.path().join("out");
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| rt().block_on(extract(&path, kind, None, &out))))
        .ok()
        .map(|r| r.map(|x| (dir, x)).map_err(|e| e.message().to_string()))
}
fn batches(out: &Path, dataset: &str) -> Vec<RecordBatch> {
    let f = std::fs::File::open(out.join("out").join(dataset)).unwrap();
    parquet::arrow::arrow_reader::ParquetRecordBatchReader::try_new(f, 8192).unwrap().map(|b| b.unwrap()).collect()
}
fn rows_of(x: &Extraction, name: &str) -> u64 {
    x.streams.iter().find(|s| s.name == name).map_or(0, |s| s.rows)
}
/// Bytes kept in `raw` columns and in the stream `raw`.
fn raw_bytes(dir: &Path, x: &Extraction) -> usize {
    let mut n = 0;
    for s in &x.streams {
        let col = if s.name == "raw" { "bytes" } else { "raw" };
        for b in batches(dir, &s.dataset) {
            let c = b.column_by_name(col).unwrap().as_binary::<i64>().clone();
            n += (0..c.len()).filter(|i| !c.is_null(*i)).map(|i| c.value(i).len()).sum::<usize>();
        }
    }
    n
}
const NMEA: &str = "$GPRMC,152926,V,6027.8259,N,02225.6713,E,10.8,0.0,121203,5.9,E,S*22\r\n\
$GPGGA,152926,6027.8259,N,02225.6713,E,8,09,2.0,44.7,M,20.6,M,,*79\r\n\
# a comment\r\n$PGRME,15.0,M,22.5,M,15.0,M*1B\r\n\
$GPGSA,A,3,07,08,,11,,20,24,,,28,,,2.4,1.6,1.7*3D\r\n";
const DUMP: &str = "(1436509052.249713) can0 123#DEADBEEF R\n(1436509052.250128) can1 12345678#0011 T\n\
(1436509052.250731) can1 123##5112233445566778899AABB\n(1436509052.251052) can0 20000080#0000000000000000\n";

proptest! {
    #![proptest_config(cfg(1500))]
    #[test]
    fn nmea0183_damaged(d in damage(6)) {
        let b = apply(NMEA.repeat(2).into_bytes(), &d);
        let lines = String::from_utf8_lossy(&b).lines().filter(|l| !l.trim().is_empty()).count() as u64;
        let r = run(&b, "a.nmea", RecordingKind::Nmea0183);
        prop_assert!(r.is_some(), "panic on {:?}", String::from_utf8_lossy(&b));
        let (_g, x) = r.unwrap().map_err(TestCaseError::fail)?;
        prop_assert_eq!(rows_of(&x, "sentences") + rows_of(&x, "raw"), lines);
    }
    #[test]
    fn candump_damaged(d in damage(6)) {
        let b = apply(DUMP.repeat(2).into_bytes(), &d);
        let lines = String::from_utf8_lossy(&b).split('\n').filter(|l| !l.trim().is_empty()).count() as u64;
        let r = run(&b, "a.log", RecordingKind::CanCandump);
        prop_assert!(r.is_some(), "panic on {:?}", String::from_utf8_lossy(&b));
        let (_g, x) = r.unwrap().map_err(TestCaseError::fail)?;
        prop_assert_eq!(rows_of(&x, "frames") + rows_of(&x, "raw"), lines);
    }
    #[test]
    fn tlog_damaged(d in damage(6)) {
        use mavlink::dialects::ardupilotmega::{ATTITUDE_DATA, HEARTBEAT_DATA, MavMessage};
        let mut t = Vec::new();
        for i in 0..6u64 {
            t.extend((1_700_000_000_000_000u64 + i).to_be_bytes());
            let m = if i % 2 == 0 { MavMessage::HEARTBEAT(HEARTBEAT_DATA::default()) }
                    else { MavMessage::ATTITUDE(ATTITUDE_DATA { roll: 1.5, ..Default::default() }) };
            mavlink::write_v2_msg(&mut t, mavlink::MavHeader::default(), &m).unwrap();
        }
        let b = apply(t, &d);
        let r = run(&b, "a.tlog", RecordingKind::Tlog);
        prop_assert!(r.is_some(), "panic");
        let (g, x) = r.unwrap().map_err(TestCaseError::fail)?;
        prop_assert_eq!(raw_bytes(g.path(), &x), b.len());
    }
}

static LAST: std::sync::Mutex<String> = std::sync::Mutex::new(String::new());
/// Real sample files, damaged: which readers panic?
#[test]
fn samples_damaged() {
    use proptest::strategy::ValueTree;
    use proptest::test_runner::TestRunner;
    let Ok(dir) = std::env::var("WB_SAMPLES") else { return };
    let cases: usize = std::env::var("WB_CASES").ok().and_then(|c| c.parse().ok()).unwrap_or(150);
    let list = [
        ("talker.mcap", RecordingKind::Mcap), ("talker.db3", RecordingKind::Db3), ("lz4.bag", RecordingKind::Ros1Bag),
        ("bz2.bag", RecordingKind::Ros1Bag), ("test.BIN", RecordingKind::ArdupilotBin), ("logfile.asc", RecordingKind::CanAsc),
        ("can.blf", RecordingKind::CanBlf), ("garmin48.nmea", RecordingKind::Nmea0183), ("small.ulg", RecordingKind::Ulog),
        ("n2k.raw", RecordingKind::Nmea2000), ("a.mf4", RecordingKind::Mdf4),
    ];
    std::panic::set_hook(Box::new(|i| { *LAST.lock().unwrap() = i.to_string(); }));
    let only = std::env::var("WB_ONLY").unwrap_or_default();
    for (f, kind) in list {
        if !f.contains(&only) { continue; }
        let Ok(orig) = std::fs::read(Path::new(&dir).join(f)) else { println!("SAMPLE {f}: absent"); continue };
        let mut runner = TestRunner::deterministic();
        let (mut ok, mut err, mut panics) = (0, 0, 0);
        let mut first: Option<String> = None;
        let t = std::time::Instant::now();
        for _ in 0..cases {
            let d = damage(8).new_tree(&mut runner).unwrap().current();
            let bytes = apply(orig.clone(), &d);
            std::fs::write(format!("/tmp/last-{f}"), &bytes).unwrap();
            match run(&bytes, f, kind) {
                None => { panics += 1; first.get_or_insert(LAST.lock().unwrap().clone()); }
                Some(Ok(_)) => ok += 1,
                Some(Err(_)) => err += 1,
            }
        }
        println!("SAMPLE {f}: read {ok}, refused {err}, panicked {panics} in {:?} {}", t.elapsed(), first.unwrap_or_default().chars().take(400).collect::<String>());
    }
}

// ---- 3. Small pure functions against an obvious reference ----

fn like_ref(p: &[char], t: &[char]) -> bool {
    match p.split_first() {
        None => t.is_empty(),
        Some(('%', r)) => (0..=t.len()).any(|i| like_ref(r, &t[i..])),
        Some((c, r)) => t.split_first().is_some_and(|(x, u)| (*c == '_' || c == x) && like_ref(r, u)),
    }
}
proptest! {
    #![proptest_config(cfg(20000))]
    #[test]
    fn like_matches_reference(p in "[ab%_]{0,7}", t in "[ab%_é]{0,8}") {
        let (a, b): (Vec<char>, Vec<char>) = (p.chars().collect(), t.chars().collect());
        prop_assert_eq!(crate::sql::like(&p, &t), like_ref(&a, &b));
    }
}

// ---- 4. The two store traces TLC found, on the real functions ----

fn csv(dir: &Path, rows: usize) -> (Root, Candidate) {
    use std::fmt::Write as _;
    let mut s = String::from("t,a\n");
    for i in 0..rows { writeln!(s, "{i},{i}.5").unwrap(); }
    std::fs::write(dir.join("a.csv"), s).unwrap();
    let root = Root { name: "r".into(), path: dir.to_path_buf(), include: vec![], exclude: vec![], origin: wb_core::config::Origin::Default };
    let c = wb_core::roots::candidate(&root, Path::new("a.csv")).unwrap();
    (root, c)
}
/// Two installed versions share the store: each removes what the other extracted.
#[test]
fn two_versions_undo_each_other() {
    let (d, state) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (root, c) = csv(d.path(), 10);
    let s = crate::store::Store::new(state.path());
    for v in [12, 13, 12, 13] {
        crate::store::V.with(|x| x.set(v));
        println!("VERSIONS v{v}: pending {}, {:?}", {s.write_candidates(std::slice::from_ref(&c)).unwrap(); s.pending(std::time::Duration::ZERO).len()},
            rt().block_on(crate::store::ingest(&s, &root, &c)).unwrap());
    }
}
/// A failure recorded by one session while another extracts the same recording.
#[test]
fn failure_recorded_during_another_extraction() {
    let (d, state) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (root, c) = csv(d.path(), 400_000);
    let s = crate::store::Store::new(state.path());
    s.write_candidates(std::slice::from_ref(&c)).unwrap();
    let (s2, c2) = (s.clone(), c.clone());
    let h = std::thread::spawn(move || {
        let parent = s2.current_dir(&c2).parent().unwrap().to_path_buf();
        while !parent.exists() { std::thread::yield_now(); }
        std::thread::sleep(std::time::Duration::from_millis(20));
        s2.record_failure(&c2, "extraction stopped (signal: 9)")
    });
    let r = rt().block_on(crate::store::ingest(&s, &root, &c));
    println!("FAILURE recorded {:?}; the good extraction: {:?}", h.join().unwrap().is_ok(), r.map_err(|e| e.message().to_string()));
    println!("FAILURE status now {:?}, pending {}", s.rows()[0].status, s.pending(std::time::Duration::ZERO).len());
}

/// One damaged byte at every position of the MCAP sample's first 4 KB: run in a child each? No: one file.
#[test]
fn one_file() {
    let Ok(f) = std::env::var("WB_FILE") else { return };
    let r = run(&std::fs::read(&f).unwrap(), "x.mcap", if f.ends_with("blf") { RecordingKind::CanBlf } else { RecordingKind::Mcap });
    println!("ONE {:?}", r.map(|r| r.map(|(_, x)| (x.streams.iter().map(|s| s.rows).sum::<u64>(), x.notes))));
}
