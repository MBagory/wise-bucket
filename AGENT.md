# AGENT.md: context for coding agents

Concise context for AI coding agents working on this repository. Human-facing documentation lives in `docs/` and the README; the history of each decision is in `docs/decisions/` (ADRs).

## What this project is

Wise Bucket: a Rust, local, stdio **MCP server** giving an R&D engineer's AI agent access to the time-series recordings of their hardware (robots, drones, vehicles, test benches). Every recording in the engineer's data roots is extracted into a **store** (a decoded, columnar copy), and the agent computes any metric with **read-only SQL**. The **harness** (Claude Code, Cline, Kilo…) owns the LLM, API keys, budgets and the conversation loop. **Wise Bucket never calls an LLM.**

## Engineering tenets

Ranked in `docs/tenets.md`: nothing lost in decoding; point, don't conclude; frugal and efficient with the agent's context; context stays attached to the data; decode once, query fast; decision records are history, not precedent. The current truth is the code, this file and `docs/`.

## Decisions (do not revisit without the maintainer; ADR numbers point to their history)

```yaml
architecture: local stdio MCP server; the agent owns the model                          # ADR 0001
language: rust (edition 2024, MSRV 1.98)
crates: [wb-core, wb-data, wb-server]
database: none; Parquet files on disk, queried by DataFusion in-process; file locks + atomic renames between processes  # ADR 0011
store_format: one Parquet file per stream (ZSTD, page statistics, 8,192-row pages, row groups up to 128 MiB); datafusion 54.1, parquet 58, re_ros_msg 0.45 and rerun 0.45 share arrow 58: upgrade together  # ADR 0021
metrics: the agent writes SQL; extraction only runs checks (gaps, early stops, t backwards, flat streams) into notes (ADR 0032) (sql tool, wisebucket sql); locked down (SQLOptions, only store tables, 30 s, 1 GB); results capped at ~60 KB (MAX_BYTES), paging and downsampling are the agent's SQL  # ADR 0010, 0017
ingestion: background worker per MCP session; discovery every minute; child process `nice wisebucket ingest root:path`; newest first; pause under 10 GB free  # ADR 0012
formats: ROS 1 bags (rosbag1), ROS 2 bags (MCAP, .db3 incl. Humble via bundled definitions), MCAP (ROS 2, protobuf, JSON), ULog, MAVLink tlog, ArduPilot DataFlash, CAN ASC/BLF/candump (signals from a confirmed DBC; NMEA 2000 in candump recognized by its PGNs), MDF4, NMEA 0183/2000, CSV, JSON Lines, Parquet, Arrow IPC; a format ships only when an external Rust crate decodes it  # ADR 0016, 0029, 0030, 0047
readers: native rust; no Python readers; no Bagel                                       # ADR 0002
config: user TOML only (user-wide; no project layer); roots declared by the engineer; no MCP tool may add or widen roots  # ADR 0004
context: what the engineer says about recordings, in context.toml next to config.toml; `note` tool / `wisebucket note`; shown as recordings.context (map, most specific target wins); `hardware` is a key, not a column  # ADR 0025
vocabulary: "hardware", not "robot"                                                     # ADR 0008
roadmap: unordered list of possible features, not milestones                            # ADR 0014
deferred: hardware knowledge (open problems in ADR 0009), skills (ADR 0006), generated-code execution
release: v0.3.0 on GitHub Releases, built by dist (shell installer to ~/.cargo/bin; .tar.gz archives with `wisebucket` only, `wbk` linked by the installer; macOS arm64/x86_64, static Linux musl x86_64/arm64); process in CONTRIBUTING.md  # ADR 0015, 0028
platforms: linux + macos (windows via WSL2)
allocator: mimalloc on musl only (static Linux binaries); a 50M-row DISTINCT was 6x slower with musl's allocator  # ADR 0027
license: Apache-2.0
branches: gitflow; main = released (tagged vX.Y.Z), develop = default; maintainer commits and pushes on develop directly (feature/* + PR for contributors only); release/X.Y.Z, hotfix/X.Y.Z; merge commits into main  # ADR 0031, 0039
versions: semver of MCP tools, SQL tables/columns, CLI, config keys; before 1.0 breaking or feature -> minor, fixes -> patch  # ADR 0031
delivery: one step at a time; after each, the CI gate (fmt, clippy, tests, network samples, docs gen --check, cargo deny), then the next; publishing waits for the maintainer's go
```

## Invariants

- stdout of `serve` carries MCP messages only; logs go to stderr and `<state>/logs/`.
- Every user-facing error is a `WbError` with a stable `code` and a documented fix (`crates/wb-core/src/error.rs`); `docs gen` renders `docs/reference/errors.md`.
- Recordings are never modified or moved; their decoded signals live in the store (`<state>/store`), which is derived and deletable.
- The agent's SQL sees only the store's tables (`recordings`, `streams`, `properties`, `stream()`). The only MCP tool that writes is `note`, and it writes only `context.toml`; documented once in `crates/wb-data/src/tables.rs` (tool description + `docs/reference/tables.md` + a test).
- Bump `EXTRACTOR_VERSION` (`crates/wb-data/src/lib.rs`) whenever extracted output changes.
- Downloads happen only in `demo`, always SHA-256 verified against pinned values.
- Documentation is part of every change (guide, troubleshooting/FAQ, CHANGELOG), and each design change comes with an ADR (never rewritten; superseded by a new one).
- A metric is a measurement, not a cause: tools and instructions never claim causality.
- Anything written to `notes` follows `docs/notes-rules.md`.

## Layout

```
crates/wb-core     config, data roots and the walk that finds recordings, errors, fsutil (atomic writes, file locks), paths, samples
crates/wb-data     readers (mcap_reader, db3, ulog, tlog, dataflash, can, candump, mdf4, nmea0183, nmea2000, tabular, ros2 + bundled definitions), payload, raw, checks, rows (streams from JSON-like rows), columns, sink (Parquet writer), store (layout, statuses, ingest), sql (DataFusion, stream(), properties), tables, rerun
crates/wb-server   CLI (clap) + MCP server (rmcp 3.x): src/cli.rs, src/commands/*, src/mcp.rs, src/worker.rs
crates/wb-data/tests        format tests on generated fixtures (exact values), SQL lockdown
crates/wb-server/tests      acceptance tests (real binary + real MCP client); samples.rs needs the network (--ignored)
evals/crosscheck.sh         dev tool, costs tokens: Claude compares Wise Bucket's findings on a format's samples with its own; reports in evals/reports/ (ignored)
docs/              plain Markdown: guide.md, tenets.md, notes-rules.md, troubleshooting.md (with FAQ), decisions/ (ADRs), spikes/, plans/, reference/ [generated], examples/
site/              the wisebucket.io landing page (Tailwind standalone CLI, GitHub Pages, deployed from develop)  # ADR 0033
```

## Commands

```sh
cargo fmt --all && cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace                     # needs a C compiler to build
cargo run -p wisebucket -- docs gen        # after changing CLI, errors, config keys or tables
cargo tree -p wb-data -i arrow-array       # must show a single arrow version
```

## Plan

Decisions: `docs/decisions/`; possible features: ADR 0014, formats updated by ADR 0030; spike findings: `docs/spikes/`; plans: `docs/plans/`.

Status: **0.3.0** published (2026-12-06). The next step is chosen from the possible features.
