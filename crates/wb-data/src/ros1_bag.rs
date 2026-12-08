//! ROS 1 bags, read by `rosbag1` in file order: bags never closed and cut bags read up to
//! their last whole record.

use std::collections::{BTreeSet, HashMap};
use std::path::Path;

use rosbag1::bag::{Compression, Event, Reader};
use wb_core::error::{ErrorKind, Result, err};

use crate::extract::{Schema, Topics};

/// Reads every message of the bag at `path` into `topics`.
pub(crate) fn read(path: &Path, topics: &mut Topics) -> Result<()> {
    let unreadable = |e: rosbag1::Error| {
        err(
            ErrorKind::RecordingUnreadable,
            format!("{}: {e}", path.display()),
        )
    };
    let mut bag = Reader::open(path).map_err(unreadable)?;
    topics.property("rosbag.version".into(), "2.0".into());
    if bag.header().index_pos == 0 {
        topics.note(
            "the bag was never closed (no index: the recorder stopped or is still recording): read in file order".into(),
        );
    }
    let mut streams: HashMap<u32, usize> = HashMap::new();
    let mut compressions = BTreeSet::new();
    let mut orphans = 0u64;
    loop {
        match bag.next_event() {
            Ok(None) => break,
            Ok(Some(Event::Connection(c))) => {
                let index = topics.topic(
                    &c.topic,
                    &c.type_name,
                    "ros1",
                    Schema::Ros1(&c.definition),
                    None,
                );
                streams.insert(c.id, index);
                if let Some(caller) = &c.callerid {
                    topics.property(format!("{}.callerid", c.topic), caller.clone());
                }
                if c.latching {
                    topics.property(format!("{}.latching", c.topic), "true".into());
                }
            }
            Ok(Some(Event::Chunk(c))) => {
                compressions.insert(match c {
                    Compression::Bz2 => "bz2",
                    Compression::Lz4 => "lz4",
                    _ => "none",
                });
            }
            Ok(Some(Event::Message(m))) => match streams.get(&m.conn) {
                Some(&index) => topics.push(index, m.time.nanos() as i64, m.data)?,
                None => orphans += 1,
            },
            Ok(Some(_)) => {}
            Err(rosbag1::Error::Truncated { offset }) => {
                topics.note(format!(
                    "the file ends mid-record at byte {offset} (cut, or the recorder stopped): its valid part was extracted"
                ));
                break;
            }
            Err(e @ rosbag1::Error::Corrupt { .. }) => {
                topics.note(format!(
                    "the bag is damaged ({e}): the part before was extracted"
                ));
                break;
            }
            Err(e) => return Err(unreadable(e)),
        }
    }
    if !compressions.is_empty() {
        let list: Vec<_> = compressions.into_iter().collect();
        topics.property("rosbag.compression".into(), list.join(", "));
    }
    if orphans > 0 {
        topics.note(format!(
            "{orphans} message(s) of a connection the bag does not define were skipped"
        ));
    }
    Ok(())
}
