# 0042. ROS 1 read with rosbag1

**Date:** 2026-12-08 · **Status:** Accepted (updates the ROS 1 lines of [0014](0014-possible-features-instead-of-milestones.md), [0016](0016-formats-need-an-external-rust-decoder.md) and [0030](0030-formats-of-0-2-0.md))

## Context

ROS 1 bags were listed as `unsupported`, and ROS 1 channels in MCAP kept their timing only: no Rust crate decoded ROS 1 messages from a definition read at runtime ([0016](0016-formats-need-an-external-rust-decoder.md)). `rosbag` with `rosrust` decoded them, but failed `cargo deny` and panicked on cut bags ([spike](../spikes/ros1-reuse.md)). Many robots still run ROS 1, and their crashed recordings are left as `.bag.active` files.

## Decision

- ROS 1 bags (`.bag`, and `.bag.active`) are read with [rosbag1](https://github.com/MBagory/rosbag1-rs), our own crate ([0037](0037-own-crates-as-git-dependencies.md)), tested against ROS Noetic's own deserializer. ROS 1 channels in MCAP (`ros1msg` schemas) are decoded the same way.
- Bags are read in file order, without their index: a bag never closed and a cut bag give their messages up to the last whole one, with a note.
- Messages map to Arrow like ROS 2 ones (structs, every array a list), with ROS 1's types: `byte` is Int8, `char` UInt8, `time` and `duration` are structs of `secs` and `nsecs` (`uint32` and `int32`). `t_sensor` is `header.stamp`, `t` the receive time.
- `rosgraph_msgs/Log` streams count WARN, ERROR and FATAL in `recordings.notes`; `/rosout_agg` repeats `/rosout`, so it is counted only without it.
- `properties` keep each topic's `callerid` and `latching`, and `rosbag.compression`.
- `deny.toml` allows `bzip2-1.0.6`, the license of `libbz2-rs-sys`, rosbag1's bz2 decoder in Rust.

## Alternatives

- **`rosbag` and `rosrust`:** fail `cargo deny` (rosrust's network stack) and panic on cut bags.
- **Rewriting ROS 1 payloads as CDR for `re_ros_msg`:** no new decoding code in Wise Bucket, but `time`, `char` and `Header.seq` would change, and every message would be copied and decoded twice.
- **`time` as a timestamp column:** easier to query, but not the field ROS 1 wrote; `t_sensor` already gives `header.stamp` as a timestamp.

## Consequences

- ROS 1 bags count among the formats; `unsupported` has no format left, and stays for the next one.
- Every recording is extracted again (`EXTRACTOR_VERSION` 12).
- A change to the decoder is a rosbag1 release first, then a tag bump here.
