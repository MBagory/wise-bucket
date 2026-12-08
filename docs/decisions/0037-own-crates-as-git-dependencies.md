# 0037. Our own crates as tagged git dependencies

**Date:** 2026-12-08 · **Status:** Accepted

## Context

Two pieces of Wise Bucket are useful beyond it: the catch22 features and, next, a ROS 1 message decoder ([0016](0016-formats-need-an-external-rust-decoder.md) ships a format only when a crate decodes it). Each gets its own public, Apache-2.0 repository, with its own tests, CI and releases: [catch22-rs](https://github.com/MBagory/catch22-rs) and rosbag1-rs.

## Decision

- **Wise Bucket depends on each such crate as a Cargo git dependency pinned to a release tag**, for example `catch22 = { git = "https://github.com/MBagory/catch22-rs", tag = "v0.1.0" }`. `Cargo.lock` records the commit.
- `deny.toml` lists each repository under `allow-git`; any other git source stays denied.
- A change to the crate is tagged in its repository first; Wise Bucket then moves the `tag`.
- To change both at once, a `[patch]` in the parent folder's `.cargo/config.toml` points at a local clone ([CONTRIBUTING](../../CONTRIBUTING.md#development-setup)).

## Alternatives

- **Git submodules under `crates/`:** one tree for both, but clones need `--recursive`, every CI and release checkout needs `submodules`, and each change needs a second commit to move the submodule. Cargo already pins the commit.
- **crates.io versions:** the usual form for a library, and possible later (the line becomes `catch22 = "0.1"`). Not needed now: Wise Bucket ships binaries ([0028](0028-release-archives.md)), not crates.
- **Code inside the workspace:** no reuse outside Wise Bucket, and no separate license or releases.

## Consequences

- Builds fetch these crates from GitHub, as others from crates.io.
- Moving to a new tag is a manual change.
