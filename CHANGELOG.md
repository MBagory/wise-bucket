# Changelog

All notable changes to this project are documented in this file.
The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Added

- **CAN logs from Linux:** logs written by `candump -l` or `-L` (`.log`) are read like the Vector ones: every frame in the stream `frames`, and signals decoded with the DBC files you confirm. A log of an NMEA 2000 bus (boats) is recognized and gives one stream per message, without a DBC ([ADR 0047](https://github.com/MBagory/wise-bucket/blob/main/docs/decisions/0047-candump-logs.md)).
- **A new engineering tenet, "Point, don't conclude":** Wise Bucket chooses what to show first by a stated rule, and leaves what a finding means to the agent and the engineer ([ADR 0045](https://github.com/MBagory/wise-bucket/blob/main/docs/decisions/0045-point-dont-conclude.md)). Seven [rules for notes](https://github.com/MBagory/wise-bucket/blob/main/docs/notes-rules.md) apply it to `recordings.notes`.

### Fixed

- **Long NMEA 2000, NMEA 0183 and MAVLink logs keep every field:** a field first set after the first 8,192 messages of its stream was left out without a word, and one that is a number in some messages and a text in others made the whole recording fail. Every recording is extracted again.
- **Cut and damaged MCAP files are read up to the damage:** a file whose end was missing (a recorder stopped by a crash or a power loss) was refused whole. Its messages before the cut are now extracted, with a note, as for ROS 1 bags. Messages of a channel the file does not define are counted in the notes.
- **JSON and protobuf topics of MCAP files keep every field:** a field first set after the first 8,192 messages was left out without a word, and one whose type changed made the whole recording fail. A field that is an object or a list in some messages only becomes a text, holding JSON.
- **A damaged BLF file no longer blocks the other recordings:** one could make its reader loop until the one-hour limit. It is now stopped after a minute without a frame, and the frames before the damage are kept.
- **A garbled NMEA 0183 sentence no longer fails the recording:** a byte that is not ASCII right after the `$` stopped the reader. The sentence is now kept as written.
- **`stream()` finds recordings with a `%` in their name:** the pattern `'flights:flight%'` left out `flight%20one.ulg`.
- **Two agent sessions:** when an extraction was killed just as another session started the same recording, the failure could replace the good result.
- **Two installed versions no longer undo each other's work:** with the Claude Desktop bundle and the command line on different versions, each deleted the other's extractions and started again. The newest version now wins, and an older one asks to be updated ([ADR 0049](https://github.com/MBagory/wise-bucket/blob/main/docs/decisions/0049-newest-version-wins.md)). Versions up to 0.4.1 don't know this rule: update every one you have.
- **A power cut can't leave empty recordings in the store:** extracted files are forced to the disk before they count as done.
- **Large lidar recordings no longer fill the memory:** ROS messages over 64 KiB were held decoded, up to 8,192 of them, before being written, so the extraction of a 10 GB ROS 2 recording needed over 13 GB of memory and could be stopped by the system. It now peaks at about 0.5 GB, with the same data in the store.

## [0.4.1] - 2026-12-17

### Fixed

- **Queries over many recordings are fast:** `stream()` over a thousand recordings took minutes to plan (1,252 PX4 flights: 44 s to over 2 minutes, growing with the square of the count), even with a `WHERE recording` filter. Its recordings now form one union instead of one nested level each: the same query takes under 2 seconds.
- **The 30 s query limit is kept:** a query that was still being planned when its 30 seconds ran out kept going, and was only reported as stopped when planning ended. The `sql` and `rerun` tools and commands now answer at 30 seconds.

## [0.4.0] - 2026-12-08

Wise Bucket 0.4.0 reads ROS 1 bags, and finds the phases of a flight with their metrics already computed:

- **Every recording is extracted again.** Events, metrics and ROS 1 change what is stored, so the first agent session with 0.4.0 extracts all your recordings again, in the background, newest first. On a large store some recordings stay `pending` for a while.
- **ROS 1 bags and ROS 1 MCAP:** read with our own crate, [rosbag1](https://github.com/MBagory/rosbag1-rs), including bags a recorder never closed.
- **Events, phases and metrics:** flight modes, arming and landing become phases, and statistics plus catch22 features are computed per log and per phase.

### Added

- **Events and phases:** an `events` table lists the flight modes, arming and landing states recorded in ULog and ArduPilot logs, and the ranges you mark with `note` (`wisebucket note <recording> --event gust=154..158`). Each event starts a phase, which lasts until the next event of its kind. `recordings.notes` counts the events per kind, and a marked range shows at once ([ADR 0040](https://github.com/MBagory/wise-bucket/blob/main/docs/decisions/0040-events-and-phases.md)). Every recording is extracted again.
- **Precomputed metrics:** a `metrics` table holds statistics of every numeric field of every stream (count, rate, intervals, min, max, mean, standard deviation, quantiles), for the whole recording and each phase, plus the 22 catch22 features of evenly sampled signals. They are computed in the background after extraction, and again when a recording's phases change; `recordings.notes` says when they are ready ([ADR 0041](https://github.com/MBagory/wise-bucket/blob/main/docs/decisions/0041-metrics-per-log-and-phase.md)).
- **ROS 1 bags:** `.bag` files, and `.bag.active` files a recorder never closed, are read with [rosbag1](https://github.com/MBagory/rosbag1-rs): every topic becomes a stream, decoded from the definitions the bag stores, uncompressed, bz2 or lz4. A cut bag gives its messages up to the cut, with a note; ROS 1 channels in MCAP files are decoded too. `/rosout` warnings and errors are counted in `recordings.notes` ([ADR 0042](https://github.com/MBagory/wise-bucket/blob/main/docs/decisions/0042-ros-1-with-rosbag1.md)). Every recording is extracted again.

## [0.3.0] - 2026-12-06

Wise Bucket 0.3.0 tells the agent what is wrong with a recording, and keeps every record as it was written:

- **Every recording is extracted again.** The new checks, `raw` columns and UTC times change what is stored, so the first agent session with 0.3.0 extracts all your recordings again, in the background, newest first. There is nothing to do, but on a large store some recordings stay `pending` for a while, and `t` changes for ArduPilot and ASC logs: queries that hard-code their old times need the new ones.
- **Extraction checks:** gaps, streams that stop early, `t` going backwards, clock drift and constant streams are reported in the notes the agent reads first.
- **Records as written:** decoded rows keep their original line or bytes in a `raw` column, and records that gave no row are kept in a `raw` stream instead of being dropped.
- **UTC times** for ArduPilot logs with a GPS fix and for ASC logs.
- **Fixed:** two `stream()` calls in one query could both read the first stream, giving wrong results.

### Added

- **Extraction checks in the notes:** gaps in periodic streams, periodic streams that stop early, `t` going backwards, `t - t_sensor` drifting, and streams whose every float column is constant or empty are reported in `streams.notes`, with a summary in `recordings.notes` ([ADR 0032](https://github.com/MBagory/wise-bucket/blob/main/docs/decisions/0032-extraction-checks-in-notes.md)). Every recording is extracted again.
- **Records as written:** decoded rows of ROS 2 and MCAP messages, MAVLink, NMEA and ASC logs keep their record in a `raw` column (the line, or the bytes); the records that gave no row (comments, headers, status lines, junk bytes, rejected messages) are in the stream `raw`, counted by kind in `recordings.notes` ([ADR 0035](https://github.com/MBagory/wise-bucket/blob/main/docs/decisions/0035-raw-records-next-to-decoded-data.md)). Every recording is extracted again.
- **More facts in `properties`:** the MCAP writer (`mcap.profile`, `mcap.library`) and channel metadata, a rosbag2 bag's version, storage and ROS distribution (`rosbag2.*`), and a Parquet file's `created_by` and key-value metadata (`parquet.*`).
- [Engineering tenets](https://github.com/MBagory/wise-bucket/blob/main/docs/tenets.md): the six ranked rules the design follows.
- A website, [wisebucket.io](https://wisebucket.io): one page on what Wise Bucket does, the formats it reads and how to start ([ADR 0033](https://github.com/MBagory/wise-bucket/blob/main/docs/decisions/0033-website-on-github-pages.md)).

### Changed

- **Recipes only for Wise Bucket's dialect and schema:** the `sql` description keeps three (gaps in seconds, plot bins, paging by time window) and says how to turn `t` into numbers (`CAST(t AS BIGINT)`); the peer-score method is an agent guideline ([ADR 0036](https://github.com/MBagory/wise-bucket/blob/main/docs/decisions/0036-recipes-only-for-the-dialect.md)).
- **UTC times for ArduPilot and ASC logs:** an ArduPilot log with a GPS fix has its `t` in UTC (the UTC time of boot plus `TimeUS`), its `start` is its first timed record and `end` its last (the UTC time of boot is the property `boot_utc`); an ASC log's `t` is its `date`, read as UTC, plus each frame's time ([ADR 0034](https://github.com/MBagory/wise-bucket/blob/main/docs/decisions/0034-utc-t-for-ardupilot-and-asc-logs.md)). Every recording is extracted again.
- Rerun 0.45, for the series sent to the Rerun viewer.

### Fixed

- **NMEA 2000:** fast-packet frames that end up in no message (frames missing or repeated) and the frames or messages canboat refuses are counted in `recordings.notes`; they were only in the server log.
- **MAVLink logs:** the last bytes of a file, too few for a record, are counted in the skipped-bytes note, which now also says where the first skipped byte is.
- A recording whose extraction can't be read (written by another build of the same extractor version) is `failed`, with the reason, instead of `pending` forever.
- **Two streams in one query:** subqueries over different streams (`(SELECT count(*) FROM stream('a'))`, `(SELECT count(*) FROM stream('b'))`) read the first one's data, and a column name returned twice (`x.n`, `y.n` of a join) kept one value. Each `stream()` now reads its own, and a name returned twice takes its qualifier, in `sql` results and in the series sent to Rerun.

## [0.2.1] - 2026-11-23

### Changed

- README and banner: Wise Bucket is a Fast & Frugal MCP server for your time-series data. The README leads with five values (fast, frugal, bring your own agent, faithful, works with your viewer) and compares an agent with and without Wise Bucket.

### Security

- Dependencies updated past the RustSec advisories published since 0.2.0: the bundled SQLite (rusqlite 0.43), tokio, rmcp, zstd, rustls-webpki, webpki-roots, url and thrift.

## [0.2.0] - 2026-10-16

Wise Bucket 0.2.0 reads the logs of vehicles, test benches, drones and boats:

- **Vehicles and test benches:** CAN logs from Vector tools (ASC, BLF) and MDF4 measurement files. The first time, the agent asks you which DBC file decodes your CAN logs. From then on, every log in that folder is decoded into signals, and the raw frames stay available next to them.
- **Drones:** ArduPilot logs, alongside PX4 and MAVLink logs.
- **Boats:** NMEA 0183 and NMEA 2000 logs.
- **Robots:** MCAP files with protobuf or JSON messages, as Foxglove tools record them.

### Added

- **CAN logs:** Vector ASC and BLF logs (CANoe, CANalyzer) are extracted into one stream, `frames`: the channel as the log numbers it, the identifier, the extended, CAN FD, remote and error flags, the direction, the DLC and the payload bytes. ASC times count from the start of the measurement, whose date is in `properties`; BLF times start at the file's start time, read as UTC. Error frames and lines that are not frames (statistics, J1939 transport) are counted in `recordings.notes`, and a BLF file cut while logging keeps its valid part.
- **CAN signals from your DBC files:** the first time a CAN log has no DBC decision, its notes tell the agent to ask you: to confirm the `.dbc` found next to the log, to choose among several (and the channel for each), or where it is. The answer is recorded with `note` (key `dbc`, or `none`) on the folder or root it holds for, so later logs are decoded without asking. Each DBC message becomes a stream `<dbc>/<message>` of physical values, with units in the stream notes and value-table labels; `frames` stays, and frames no DBC decodes are counted in `recordings.notes`. Editing a DBC or the answer extracts the logs again ([ADR 0029](https://github.com/MBagory/wise-bucket/blob/main/docs/decisions/0029-can-signals-from-confirmed-dbc.md)).
- **ArduPilot DataFlash logs** (`.bin`): one stream per message type (`ATT`, `IMU`, `GPS`…), scaled as pymavlink reads them, with the log's units in `streams.notes`; `PARM` (parameters), `MSG`, `ERR` and `EV`; the firmware and the `VER` record in `properties`; error codes counted in `recordings.notes`; and the start time in UTC when the log has a GPS fix.
- **MCAP protobuf and JSON messages** are decoded: protobuf with the schema the file stores, JSON as it is; one column per field, nested messages as structs, enums by name, and `bytes` fields as their length, so images and point clouds keep their sizes only.
- **NMEA 0183 logs** (`.nmea`): every sentence in the stream `sentences`, as written, with its talker, type and checksum validity, so proprietary sentences stay queryable; the sentence types the `nmea` crate decodes also get one stream each (`GGA`, `RMC`, `GSV`…). Times are the sentences' UTC times on the date of the latest `RMC` or `ZDA`. Bad checksums and the sentence types not decoded are counted in `recordings.notes`.
- **NMEA 2000 captures** (`.raw`, canboat's PLAIN format): every frame in the stream `frames`, and one stream per message decoded with the CANboat PGN database (`windData`, `vesselHeading`…), fast-packet messages reassembled, values in SI units with each stream's units in its notes. The PGNs whose frames were not decoded are listed in `recordings.notes`.
- **MDF4 files** (`.mf4`): one stream per channel group, with physical values and units, timed from the file's start time and the group's time master; the header's comment and properties go to `properties`.

### Changed

- Building from source needs Rust 1.98.

## [0.1.1] - 2026-10-16

### Changed

- The release archives are `.tar.gz`, so the installer works on Linux systems without `xz`, such as minimal and container images ([ADR 0028](https://github.com/MBagory/wise-bucket/blob/main/docs/decisions/0028-release-archives.md)).
- `wbk` is installed as a link to `wisebucket`: the download holds one binary, and the installation takes half the space.

## [0.1.0] - 2026-10-15

### Added

- **Every recording in your data roots is extracted into a store**: a decoded, columnar copy of its signals, one table per stream, with a common nanosecond time column `t` (plus `t_sensor` from `header.stamp`, and `message_bytes`). Wise Bucket trades disk space for query speed ([ADR 0012](https://github.com/MBagory/wise-bucket/blob/main/docs/decisions/0012-trade-storage-for-query-speed.md)). Readable formats: ROS 2 bags (MCAP or SQLite `.db3`; Humble bags are decoded with bundled standard message definitions), MCAP files, PX4 ULog (with its parameters and their defaults, logged messages, logger dropouts, texts such as the boot console or a crash dump, and the message types the file defines (`formats`, with those never logged) as streams, its info in `properties`, and its start from the header), MAVLink telemetry logs (`.tlog`, one stream per message, with `system_id` and `component_id`), CSV, JSON Lines, Parquet and Arrow IPC. A format ships only when an external Rust crate decodes it ([ADR 0016](https://github.com/MBagory/wise-bucket/blob/main/docs/decisions/0016-formats-need-an-external-rust-decoder.md)). ROS 2 topics keep their publishers' QoS in short (`streams.qos`: `reliable, volatile, depth 10`). Images, point clouds, maps and video keep their timing and sizes only. A stream whose time never changes is flagged in its `notes`. ROS 1 bags, ArduPilot DataFlash logs, CAN ASC and BLF logs, and MDF4 files are listed as `unsupported`; `.bin` and `.asc` files only when their first bytes match.
- **Automatic, in the background:** while an agent session is open, new and changed recordings are found through file events and extracted, newest first, one at a time, in a low-priority child process: a file renamed into place (a finished download) at once, a file written in place once it has not changed for 5 seconds ([ADR 0018](https://github.com/MBagory/wise-bucket/blob/main/docs/decisions/0018-extraction-on-file-events.md)). Several agent windows never extract the same file twice. A deleted recording stays queryable as `missing`. Extraction pauses below 10 GB of free disk space.
- **Notes that point to problems:** `recordings.notes` counts the warnings and errors logged by ULog, ROS 2 `/rosout` and MAVLink `STATUSTEXT`, and quotes the first one; it also reports ULog logger dropouts, crash dumps and files cut or damaged. Stream notes flag ULog timestamps that are not set.
- **The `sql` tool** (and `wisebucket sql "<query>"`): read-only SQL over the tables `recordings`, `streams` and `properties` (short facts a recording states about itself, such as MCAP metadata records) and the function `stream('<name>' [, '<recording LIKE pattern>'])`, run by Apache DataFusion over Parquet files, with no database to install ([ADR 0011](https://github.com/MBagory/wise-bucket/blob/main/docs/decisions/0011-no-database.md)). Nothing is computed in advance: rates, gaps, windows, percentiles and joins are written when a question needs them ([ADR 0010](https://github.com/MBagory/wise-bucket/blob/main/docs/decisions/0010-metrics-are-sql-written-by-the-agent.md)). Queries are capped at 30 s and 1 GB; DDL, writes and file access are refused. A result holds about 60 KB of rows (or `limit` rows, `--limit` in the terminal), as arrays in the order of `columns`, with their `types`; when rows are cut, a `hint` says how to aggregate or fetch the next page, by another column when the last rows share one time. Recipes show how to plot (min, avg and max per time bin) and how to page by time window or by key ([ADR 0017](https://github.com/MBagory/wise-bucket/blob/main/docs/decisions/0017-result-size-and-paging.md)).
- **What you know about recordings:** the `note` tool (and `wisebucket note <target> key=value…`) records what the engineer says that the files don't, for a recording, a folder or a root; it shows at once in `recordings.context` (a map: `context['hardware']` is the machine), where the most specific target wins. It is kept in `context.toml`, next to the settings file, and never in the recordings.
- **The `rerun` tool** (and `wisebucket rerun "<query>"`): sends every row of a read-only query to a running Rerun viewer, with no size cap ([ADR 0019](https://github.com/MBagory/wise-bucket/blob/main/docs/decisions/0019-send-query-results-to-rerun.md)). Each timestamp column (`t`, `t_sensor`) becomes a timeline, shown as durations when it counts from boot; each numeric or boolean column a scalar series at `<entity>/<column>`. All sends go to the Rerun recording `wisebucket`.
- **Abnormal and similar recordings:** recipes for a robust z-score of one value per recording against its peers, spikes inside a recording, and the recordings closest to a reference by distribution ([ADR 0020](https://github.com/MBagory/wise-bucket/blob/main/docs/decisions/0020-abnormality-and-similarity-as-sql-recipes.md)).
- **The `server_info` tool:** the version, the store (recordings per status, size, paused), and each data root with its candidate recordings by kind (each root's scan stops after 5 seconds). Declared read-only.
- **Prebuilt binaries** for macOS (Apple Silicon and Intel) and Linux (x86_64 and arm64, static, for any distribution), and a shell installer that puts them in `~/.cargo/bin`.
- **The `wisebucket` binary** (short alias `wbk`): the MCP server over stdio (`serve`) and the command-line tool, built on DataFusion and Parquet for instant analysis.
- `setup`: asks for your recording folders (or `--yes --root name=path`), downloads nothing, and prints how to register Wise Bucket once for your user (`claude mcp add --scope user …`, or a JSON entry for other agents).
- Data roots, user-wide ([ADR 0004](https://github.com/MBagory/wise-bucket/blob/main/docs/decisions/0004-user-wide-only.md)): `roots add|list|remove|check`, include and exclude globs (a rosbag2 folder is matched through its `metadata.yaml`), overlap and symlink checks, and candidate recordings counted by kind.
- Configuration: flags > `WB_*` environment variables > user configuration > defaults, with `config show --origin` and `config path`.
- `doctor`: checks the configuration, the state directory, the store, SQL and the data roots, with error codes and documentation links.
- `demo [FORMAT…] | --all | --list`: downloads public sample recordings (ROS 2 MCAP and SQLite bags, MCAP, PX4 ULog, ArduPilot DataFlash, MAVLink tlog, CAN ASC/BLF, MDF4, Parquet; six PX4 ULogs, to compare recordings; only formats an existing Rust crate can decode) from their upstream projects at pinned commits, verifies their SHA-256, and declares them as the `demo` data root. Nothing is redistributed by this repository. Downloads time out (30 s to connect, 60 s for the server to answer, 30 min per file) with `download_failed`.
- `completions <bash|zsh|fish|elvish|powershell>` prints a completion script for the name it is invoked as (`wisebucket` or `wbk`).
- Structured errors with stable codes and documented fixes; JSON errors, in tool results and `--json` output, include the absolute `docs_url`.
- CLI: colored status glyphs and `--help` (off when piped or with `NO_COLOR`), examples in `--help`, `--json` on `config`, `roots`, `sql` and `doctor`, with errors printed as `{"error": {…}}` on stderr.
- Documentation as plain Markdown: the README with Wise Bucket's principles, the user guide (with compatible [viewers](https://github.com/MBagory/wise-bucket/blob/main/docs/guide.md#viewers)), troubleshooting and FAQ, generated references (CLI, configuration, errors, tables), [decision records](https://github.com/MBagory/wise-bucket/blob/main/docs/decisions/README.md) with the list of possible features that replaces a roadmap, and privacy notes in `SECURITY.md`.
- Tests: acceptance tests drive the real binary through a real MCP client; format tests check exact values on generated fixtures; per-format sample tests (`cargo test -p wisebucket --test samples -- --ignored`) run in a dedicated CI job per format.

[Unreleased]: https://github.com/MBagory/wise-bucket/compare/v0.4.1...HEAD
[0.4.1]: https://github.com/MBagory/wise-bucket/compare/v0.4.0...v0.4.1
[0.4.0]: https://github.com/MBagory/wise-bucket/compare/v0.3.0...v0.4.0
[0.3.0]: https://github.com/MBagory/wise-bucket/compare/v0.2.1...v0.3.0
[0.2.1]: https://github.com/MBagory/wise-bucket/compare/v0.2.0...v0.2.1
[0.2.0]: https://github.com/MBagory/wise-bucket/compare/v0.1.1...v0.2.0
[0.1.1]: https://github.com/MBagory/wise-bucket/compare/v0.1.0...v0.1.1
[0.1.0]: https://github.com/MBagory/wise-bucket/releases/tag/v0.1.0
