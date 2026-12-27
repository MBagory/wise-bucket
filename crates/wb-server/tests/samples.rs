//! Public sample recordings, one test per format (see `wb_core::samples`).
//!
//! The samples are downloaded from their upstream repositories (pinned commits,
//! SHA-256 verified) into `target/tmp/samples`, never into the repository. The
//! tests need the network, so they are ignored by default:
//!
//! ```text
//! cargo test -p wisebucket --test samples -- --ignored            # every format
//! cargo test -p wisebucket --test samples ulog -- --ignored --exact
//! ```
//!
//! Readable formats are also extracted into the store and checked with SQL.

mod common;

use std::path::{Path, PathBuf};

use common::TestEnv;
use wb_core::samples;

fn cache_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("samples")
}

/// Leading bytes (per file suffix) proving a file is real data, not an LFS pointer or an HTML page.
const SIGNATURES: &[(&str, &[u8])] = &[
    ("metadata.yaml", b"rosbag2_bagfile_information:"),
    (".mcap", b"\x89MCAP0\r\n"),
    (".bag", b"#ROSBAG V2.0\n"),
    (".db3", b"SQLite format 3\0"),
    (".ulg", b"ULog\x01\x12\x35"),
    (".BIN", b"\xa3\x95"),
    (".asc", b"date "),
    (".blf", b"LOGG"),
    (".nmea", b"# Name: "),
    (".raw", b"# \n# Capture"),
    (".log", b"# candump sample"),
    (".mf4", b"MDF     4."),
    (".parquet", b"PAR1"),
];

fn assert_signature(path: &Path) {
    let bytes = std::fs::read(path).unwrap();
    let name = path.to_string_lossy();
    if name.ends_with(".tlog") {
        // Each record: 8-byte timestamp, then a MAVLink 2 (0xFD) or 1 (0xFE) frame.
        assert!(matches!(bytes.get(8), Some(0xFD | 0xFE)), "{name}");
        return;
    }
    let (suffix, magic) = SIGNATURES
        .iter()
        .find(|(s, _)| name.ends_with(s))
        .unwrap_or_else(|| panic!("no signature for {name}"));
    assert!(bytes.starts_with(magic), "{name}: bad header");
    // MCAP and Parquet repeat their magic at the end of a complete file.
    if matches!(*suffix, ".mcap" | ".parquet") {
        assert!(bytes.ends_with(magic), "{name}: bad footer");
    }
}

/// Fetches a format's samples (checking every file's signature) and returns their folder.
fn fetched(key: &str) -> std::path::PathBuf {
    let format = samples::find(key).unwrap();
    let cache = cache_dir();
    samples::fetch(format, &cache, &|msg| eprintln!("{msg}")).unwrap();
    let dir = cache.join(key);
    for f in format.files {
        assert_signature(&dir.join(f.path));
    }
    dir
}

/// Declares a format's samples as a root and checks how `roots check` counts them.
fn check(key: &str, kind: &str, count: u64) -> (TestEnv, std::path::PathBuf) {
    let dir = fetched(key);
    let env = TestEnv::new();
    env.setup();
    env.ok(&["roots", "add", "s", &dir.to_string_lossy()]);
    let check = env.json(&["roots", "check"]);
    assert_eq!(
        check["roots"][0]["candidates"][kind].as_u64(),
        Some(count),
        "{check:#}"
    );
    (env, dir)
}

/// Opens a session and waits until `done` recordings are extracted, none failed.
async fn extracted(env: &TestEnv, done: u64) -> common::Session {
    let s = env.session("samples").await;
    let n = |i: &serde_json::Value, st: &str| i["store"]["recordings"][st].as_u64().unwrap_or(0);
    s.wait_until("extraction", |i| n(i, "done") + n(i, "failed") == done)
        .await;
    let failed = s
        .sql("SELECT recording, error FROM recordings WHERE status = 'failed'")
        .await;
    assert_eq!(failed["row_count"], 0, "{failed:#}");
    s
}

/// Lines of a file that hold something: each is a decoded row's `raw` or a row of `raw`.
fn non_empty_lines(path: &Path) -> u64 {
    String::from_utf8_lossy(&std::fs::read(path).unwrap())
        .lines()
        .filter(|l| !l.trim().is_empty())
        .count() as u64
}

async fn number(s: &common::Session, query: &str) -> u64 {
    let r = s.sql(query).await;
    r["rows"][0]["n"]
        .as_u64()
        .unwrap_or_else(|| panic!("{query}: {r:#}"))
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "network: fetches public samples"]
async fn ros2_mcap() {
    let (env, _) = check("ros2-mcap", "rosbag2", 1);
    let s = extracted(&env, 1).await;
    assert!(number(&s, "SELECT count(*) AS n FROM stream('/topic')").await > 0);
    let r = s
        .sql("SELECT decoded FROM streams WHERE stream = '/rosout'")
        .await;
    assert_eq!(r["rows"][0]["decoded"], true, "{r:#}");
    // The MCAP header's writer, and what metadata.yaml says of the bag.
    let r = s
        .sql("SELECT key, value FROM properties ORDER BY key")
        .await;
    assert_eq!(
        r["rows"],
        serde_json::json!([
            {"key": "mcap.library", "value": "mcap go #(devel)"},
            {"key": "mcap.profile", "value": "ros2"},
            {"key": "rosbag2.storage_identifier", "value": "mcap"},
            {"key": "rosbag2.version", "value": "4"},
        ]),
        "{r:#}"
    );
    s.close().await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "network: fetches public samples"]
async fn ros2_db3() {
    let (env, _) = check("ros2-db3", "rosbag2", 1);
    let s = extracted(&env, 1).await;
    assert!(
        number(
            &s,
            "SELECT count(*) AS n FROM stream('/topic') WHERE data IS NOT NULL"
        )
        .await
            > 0
    );
    // The bag defines rcl_interfaces/msg/Log as `uint8 level` alone, so the decoded level is
    // wrong; the raw payload keeps the real one: 0x14 (INFO) at byte 12, after the CDR
    // header and the stamp.
    let r = s
        .sql("SELECT length(encode(raw, 'hex')) / 2 AS n, substr(encode(raw, 'hex'), 25, 2) AS level FROM stream('/rosout') ORDER BY t LIMIT 1")
        .await;
    assert_eq!(
        (&r["rows"][0]["n"], &r["rows"][0]["level"]),
        (&176.into(), &"14".into()),
        "{r:#}"
    );
    // metadata.yaml, and the distribution in the SQLite file's `schema` table.
    let r = s
        .sql("SELECT key, value FROM properties ORDER BY key")
        .await;
    assert_eq!(
        r["rows"],
        serde_json::json!([
            {"key": "rosbag2.ros_distro", "value": "rolling"},
            {"key": "rosbag2.storage_identifier", "value": "sqlite3"},
            {"key": "rosbag2.version", "value": "4"},
        ]),
        "{r:#}"
    );
    s.close().await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "network: fetches public samples"]
async fn mcap() {
    let (env, _) = check("mcap", "mcap", 1);
    let s = extracted(&env, 1).await;
    assert!(number(&s, "SELECT count(*) AS n FROM streams").await > 0);
    // The encoding `a` is not decoded; the payloads stay in `raw`.
    let r = s
        .sql("SELECT encode(raw, 'hex') AS h FROM stream('example') ORDER BY t LIMIT 1")
        .await;
    assert_eq!(r["rows"][0]["h"], "010203", "{r:#}");
    // The channel's metadata, `foo=bar` (the header's profile and library are empty).
    let r = s.sql("SELECT key, value FROM properties").await;
    assert_eq!(
        r["rows"],
        serde_json::json!([{"key": "example.foo", "value": "bar"}]),
        "{r:#}"
    );
    s.close().await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "network: fetches public samples"]
async fn ros1_bag() {
    let (env, _) = check("ros1-bag", "ros1_bag", 4);
    let s = extracted(&env, 5).await;
    // The same messages in the three compressions.
    let r = s
        .sql(
            "SELECT recording, count(*) AS n FROM recordings r JOIN streams s USING (recording) \
             WHERE r.path LIKE 'noetic-multitopic-%' AND s.decoded GROUP BY recording ORDER BY 1",
        )
        .await;
    assert_eq!(r["row_count"], 3, "{r:#}");
    // demo.mcap's ROS 1 channels are decoded.
    let r = s
        .sql("SELECT count(*) AS n FROM stream('/chatter', '%demo.mcap') WHERE data IS NOT NULL")
        .await;
    assert!(r["rows"][0]["n"].as_u64() > Some(0), "{r:#}");
    s.close().await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "network: fetches public samples"]
async fn ulog() {
    let (env, _) = check("ulog", "ulog", 6);
    let s = extracted(&env, 6).await;
    assert!(
        number(
            &s,
            "SELECT count(*) AS n FROM streams WHERE decoded AND rows > 0"
        )
        .await
            > 10
    );
    // Expected values from pyulog (ulog_info, ulog_params, ulog_messages).
    let rows = |q: &'static str| {
        let s = &s;
        async move { s.sql(q).await["rows"].clone() }
    };
    assert_eq!(
        rows("SELECT name, value FROM stream('parameters', 's:sample.ulg') WHERE initial AND name IN ('SYS_MC_EST_GROUP', 'COM_ARM_IMU_GYR') ORDER BY name").await,
        serde_json::json!([
            {"name": "COM_ARM_IMU_GYR", "value": 0.09},
            {"name": "SYS_MC_EST_GROUP", "value": 1.0}
        ])
    );
    assert_eq!(
        number(
            &s,
            "SELECT count(*) AS n FROM stream('parameters', 's:sample.ulg') WHERE NOT initial"
        )
        .await,
        6
    );
    assert_eq!(
        number(&s, "SELECT count(*) AS n FROM stream('logged_messages', 's:sample.ulg') WHERE level = 'ERROR' AND message LIKE '%no barometer found%'").await,
        4
    );
    assert_eq!(
        rows("SELECT value FROM properties WHERE recording = 's:sample.ulg' AND key = 'ver_hw'")
            .await,
        serde_json::json!([{"value": "AUAV_X21"}])
    );
    assert_eq!(
        rows("SELECT CAST(start AS BIGINT) AS s, CAST(\"end\" AS BIGINT) AS e, regexp_replace(notes, '; metrics .*$', '') AS notes FROM recordings WHERE recording = 's:sample.ulg'").await,
        serde_json::json!([{
            "s": 112_500_176_000_i64,
            "e": 181_493_506_000_i64,
            "notes": "among 3 ulog recordings of root s with mostly the same streams: ERROR \"[sensors] no barometer found on /dev/baro0 (2)\" ×4, first at 158.216 s (in 1); stream missing: ekf2_timestamps (in 1), system_power (in 1), task_stack_info (in 1) and 3 more; as in most: 2 constant stream(s) (see findings); 4 logger dropouts, 119 ms in total (stream dropouts); events (table events): 1 armed (disarmed), 1 mode (MANUAL)"
        }])
    );
    assert_eq!(
        rows("SELECT stream, type, notes FROM streams WHERE recording = 's:sample.ulg' AND (type <> 'ulog' OR stream = 'ekf2_innovations') ORDER BY stream").await,
        serde_json::json!([
            {"stream": "dropouts", "type": "ulog dropouts", "notes": null},
            {"stream": "ekf2_innovations", "type": "ulog", "notes": "timestamp 0 (not set) on every row"},
            {"stream": "formats", "type": "ulog formats", "notes": null},
            {"stream": "logged_messages", "type": "ulog logged messages", "notes": null},
            {"stream": "parameters", "type": "ulog parameters", "notes": null}
        ])
    );
    // pyulog's message_formats: 103 defined, 15 with data; the barometer never logged.
    assert_eq!(
        rows("SELECT count(*) AS n, count(*) FILTER (WHERE NOT logged) AS unlogged, bool_or(name = 'sensor_baro' AND NOT logged) AS baro FROM stream('formats', 's:sample.ulg')").await,
        serde_json::json!([{"n": 103, "unlogged": 88, "baro": true}])
    );
    assert_eq!(
        s.sql("SELECT * FROM stream('parameters', 's:sample.ulg') LIMIT 0")
            .await["types"],
        serde_json::json!(["Utf8", "Timestamp(ns)", "Utf8View", "Float64", "Boolean"])
    );
    assert_eq!(
        number(&s, "SELECT count(DISTINCT name) AS n FROM stream('parameters', 's:sample_logging_tagged_and_default_params.ulg') WHERE system_default IS NOT NULL OR airframe_default IS NOT NULL").await,
        44
    );
    assert_eq!(
        number(&s, "SELECT count(*) AS n FROM stream('logged_messages', 's:sample_logging_tagged_and_default_params.ulg') WHERE tag IS NOT NULL").await,
        3
    );
    assert!(number(&s, "SELECT count(*) AS n FROM stream('texts', 's:sample_log_small.ulg') WHERE name = 'boot_console_output'").await > 10);
    assert!(number(&s, "SELECT count(*) AS n FROM stream('texts', 's:sample_appended_multiple.ulg') WHERE name = 'hardfault_plain'").await > 100);
    let notes =
        rows("SELECT notes FROM recordings WHERE recording = 's:sample_appended_multiple.ulg'")
            .await;
    assert!(
        notes[0]["notes"]
            .as_str()
            .unwrap()
            .contains("crash dump from an earlier crash (stream texts, name hardfault_plain)"),
        "{notes:#}"
    );
    // Older logs number the lines of a text as info keys: they go to `texts`.
    assert_eq!(
        number(&s, "SELECT count(*) AS n FROM properties WHERE recording = 's:sample_appended.ulg' AND key LIKE 'perf_%'").await,
        0
    );
    assert_eq!(
        number(&s, "SELECT count(*) AS n FROM stream('texts', 's:sample_appended.ulg') WHERE name = 'perf_counter_preflight'").await,
        34
    );
    s.close().await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "network: fetches public samples"]
async fn parquet() {
    let (env, _) = check("parquet", "parquet", 1);
    let s = extracted(&env, 1).await;
    assert_eq!(
        number(
            &s,
            "SELECT count(*) AS n FROM stream('table') WHERE t IS NOT NULL"
        )
        .await,
        8
    );
    // pyarrow: `ParquetFile(f).metadata.created_by`.
    let r = s
        .sql("SELECT value FROM properties WHERE key = 'parquet.created_by'")
        .await;
    assert_eq!(
        r["rows"][0]["value"],
        "impala version 1.3.0-INTERNAL (build 8a48ddb1eff84592b3fc06bc6f51ec120e1fffc9)",
        "{r:#}"
    );
    s.close().await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "network: fetches public samples"]
async fn tlog() {
    let (env, dir) = check("tlog", "tlog", 1);
    let s = extracted(&env, 1).await;
    let r = s
        .sql(
            "SELECT CAST(t AS BIGINT) AS t, voltages[1] AS v, battery_remaining, \
             battery_function, system_id FROM stream('BATTERY_STATUS')",
        )
        .await;
    assert_eq!(r["row_count"], 1, "{r:#}");
    let row = &r["rows"][0];
    assert_eq!(row["t"], 47_333_000_000_i64, "{r:#}");
    assert_eq!(row["v"], 12587, "{r:#}");
    assert_eq!(row["battery_remaining"], 100, "{r:#}");
    assert_eq!(
        row["battery_function"], "MAV_BATTERY_FUNCTION_UNKNOWN",
        "{r:#}"
    );
    assert_eq!(row["system_id"], 1, "{r:#}");
    // The 14 bytes after the only record (8 + 48) are reported, not an error.
    let r = s.sql("SELECT notes FROM recordings").await;
    assert!(
        r["rows"][0]["notes"].as_str().unwrap().contains(
            "14 byte(s) skipped: not MAVLink frames, the first at byte 56, kept in stream raw"
        ),
        "{r:#}"
    );
    // The record in `raw` and those 14 bytes in the stream `raw`: every byte of the file.
    let record = number(
        &s,
        "SELECT length(encode(raw, 'hex')) / 2 AS n FROM stream('BATTERY_STATUS')",
    )
    .await;
    let r = s
        .sql("SELECT kind, position, length(encode(bytes, 'hex')) / 2 AS n FROM stream('raw')")
        .await;
    let junk = &r["rows"][0];
    assert_eq!(
        (&junk["kind"], &junk["position"], &junk["n"]),
        (&"junk".into(), &56.into(), &14.into()),
        "{r:#}"
    );
    let size = std::fs::metadata(dir.join("capture.mav2.battery_status.tlog"))
        .unwrap()
        .len();
    assert_eq!(record + 14, size);
    s.close().await;
}

/// Expected values from python-can 4.6.1 (`ASCReader`, `BLFReader`), with channels as the
/// log numbers them (python-can counts from 0).
#[tokio::test(flavor = "multi_thread")]
#[ignore = "network: fetches public samples"]
async fn can() {
    let (env, dir) = check("can", "can_asc", 1);
    let c = &env.json(&["roots", "check"])["roots"][0]["candidates"];
    assert_eq!(c["can_blf"].as_u64(), Some(1), "{c:#}");
    let s = extracted(&env, 2).await;
    let asc = "stream('frames', 's:logfile.asc')";

    // python-can reads 20 frames: blf_asc 0.2 skips the remote frame written without a
    // length (`2.510001 2 100 Tx r`).
    assert_eq!(
        number(&s, &format!("SELECT count(*) AS n FROM {asc}")).await,
        19
    );
    assert_eq!(
        number(&s, &format!("SELECT count(*) AS n FROM {asc} WHERE error")).await,
        4
    );
    let r = s
        .sql(&format!(
            "SELECT CAST(t AS BIGINT) AS t, channel, id, extended, fd, remote, rx, dlc, data \
             FROM {asc} WHERE id = 418119424 ORDER BY t LIMIT 1"
        ))
        .await;
    let row = &r["rows"][0];
    // The log's date, 2017-09-30T15:06:13.191 read as UTC, plus 3.098426 s.
    assert_eq!(row["t"], 1_506_783_976_289_426_000_i64, "{r:#}");
    assert_eq!(row["channel"], 1, "{r:#}");
    assert_eq!(row["extended"], true, "{r:#}");
    assert_eq!(row["dlc"], 8, "{r:#}");
    assert_eq!(
        row["data"],
        serde_json::json!([0x01, 0xA0, 0x0F, 0xA6, 0x60, 0x3B, 0xD1, 0x40]),
        "{r:#}"
    );
    // The 64-byte CAN FD frame.
    let r = s
        .sql(&format!(
            "SELECT CAST(t AS BIGINT) AS t, channel, id, fd, cardinality(data) AS len, \
             data[1] AS first, data[64] AS last FROM {asc} WHERE dlc = 64"
        ))
        .await;
    let row = &r["rows"][0];
    assert_eq!(row["t"], 1_506_784_003_697_898_000_i64, "{r:#}");
    assert_eq!(
        (&row["channel"], &row["id"]),
        (&4.into(), &0x4EE.into()),
        "{r:#}"
    );
    assert_eq!(
        (&row["fd"], &row["len"]),
        (&true.into(), &64.into()),
        "{r:#}"
    );
    assert_eq!(
        (&row["first"], &row["last"]),
        (&1.into(), &0x64.into()),
        "{r:#}"
    );
    let r = s
        .sql("SELECT notes FROM recordings WHERE recording = 's:logfile.asc'")
        .await;
    let notes = r["rows"][0]["notes"].as_str().unwrap();
    assert!(notes.contains("4 error frames"), "{r:#}");
    assert!(
        notes.contains(
            "20 line(s) not read as frames, kept in stream raw: header 7, Statistic 6, Status 3, J1939TP 2, Start 1, frame 1"
        ),
        "{r:#}"
    );
    // Every line is a frame's `raw` or a row of `raw`. The remote frame blf_asc drops is
    // line 16, kept as written.
    let raw = number(
        &s,
        "SELECT count(*) AS n FROM stream('raw', 's:logfile.asc')",
    )
    .await;
    assert_eq!(19 + raw, non_empty_lines(&dir.join("logfile.asc")));
    let r = s
        .sql("SELECT position, trim(text) AS text FROM stream('raw', 's:logfile.asc') WHERE kind = 'frame'")
        .await;
    assert_eq!(
        (&r["rows"][0]["position"], &r["rows"][0]["text"]),
        (&16.into(), &"2.510001 2 100 Tx r".into()),
        "{r:#}"
    );
    let r = s
        .sql("SELECT value FROM properties WHERE recording = 's:logfile.asc' AND key = 'date'")
        .await;
    assert_eq!(
        r["rows"][0]["value"], "Sam Sep 30 15:06:13.191 2017",
        "{r:#}"
    );

    // BLF: python-can's two (synthetic) frames, times to the microsecond.
    let r = s
        .sql(
            "SELECT CAST(t AS BIGINT) AS t, channel, id, extended, dlc, data \
             FROM stream('frames', 's:test_CanMessage.blf')",
        )
        .await;
    assert_eq!(r["row_count"], 2, "{r:#}");
    let row = &r["rows"][0];
    assert_eq!(row["t"], 2_459_565_876_494_607_000_i64, "{r:#}");
    assert_eq!(
        (&row["channel"], &row["id"]),
        (&4369.into(), &0x4444444.into()),
        "{r:#}"
    );
    assert_eq!(
        (&row["extended"], &row["dlc"]),
        (&false.into(), &51.into()),
        "{r:#}"
    );
    assert_eq!(
        row["data"],
        serde_json::json!([0x55, 0x66, 0x77, 0x88, 0x99, 0xAA, 0xBB, 0xCC]),
        "{r:#}"
    );
    s.close().await;
}

/// The agent's flow for a CAN log and a DBC next to it: the note asks for confirmation, the
/// engineer's answer (recorded with `note`) decodes the log, and editing the DBC decodes it
/// again.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "network: fetches public samples"]
async fn can_dbc() {
    let env = TestEnv::new();
    env.setup();
    let root = env.root.join("can-dbc");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::copy(fetched("can").join("logfile.asc"), root.join("logfile.asc")).unwrap();
    // 0x6F9 on channel 1 carries 05 0C 00…: Speed = 0x0C05 × factor.
    let dbc = |factor: &str| {
        format!(
            "VERSION \"\"\n\nNS_ :\n\nBS_:\n\nBU_: ECU\n\nBO_ 1785 Status: 8 ECU\n SG_ Speed : 0|16@1+ ({factor},0) [0|65535] \"km/h\" Vector__XXX\n"
        )
    };
    common::write(&root.join("vehicle.dbc"), &dbc("0.5"));
    env.ok(&["roots", "add", "s", &root.to_string_lossy()]);
    let s = extracted(&env, 1).await;
    let r = s.sql("SELECT notes FROM recordings").await;
    assert!(
        r["rows"][0]["notes"]
            .as_str()
            .unwrap()
            .contains("DBC not confirmed: ask the engineer whether s:vehicle.dbc decodes this log"),
        "{r:#}"
    );

    // The engineer confirms; the agent records it for the whole root.
    s.call(
        "note",
        serde_json::json!({"target": "s:", "context": {"dbc": "s:vehicle.dbc"}}),
    )
    .await;
    let speed = |expected: f64| {
        let s = &s;
        async move {
            let start = std::time::Instant::now();
            loop {
                let r = s
                    .sql("SELECT \"Speed\" FROM stream('vehicle/Status') LIMIT 1")
                    .await;
                if r["rows"][0]["Speed"].as_f64() == Some(expected) {
                    return;
                }
                assert!(
                    start.elapsed() < std::time::Duration::from_secs(60),
                    "Speed is not {expected}: {r:#}"
                );
                tokio::time::sleep(std::time::Duration::from_millis(300)).await;
            }
        }
    };
    speed(1538.5).await;
    // The raw frames stay.
    assert_eq!(
        number(&s, "SELECT count(*) AS n FROM stream('frames')").await,
        19
    );
    // Editing the DBC decodes the log again.
    common::write(&root.join("vehicle.dbc"), &dbc("0.25"));
    speed(769.25).await;
    s.close().await;
}

/// Expected values from pymavlink 2.4.50 (`DFReader_binary`).
#[tokio::test(flavor = "multi_thread")]
#[ignore = "network: fetches public samples"]
async fn dataflash() {
    let (env, _) = check("dataflash", "ardupilot_bin", 1);
    let s = extracted(&env, 1).await;
    assert_eq!(number(&s, "SELECT count(*) AS n FROM streams").await, 47);
    assert_eq!(
        number(&s, "SELECT count(*) AS n FROM stream('ATT')").await,
        24
    );
    let r = s
        .sql("SELECT CAST(t AS BIGINT) AS t, \"Roll\", \"Pitch\" FROM stream('ATT') ORDER BY t LIMIT 1")
        .await;
    let row = &r["rows"][0];
    // The UTC time of boot (below) plus `TimeUS` (pymavlink: 81.795644 s).
    assert_eq!(
        row["t"],
        1_509_241_548_145_000_000_i64 + 81_795_644_000,
        "{r:#}"
    );
    assert_eq!(
        (&row["Roll"], &row["Pitch"]),
        (&(-7.18).into(), &2.58.into()),
        "{r:#}"
    );
    // Latitude and longitude in degrees (`L` fields).
    let r = s
        .sql("SELECT \"Lat\", \"Lng\", \"Alt\" FROM stream('GPS') ORDER BY t LIMIT 1")
        .await;
    let row = &r["rows"][0];
    assert_eq!(
        (&row["Lat"], &row["Lng"]),
        (&(-35.3626277).into(), &149.1653034.into()),
        "{r:#}"
    );
    assert_eq!(row["Alt"], 588.82, "{r:#}");
    assert_eq!(
        number(&s, "SELECT count(*) AS n FROM stream('PARM')").await,
        809
    );
    let r = s
        .sql("SELECT \"Name\", \"Value\" FROM stream('PARM') ORDER BY t LIMIT 1")
        .await;
    assert_eq!(
        (&r["rows"][0]["Name"], &r["rows"][0]["Value"]),
        (&"FORMAT_VERSION".into(), &13.0.into()),
        "{r:#}"
    );
    let r = s
        .sql("SELECT value FROM properties WHERE key = 'firmware'")
        .await;
    assert_eq!(
        r["rows"][0]["value"], "ArduPlane V3.8.2-dev (8178ab40)",
        "{r:#}"
    );
    // The sample is the first 64 KiB of a longer log. Its GPS gives the UTC time of boot
    // (pymavlink: 2017-10-29T01:45:48.1445Z, to the GPS millisecond), kept as `boot_utc`;
    // the recording starts at its first timed record (`TimeUS` 81.718843 s) and ends at
    // its last (82.770403 s): 1.05 s of data.
    let r = s
        .sql("SELECT notes, CAST(start AS BIGINT) AS start, CAST(\"end\" AS BIGINT) - CAST(start AS BIGINT) AS span FROM recordings")
        .await;
    assert!(
        r["rows"][0]["notes"].as_str().unwrap().contains("cut"),
        "{r:#}"
    );
    assert_eq!(
        r["rows"][0]["start"],
        1_509_241_548_145_000_000_i64 + 81_718_843_000,
        "{r:#}"
    );
    assert_eq!(r["rows"][0]["span"], 1_051_560_000_i64, "{r:#}");
    let r = s
        .sql("SELECT value FROM properties WHERE key = 'boot_utc'")
        .await;
    assert_eq!(r["rows"][0]["value"], "2017-10-29T01:45:48.145Z", "{r:#}");
    s.close().await;
}

/// Expected values from pynmea2 1.19 (positions, times), and the sentences it reads.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "network: fetches public samples"]
async fn nmea0183() {
    let (env, dir) = check("nmea0183", "nmea0183", 1);
    let s = extracted(&env, 1).await;
    assert_eq!(
        number(&s, "SELECT count(*) AS n FROM stream('sentences')").await,
        92
    );
    // The other lines (the header's comments) are in `raw`: every line, once.
    let raw = number(&s, "SELECT count(*) AS n FROM stream('raw')").await;
    assert_eq!(92 + raw, non_empty_lines(&dir.join("garmin48.nmea")));
    let r = s
        .sql("SELECT raw FROM stream('GGA') ORDER BY t LIMIT 1")
        .await;
    assert!(
        r["rows"][0]["raw"].as_str().unwrap().starts_with("$GPGGA,"),
        "{r:#}"
    );
    assert_eq!(
        number(&s, "SELECT count(*) AS n FROM stream('RMC')").await,
        7
    );
    let r = s
        .sql("SELECT CAST(t AS BIGINT) AS t, lat, lon, speed_over_ground, true_course FROM stream('RMC') ORDER BY t LIMIT 1")
        .await;
    let row = &r["rows"][0];
    assert_eq!(row["t"], 991_867_988_000_000_000_i64, "{r:#}"); // 2001-06-06T22:53:08Z
    assert_eq!(
        (&row["lat"], &row["lon"]),
        (&(-45.457633333333334).into(), &167.15275.into()),
        "{r:#}"
    );
    assert_eq!(
        (&row["speed_over_ground"], &row["true_course"]),
        (&0.0.into(), &94.5.into()),
        "{r:#}"
    );
    let r = s
        .sql("SELECT altitude, fix_satellites, hdop, talker FROM stream('GGA') ORDER BY t LIMIT 1")
        .await;
    let row = &r["rows"][0];
    assert_eq!(
        (&row["altitude"], &row["fix_satellites"], &row["hdop"]),
        (&14.7.into(), &5.into(), &2.1.into()),
        "{r:#}"
    );
    assert_eq!(row["talker"], "GP", "{r:#}");
    // Garmin's proprietary sentences stay in `sentences`, fields split in SQL.
    let r = s
        .sql("SELECT split_part(text, ',', 2) AS horizontal FROM stream('sentences') WHERE type = 'PGRME' ORDER BY t LIMIT 1")
        .await;
    assert_eq!(r["rows"][0]["horizontal"], "9.1", "{r:#}");
    let r = s.sql("SELECT notes FROM recordings").await;
    let notes = r["rows"][0]["notes"].as_str().unwrap();
    assert!(
        notes.contains("not decoded, kept in stream sentences"),
        "{r:#}"
    );
    assert!(notes.contains("PGRME (7)"), "{r:#}");
    s.close().await;
}

/// Expected values from canboat's C analyzer (`analyzer -json -si -camel`), at the
/// sample's commit.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "network: fetches public samples"]
async fn nmea2000() {
    let (env, dir) = check("nmea2000", "nmea2000", 1);
    let s = extracted(&env, 1).await;
    // 6104 lines; two are cut short (`cannot find sixth comma` for the analyzer too).
    assert_eq!(
        number(&s, "SELECT count(*) AS n FROM stream('frames')").await,
        6102
    );
    let r = s.sql("SELECT notes FROM recordings").await;
    let notes = r["rows"][0]["notes"].as_str().unwrap();
    assert!(
        notes.contains("8 line(s) not read as frames, kept in stream raw: comment 6, unread 2"),
        "{r:#}"
    );
    let raw = number(&s, "SELECT count(*) AS n FROM stream('raw')").await;
    assert_eq!(6102 + raw, non_empty_lines(&dir.join("susteranna2020.raw")));
    // Frames no decoded message took: canboat restarts 89 B&G sequences (130824, 130860)
    // on a repeated frame, and the one 130845 frame is frame 1 of a message whose frame 0
    // is not in the capture.
    assert!(
        notes.contains(
            "695 fast-packet frame(s) in no message (frames missing or repeated), by PGN: \
             130820 (10), 130822 (9), 130824 (666), 130845 (1), 130847 (1), 130860 (8)"
        ),
        "{r:#}"
    );
    assert_eq!(
        number(&s, "SELECT count(*) AS n FROM stream('windData')").await,
        506
    );
    assert_eq!(
        number(
            &s,
            "SELECT count(*) AS n FROM stream('positionRapidUpdate')"
        )
        .await,
        244
    );
    let r = s
        .sql("SELECT CAST(t AS BIGINT) AS t, src, \"windSpeed\", \"windAngle\", reference FROM stream('windData') ORDER BY t LIMIT 1")
        .await;
    let row = &r["rows"][0];
    assert_eq!(row["t"], 1_598_104_356_950_000_000_i64, "{r:#}"); // 2020-08-22T13:52:36.950Z
    assert_eq!(
        (&row["src"], &row["reference"]),
        (&33.into(), &"Apparent".into()),
        "{r:#}"
    );
    let close = |v: &serde_json::Value, x: f64| (v.as_f64().unwrap() - x).abs() < 1e-9;
    assert!(
        close(&row["windSpeed"], 10.82) && close(&row["windAngle"], 4.0488),
        "{r:#}"
    );
    let r = s
        .sql("SELECT latitude, longitude FROM stream('positionRapidUpdate') ORDER BY t LIMIT 1")
        .await;
    let row = &r["rows"][0];
    assert!(
        close(&row["latitude"], 53.1750601) && close(&row["longitude"], 5.4340946),
        "{r:#}"
    );
    let r = s
        .sql("SELECT heading, reference FROM stream('vesselHeading') ORDER BY t LIMIT 1")
        .await;
    assert!(close(&r["rows"][0]["heading"], 5.9782), "{r:#}");
    s.close().await;
}

/// Expected values from asammdf 8.8 (`MDF.get`): one channel group of 1051 samples, a
/// time master in seconds and three float channels (the file's names are scrambled).
#[tokio::test(flavor = "multi_thread")]
#[ignore = "network: fetches public samples"]
async fn mdf4() {
    let (env, _) = check("mdf4", "mdf4", 1);
    let s = extracted(&env, 1).await;
    assert_eq!(
        number(&s, "SELECT count(*) AS n FROM stream('group_1')").await,
        1051
    );
    let r = s
        .sql("SELECT CAST(t AS BIGINT) AS t, \"BNXJPMAPAVZXPSX\" AS a, \"XMFJPKJRIVXIQNR\" AS b FROM stream('group_1') ORDER BY t LIMIT 2")
        .await;
    // Started 2018-03-13T19:24:42Z; the master steps by 0.01 s.
    assert_eq!(r["rows"][0]["t"], 1_520_969_082_000_000_000_i64, "{r:#}");
    assert_eq!(r["rows"][1]["t"], 1_520_969_082_010_000_000_i64, "{r:#}");
    // The channels are f32: equal to asammdf's values at single precision.
    let close = |v: &serde_json::Value, x: f64| (v.as_f64().unwrap() - x).abs() <= x.abs() * 1e-7;
    assert!(close(&r["rows"][0]["a"], 0.013000048696994781), "{r:#}");
    assert!(close(&r["rows"][1]["b"], -2.004493126150919e-06), "{r:#}");
    let r = s
        .sql("SELECT notes FROM streams WHERE stream = 'group_1'")
        .await;
    assert!(
        r["rows"][0]["notes"]
            .as_str()
            .unwrap()
            .contains("BNXJPMAPAVZXPSX [HBUNLOS]"),
        "{r:#}"
    );
    s.close().await;
}

/// Expected values from python-can 4 (`CanutilsLogReader`) for the frames.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "network: fetches public samples"]
async fn candump() {
    let (env, dir) = check("candump", "can_candump", 1);
    let s = extracted(&env, 1).await;
    let r = s
        .sql(
            "SELECT count(*) AS n, count(DISTINCT id) AS ids, \
             count(*) FILTER (WHERE id = 166792652) AS rudder, \
             CAST(min(t) AS BIGINT) AS first FROM stream('frames')",
        )
        .await;
    assert_eq!(
        r["rows"][0],
        serde_json::json!({"n": 2368, "ids": 33, "rudder": 348, "first": 1_502_984_866_421_964_000_i64}),
        "{r:#}"
    );
    let raw = number(&s, "SELECT count(*) AS n FROM stream('raw')").await;
    assert_eq!(2368 + raw, non_empty_lines(&dir.join("candumpSample3.log")));
    let r = s.sql("SELECT notes FROM recordings").await;
    let notes = r["rows"][0]["notes"].as_str().unwrap();
    assert!(notes.contains("NMEA 2000 bus"), "{r:#}");
    assert!(notes.contains("raw: comment 9"), "{r:#}");
    // The first line, 09F112CC#FF725AFF7FFF7FFD: heading 0x5A72 × 0.0001 rad, magnetic.
    let r = s
        .sql("SELECT interface, src, heading, reference FROM stream('vesselHeading') ORDER BY t LIMIT 1")
        .await;
    let row = &r["rows"][0];
    assert_eq!(
        (&row["interface"], &row["src"], &row["reference"]),
        (&"slcan0".into(), &0xCC.into(), &"Magnetic".into()),
        "{r:#}"
    );
    assert!(
        (row["heading"].as_f64().unwrap() - 2.3154).abs() < 1e-9,
        "{r:#}"
    );
    s.close().await;
}

#[test]
fn every_format_has_a_test() {
    let tests = [
        "ros2-mcap",
        "ros2-db3",
        "mcap",
        "ros1-bag",
        "ulog",
        "dataflash",
        "tlog",
        "can",
        "nmea0183",
        "nmea2000",
        "candump",
        "mdf4",
        "parquet",
    ];
    assert_eq!(samples::keys().collect::<Vec<_>>(), tests);
}

/// The `demo` command end to end: download, declare the root, rerun from cache,
/// and see the root over MCP.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "network: fetches public samples"]
async fn demo_command() {
    let env = TestEnv::new();
    env.setup();
    env.ok(&["demo", "ros2-mcap", "tlog", "-y"]);
    let demo = env.state.join("demo");
    assert!(demo.join("ros2-mcap/talker/talker.mcap").is_file());
    assert!(demo.join("tlog/capture.mav2.battery_status.tlog").is_file());

    let again = env.ok(&["demo", "ros2-mcap", "tlog", "-y"]);
    let stderr = String::from_utf8_lossy(&again.stderr);
    assert!(!stderr.contains("Downloading"), "{stderr}");
    assert!(stderr.contains("already declared"), "{stderr}");

    let s = env.session("c").await;
    let info = s.server_info().await;
    assert_eq!(info["roots"][0]["name"], "demo", "{info:#}");
    s.close().await;
}
