//! Extraction of every supported format into the store, and SQL over it, on fixtures
//! generated here with exact expected values.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use datafusion::arrow::array::{Array, AsArray, Float64Array, RecordBatch};
use datafusion::arrow::datatypes::{DataType, Field, Float32Type, Schema};
use datafusion::common::tree_node::{TreeNode, TreeNodeRecursion};
use datafusion::logical_expr::LogicalPlan;
use datafusion::parquet::arrow::arrow_reader::ParquetRecordBatchReaderBuilder;
use serde_json::{Value, json};
use wb_core::ErrorKind;
use wb_core::config::Origin;
use wb_core::roots::{self, Candidate, RecordingKind, Root};
use wb_data::sql;
use wb_data::store::{self, Outcome, Status, Store};

/// 2023-11-14T22:13:20Z: a round number of seconds, so 1 s windows align with it.
const T0: i64 = 1_700_000_000_000_000_000;
const MS: i64 = 1_000_000;

const SAMPLE_DEF: &str = "std_msgs/Header header
float64 x
================================================================================
MSG: std_msgs/Header
builtin_interfaces/Time stamp
string frame_id
================================================================================
MSG: builtin_interfaces/Time
int32 sec
uint32 nanosec";

/// CDR (little endian) of a message starting with a `std_msgs/Header`, followed by `f64`s.
fn cdr(stamp_ns: i64, frame: &str, values: &[f64]) -> Vec<u8> {
    let mut body = Vec::new();
    body.extend(((stamp_ns / 1_000_000_000) as i32).to_le_bytes());
    body.extend(((stamp_ns % 1_000_000_000) as u32).to_le_bytes());
    body.extend(((frame.len() + 1) as u32).to_le_bytes());
    body.extend(frame.as_bytes());
    body.push(0);
    for v in values {
        while body.len() % 8 != 0 {
            body.push(0);
        }
        body.extend(v.to_le_bytes());
    }
    let mut out = vec![0x00, 0x01, 0x00, 0x00];
    out.extend(body);
    out
}

const LOG_DEF: &str = "builtin_interfaces/Time stamp
uint8 level
string name
string msg
string file
string function
uint32 line
================================================================================
MSG: builtin_interfaces/Time
int32 sec
uint32 nanosec";

/// CDR (little endian) of an `rcl_interfaces/msg/Log`.
fn log_cdr(stamp_ns: i64, level: u8, msg: &str) -> Vec<u8> {
    let mut body = Vec::new();
    body.extend(((stamp_ns / 1_000_000_000) as i32).to_le_bytes());
    body.extend(((stamp_ns % 1_000_000_000) as u32).to_le_bytes());
    body.push(level);
    for s in ["talker", msg, "talker.cpp", "main"] {
        while body.len() % 4 != 0 {
            body.push(0);
        }
        body.extend(((s.len() + 1) as u32).to_le_bytes());
        body.extend(s.as_bytes());
        body.push(0);
    }
    while body.len() % 4 != 0 {
        body.push(0);
    }
    body.extend(42u32.to_le_bytes());
    let mut out = vec![0x00, 0x01, 0x00, 0x00];
    out.extend(body);
    out
}

/// 10 Hz for 10 s with messages 31–49 missing: a 2 s gap after t = 3.0 s. `x` = index + offset.
fn sample_messages(offset: f64) -> Vec<(i64, Vec<u8>)> {
    (0..100)
        .filter(|i| !(31..=49).contains(i))
        .map(|i| {
            let stamp = T0 + i * 100 * MS;
            (stamp + 5 * MS, cdr(stamp, "base", &[i as f64 + offset]))
        })
        .collect()
}

fn write_mcap(path: &Path, offset: f64) {
    let mut w = mcap::Writer::new(std::io::BufWriter::new(
        std::fs::File::create(path).unwrap(),
    ))
    .unwrap();
    let sample = w
        .add_schema("my_msgs/msg/Sample", "ros2msg", SAMPLE_DEF.as_bytes())
        .unwrap();
    let image = w
        .add_schema("sensor_msgs/msg/Image", "ros2msg", b"uint8[] data")
        .unwrap();
    let qos = "- history: 1\n  depth: 10\n  reliability: 2\n  durability: 2\n  deadline:\n    sec: 0\n    nsec: 0";
    let ch = w
        .add_channel(
            sample,
            "/sample",
            "cdr",
            &BTreeMap::from([("offered_qos_profiles".into(), qos.into())]),
        )
        .unwrap();
    let cam = w
        .add_channel(image, "/camera/image", "cdr", &BTreeMap::new())
        .unwrap();
    let log = w
        .add_schema("rcl_interfaces/msg/Log", "ros2msg", LOG_DEF.as_bytes())
        .unwrap();
    let rosout = w
        .add_channel(log, "/rosout", "cdr", &BTreeMap::new())
        .unwrap();
    w.write_metadata(&mcap::records::Metadata {
        name: "rig".into(),
        metadata: BTreeMap::from([("serial".into(), "R-17".into())]),
    })
    .unwrap();
    // The bag summary repeats `recordings` and `streams`: left out.
    w.write_metadata(&mcap::records::Metadata {
        name: "rosbag2".into(),
        metadata: BTreeMap::from([("serialized_metadata".into(), "version: 9".into())]),
    })
    .unwrap();
    let mut msgs: Vec<(i64, u16, Vec<u8>)> = sample_messages(offset)
        .into_iter()
        .map(|(t, d)| (t, ch, d))
        .collect();
    msgs.extend((0..20).map(|i| (T0 + i * 500 * MS, cam, vec![0u8; 1000])));
    msgs.push((
        T0 + 1000 * MS,
        rosout,
        log_cdr(T0 + 1000 * MS, 20, "Publishing"),
    ));
    msgs.push((
        T0 + 2000 * MS,
        rosout,
        log_cdr(T0 + 2000 * MS, 40, "lost link to /dev/ttyUSB0"),
    ));
    msgs.sort_by_key(|m| m.0);
    for (seq, (t, channel_id, data)) in (1..).zip(msgs) {
        w.write_to_known_channel(
            &mcap::records::MessageHeader {
                channel_id,
                sequence: seq,
                log_time: t as u64,
                publish_time: t as u64,
            },
            &data,
        )
        .unwrap();
    }
    w.finish().unwrap();
}

/// A rosbag2 SQLite bag. Without `definitions` it is a Humble bag (no definitions stored).
fn write_db3(
    path: &Path,
    topic: &str,
    ty: &str,
    definition: Option<&str>,
    messages: &[(i64, Vec<u8>)],
) {
    let db = rusqlite::Connection::open(path).unwrap();
    db.execute_batch(
        "CREATE TABLE topics(id INTEGER PRIMARY KEY, name TEXT NOT NULL, type TEXT NOT NULL,
            serialization_format TEXT NOT NULL, offered_qos_profiles TEXT NOT NULL);
         CREATE TABLE messages(id INTEGER PRIMARY KEY, topic_id INTEGER NOT NULL,
            timestamp INTEGER NOT NULL, data BLOB NOT NULL);",
    )
    .unwrap();
    db.execute(
        "INSERT INTO topics VALUES (1, ?1, ?2, 'cdr',
            '- history: 3\n  depth: 0\n  reliability: 1\n  durability: 1')",
        rusqlite::params![topic, ty],
    )
    .unwrap();
    if let Some(def) = definition {
        db.execute_batch(
            "CREATE TABLE message_definitions(id INTEGER PRIMARY KEY, topic_type TEXT NOT NULL,
                encoding TEXT NOT NULL, encoded_message_definition TEXT NOT NULL,
                type_description_hash TEXT NOT NULL);",
        )
        .unwrap();
        db.execute(
            "INSERT INTO message_definitions VALUES (1, ?1, 'ros2msg', ?2, '')",
            rusqlite::params![ty, def],
        )
        .unwrap();
    }
    for (t, data) in messages {
        db.execute(
            "INSERT INTO messages (topic_id, timestamp, data) VALUES (1, ?1, ?2)",
            rusqlite::params![t, data],
        )
        .unwrap();
    }
}

fn table_batch() -> RecordBatch {
    RecordBatch::try_new(
        Arc::new(Schema::new(vec![
            Field::new("t", DataType::Float64, false),
            Field::new("temp", DataType::Float64, false),
        ])),
        vec![
            Arc::new(Float64Array::from(vec![
                1_700_000_000.0,
                1_700_000_000.5,
                1_700_000_001.0,
            ])),
            Arc::new(Float64Array::from(vec![20.0, 21.0, 25.5])),
        ],
    )
    .unwrap()
}

struct Fixture {
    _dir: tempfile::TempDir,
    bags: PathBuf,
    root: Root,
    store: Store,
}

/// A ROS 1 record: header fields, then data.
fn ros1_record(fields: &[(&str, &[u8])], data: &[u8]) -> Vec<u8> {
    let mut header = Vec::new();
    for (name, value) in fields {
        header.extend_from_slice(&((name.len() + 1 + value.len()) as u32).to_le_bytes());
        header.extend_from_slice(name.as_bytes());
        header.push(b'=');
        header.extend_from_slice(value);
    }
    let mut r = (header.len() as u32).to_le_bytes().to_vec();
    r.extend_from_slice(&header);
    r.extend_from_slice(&(data.len() as u32).to_le_bytes());
    r.extend_from_slice(data);
    r
}

/// A ROS 1 bag, never closed (no index), in one uncompressed chunk: `/reading`
/// (`demo/Reading`: a header, a float, a float array, bytes), and the same ERROR logged
/// on `/rosout` and `/rosout_agg`.
fn ros1_bag() -> Vec<u8> {
    const SEP: &str =
        "================================================================================";
    let header_def =
        format!("{SEP}\nMSG: std_msgs/Header\nuint32 seq\ntime stamp\nstring frame_id\n");
    let reading = format!("Header header\nfloat64 x\nfloat64[] v\nuint8[] blob\n{header_def}");
    let log = format!(
        "byte ERROR=8\nHeader header\nbyte level\nstring name\nstring msg\nstring file\nstring function\nuint32 line\nstring[] topics\n{header_def}"
    );
    let connection = |id: u32, topic: &str, ty: &str, def: &str| {
        let h = ros1_record(
            &[
                ("topic", topic.as_bytes()),
                ("type", ty.as_bytes()),
                ("md5sum", b"*"),
                ("message_definition", def.as_bytes()),
                ("callerid", b"/node"),
            ],
            &[],
        );
        ros1_record(
            &[
                ("op", &[7]),
                ("conn", &id.to_le_bytes()),
                ("topic", topic.as_bytes()),
            ],
            &h[4..h.len() - 4],
        )
    };
    let message = |conn: u32, secs: u32, payload: &[u8]| {
        let time = u64::from(secs).to_le_bytes();
        ros1_record(
            &[("op", &[2]), ("conn", &conn.to_le_bytes()), ("time", &time)],
            payload,
        )
    };
    let text = |s: &str| [&(s.len() as u32).to_le_bytes()[..], s.as_bytes()].concat();
    // seq, stamp (secs, nsecs), frame_id.
    let header = |secs: u32| {
        [
            &7u32.to_le_bytes()[..],
            &secs.to_le_bytes(),
            &5u32.to_le_bytes(),
            &text("base"),
        ]
        .concat()
    };
    let mut chunk = connection(0, "/reading", "demo/Reading", &reading);
    chunk.extend(connection(1, "/rosout", "rosgraph_msgs/Log", &log));
    chunk.extend(connection(2, "/rosout_agg", "rosgraph_msgs/Log", &log));
    for i in 0..3u32 {
        let payload = [
            header(100 + i),
            f64::from(i).mul_add(0.5, 1.0).to_le_bytes().to_vec(),
            [
                &2u32.to_le_bytes()[..],
                &f64::from(i).to_le_bytes(),
                &(-1.0f64).to_le_bytes(),
            ]
            .concat(),
            [&2u32.to_le_bytes()[..], &[9, 8]].concat(),
        ]
        .concat();
        chunk.extend(message(0, 1000 + i, &payload));
    }
    let log_msg = [
        header(101),
        vec![8],
        text("/node"),
        text("lost link"),
        text("n.py"),
        text("run"),
        42u32.to_le_bytes().to_vec(),
        0u32.to_le_bytes().to_vec(),
    ]
    .concat();
    chunk.extend(message(1, 1001, &log_msg));
    chunk.extend(message(2, 1001, &log_msg));
    let mut bag = b"#ROSBAG V2.0\n".to_vec();
    bag.extend(ros1_record(
        &[
            ("op", &[3]),
            ("index_pos", &[0; 8]),
            ("conn_count", &[0; 4]),
            ("chunk_count", &[0; 4]),
        ],
        &[],
    ));
    bag.extend(ros1_record(
        &[
            ("op", &[5]),
            ("compression", b"none"),
            ("size", &(chunk.len() as u32).to_le_bytes()),
        ],
        &chunk,
    ));
    bag
}

fn fixture() -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let bags = dir.path().join("bags");
    std::fs::create_dir_all(bags.join("jazzy")).unwrap();
    write_mcap(&bags.join("run1.mcap"), 0.0);
    write_mcap(&bags.join("run2.mcap"), 1000.0);
    // Humble: sensor_msgs/Temperature from the bundled definitions.
    let temps: Vec<(i64, Vec<u8>)> = (0..50)
        .map(|i| {
            (
                T0 + i * 20 * MS,
                cdr(T0 + i * 20 * MS, "probe", &[30.0 + i as f64, 0.5]),
            )
        })
        .collect();
    write_db3(
        &bags.join("humble.db3"),
        "/temperature",
        "sensor_msgs/msg/Temperature",
        None,
        &temps,
    );
    // A newer rosbag2 folder storing the definition of a custom type.
    std::fs::write(
        bags.join("jazzy/metadata.yaml"),
        "rosbag2_bagfile_information:\n",
    )
    .unwrap();
    write_db3(
        &bags.join("jazzy/jazzy_0.db3"),
        "/sample",
        "my_msgs/msg/Sample",
        Some(SAMPLE_DEF),
        &sample_messages(5000.0),
    );
    std::fs::write(
        bags.join("bench.csv"),
        "time_s;voltage\n0.0;12.5\n0.1;12.4\n0.2;11.9\n",
    )
    .unwrap();
    // A logger that never updated its clock.
    std::fs::write(bags.join("frozen.csv"), "time_s;v\n5;1\n5;2\n5;3\n").unwrap();
    std::fs::write(
        bags.join("log.jsonl"),
        "{\"timestamp_ms\": 1000, \"v\": 1.5}\n{\"timestamp_ms\": 2000, \"v\": 2.5}\n",
    )
    .unwrap();
    let batch = table_batch();
    let mut pq = datafusion::parquet::arrow::ArrowWriter::try_new(
        std::fs::File::create(bags.join("table.parquet")).unwrap(),
        batch.schema(),
        None,
    )
    .unwrap();
    pq.write(&batch).unwrap();
    pq.close().unwrap();
    let mut ipc = datafusion::arrow::ipc::writer::FileWriter::try_new(
        std::fs::File::create(bags.join("table.arrow")).unwrap(),
        &batch.schema(),
    )
    .unwrap();
    ipc.write(&batch).unwrap();
    ipc.finish().unwrap();
    let bag = ros1_bag();
    std::fs::write(bags.join("old.bag"), &bag).unwrap();
    // The same bag, never closed and cut inside its last message.
    std::fs::write(bags.join("crashed.bag.active"), &bag[..bag.len() - 3]).unwrap();
    // ROS 1 in MCAP: a `ros1msg` schema.
    let mut w = mcap::Writer::new(std::fs::File::create(bags.join("ros1.mcap")).unwrap()).unwrap();
    let schema = w
        .add_schema("std_msgs/String", "ros1msg", b"string data")
        .unwrap();
    let ch = w
        .add_channel(schema, "/chatter", "ros1", &BTreeMap::new())
        .unwrap();
    let header = |seq| mcap::records::MessageHeader {
        channel_id: ch,
        sequence: seq,
        log_time: T0 as u64,
        publish_time: T0 as u64,
    };
    w.write_to_known_channel(&header(1), b"\x05\0\0\0hello")
        .unwrap();
    w.finish().unwrap();
    std::fs::write(bags.join("corrupt.mcap"), "this is not an MCAP file").unwrap();

    let root = Root {
        name: "bags".into(),
        path: dunce_like(&bags),
        include: vec![],
        exclude: vec![],
        origin: Origin::Default,
    };
    // What the engineer said: the root, a folder, a recording.
    let context = dir.path().join("context.toml");
    std::fs::write(
        &context,
        "[\"bags:\"]\nhardware = \"rover-b\"\n\n[\"bags:jazzy/\"]\nhardware = \"rover-c\"\n\n[\"bags:run2.mcap\"]\nwind = \"gusty\"\n",
    )
    .unwrap();
    let store = Store {
        context_file: Some(context),
        ..Store::new(&dir.path().join("state"))
    };
    Fixture {
        bags,
        root,
        store,
        _dir: dir,
    }
}

fn dunce_like(p: &Path) -> PathBuf {
    std::fs::canonicalize(p).unwrap()
}

fn discover(f: &Fixture) -> Vec<Candidate> {
    let found = roots::candidates(&f.root, 10_000, Duration::from_secs(10)).candidates;
    f.store.write_candidates(&found).unwrap();
    found
}

async fn ingest_all(f: &Fixture) -> BTreeMap<String, Outcome> {
    let mut out = BTreeMap::new();
    for c in discover(f) {
        if c.kind.supported() {
            let o = store::ingest(&f.store, &f.root, &c).await.unwrap();
            out.insert(c.path.display().to_string(), o);
        }
    }
    out
}

/// The rows as objects keyed by column.
async fn q(f: &Fixture, sql_text: &str) -> Vec<Value> {
    let r = sql::query(&f.store, sql_text, None)
        .await
        .unwrap_or_else(|e| panic!("{sql_text}\n→ {e}"));
    r.rows
        .into_iter()
        .map(|row| Value::Object(r.columns.iter().cloned().zip(row).collect()))
        .collect()
}

async fn one(f: &Fixture, sql_text: &str) -> Value {
    let rows = q(f, sql_text).await;
    assert_eq!(rows.len(), 1, "{sql_text}: {rows:?}");
    rows[0].clone()
}

fn hashes(dir: &Path) -> BTreeMap<PathBuf, String> {
    let mut out = BTreeMap::new();
    for e in std::fs::read_dir(dir).unwrap().flatten() {
        let p = e.path();
        if p.is_dir() {
            out.extend(hashes(&p));
        } else {
            out.insert(p.clone(), wb_core::fsutil::file_sha256(&p).unwrap());
        }
    }
    out
}

#[tokio::test(flavor = "multi_thread")]
async fn every_format_is_extracted_and_queryable() {
    let f = fixture();
    let before = hashes(&f.bags);
    let outcomes = ingest_all(&f).await;
    assert_eq!(hashes(&f.bags), before, "recordings must never be modified");
    for (path, o) in &outcomes {
        if path == "corrupt.mcap" {
            assert!(matches!(o, Outcome::Failed(_)), "{path}: {o:?}");
        } else {
            assert!(matches!(o, Outcome::Extracted { .. }), "{path}: {o:?}");
        }
    }
    // A second pass finds everything up to date.
    let again = ingest_all(&f).await;
    assert!(again.values().all(|o| *o == Outcome::UpToDate), "{again:?}");

    let statuses = q(&f, "SELECT path, status FROM recordings ORDER BY path").await;
    let status = |p: &str| {
        statuses
            .iter()
            .find(|r| r["path"] == p)
            .map(|r| r["status"].clone())
            .unwrap_or(Value::Null)
    };
    assert_eq!(status("run1.mcap"), "done");
    assert_eq!(status("jazzy"), "done");
    assert_eq!(status("old.bag"), "done");
    assert_eq!(status("crashed.bag.active"), "done");

    // ROS 1: values, header.stamp as t_sensor, the log counted once, a cut bag's note.
    let rows = q(
        &f,
        "SELECT CAST(t AS BIGINT) AS t, CAST(t_sensor AS BIGINT) AS t_sensor, x, v, blob, \"header.frame_id\" AS frame, \"header.stamp.nsecs\" AS nsecs \
         FROM stream('/reading', 'bags:old.bag') ORDER BY t",
    )
    .await;
    assert_eq!(rows.len(), 3);
    assert_eq!(
        rows[1],
        json!({"t": 1_001_000_000_000i64, "t_sensor": 101_000_000_005i64, "x": 1.5, "v": [1.0, -1.0], "blob": [9, 8], "frame": "base", "nsecs": 5})
    );
    let notes = q(
        &f,
        "SELECT recording, notes FROM recordings WHERE kind = 'ros1_bag' ORDER BY 1",
    )
    .await;
    let note = |i: usize| notes[i]["notes"].to_string();
    assert!(note(0).contains("ends mid-record"), "{}", note(0));
    assert!(
        note(1).contains(r#"ERROR \"lost link\" at 1001 s"#) && !note(1).contains("/rosout_agg"),
        "{}",
        note(1)
    );
    assert!(note(1).contains("never closed"), "{}", note(1));
    assert_eq!(status("corrupt.mcap"), "failed");
    let r = one(&f, "SELECT data FROM stream('/chatter', 'bags:ros1.mcap')").await;
    assert_eq!(r, json!({"data": "hello"}));

    // What the engineer said: for each key, the most specific target wins.
    let rows = q(
        &f,
        "SELECT recording, context FROM recordings WHERE recording IN ('bags:jazzy', 'bags:run1.mcap', 'bags:run2.mcap') ORDER BY 1",
    )
    .await;
    assert_eq!(
        rows,
        vec![
            json!({"recording": "bags:jazzy", "context": {"hardware": "rover-c"}}),
            json!({"recording": "bags:run1.mcap", "context": {"hardware": "rover-b"}}),
            json!({"recording": "bags:run2.mcap", "context": {"hardware": "rover-b", "wind": "gusty"}}),
        ]
    );

    // Values come back exactly.
    let r = one(
        &f,
        "SELECT count(*) AS n, min(x) AS lo, max(x) AS hi FROM stream('/sample', 'bags:run1%')",
    )
    .await;
    assert_eq!(r, json!({"n": 81, "lo": 0.0, "hi": 99.0}));
    // The planted gap, with lead().
    let r = one(
        &f,
        "SELECT max(next_ns - t_ns) AS gap_ns FROM (
           SELECT CAST(t AS BIGINT) AS t_ns, lead(CAST(t AS BIGINT)) OVER (ORDER BY t) AS next_ns
           FROM stream('/sample', 'bags:run1%'))",
    )
    .await;
    assert_eq!(r["gap_ns"], 2_000_000_000i64);
    // Rate per window, with date_bin: 8 full one-second windows of 10 messages.
    let r = one(
        &f,
        "SELECT count(*) AS full_windows FROM (
           SELECT date_bin(INTERVAL '1 second', t) AS w, count(*) AS n
           FROM stream('/sample', 'bags:run1%') GROUP BY w) WHERE n = 10",
    )
    .await;
    assert_eq!(r["full_windows"], 8);
    // header.stamp becomes t_sensor (5 ms before the receive time).
    let r = one(
        &f,
        "SELECT count(*) AS n FROM stream('/sample', 'bags:run1%')
         WHERE CAST(t AS BIGINT) - CAST(t_sensor AS BIGINT) = 5000000",
    )
    .await;
    assert_eq!(r["n"], 81);
    // A join between streams on time buckets.
    let r = one(
        &f,
        "SELECT count(*) AS shared FROM
           (SELECT date_bin(INTERVAL '1 second', t) AS w FROM stream('/camera/image', 'bags:run1%') GROUP BY w) a
           JOIN (SELECT date_bin(INTERVAL '1 second', t) AS w FROM stream('/sample', 'bags:run1%') GROUP BY w) b
           ON a.w = b.w",
    )
    .await;
    assert_eq!(r["shared"], 9);
    // Two streams in one query, as subqueries or joined: each reads its own.
    let r = one(
        &f,
        "SELECT (SELECT count(*) FROM stream('/sample', 'bags:run1%')) AS a,
                (SELECT count(*) FROM stream('/camera/image', 'bags:run1%')) AS b",
    )
    .await;
    assert_eq!((&r["a"], &r["b"]), (&json!(81), &json!(20)), "{r}");
    let r = one(
        &f,
        "SELECT x.n AS a, y.n AS b
           FROM (SELECT count(*) AS n FROM stream('/sample', 'bags:run1%')) x
           CROSS JOIN (SELECT count(*) AS n FROM stream('/camera/image', 'bags:run1%')) y",
    )
    .await;
    assert_eq!((&r["a"], &r["b"]), (&json!(81), &json!(20)), "{r}");
    // A name twice in the result (`x.n`, `y.n`) keeps its qualifier, and its own value.
    let r = q(
        &f,
        "SELECT x.n, y.n FROM (SELECT 1 AS n) x CROSS JOIN (SELECT 2 AS n) y",
    )
    .await;
    assert_eq!(r, vec![json!({"x.n": 1, "y.n": 2})]);
    // The same metric across every recording of a hardware.
    let rows = q(
        &f,
        "SELECT s.recording, max(x) AS hi FROM stream('/sample') s
         JOIN recordings r ON s.recording = r.recording
         WHERE r.context['hardware'] = 'rover-b' GROUP BY s.recording ORDER BY s.recording",
    )
    .await;
    assert_eq!(
        rows,
        vec![
            json!({"recording": "bags:run1.mcap", "hi": 99.0}),
            json!({"recording": "bags:run2.mcap", "hi": 1099.0}),
        ]
    );
    // Images keep their timing and size only.
    let r = one(
        &f,
        "SELECT decoded, columns, notes FROM streams WHERE recording = 'bags:run1.mcap' AND stream = '/camera/image'",
    )
    .await;
    assert_eq!(
        (&r["decoded"], &r["columns"]),
        (&json!(false), &json!("t, message_bytes"))
    );
    let r = one(
        &f,
        "SELECT min(message_bytes) AS b, count(*) AS n FROM stream('/camera/image', 'bags:run1%')",
    )
    .await;
    assert_eq!(r, json!({"b": 1000, "n": 20}));
    // Each column comes with its type, even without rows.
    let r = sql::query(
        &f.store,
        "SELECT recording, t, message_bytes, message_bytes > 0 AS sent FROM stream('/camera/image') LIMIT 0",
        None,
    )
    .await
    .unwrap();
    assert_eq!(r.types, ["Utf8", "Timestamp(ns)", "UInt32", "Boolean"]);
    // Humble bag: decoded with the bundled sensor_msgs/Temperature.
    let r = one(
        &f,
        "SELECT count(*) AS n, max(temperature) AS hi, min(variance) AS var FROM stream('/temperature')",
    )
    .await;
    assert_eq!(r, json!({"n": 50, "hi": 79.0, "var": 0.5}));
    // Table-like files: the time column becomes t.
    let r = one(
        &f,
        "SELECT CAST(max(t) AS BIGINT) AS last_ns, max(voltage) AS v FROM stream('table', 'bags:bench.csv')",
    )
    .await;
    assert_eq!(r, json!({"last_ns": 200_000_000, "v": 12.5}));
    let r = one(
        &f,
        "SELECT CAST(min(t) AS BIGINT) AS ns FROM stream('table', 'bags:log.jsonl')",
    )
    .await;
    assert_eq!(r["ns"], 1_000_000_000i64);
    for file in ["table.parquet", "table.arrow"] {
        let r = one(
            &f,
            &format!("SELECT CAST(max(t) AS BIGINT) AS ns, max(temp) AS hi FROM stream('table', 'bags:{file}')"),
        )
        .await;
        assert_eq!(
            r,
            json!({"ns": 1_700_000_001_000_000_000i64, "hi": 25.5}),
            "{file}"
        );
    }

    // Warnings and errors of a log topic are counted in the recording's notes, and the
    // extraction checks find the 2 s silence of the 10 Hz stream, which two of the three
    // recordings of this rover have.
    let r = one(
        &f,
        "SELECT notes FROM recordings WHERE recording = 'bags:run1.mcap'",
    )
    .await;
    assert_eq!(
        r["notes"],
        "among 3 mcap recordings of hardware rover-b: nothing that most of them don't have; \
         also logged: ERROR \"lost link to /dev/ttyUSB0\" at 2023-11-14 22:13:22 (in 2); \
         also silent, as in most: /sample (in 2) silent for 2 s at 2023-11-14 22:13:23.005; \
         as in most: 1 silent stream(s) (see findings); \
         metrics pending"
    );
    // The same facts as rows, those most peers share included.
    let r = q(
        &f,
        "SELECT kind, stream, what, detail, CAST(t AS BIGINT) AS t_ns, seconds, n, in_peers, peers \
         FROM findings WHERE recording = 'bags:run1.mcap' AND kind <> 'busiest' ORDER BY kind",
    )
    .await;
    assert_eq!(
        r,
        vec![
            json!({"kind": "error", "stream": "/rosout", "what": "lost link to /dev/ttyUSB#",
                "detail": "ERROR lost link to /dev/ttyUSB0", "t_ns": T0 + 2000 * MS,
                "seconds": null, "n": 1, "in_peers": 2, "peers": 3}),
            json!({"kind": "silent", "stream": "/sample", "what": null,
                "detail": "1 of 1 other streams kept recording", "t_ns": T0 + 3005 * MS,
                "seconds": 2.0, "n": 1, "in_peers": 2, "peers": 3}),
        ]
    );
    let r = one(
        &f,
        "SELECT notes FROM streams WHERE recording = 'bags:run1.mcap' AND stream = '/sample'",
    )
    .await;
    assert_eq!(
        r["notes"],
        "silent 1 time(s) by t_sensor longer than 5× its usual interval (100 ms), longest 2 s at 2023-11-14 22:13:23.005"
    );
    let r = one(
        &f,
        "SELECT count(*) AS n, max(level) AS worst FROM stream('/rosout', 'bags:run1%')",
    )
    .await;
    assert_eq!(r, json!({"n": 2, "worst": 40}));

    // The publishers' QoS, in short.
    let rows = q(
        &f,
        "SELECT recording, stream, qos FROM streams WHERE qos IS NOT NULL AND recording IN ('bags:run1.mcap', 'bags:humble.db3') ORDER BY 1, 2",
    )
    .await;
    assert_eq!(
        rows,
        vec![
            json!({"recording": "bags:humble.db3", "stream": "/temperature", "qos": "reliable, transient_local"}),
            json!({"recording": "bags:run1.mcap", "stream": "/sample", "qos": "best_effort, volatile, depth 10"}),
        ]
    );

    // Facts the recording states about itself, and the library that wrote it.
    let rows = q(
        &f,
        "SELECT key, value FROM properties WHERE recording = 'bags:run1.mcap' ORDER BY key",
    )
    .await;
    assert_eq!(rows.len(), 2, "{rows:?}");
    assert_eq!(rows[0]["key"], "mcap.library");
    assert!(
        rows[0]["value"].as_str().unwrap().starts_with("mcap-rust/"),
        "{rows:?}"
    );
    assert_eq!(rows[1], json!({"key": "rig.serial", "value": "R-17"}));

    // A time that never changes is flagged.
    let r = one(
        &f,
        "SELECT notes FROM streams WHERE recording = 'bags:frozen.csv'",
    )
    .await;
    assert!(
        r["notes"]
            .as_str()
            .unwrap()
            .contains("t is the same on every row"),
        "{r}"
    );

    // Every stream is a Parquet file with page statistics on `t`.
    let rows = f.store.rows();
    let run1 = rows
        .iter()
        .find(|r| r.recording == "bags:run1.mcap")
        .unwrap();
    let meta = run1.meta.as_ref().unwrap();
    let sample = meta.streams.iter().find(|s| s.name == "/sample").unwrap();
    let file = std::fs::File::open(run1.dir.as_ref().unwrap().join(&sample.dataset)).unwrap();
    let reader = parquet::file::serialized_reader::SerializedFileReader::new(file).unwrap();
    use parquet::file::reader::FileReader;
    let md = reader.metadata();
    let t = md
        .file_metadata()
        .schema_descr()
        .columns()
        .iter()
        .position(|c| c.name() == "t")
        .unwrap();
    assert!(
        md.row_group(0).column(t).statistics().is_some(),
        "no statistics on t"
    );
}

/// A stream in many recordings is one flat union: nested one level per recording, the
/// optimizer took minutes over a thousand of them.
#[tokio::test(flavor = "multi_thread")]
async fn stream_over_many_recordings() {
    const N: usize = 300;
    let dir = tempfile::tempdir().unwrap();
    let bags = dir.path().join("bags");
    std::fs::create_dir_all(&bags).unwrap();
    for i in 0..N {
        // Integers in some recordings, decimals in others: compared as Float64.
        let v = if i % 2 == 0 { "1" } else { "1.5" };
        std::fs::write(
            bags.join(format!("log{i:03}.csv")),
            format!("time_s;v\n0;{v}\n1;{v}\n"),
        )
        .unwrap();
    }
    let f = Fixture {
        root: Root {
            name: "bags".into(),
            path: dunce_like(&bags),
            include: vec![],
            exclude: vec![],
            origin: Origin::Default,
        },
        store: Store::new(&dir.path().join("state")),
        bags,
        _dir: dir,
    };
    ingest_all(&f).await;
    let plan = sql::dataframe(&f.store, "SELECT * FROM stream('table')")
        .await
        .unwrap()
        .into_unoptimized_plan();
    let mut widest = 0;
    plan.apply(|p| {
        if let LogicalPlan::Union(u) = p {
            widest = widest.max(u.inputs.len());
        }
        Ok(TreeNodeRecursion::Continue)
    })
    .unwrap();
    assert_eq!(widest, N, "{}", plan.display_indent());
    let r = one(
        &f,
        "SELECT count(*) AS n, sum(v) AS total, count(DISTINCT recording) AS recs FROM stream('table')",
    )
    .await;
    assert_eq!(r, json!({"n": 2 * N, "total": 2.5 * N as f64, "recs": N}));
    let r = one(
        &f,
        "SELECT count(*) AS n FROM stream('table') WHERE recording IN ('bags:log007.csv', 'bags:log100.csv')",
    )
    .await;
    assert_eq!(r, json!({"n": 4}));
}

#[tokio::test(flavor = "multi_thread")]
async fn sql_is_locked_down_and_capped() {
    let f = fixture();
    ingest_all(&f).await;
    let outside = f.bags.join("bench.csv").display().to_string();
    for bad in [
        "CREATE TABLE x (a INT)".to_string(),
        "INSERT INTO recordings (recording) VALUES ('x')".into(),
        "DROP TABLE recordings".into(),
        "SET datafusion.execution.batch_size = 1".into(),
        format!("CREATE EXTERNAL TABLE e STORED AS CSV LOCATION '{outside}'"),
        format!("COPY (SELECT 1) TO '{}'", f.bags.join("copy.csv").display()),
        format!("SELECT * FROM '{outside}'"),
        format!("SELECT * FROM read_csv('{outside}')"),
        "SELECT 1; SELECT 2".into(),
        "SELECT * FROM stream('/nope')".into(),
    ] {
        let e = sql::query(&f.store, &bad, None).await.expect_err(&bad);
        assert_eq!(e.kind(), ErrorKind::QueryFailed, "{bad}: {e}");
    }
    assert!(!f.bags.join("copy.csv").exists());
    // Results are capped by size, and by `limit` when the agent sets one.
    let big = "SELECT value, repeat('x', 100) AS s FROM generate_series(1, 100000)";
    let r = sql::query(&f.store, big, None).await.unwrap();
    assert!(r.truncated && r.row_count > 100, "{}", r.row_count);
    assert!(serde_json::to_vec(&r.rows).unwrap().len() <= sql::MAX_BYTES);
    assert!(r.hint.unwrap().contains("KB"));
    let r = sql::query(&f.store, big, Some(3)).await.unwrap();
    assert_eq!((r.row_count, r.truncated), (3, true));
    assert!(r.hint.unwrap().contains("limit 3"));
    let r = sql::query(&f.store, "SELECT 1 AS a", Some(1))
        .await
        .unwrap();
    assert_eq!(
        (r.rows, r.truncated, r.hint),
        (vec![vec![json!(1)]], false, None)
    );
    // The hint gives the next page's condition when the result has `t`.
    let r = sql::query(
        &f.store,
        "SELECT t FROM stream('/sample', 'bags:run1%') ORDER BY t",
        Some(2),
    )
    .await
    .unwrap();
    assert!(
        r.hint.as_deref().unwrap().contains(&format!(
            "t > TIMESTAMP '{}'",
            r.rows[1][0].as_str().unwrap()
        )),
        "{:?}",
        r.hint
    );
    // Rows sharing one `t`: paging with `t >` would skip the rest of them.
    let r = sql::query(
        &f.store,
        "SELECT t, v FROM stream('table', 'bags:frozen.csv') ORDER BY t",
        Some(2),
    )
    .await
    .unwrap();
    let hint = r.hint.unwrap();
    assert!(
        hint.contains("share the same t") && !hint.contains("t > TIMESTAMP"),
        "{hint}"
    );
    // A broken context file is reported with its own code and fix.
    let context = f.store.context_file.clone().unwrap();
    let good = std::fs::read(&context).unwrap();
    std::fs::write(&context, "[oops\n").unwrap();
    let e = sql::query(&f.store, "SELECT 1", None).await.unwrap_err();
    assert_eq!(e.kind(), ErrorKind::ContextInvalid, "{e}");
    std::fs::write(&context, good).unwrap();
    assert_eq!(
        q(
            &f,
            "SELECT table_name FROM information_schema.tables WHERE table_schema = 'public' ORDER BY 1",
        )
        .await,
        vec![
            json!({"table_name": "events"}),
            json!({"table_name": "findings"}),
            json!({"table_name": "metrics"}),
            json!({"table_name": "properties"}),
            json!({"table_name": "recordings"}),
            json!({"table_name": "streams"})
        ]
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn changed_and_deleted_recordings() {
    let f = fixture();
    ingest_all(&f).await;
    // A changed file gets a new fingerprint: pending, then extracted again.
    write_mcap(&f.bags.join("run2.mcap"), 2000.0);
    let entries = discover(&f);
    let run2: Candidate = entries
        .iter()
        .find(|c| c.path == Path::new("run2.mcap"))
        .unwrap()
        .clone();
    let pending: Vec<_> = f
        .store
        .pending(Duration::ZERO)
        .into_iter()
        .map(|c| c.path)
        .collect();
    assert_eq!(pending, vec![PathBuf::from("run2.mcap")]);
    assert!(matches!(
        store::ingest(&f.store, &f.root, &run2).await.unwrap(),
        Outcome::Extracted { .. }
    ));
    let r = one(
        &f,
        "SELECT max(x) AS hi FROM stream('/sample', 'bags:run2%')",
    )
    .await;
    assert_eq!(r["hi"], 2099.0);
    // A deleted file shows `missing`, and its data stays queryable.
    std::fs::remove_file(f.bags.join("run1.mcap")).unwrap();
    discover(&f);
    let r = one(
        &f,
        "SELECT status FROM recordings WHERE recording = 'bags:run1.mcap'",
    )
    .await;
    assert_eq!(r["status"], "missing");
    let r = one(
        &f,
        "SELECT count(*) AS n FROM stream('/sample', 'bags:run1%')",
    )
    .await;
    assert_eq!(r["n"], 81);
    let counts = f.store.counts();
    assert_eq!(counts.get(&Status::Missing), Some(&1));
}

#[tokio::test(flavor = "multi_thread")]
async fn documented_recipes_run() {
    let f = fixture();
    ingest_all(&f).await;
    let file = f.store.context_file.clone().unwrap();
    let step = wb_core::context::EventChange {
        name: "step".into(),
        start: Some(wb_core::context::At::Seconds(1.0)),
        end: None,
        notes: None,
        remove: false,
    };
    wb_core::context::update(&file, "bags:run1.mcap", &BTreeMap::new(), &[step]).unwrap();
    for line in wb_data::tables::RECIPES.lines() {
        let Some((_, sql_text)) = line.split_once(": ") else {
            continue;
        };
        if !sql_text.starts_with("SELECT") && !sql_text.starts_with("WITH") {
            continue;
        }
        // Map the recipes' example names onto the fixture.
        let sql_text = sql_text
            .replace("'/scan'", "'/sample'")
            .replace("'/imu'", "'/sample'")
            .replace("\"linear_acceleration.z\"", "\"header.stamp.sec\"")
            .replace("'bags:run3'", "'bags:run1.mcap'")
            .replace("'%imu%'", "'%sample%'")
            .replace("e.kind = 'mode'", "e.kind = 'marked'");
        let r = sql::query(&f.store, &sql_text, None)
            .await
            .unwrap_or_else(|e| panic!("recipe failed: {sql_text}\n→ {e}"));
        assert!(r.row_count > 0, "{sql_text}");
        // Messages 31–49 are missing: the longest gap is 2 s, as a number.
        if line.starts_with("- Gaps") {
            assert_eq!(r.rows[0][1], json!(2.0), "{sql_text}");
        }
    }
}

/// A range marked with `note` shows at once in `events` and in `recordings.notes`, with its
/// phase: its own end, else the next range of its name, else the recording's end.
#[tokio::test(flavor = "multi_thread")]
async fn marked_ranges_are_events() {
    use wb_core::context::{At, EventChange};
    let f = fixture();
    ingest_all(&f).await;
    let rec = "bags:run1.mcap";
    let range = |name: &str, start: f64, end: Option<f64>| EventChange {
        name: name.into(),
        start: Some(At::Seconds(start)),
        end: end.map(At::Seconds),
        notes: (name == "gust").then(|| "gusts".into()),
        remove: false,
    };
    let file = f.store.context_file.clone().unwrap();
    wb_core::context::update(
        &file,
        rec,
        &BTreeMap::new(),
        &[range("gust", 1.0, Some(2.5)), range("step", 3.0, None)],
    )
    .unwrap();
    let rows = q(
        &f,
        "SELECT e.kind, event, CAST(e.start AS BIGINT) - CAST(r.start AS BIGINT) AS from_ns, \
         CAST(e.\"end\" AS BIGINT) - CAST(e.start AS BIGINT) AS ns, e.\"end\" = r.\"end\" AS to_end, \
         source, e.notes AS notes FROM events e JOIN recordings r USING (recording) ORDER BY e.start",
    )
    .await;
    assert_eq!(
        rows,
        vec![
            json!({"kind": "marked", "event": "gust", "from_ns": 1_000_000_000i64, "ns": 1_500_000_000i64, "to_end": false, "source": "note", "notes": "gusts"}),
            json!({"kind": "marked", "event": "step", "from_ns": 3_000_000_000i64, "ns": rows[1]["ns"], "to_end": true, "source": "note", "notes": null}),
        ]
    );
    let notes = one(
        &f,
        &format!("SELECT notes FROM recordings WHERE recording = '{rec}'"),
    )
    .await;
    assert!(
        notes["notes"]
            .as_str()
            .unwrap()
            .ends_with("events (table events): 2 marked (gust, step); metrics pending"),
        "{notes}"
    );
}

/// Metrics are pending, then computed for the whole log and each phase; a changed range
/// makes them pending again.
#[tokio::test(flavor = "multi_thread")]
async fn metrics_per_log_and_phase() {
    use wb_core::context::{At, EventChange};
    use wb_data::metrics::{self, Outcome};
    let f = fixture();
    ingest_all(&f).await;
    let rec = "bags:humble.db3";
    let notes = format!("SELECT notes FROM recordings WHERE recording = '{rec}'");
    assert!(
        one(&f, &notes).await["notes"]
            .as_str()
            .unwrap()
            .ends_with("metrics pending")
    );
    let file = f.store.context_file.clone().unwrap();
    let half = |start: f64| EventChange {
        name: "half".into(),
        start: Some(At::Seconds(start)),
        end: None,
        notes: None,
        remove: false,
    };
    wb_core::context::update(&file, rec, &BTreeMap::new(), &[half(0.5)]).unwrap();
    let Outcome::Computed(summary) = metrics::run(&f.store, rec).unwrap() else {
        panic!("not computed");
    };
    assert_eq!(metrics::run(&f.store, rec).unwrap(), Outcome::UpToDate);
    assert!(
        one(&f, &notes).await["notes"]
            .as_str()
            .unwrap()
            .ends_with(&summary.note()),
    );
    let rows = q(
        &f,
        "SELECT kind, event, n, mean, p50, evenly_sampled, catch22_skipped FROM metrics \
         WHERE stream = '/temperature' AND field = 'temperature' ORDER BY kind NULLS FIRST",
    )
    .await;
    assert_eq!(
        rows,
        vec![
            json!({"kind": null, "event": null, "n": 50, "mean": 54.5, "p50": 54.5, "evenly_sampled": true, "catch22_skipped": "fewer than 100 values"}),
            json!({"kind": "marked", "event": "half", "n": 25, "mean": 67.0, "p50": 67.0, "evenly_sampled": true, "catch22_skipped": "fewer than 100 values"}),
        ]
    );
    wb_core::context::update(&file, rec, &BTreeMap::new(), &[half(0.6)]).unwrap();
    assert!(
        one(&f, &notes).await["notes"]
            .as_str()
            .unwrap()
            .ends_with("metrics pending")
    );
    assert_eq!(
        one(&f, "SELECT count(*) AS n FROM metrics").await["n"],
        0,
        "only current metrics are queried"
    );
}

/// Large messages are written in several batches, which keep the columns of the first one.
#[tokio::test]
async fn large_messages_in_several_batches() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("lidar.mcap");
    let mut w = mcap::Writer::new(std::fs::File::create(&path).unwrap()).unwrap();
    let schema = w
        .add_schema(
            "my_msgs/msg/Scan",
            "ros2msg",
            b"float32[] ranges\nuint8[] mask",
        )
        .unwrap();
    let ch = w
        .add_channel(schema, "/scan", "cdr", &BTreeMap::new())
        .unwrap();
    // 40 scans of 1 MiB: the first 32 fill a batch, the others have an empty mask.
    const POINTS: usize = 1 << 18;
    for i in 0..40u32 {
        let mask = if i < 32 { 200 } else { 0 };
        let mut data = vec![0x00, 0x01, 0x00, 0x00];
        data.extend((POINTS as u32).to_le_bytes());
        data.extend((i as f32).to_le_bytes().repeat(POINTS));
        data.extend((mask as u32).to_le_bytes());
        data.extend(vec![1u8; mask]);
        let time = T0 as u64 + u64::from(i) * 100 * MS as u64;
        w.write_to_known_channel(
            &mcap::records::MessageHeader {
                channel_id: ch,
                sequence: i,
                log_time: time,
                publish_time: time,
            },
            &data,
        )
        .unwrap();
    }
    w.finish().unwrap();

    let out = dir.path().join("out");
    let x = wb_data::extract::extract(&path, RecordingKind::Mcap, None, &out)
        .await
        .unwrap();
    let scan = &x.streams[0];
    assert_eq!(scan.rows, 40);
    assert_eq!(scan.columns, ["t", "message_bytes", "ranges", "raw"]);
    assert_eq!(
        scan.notes,
        [
            "large byte arrays left out: mask",
            "40 message(s) over 64 KiB without their raw bytes (message_bytes keeps their size)"
        ]
    );
    let file = std::fs::File::open(out.join(&scan.dataset)).unwrap();
    let batches: Vec<RecordBatch> = ParquetRecordBatchReaderBuilder::try_new(file)
        .unwrap()
        .with_batch_size(40)
        .build()
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    let ranges = batches[0].column_by_name("ranges").unwrap();
    let ranges = ranges.as_list::<i32>();
    for i in 0..40 {
        let scan = ranges.value(i);
        assert_eq!(scan.len(), POINTS);
        let scan = scan.as_primitive::<Float32Type>();
        assert!(scan.values().iter().all(|v| *v == i as f32));
    }
}
