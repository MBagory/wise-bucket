//! NMEA 2000 captures in canboat's text formats (`.raw`: PLAIN/FAST, Actisense ASCII,
//! YDWG-02, candump…), read by `canboat`: every frame goes to the stream `frames`, and
//! each message it decodes (fast-packet messages reassembled) to one stream per PGN,
//! named as canboat names it (`windData`), in SI units.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

use canboat::read::InputFormat;
use canboat::schema::PacketType;
use canboat::{
    Database, DecodedField, DecodedPgn, FieldValue, Frame, FramePacketType, Reassembled,
    Reassembler, Units,
};
use chrono::{DateTime, NaiveDateTime};
use datafusion::arrow::array::{
    ArrayRef, ListBuilder, RecordBatch, StringArray, TimestampNanosecondArray, UInt8Array,
    UInt8Builder, UInt32Array,
};
use datafusion::arrow::datatypes::{Field, Schema};
use serde_json::Value;
use wb_core::error::{ErrorKind, Result, err};

use crate::columns::{T, time_type};
use crate::extract::{BATCH, Extraction};
use crate::raw::{RAW, RawRecords};
use crate::rows::Rows;
use crate::sink::StreamSink;

/// The stream holding every frame of a capture.
pub const FRAMES: &str = "frames";

/// A capture's timestamp in ns: ISO 8601 (`2020-08-22T13:52:36.950Z`) or canboat's older
/// `2011-11-24-22:42:04.388`, read as UTC.
fn timestamp_ns(s: &str) -> Option<i64> {
    let s = s.trim();
    if let Ok(t) = DateTime::parse_from_rfc3339(s) {
        return t.timestamp_nanos_opt();
    }
    for format in [
        "%Y-%m-%d-%H:%M:%S%.f",
        "%Y-%m-%dT%H:%M:%S%.f",
        "%Y-%m-%d %H:%M:%S%.f",
    ] {
        if let Ok(t) = NaiveDateTime::parse_from_str(s.trim_end_matches('Z'), format) {
            return t.and_utc().timestamp_nanos_opt();
        }
    }
    None
}

/// A field's value as a column value: numbers exact (canboat's JSON rounds them),
/// lookups by name, times in seconds, dates as `YYYY-MM-DD`; reserved, spare and
/// unavailable fields are left out.
fn value(v: &FieldValue) -> Option<Value> {
    Some(match v {
        FieldValue::Number(x) | FieldValue::Float(x) => Value::from(*x),
        FieldValue::Integer(x) => Value::from(*x),
        FieldValue::Lookup { value, name } => {
            name.map_or_else(|| Value::from(value.to_string()), Value::from)
        }
        FieldValue::BitField { value, bits } => {
            let names: Vec<&str> = bits.iter().filter_map(|(_, n)| *n).collect();
            if names.is_empty() {
                Value::from(value.to_string())
            } else {
                Value::from(names.join(", "))
            }
        }
        FieldValue::Decimal(s) | FieldValue::String(s) => Value::from(s.as_str()),
        FieldValue::Date(days) => Value::from(
            (chrono::NaiveDate::from_ymd_opt(1970, 1, 1)? + chrono::Days::new(u64::from(*days)))
                .to_string(),
        ),
        FieldValue::Time { seconds, .. } => Value::from(*seconds),
        FieldValue::Mmsi(x) => Value::from(*x),
        FieldValue::Pgn { value, .. } => Value::from(*value),
        FieldValue::IsoName { value, .. } => Value::from(format!("{value:#018x}")),
        _ => return None,
    })
}

/// The columns of a decoded message: its fields by canboat id (`windSpeed`), the
/// repeating sets as `list` and `list2` arrays, and `src`, `dst`, `prio`.
fn row(m: &DecodedPgn) -> serde_json::Map<String, Value> {
    let mut row = serde_json::Map::new();
    let mut sets: [Vec<serde_json::Map<String, Value>>; 2] = [Vec::new(), Vec::new()];
    for f in &m.fields {
        let Some(v) = value(&f.value) else { continue };
        match (f.repeat_set, f.repeat_index) {
            (s @ (1 | 2), Some(i)) => {
                let set = &mut sets[usize::from(s - 1)];
                let i = i as usize;
                if set.len() <= i {
                    set.resize_with(i + 1, serde_json::Map::new);
                }
                set[i].insert(f.info.id.to_string(), v);
            }
            _ => {
                row.insert(f.info.id.to_string(), v);
            }
        }
    }
    for (name, set) in ["list", "list2"].into_iter().zip(sets) {
        if !set.is_empty() {
            row.insert(
                name.into(),
                Value::Array(set.into_iter().map(Value::Object).collect()),
            );
        }
    }
    row.insert("src".into(), m.src.into());
    row.insert("dst".into(), m.dst.into());
    row.insert("prio".into(), m.prio.into());
    row
}

/// `windSpeed [m/s], windAngle [rad]…` for a message's top-level fields.
fn units(m: &DecodedPgn) -> Option<String> {
    let u: Vec<String> = m
        .fields
        .iter()
        .filter(|f: &&DecodedField| f.repeat_set == 0)
        .filter_map(|f| f.info.unit.map(|u| format!("{} [{u}]", f.info.id)))
        .collect();
    (!u.is_empty()).then(|| format!("units: {}", u.join(", ")))
}

/// The raw `frames` stream, a batch at a time.
struct Raw {
    sink: StreamSink,
    t: Vec<Option<i64>>,
    prio: Vec<u8>,
    pgn: Vec<u32>,
    src: Vec<u8>,
    dst: Vec<u8>,
    data: ListBuilder<UInt8Builder>,
    /// Each frame's line, as written.
    raw: Vec<String>,
}

impl Raw {
    fn push(&mut self, f: &Frame, line: &str) -> Result<()> {
        self.t.push(f.timestamp.as_deref().and_then(timestamp_ns));
        self.prio.push(f.prio);
        self.pgn.push(f.pgn);
        self.src.push(f.src);
        self.dst.push(f.dst);
        self.data.values().append_slice(&f.data);
        self.data.append(true);
        self.raw.push(line.to_string());
        if self.t.len() >= BATCH {
            self.flush()?;
        }
        Ok(())
    }

    fn flush(&mut self) -> Result<()> {
        if self.t.is_empty() {
            return Ok(());
        }
        let arrays: Vec<(&str, ArrayRef)> = vec![
            (
                T,
                Arc::new(TimestampNanosecondArray::from(std::mem::take(&mut self.t))),
            ),
            (
                "prio",
                Arc::new(UInt8Array::from(std::mem::take(&mut self.prio))),
            ),
            (
                "pgn",
                Arc::new(UInt32Array::from(std::mem::take(&mut self.pgn))),
            ),
            (
                "src",
                Arc::new(UInt8Array::from(std::mem::take(&mut self.src))),
            ),
            (
                "dst",
                Arc::new(UInt8Array::from(std::mem::take(&mut self.dst))),
            ),
            ("data", Arc::new(self.data.finish())),
            (
                RAW,
                Arc::new(StringArray::from(std::mem::take(&mut self.raw))),
            ),
        ];
        let fields: Vec<Field> = arrays
            .iter()
            .map(|(n, a)| match *n {
                T => Field::new(T, time_type(), true),
                _ => Field::new(*n, a.data_type().clone(), true),
            })
            .collect();
        let batch = RecordBatch::try_new(
            Arc::new(Schema::new(fields)),
            arrays.into_iter().map(|(_, a)| a).collect(),
        )
        .map_err(|e| err(ErrorKind::Internal, format!("NMEA 2000 frames: {e}")))?;
        self.sink.append(batch)
    }
}

/// Whether most of these 29-bit identifiers, out of `frames` frames, are messages of the
/// NMEA 2000 range that canboat's database names. J1939 (trucks, engines) uses the same
/// identifiers with other PGNs, almost all below that range.
pub(crate) fn is_nmea2000(ids: &[u32], frames: usize) -> bool {
    const FIRST: u32 = 0x1F000;
    let db = Database::embedded(Units::Si);
    let known = ids
        .iter()
        .map(|id| canboat::codec::can_id::decompose(*id).1)
        .filter(|pgn| *pgn >= FIRST && db.first_pgn(*pgn).is_some_and(|p| p.fallback != Some(true)))
        .count();
    known > 0 && known * 2 > frames
}

/// The decoded messages of a capture, one stream per PGN: canboat's `Decoder` loop, counting
/// for the notes what it only logs: fast-packet frames that end up in no message, and frames
/// or messages it refuses.
pub(crate) struct Messages {
    db: &'static Database,
    /// One per bus: two buses may use the same source addresses.
    reassemblers: Vec<(Option<String>, Reassembler)>,
    rows: Rows,
    pgns: BTreeMap<u32, u64>,
    decoded: BTreeMap<u32, u64>,
    /// Per fast-packet PGN: its frames, and the frames its complete messages took.
    fast: BTreeMap<u32, (u64, u64)>,
    refused: u64,
    first_refusal: Option<String>,
    unit_notes: BTreeMap<&'static str, String>,
}

impl Messages {
    /// `first_index` numbers the first stream's file.
    pub fn new(out: &Path, first_index: usize) -> Self {
        Self {
            db: Database::embedded(Units::Si),
            reassemblers: Vec::new(),
            rows: Rows::new(out, first_index),
            pgns: BTreeMap::new(),
            decoded: BTreeMap::new(),
            fast: BTreeMap::new(),
            refused: 0,
            first_refusal: None,
            unit_notes: BTreeMap::new(),
        }
    }

    /// The dataset number of a stream created after these.
    pub fn next_index(&self) -> usize {
        self.rows.next_index()
    }

    fn refuse(&mut self, e: &dyn std::fmt::Display) {
        self.refused += 1;
        self.first_refusal.get_or_insert_with(|| e.to_string());
    }

    /// Adds a frame; `interface`, when the capture names its buses, becomes a column.
    pub fn push(&mut self, f: Frame, interface: Option<&str>) -> Result<()> {
        let db = self.db;
        *self.pgns.entry(f.pgn).or_default() += 1;
        let packet_type = match db.first_pgn(f.pgn).or_else(|| db.fallback_pgn(f.pgn)) {
            Some(p) if p.packet_type == PacketType::Fast => FramePacketType::Fast,
            Some(p) if p.packet_type == PacketType::Single => FramePacketType::Single,
            _ => FramePacketType::Other,
        };
        let (pgn, fragment) = (
            f.pgn,
            packet_type == FramePacketType::Fast && f.data.len() <= 8,
        );
        if fragment {
            self.fast.entry(pgn).or_default().0 += 1;
        }
        let bus = match self
            .reassemblers
            .iter()
            .position(|(i, _)| i.as_deref() == interface)
        {
            Some(i) => i,
            None => {
                self.reassemblers
                    .push((interface.map(str::to_string), Reassembler::new()));
                self.reassemblers.len() - 1
            }
        };
        let assembled = match self.reassemblers[bus].1.push(f, packet_type) {
            Reassembled::PassThrough(f) => f,
            Reassembled::Complete(f) => {
                // A fast packet of n bytes takes 1 + n / 7 frames.
                if fragment {
                    self.fast.entry(pgn).or_default().1 += 1 + f.data.len() as u64 / 7;
                }
                f
            }
            Reassembled::Partial => return Ok(()),
            Reassembled::Error(e) => {
                self.refuse(&e);
                return Ok(());
            }
        };
        let m = match db.decode(&assembled) {
            Ok(m) => m,
            Err(e) => {
                self.refuse(&e);
                return Ok(());
            }
        };
        let t = m.timestamp.as_deref().and_then(timestamp_ns).unwrap_or(0);
        *self.decoded.entry(m.pgn).or_default() += 1;
        if !self.unit_notes.contains_key(m.id)
            && let Some(u) = units(&m)
        {
            self.unit_notes.insert(m.id, u);
        }
        let mut row = row(&m);
        if let Some(i) = interface {
            row.insert("interface".into(), i.into());
        }
        self.rows
            .push(m.id, &format!("PGN {}", m.pgn), "nmea2000", t, row)
    }

    /// The streams, and the notes on what is in none of them.
    pub async fn finish(self, out: &Path) -> Result<Extraction> {
        let mut extraction = self.rows.finish(out).await?;
        for s in &mut extraction.streams {
            if let Some(u) = self.unit_notes.get(s.name.as_str()) {
                s.notes.push(u.clone());
            }
        }
        let not_decoded: Vec<String> = self
            .pgns
            .iter()
            .filter(|(pgn, _)| !self.decoded.contains_key(pgn))
            .map(|(pgn, n)| format!("{pgn} ({n})"))
            .collect();
        if !not_decoded.is_empty() {
            extraction.notes.push(format!(
                "frames of PGNs not decoded, kept in stream {FRAMES}: {}",
                not_decoded.join(", ")
            ));
        }
        let left: Vec<(u32, u64)> = self
            .fast
            .iter()
            .filter(|(_, (n, used))| n > used)
            .map(|(pgn, (n, used))| (*pgn, n - used))
            .collect();
        if !left.is_empty() {
            let total: u64 = left.iter().map(|(_, n)| n).sum();
            let by_pgn: Vec<String> = left.iter().map(|(pgn, n)| format!("{pgn} ({n})")).collect();
            extraction.notes.push(format!(
                "{total} fast-packet frame(s) in no message (frames missing or repeated), by PGN: {}",
                by_pgn.join(", ")
            ));
        }
        if let Some(first) = self.first_refusal {
            extraction.notes.push(format!(
                "{} frame(s) or message(s) canboat refused, first: {first}",
                self.refused
            ));
        }
        Ok(extraction)
    }
}

pub(crate) async fn read(path: &Path, out: &Path) -> Result<Extraction> {
    let bytes = std::fs::read(path).map_err(crate::sink::io_err(path.display()))?;
    let text = String::from_utf8_lossy(&bytes);
    // The format of the first line that is not a comment, as canboat detects it.
    let mut format: Option<InputFormat> = None;
    // Each frame with its line; the other lines go to the stream `raw`.
    let (mut frames, mut lines) = (Vec::new(), Vec::new());
    let mut other = RawRecords::default();
    for (i, line) in text.lines().enumerate() {
        let (number, l) = (i as u64 + 1, line.trim());
        if l.is_empty() {
            continue;
        }
        if l.starts_with('#') {
            other.line(None, number, "comment", line);
            continue;
        }
        let f = *format
            .get_or_insert_with(|| canboat::codec::line::detect(l).unwrap_or(InputFormat::Plain));
        match canboat::codec::line::parse(f, l) {
            Ok(Some(frame)) => {
                frames.push(frame);
                lines.push(line);
            }
            Ok(None) => other.line(None, number, "no frame", line),
            Err(_) => other.line(None, number, "unread", line),
        }
    }
    if frames.is_empty() {
        return Err(err(
            ErrorKind::RecordingUnreadable,
            format!("{}: no NMEA 2000 frame in it", path.display()),
        ));
    }

    let mut raw = Raw {
        sink: StreamSink::new(out, 0, FRAMES, "nmea2000", "nmea2000"),
        t: Vec::new(),
        prio: Vec::new(),
        pgn: Vec::new(),
        src: Vec::new(),
        dst: Vec::new(),
        data: ListBuilder::new(UInt8Builder::new()),
        raw: Vec::new(),
    };
    raw.sink.meta.decoded = true;
    for (f, line) in frames.iter().zip(&lines) {
        raw.push(f, line)?;
    }
    raw.flush()?;

    let mut messages = Messages::new(out, 1);
    for f in frames {
        messages.push(f, None)?;
    }
    let raw_index = messages.next_index();
    let mut extraction = messages.finish(out).await?;
    if let Some(meta) = raw.sink.finish(out)? {
        extraction.streams.insert(0, meta);
    }
    extraction
        .notes
        .extend(other.note("line(s) not read as frames"));
    extraction
        .streams
        .extend(other.finish(out, raw_index, "nmea2000")?);
    Ok(extraction)
}

#[cfg(test)]
mod tests {
    use super::*;
    use datafusion::arrow::array::{Array, AsArray};
    use datafusion::arrow::datatypes::Float64Type;

    fn stream(out: &Path, x: &Extraction, name: &str) -> RecordBatch {
        let meta = x.streams.iter().find(|s| s.name == name).unwrap();
        let file = std::fs::File::open(out.join(&meta.dataset)).unwrap();
        let reader =
            parquet::arrow::arrow_reader::ParquetRecordBatchReader::try_new(file, 1 << 20).unwrap();
        let batches: Vec<RecordBatch> = reader.map(|b| b.unwrap()).collect();
        datafusion::arrow::compute::concat_batches(&batches[0].schema(), &batches).unwrap()
    }

    #[test]
    fn timestamps() {
        assert_eq!(
            timestamp_ns("2020-08-22T13:52:36.950Z"),
            Some(1_598_104_356_950_000_000)
        );
        assert_eq!(
            timestamp_ns("2011-11-24-22:42:04.388"),
            Some(1_322_174_524_388_000_000)
        );
        assert_eq!(timestamp_ns("13:52:36.950"), None);
    }

    /// Lines of canboat's samples/susteranna2020.raw: a wind message, and a B&G
    /// fast-packet message in 7 frames.
    #[tokio::test]
    async fn frames_and_decoded_messages() {
        let capture = "# PLAIN capture\n\
            2020-08-22T13:52:36.950Z,2,130306,33,255,8,b7,3a,04,28,9e,fa,ff,ff\n\
            2020-08-22T13:52:36.950Z,3,130824,27,255,8,a0,2e,7d,99,37,21,fa,3f\n\
            2020-08-22T13:52:36.950Z,3,130824,27,255,8,a1,38,21,34,04,7e,20,a9\n\
            2020-08-22T13:52:36.950Z,3,130824,27,255,8,a2,01,7c,20,00,00,32,21\n\
            2020-08-22T13:52:36.950Z,3,130824,27,255,8,a3,c0,e5,33,21,c5,22,3a\n\
            2020-08-22T13:52:36.950Z,3,130824,27,255,8,a4,21,00,00,1d,21,00,00\n\
            2020-08-22T13:52:36.950Z,3,130824,27,255,8,a5,50,21,61,96,51,21,ce\n\
            2020-08-22T13:52:36.950Z,3,130824,27,255,8,a6,08,52,21,32,f7,ff,ff\n\
            not a frame\n";
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("boat.raw");
        std::fs::write(&path, capture).unwrap();
        let out = dir.path().join("out");
        std::fs::create_dir_all(out.join("data")).unwrap();
        let x = read(&path, &out).await.unwrap();
        let names: Vec<&str> = x.streams.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(names, ["frames", "windData", "bGKeyValueData", "raw"]);
        assert_eq!(stream(&out, &x, FRAMES).num_rows(), 8);

        let w = stream(&out, &x, "windData");
        let f = |c: &str| {
            w.column_by_name(c)
                .unwrap()
                .as_primitive::<Float64Type>()
                .value(0)
        };
        // 1082 × 0.01 m/s and 40488 × 0.0001 rad, exact (canboat's JSON rounds them).
        assert_eq!(
            (f("windSpeed"), f("windAngle")),
            (1082.0 * 0.01, 40488.0 * 0.0001)
        );
        assert_eq!(
            w.column_by_name("reference")
                .unwrap()
                .as_string::<i32>()
                .value(0),
            "Apparent"
        );
        let meta = x.streams.iter().find(|s| s.name == "windData").unwrap();
        assert_eq!(
            (meta.type_.as_str(), meta.notes[0].as_str()),
            ("PGN 130306", "units: windSpeed [m/s], windAngle [rad]")
        );

        let bg = stream(&out, &x, "bGKeyValueData");
        assert_eq!(bg.num_rows(), 1, "seven frames, one message");
        assert!(!bg.column_by_name("list").unwrap().is_null(0));
        assert_eq!(
            x.notes,
            ["2 line(s) not read as frames, kept in stream raw: comment 1, unread 1"]
        );
        // Each frame keeps its line.
        let f = stream(&out, &x, FRAMES);
        let raw = f.column_by_name(RAW).unwrap().as_string::<i32>();
        assert_eq!(
            raw.value(0),
            "2020-08-22T13:52:36.950Z,2,130306,33,255,8,b7,3a,04,28,9e,fa,ff,ff"
        );
    }

    /// The same message, then another with its frame 3 lost: its 6 frames make no message.
    #[tokio::test]
    async fn fast_packet_frames_in_no_message() {
        let mut capture = String::new();
        for seq in ['a', 'c'] {
            for (i, rest) in [
                "2e,7d,99,37,21,fa,3f",
                "38,21,34,04,7e,20,a9",
                "01,7c,20,00,00,32,21",
                "c0,e5,33,21,c5,22,3a",
                "21,00,00,1d,21,00,00",
                "50,21,61,96,51,21,ce",
                "08,52,21,32,f7,ff,ff",
            ]
            .iter()
            .enumerate()
            {
                if seq == 'c' && i == 3 {
                    continue;
                }
                capture.push_str(&format!(
                    "2020-08-22T13:52:36.950Z,3,130824,27,255,8,{seq}{i},{rest}\n"
                ));
            }
        }
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("boat.raw");
        std::fs::write(&path, capture).unwrap();
        let out = dir.path().join("out");
        std::fs::create_dir_all(out.join("data")).unwrap();
        let x = read(&path, &out).await.unwrap();
        assert_eq!(stream(&out, &x, "bGKeyValueData").num_rows(), 1);
        assert_eq!(
            x.notes,
            [
                "6 fast-packet frame(s) in no message (frames missing or repeated), by PGN: 130824 (6)"
            ]
        );
    }
}
