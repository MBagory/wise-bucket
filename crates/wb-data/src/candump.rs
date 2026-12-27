//! CAN logs written by Linux's `candump -l` or `-L` (`.log`), read by `canbus-log`: every
//! frame goes to the stream `frames`, as for the Vector logs of [`crate::can`]. DBC files the
//! engineer confirmed decode it the same way; without one, a log of an NMEA 2000 bus (boats)
//! gets one stream per PGN, as in [`crate::nmea2000`]. Each bus of a log is told apart.

use std::collections::BTreeMap;
use std::fs::File;
use std::io::{BufRead, BufReader};
use std::path::Path;
use std::time::Duration;

use blf_asc::Message;
use canbus_core::CanMessage;
use canbus_log::{CandumpReader, Record};
use chrono::{DateTime, SecondsFormat};
use wb_core::error::{ErrorKind, Result, err};
use wb_core::roots::DbcChoice;

use crate::can::{Decoders, FRAMES, Frames};
use crate::extract::{BATCH, Extraction};
use crate::nmea2000::{Messages, is_nmea2000};
use crate::raw::RawRecords;
use crate::sink::StreamSink;

const ENCODING: &str = "candump";

/// Lines read ahead to tell an NMEA 2000 bus from another.
const HEAD: usize = 10_000;

/// The next line of `reader`, or `None` at the end.
fn next_line(reader: &mut impl BufRead, buffer: &mut Vec<u8>) -> std::io::Result<Option<String>> {
    buffer.clear();
    if reader.read_until(b'\n', buffer)? == 0 {
        return Ok(None);
    }
    let line = String::from_utf8_lossy(buffer);
    Ok(Some(line.trim_end_matches(['\r', '\n']).to_string()))
}

fn parse(line: &str) -> Option<Record> {
    CandumpReader::new(line.as_bytes()).next()?.ok()
}

fn ns(t: Duration) -> Option<i64> {
    i64::try_from(t.as_nanos()).ok()
}

/// The time of a line whose frame `canbus-log` refuses.
fn time_of(line: &str) -> Option<i64> {
    let time = line.split_whitespace().next()?;
    ns(parse(&format!("{time} can0 000#"))?.timestamp()?)
}

/// The number an interface's name ends with (`can1` is 1), which a DBC can be bound to.
fn channel(interface: &str) -> Option<u16> {
    let name = interface.trim_end_matches(|c: char| c.is_ascii_digit());
    interface[name.len()..].parse().ok()
}

/// The interfaces in the log's first lines, and whether each is an NMEA 2000 bus.
fn buses(path: &Path) -> std::io::Result<BTreeMap<String, bool>> {
    let (mut reader, mut buffer) = (BufReader::new(File::open(path)?), Vec::new());
    let mut seen: BTreeMap<String, (Vec<u32>, usize)> = BTreeMap::new();
    for _ in 0..HEAD {
        let Some(line) = next_line(&mut reader, &mut buffer)? else {
            break;
        };
        let Some(m) = parse(&line).map(|r| r.message) else {
            continue;
        };
        if !m.is_error_frame() {
            let interface = line.split_whitespace().nth(1).unwrap_or_default();
            let (ids, frames) = seen.entry(interface.to_string()).or_default();
            *frames += 1;
            if m.is_extended() {
                ids.push(m.id());
            }
        }
    }
    Ok(seen
        .into_iter()
        .map(|(i, (ids, frames))| (i, is_nmea2000(&ids, frames)))
        .collect())
}

/// A frame as the CAN readers share it.
fn message(m: &CanMessage) -> Message {
    Message {
        arbitration_id: m.id().into(),
        is_extended_id: m.is_extended(),
        is_remote_frame: m.is_remote(),
        is_error_frame: m.is_error_frame(),
        is_fd: m.is_fd(),
        dlc: u8::try_from(m.len()).unwrap_or(u8::MAX),
        data: m.data().to_vec().into(),
        ..Default::default()
    }
}

pub(crate) async fn read(path: &Path, dbc: Option<&DbcChoice>, out: &Path) -> Result<Extraction> {
    let io = || crate::sink::io_err(path.display());
    let mut extraction = Extraction::default();
    let buses = buses(path).map_err(io())?;
    let confirmed = matches!(dbc, Some(DbcChoice::Confirmed(files)) if !files.is_empty());
    // NMEA 2000 buses need no DBC: nothing to ask the engineer about a log of them alone.
    let boat = !buses.is_empty() && buses.values().all(|n| *n);
    let mut decoders = Decoders::new(dbc.filter(|_| confirmed || !boat), &mut extraction.notes);
    // The DBC the engineer confirmed is what decodes its bus, whatever that looks like.
    let (replaced, nmea2000): (Vec<String>, Vec<String>) = buses
        .into_iter()
        .filter_map(|(i, is_nmea2000)| is_nmea2000.then_some(i))
        .partition(|i| decoders.covers(channel(i)));
    if !replaced.is_empty() {
        extraction.notes.push(format!(
            "NMEA 2000 bus {}: decoded with the confirmed DBC instead of the canboat database (to change it, bind the DBC to another channel, or note dbc = none)",
            replaced.join(", ")
        ));
    }
    let mut messages =
        (!nmea2000.is_empty()).then(|| Messages::new(out, 1 + decoders.max_streams()));

    let mut sink = StreamSink::new(out, 0, FRAMES, "can", ENCODING);
    sink.meta.decoded = true;
    let mut frames = Frames::new(true);
    frames.interface = Some(Vec::new());
    frames.header = messages.is_some().then(Vec::new);
    let mut other = RawRecords::default();
    let (mut error_frames, mut extra_fields) = (0u64, 0u64);
    let (mut reader, mut buffer) = (BufReader::new(File::open(path).map_err(io())?), Vec::new());
    let mut number = 0;
    while let Some(line) = next_line(&mut reader, &mut buffer).map_err(io())? {
        number += 1;
        if line.trim().is_empty() {
            continue;
        }
        let record = parse(&line);
        let t = record.as_ref().and_then(|r| ns(r.timestamp()?));
        let (Some(record), Some(t_ns)) = (record, t) else {
            let kind = if line.starts_with('#') {
                "comment"
            } else if line.contains('#') && line.trim_start().starts_with('(') {
                "frame"
            } else {
                "unread"
            };
            other.line(time_of(&line), number, kind, &line);
            continue;
        };
        let mut words = line.split_whitespace().skip(1);
        let interface = words.next().unwrap_or_default();
        // `candump -x` ends a line with the direction; without it, the log doesn't say.
        let mut rest = words.skip(1).peekable();
        let rx = match rest.peek() {
            Some(&"R") => Some(true),
            Some(&"T") => Some(false),
            _ => None,
        };
        extra_fields += u64::from(rest.nth(usize::from(rx.is_some())).is_some());

        let m = message(&record.message);
        error_frames += u64::from(m.is_error_frame);
        let channel = channel(interface);
        frames.push(&m, t_ns, channel, rx, Some(&line));
        if let Some(i) = frames.interface.as_mut() {
            i.push(interface.to_string());
        }
        let boat = nmea2000.iter().any(|i| i == interface);
        if !boat {
            decoders.push(&m, t_ns, channel, Some(interface), out, ENCODING)?;
        }
        if let Some(messages) = messages.as_mut() {
            let id = m.arbitration_id.0;
            let header = (boat && m.is_extended_id && !m.is_error_frame)
                .then(|| canboat::codec::can_id::decompose(id));
            if let Some(h) = frames.header.as_mut() {
                h.push(header);
            }
            if let Some((prio, pgn, src, dst)) = header
                && !m.is_remote_frame
                && !m.is_fd
            {
                let f = canboat::Frame {
                    timestamp: Some(
                        DateTime::from_timestamp_nanos(t_ns)
                            .to_rfc3339_opts(SecondsFormat::Nanos, true),
                    ),
                    prio,
                    pgn,
                    src,
                    dst,
                    data: record.message.data().iter().copied().collect(),
                };
                messages.push(f, Some(interface))?;
            }
        }
        if frames.len() >= BATCH {
            sink.append(frames.batch()?)?;
        }
    }
    if frames.len() > 0 {
        sink.append(frames.batch()?)?;
    }
    let Some(meta) = sink.finish(out)? else {
        return Err(err(
            ErrorKind::RecordingUnreadable,
            format!("{}: no candump frame in it", path.display()),
        ));
    };
    extraction.streams.push(meta);
    let mut raw_index = decoders.next_index();
    decoders.finish(out, &mut extraction)?;
    if let Some(messages) = messages {
        raw_index = messages.next_index();
        let decoded = messages.finish(out).await?;
        extraction.streams.extend(decoded.streams);
        extraction.notes.push(format!(
            "NMEA 2000 bus {}: decoded with the canboat database, no DBC needed",
            nmea2000.join(", ")
        ));
        extraction.notes.extend(decoded.notes);
    }
    if error_frames > 0 {
        extraction.notes.push(format!(
            "{error_frames} error frames (stream {FRAMES}, error = true)"
        ));
    }
    if extra_fields > 0 {
        extraction.notes.push(format!(
            "{extra_fields} line(s) end with a field candump does not write, kept in the column raw of {FRAMES} only"
        ));
    }
    extraction
        .notes
        .extend(other.note("line(s) not read as frames"));
    extraction
        .streams
        .extend(other.finish(out, raw_index, ENCODING)?);
    Ok(extraction)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::raw::RAW;
    use datafusion::arrow::array::{Array, AsArray, RecordBatch};
    use datafusion::arrow::datatypes::{
        Float64Type, TimestampNanosecondType, UInt8Type, UInt16Type, UInt32Type,
    };
    use wb_core::roots::DbcFile;

    fn stream(out: &Path, x: &Extraction, name: &str) -> RecordBatch {
        let meta = x.streams.iter().find(|s| s.name == name).unwrap();
        let file = File::open(out.join(&meta.dataset)).unwrap();
        let reader =
            parquet::arrow::arrow_reader::ParquetRecordBatchReader::try_new(file, 1 << 20).unwrap();
        let batches: Vec<RecordBatch> = reader.map(|b| b.unwrap()).collect();
        datafusion::arrow::compute::concat_batches(&batches[0].schema(), &batches).unwrap()
    }

    async fn extract(dir: &Path, log: &str, dbc: Option<&DbcChoice>) -> Extraction {
        let path = dir.join("bus.log");
        std::fs::write(&path, log).unwrap();
        std::fs::create_dir_all(dir.join("data")).unwrap();
        read(&path, dbc, dir).await.unwrap()
    }

    /// Every kind of frame `candump -L` writes, an anonymized identifier (ROAD dataset) and
    /// a label added to a frame (CAN-MIRGU).
    const LOG: &str = "(1436509052.249713) can0 123#DEADBEEF R\n\
        (1436509052.250128) can1 12345678#0011 T\n\
        (1436509052.250412) can0 1F334455#R5\n\
        (1436509052.250731) can1 123##5112233445566778899AABB\n\
        (1436509052.251052) can0 20000080#0000000000000000\n\
        (1436509052.251100) can0 7FF#\n\
        (1436509052.251200) can0 FFF#0102\n\
        (1436509052.251300) slcan 0C0#01 1\n\
        \n\
        (1436509052.2514";

    #[tokio::test]
    async fn every_kind_of_frame() {
        let dir = tempfile::tempdir().unwrap();
        let x = extract(dir.path(), LOG, None).await;
        let b = stream(dir.path(), &x, FRAMES);
        assert_eq!(b.num_rows(), 7);
        let column = |n: &str| b.column_by_name(n).unwrap();
        assert_eq!(
            column("t")
                .as_primitive::<TimestampNanosecondType>()
                .value(1),
            1_436_509_052_250_128_000
        );
        let id: Vec<_> = column("id").as_primitive::<UInt32Type>().iter().collect();
        assert_eq!(
            id,
            [
                Some(0x123),
                Some(0x1234_5678),
                Some(0x1F33_4455),
                Some(0x123),
                None,
                Some(0x7FF),
                Some(0xC0)
            ]
        );
        let flags = |n: &str| -> Vec<Option<bool>> { column(n).as_boolean().iter().collect() };
        let on = |rows: &[usize]| -> Vec<Option<bool>> {
            (0..7).map(|i| Some(rows.contains(&i))).collect()
        };
        assert_eq!(flags("fd"), on(&[3]));
        assert_eq!(flags("remote"), on(&[2]));
        assert_eq!(flags("error"), on(&[4]));
        // Only a log written with `-x` says which way a frame went.
        assert_eq!(flags("rx")[..3], [Some(true), Some(false), None]);
        let extended = flags("extended");
        assert_eq!(extended[..4], on(&[1, 2])[..4]);
        assert_eq!(extended[4], None);
        let dlc = column("dlc").as_primitive::<UInt8Type>();
        // CAN FD has no 11-byte frame: the next length is 12, as candump pads it.
        assert_eq!(dlc.values(), &[4, 2, 5, 12, 8, 0, 1]);
        let data = column("data").as_list::<i32>().value(0);
        assert_eq!(
            data.as_primitive::<UInt8Type>().values(),
            &[0xDE, 0xAD, 0xBE, 0xEF]
        );
        let interface = column("interface").as_string::<i32>();
        assert_eq!((interface.value(1), interface.value(6)), ("can1", "slcan"));
        let channel = column("channel").as_primitive::<UInt16Type>();
        assert_eq!((channel.value(1), channel.is_null(6)), (1, true));
        assert_eq!(
            x.notes,
            [
                "1 error frames (stream frames, error = true)",
                "1 line(s) end with a field candump does not write, kept in the column raw of frames only",
                "2 line(s) not read as frames, kept in stream raw: frame 1, unread 1"
            ]
        );
        // Every line is a frame's `raw` or a row of `raw`, once.
        let r = stream(dir.path(), &x, RAW);
        let times = r
            .column_by_name("t")
            .unwrap()
            .as_primitive::<TimestampNanosecondType>();
        assert_eq!(
            (times.value(0), times.is_null(1)),
            (1_436_509_052_251_200_000, true)
        );
        let text = |b: &RecordBatch, n: &str| -> Vec<String> {
            let c = b.column_by_name(n).unwrap().as_string::<i32>();
            c.iter().map(|v| v.unwrap().to_string()).collect()
        };
        let mut kept = [text(&b, RAW), text(&r, "text")].concat();
        let mut all: Vec<&str> = LOG.lines().filter(|l| !l.is_empty()).collect();
        kept.sort();
        all.sort();
        assert_eq!(kept, all);
    }

    #[tokio::test]
    async fn a_dbc_decodes_its_channel() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("car.dbc");
        std::fs::write(
            &path,
            "VERSION \"\"\n\nNS_ :\n\nBS_:\n\nBU_: ECU\n\n\
             BO_ 291 Speed: 2 ECU\n SG_ Speed : 0|16@1+ (0.1,0) [0|6553.5] \"km/h\" ECU\n",
        )
        .unwrap();
        let log = "(1.000000) can0 123#E803\n(2.000000) can1 123#D007\n";
        let nearby = DbcChoice::Nearby(Vec::new());
        let x = extract(dir.path(), log, Some(&nearby)).await;
        assert!(x.notes[0].starts_with("no DBC found"), "{:?}", x.notes);
        let confirmed = DbcChoice::Confirmed(vec![DbcFile {
            path,
            shown: "s:car.dbc".into(),
            channel: Some(1),
        }]);
        let x = extract(dir.path(), log, Some(&confirmed)).await;
        let s = stream(dir.path(), &x, "car/Speed");
        let speed = s.column_by_name("Speed").unwrap();
        assert_eq!(speed.as_primitive::<Float64Type>().values(), &[200.0]);
    }

    /// Frames of a real ship (Project Haris, zenodo 21994503, CC BY 4.0), its position first.
    const SHIP: &str = "(1785908025.329696) can0 09F80110#A0BB70233127BC0E\n\
        (1785908025.331372) can0 09F11210#2EC4CF00000907FC\n\
        (1785908025.346057) can0 15FD0723#FFC03B72FF7FFFFF\n\
        (1785908025.391368) can0 09F10508#E0153038FFFF7FFF\n\
        (1785908025.391933) can0 09F10508#E1FFFFFF0B11A30D\n\
        (1785908025.392530) can0 09F10508#E2FF7FFF7FFF7FFF\n\
        (1785908025.393102) can0 09F10508#E3FFFFFFFFFFFFFF\n";

    #[tokio::test]
    async fn a_boat_needs_no_dbc() {
        let dir = tempfile::tempdir().unwrap();
        let nearby = DbcChoice::Nearby(Vec::new());
        let x = extract(dir.path(), SHIP, Some(&nearby)).await;
        assert!(x.notes[0].starts_with("NMEA 2000 bus"), "{:?}", x.notes);
        let p = stream(dir.path(), &x, "positionRapidUpdate");
        let latitude = p.column_by_name("latitude").unwrap();
        let latitude = latitude.as_primitive::<Float64Type>().value(0);
        assert!((latitude - f64::from(0x2370_BBA0) * 1e-7).abs() < 1e-9);
        // To the microsecond: canboat alone keeps milliseconds.
        let t = p.column_by_name("t").unwrap();
        assert_eq!(
            t.as_primitive::<TimestampNanosecondType>().value(0),
            1_785_908_025_329_696_000
        );
        assert_eq!(
            p.column_by_name("interface")
                .unwrap()
                .as_string::<i32>()
                .value(0),
            "can0"
        );
        let f = stream(dir.path(), &x, FRAMES);
        let pgn = f.column_by_name("pgn").unwrap();
        assert_eq!(pgn.as_primitive::<UInt32Type>().value(0), 129_025);
    }

    /// Each bus of a log is decoded its own way; a DBC takes only the bus it is bound to.
    #[tokio::test]
    async fn a_boat_bus_next_to_an_engine_bus() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("engine.dbc");
        std::fs::write(
            &path,
            "VERSION \"\"\n\nNS_ :\n\nBS_:\n\nBU_: ECU\n\n\
             BO_ 291 Speed: 2 ECU\n SG_ Speed : 0|16@1+ (0.1,0) [0|6553.5] \"km/h\" ECU\n",
        )
        .unwrap();
        // The engine bus speaks more than the boat's.
        let engine: String = (0..20)
            .map(|i| format!("(1785908026.{i:06}) can1 123#E803\n"))
            .collect();
        let log = format!("{SHIP}{engine}");
        let names =
            |x: &Extraction| -> Vec<String> { x.streams.iter().map(|s| s.name.clone()).collect() };
        let x = extract(dir.path(), &log, Some(&DbcChoice::Nearby(Vec::new()))).await;
        assert!(x.notes[0].starts_with("no DBC found"), "{:?}", x.notes);
        assert!(x.notes[1].starts_with("NMEA 2000 bus can0: decoded with the canboat"));
        assert!(names(&x).contains(&"positionRapidUpdate".into()));
        let pgn = stream(dir.path(), &x, FRAMES);
        let pgn = pgn.column_by_name("pgn").unwrap();
        assert_eq!(pgn.null_count(), 20);

        let bound = |channel| {
            DbcChoice::Confirmed(vec![DbcFile {
                path: path.clone(),
                shown: "s:engine.dbc".into(),
                channel,
            }])
        };
        let x = extract(dir.path(), &log, Some(&bound(Some(1)))).await;
        assert!(names(&x).contains(&"positionRapidUpdate".into()));
        let speed = stream(dir.path(), &x, "engine/Speed");
        assert_eq!(speed.num_rows(), 20);
        let interface = speed.column_by_name("interface").unwrap();
        assert_eq!(interface.as_string::<i32>().value(0), "can1");
        let mut files: Vec<_> = x.streams.iter().map(|s| &s.dataset).collect();
        files.sort();
        files.dedup();
        assert_eq!(files.len(), x.streams.len());

        // A DBC for every channel replaces canboat, and the notes say so.
        let x = extract(dir.path(), &log, Some(&bound(None))).await;
        assert!(!names(&x).contains(&"positionRapidUpdate".into()));
        assert!(x.notes[0].starts_with("NMEA 2000 bus can0: decoded with the confirmed DBC"));
    }

    /// A truck's engine speed (J1939) has the same kind of identifier, and is no boat.
    #[tokio::test]
    async fn a_truck_is_not_a_boat() {
        let dir = tempfile::tempdir().unwrap();
        let log = "(1.000000) can0 0CF00400#F07D870000F07D00\n(2.000000) can0 18FEF100#FFFFFFFFFFFFFFFF\n";
        let x = extract(dir.path(), log, Some(&DbcChoice::Nearby(Vec::new()))).await;
        assert!(x.notes[0].starts_with("no DBC found"), "{:?}", x.notes);
        assert_eq!(x.streams.len(), 1);
    }
}
