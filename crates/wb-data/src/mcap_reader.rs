//! MCAP files (alone, or as rosbag2 splits), read as a stream: chunks are
//! decompressed on the way, and the file is never loaded whole.

use std::collections::HashMap;
use std::io::Read;
use std::path::PathBuf;

use mcap::records::Record;
use mcap::sans_io::linear_reader::{LinearReadEvent, LinearReader};
use wb_core::error::{ErrorKind, Result, err};

use crate::extract::{Schema, Topics};

fn unreadable(path: &std::path::Path, e: impl std::fmt::Display) -> wb_core::WbError {
    err(
        ErrorKind::RecordingUnreadable,
        format!("{}: {e}", path.display()),
    )
}

/// Reads every message of `paths`, in order, into `topics`.
pub(crate) fn read(paths: &[PathBuf], topics: &mut Topics) -> Result<()> {
    for path in paths {
        let mut file = std::fs::File::open(path).map_err(|e| unreadable(path, e))?;
        let mut reader = LinearReader::new();
        // Per file: schema id → (name, encoding, definition), channel id → stream index.
        let mut schemas: HashMap<u16, (String, String, Vec<u8>)> = HashMap::new();
        let mut channels: HashMap<u16, usize> = HashMap::new();
        while let Some(event) = reader.next_event() {
            match event.map_err(|e| unreadable(path, e))? {
                LinearReadEvent::ReadRequest(need) => {
                    let n = file
                        .read(reader.insert(need))
                        .map_err(|e| unreadable(path, e))?;
                    reader.notify_read(n);
                }
                LinearReadEvent::Record { opcode, data } => {
                    match mcap::parse_record(opcode, data).map_err(|e| unreadable(path, e))? {
                        // The writer: `ros2`, `mcap go #(devel)`.
                        Record::Header(h) => {
                            for (key, value) in [("profile", h.profile), ("library", h.library)] {
                                if !value.is_empty() {
                                    topics.property(format!("mcap.{key}"), value);
                                }
                            }
                        }
                        Record::Schema { header, data } => {
                            schemas.insert(
                                header.id,
                                (header.name, header.encoding, data.into_owned()),
                            );
                        }
                        Record::Channel(ch) => {
                            let (type_, encoding, data) = match schemas.get(&ch.schema_id) {
                                Some((name, encoding, data)) => {
                                    (name.clone(), encoding.as_str(), data.as_slice())
                                }
                                None => (String::new(), "", &[][..]),
                            };
                            let text;
                            let schema = match encoding {
                                "ros2msg" => {
                                    text = String::from_utf8_lossy(data);
                                    Schema::Ros2(&text)
                                }
                                "ros1msg" => {
                                    text = String::from_utf8_lossy(data);
                                    Schema::Ros1(&text)
                                }
                                "protobuf" => Schema::Protobuf(data),
                                _ => Schema::None,
                            };
                            let index = topics.topic(
                                &ch.topic,
                                &type_,
                                &ch.message_encoding,
                                schema,
                                ch.metadata.get("offered_qos_profiles").map(String::as_str),
                            );
                            channels.insert(ch.id, index);
                            // The QoS is already in `streams.qos`.
                            for (key, value) in &ch.metadata {
                                if key != "offered_qos_profiles" {
                                    topics.property(format!("{}.{key}", ch.topic), value.clone());
                                }
                            }
                        }
                        // The `rosbag2` record repeats the bag summary (topics, counts,
                        // times) that `recordings` and `streams` already show.
                        Record::Metadata(m) if m.name != "rosbag2" => {
                            for (key, value) in m.metadata {
                                topics.property(format!("{}.{key}", m.name), value);
                            }
                        }
                        Record::Message { header, data } => {
                            if let Some(&index) = channels.get(&header.channel_id) {
                                topics.push(index, header.log_time as i64, &data)?;
                            }
                        }
                        _ => {}
                    }
                }
            }
        }
    }
    Ok(())
}
