//! Damaged recordings, generated at random (tenet 1, "Nothing lost in decoding"): a reader
//! never panics or hangs on one, and what it can't decode is kept or counted.

use std::path::Path;

use datafusion::arrow::array::{Array, AsArray};
use proptest::prelude::*;
use proptest::sample::Index;
use serde_json::json;
use wb_core::roots::RecordingKind;

use crate::extract::{BATCH, Extraction, extract};
use crate::raw::RAW;

fn config(cases: u32) -> ProptestConfig {
    ProptestConfig {
        cases,
        failure_persistence: None,
        ..Default::default()
    }
}

/// Bytes changed, removed and added at random places.
fn damage(mut bytes: Vec<u8>, changes: &[(Index, u8, u8)]) -> Vec<u8> {
    for (at, what, byte) in changes {
        if bytes.is_empty() {
            break;
        }
        let at = at.index(bytes.len());
        match what {
            0 => bytes[at] = *byte,
            1 => {
                bytes.remove(at);
            }
            _ => bytes.insert(at, *byte),
        }
    }
    bytes
}

fn changes() -> impl Strategy<Value = Vec<(Index, u8, u8)>> {
    prop::collection::vec((any::<Index>(), 0u8..3, any::<u8>()), 0..6)
}

/// Extracts a file holding `bytes`. A panic fails the test.
fn read(bytes: &[u8], kind: RecordingKind) -> Result<(tempfile::TempDir, Extraction), String> {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("recording");
    std::fs::write(&path, bytes).unwrap();
    let x = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(extract(&path, kind, None, dir.path()))
        .map_err(|e| e.message().to_string())?;
    Ok((dir, x))
}

fn rows(x: &Extraction, stream: &str) -> u64 {
    x.streams
        .iter()
        .find(|s| s.name == stream)
        .map_or(0, |s| s.rows)
}

/// How many bytes the columns `raw` and the stream `raw` hold.
fn kept_bytes(dir: &Path, x: &Extraction) -> usize {
    let mut n = 0;
    for s in &x.streams {
        let column = if s.name == RAW { "bytes" } else { RAW };
        let file = std::fs::File::open(dir.join(&s.dataset)).unwrap();
        for b in
            parquet::arrow::arrow_reader::ParquetRecordBatchReader::try_new(file, BATCH).unwrap()
        {
            let b = b.unwrap();
            let c = b.column_by_name(column).unwrap().as_binary::<i64>();
            n += c.iter().flatten().map(<[u8]>::len).sum::<usize>();
        }
    }
    n
}

const NMEA: &str = "$GPRMC,152926,V,6027.8259,N,02225.6713,E,10.8,0.0,121203,5.9,E,S*22\r\n\
$GPGGA,152926,6027.8259,N,02225.6713,E,8,09,2.0,44.7,M,20.6,M,,*79\r\n\
# a comment\r\n$PGRME,15.0,M,22.5,M,15.0,M*1B\r\n\
$GPGSA,A,3,07,08,,11,,20,24,,,28,,,2.4,1.6,1.7*3D\r\n";

const CANDUMP: &str = "(1436509052.249713) can0 123#DEADBEEF R\n\
(1436509052.250128) can1 12345678#0011 T\n\
(1436509052.250731) can1 123##5112233445566778899AABB\n\
(1436509052.251052) can0 20000080#0000000000000000\n";

fn tlog() -> Vec<u8> {
    use mavlink::dialects::ardupilotmega::{ATTITUDE_DATA, HEARTBEAT_DATA, MavMessage};
    let mut out = Vec::new();
    for i in 0..6u64 {
        out.extend((1_700_000_000_000_000 + i).to_be_bytes());
        let m = if i % 2 == 0 {
            MavMessage::HEARTBEAT(HEARTBEAT_DATA::default())
        } else {
            MavMessage::ATTITUDE(ATTITUDE_DATA::default())
        };
        mavlink::write_v2_msg(&mut out, mavlink::MavHeader::default(), &m).unwrap();
    }
    out
}

/// An MCAP of JSON messages.
fn mcap(messages: &[serde_json::Value], chunked: bool) -> Vec<u8> {
    let mut out = std::io::Cursor::new(Vec::new());
    let mut w = mcap::WriteOptions::new()
        .use_chunks(chunked)
        .create(&mut out)
        .unwrap();
    let schema = w.add_schema("Status", "jsonschema", b"{}").unwrap();
    let channel = w
        .add_channel(schema, "/status", "json", &Default::default())
        .unwrap();
    for (i, m) in messages.iter().enumerate() {
        let header = mcap::records::MessageHeader {
            channel_id: channel,
            sequence: i as u32,
            log_time: i as u64 * 1000,
            publish_time: 0,
        };
        w.write_to_known_channel(&header, m.to_string().as_bytes())
            .unwrap();
    }
    w.finish().unwrap();
    drop(w);
    out.into_inner()
}

/// Where each record of an MCAP without chunks ends, and whether it is a message.
fn records(mcap: &[u8]) -> Vec<(usize, bool)> {
    let mut at = 8;
    let mut out = Vec::new();
    while at + 9 <= mcap.len() - 8 {
        let len = u64::from_le_bytes(mcap[at + 1..at + 9].try_into().unwrap());
        let message = mcap[at] == 5;
        at += 9 + len as usize;
        out.push((at, message));
    }
    out
}

proptest! {
    #![proptest_config(config(256))]

    #[test]
    fn nmea0183_keeps_every_line(c in changes()) {
        let bytes = damage(NMEA.repeat(2).into(), &c);
        let text = String::from_utf8_lossy(&bytes);
        let lines = text.lines().filter(|l| !l.trim().is_empty()).count() as u64;
        let (_dir, x) = read(&bytes, RecordingKind::Nmea0183).map_err(TestCaseError::fail)?;
        prop_assert_eq!(rows(&x, "sentences") + rows(&x, RAW), lines);
    }

    #[test]
    fn candump_keeps_every_line(c in changes()) {
        let bytes = damage(CANDUMP.repeat(2).into(), &c);
        let text = String::from_utf8_lossy(&bytes);
        let lines = text.split('\n').filter(|l| !l.trim().is_empty()).count() as u64;
        let (_dir, x) = read(&bytes, RecordingKind::CanCandump).map_err(TestCaseError::fail)?;
        prop_assert_eq!(rows(&x, "frames") + rows(&x, RAW), lines);
    }

    #[test]
    fn tlog_keeps_every_byte(c in changes()) {
        let bytes = damage(tlog(), &c);
        let (dir, x) = read(&bytes, RecordingKind::Tlog).map_err(TestCaseError::fail)?;
        prop_assert_eq!(kept_bytes(dir.path(), &x), bytes.len());
    }

    /// A cut MCAP gives every message before the cut, and says it was cut.
    #[test]
    fn mcap_reads_up_to_the_cut(at in any::<Index>()) {
        let messages: Vec<_> = (0..20).map(|i| json!({"a": i})).collect();
        let whole = mcap(&messages, false);
        let records = records(&whole);
        // From the end of the first record: before it, the file is no MCAP.
        let first = records[0].0;
        let cut = first + at.index(whole.len() - first);
        let before = records.iter().filter(|(end, message)| *message && *end <= cut).count();
        let (_dir, x) = read(&whole[..cut], RecordingKind::Mcap).map_err(TestCaseError::fail)?;
        prop_assert_eq!(rows(&x, "/status"), before as u64);
        prop_assert!(x.notes[0].starts_with("the file ends mid-record"), "{:?}", x.notes);
    }

    /// Whatever the damage, neither a panic nor a huge allocation; an error is fine.
    #[test]
    fn mcap_survives_damage(c in changes(), chunked: bool) {
        let messages: Vec<_> = (0..20).map(|i| json!({"a": i})).collect();
        let _ = read(&damage(mcap(&messages, chunked), &c), RecordingKind::Mcap);
    }
}

/// Chunks are compressed: the last byte missing loses no message.
#[test]
fn a_chunked_mcap_without_its_last_byte() {
    let messages: Vec<_> = (0..20).map(|i| json!({"a": i})).collect();
    let whole = mcap(&messages, true);
    let (_dir, x) = read(&whole[..whole.len() - 1], RecordingKind::Mcap).unwrap();
    assert_eq!(rows(&x, "/status"), 20);
    assert!(read(b"no MCAP file at all", RecordingKind::Mcap).is_err());
}

/// A JSON topic keeps the fields its first batch doesn't have.
#[test]
fn mcap_json_fields_that_appear_or_change_late() {
    let mut messages = vec![json!({"a": 1}); BATCH];
    messages.push(json!({"a": "off", "fault": "motor 3"}));
    let (dir, x) = read(&mcap(&messages, true), RecordingKind::Mcap).unwrap();
    let file = std::fs::File::open(dir.path().join(&x.streams[0].dataset)).unwrap();
    let batches: Vec<_> =
        parquet::arrow::arrow_reader::ParquetRecordBatchReader::try_new(file, 1 << 20)
            .unwrap()
            .map(|b| b.unwrap())
            .collect();
    let b = datafusion::arrow::compute::concat_batches(&batches[0].schema(), &batches).unwrap();
    let text = |name: &str, row: usize| {
        let c = b.column_by_name(name).unwrap().as_string::<i32>();
        c.is_valid(row).then(|| c.value(row).to_string())
    };
    assert_eq!(text("a", 0), Some("1".into()));
    assert_eq!(text("a", BATCH), Some("off".into()));
    assert_eq!(text("fault", 0), None);
    assert_eq!(text("fault", BATCH), Some("motor 3".into()));
}

/// A BLF object of size 0 makes blf_asc 0.2.0 loop forever.
#[test]
fn a_blf_object_of_size_0_ends_the_reading() {
    // File header: signature, its own size; no start time.
    let mut blf = vec![0u8; 144];
    blf[..4].copy_from_slice(b"LOGG");
    blf[4..8].copy_from_slice(&144u32.to_le_bytes());
    let object = |type_: u32, size: u32, body: &[u8]| {
        let mut o = b"LOBJ".to_vec();
        o.extend(16u16.to_le_bytes());
        o.extend(1u16.to_le_bytes());
        o.extend(size.to_le_bytes());
        o.extend(type_.to_le_bytes());
        o.extend(body);
        o
    };
    // A container's body: no compression, then the objects.
    let container = |objects: Vec<u8>| {
        let mut body = vec![0u8; 16];
        body.extend(objects);
        object(10, 16 + body.len() as u32, &body)
    };
    // A CAN message: flags and time, then channel 1, 2 bytes, identifier 0x123.
    let mut message = vec![0u8; 16];
    message.extend([1, 0, 0, 2, 0x23, 1, 0, 0, 0xAB, 0xCD, 0, 0, 0, 0, 0, 0]);
    blf.extend(container(object(1, 48, &message)));
    blf.extend(container(object(999, 0, &[0; 32])));
    let (_dir, x) = read(&blf, RecordingKind::CanBlf).unwrap();
    assert_eq!(rows(&x, "frames"), 1);
    assert!(
        x.notes
            .iter()
            .any(|n| n.starts_with("the file is cut or damaged")),
        "{:?}",
        x.notes
    );
}
