//! The tables the agent can query, documented once: for the `sql` tool description,
//! `docs/reference/tables.md`, and a test against the real schemas.

/// One documented column.
pub struct ColumnDoc {
    pub name: &'static str,
    pub ty: &'static str,
    pub description: &'static str,
}

/// One documented table (or table function).
pub struct TableDoc {
    pub name: &'static str,
    pub description: &'static str,
    pub columns: &'static [ColumnDoc],
}

macro_rules! cols {
    ($( $name:literal $ty:literal $desc:literal ),* $(,)?) => {
        &[ $( ColumnDoc { name: $name, ty: $ty, description: $desc }, )* ]
    };
}

pub const TABLES: &[TableDoc] = &[
    TableDoc {
        name: "recordings",
        description: "Every recording found in the data roots, with its extraction status.",
        columns: cols![
            "recording" "text" "Identifier `root:path`, used everywhere else",
            "root" "text" "Data root name",
            "path" "text" "Path inside the root (a folder for rosbag2)",
            "kind" "text" "`rosbag2`, `mcap`, `db3`, `ulog`, `csv`, `json_lines`, `parquet`, `arrow_ipc`, `tlog`, `can_asc`, `can_blf`, `can_candump`, `ardupilot_bin`, `nmea0183`, `nmea2000`, `mdf4`, `ros1_bag`",
            "context" "map" "What the engineer said about the recording (`note` tool), key → value: `context['hardware']` is the machine; `context['dbc']` names the DBC files of CAN logs (`[<channel>=]<root:path>` separated by `;`, or `none`). For each key, the most specific target wins: the recording, then its folders, then its root",
            "status" "text" "`done`, `pending`, `extracting`, `failed`, `paused` (low disk space), `missing` (file gone, data kept), `unsupported`",
            "error" "text" "Why extraction failed",
            "size_bytes" "bigint" "Size of the recording",
            "modified" "timestamp" "Last modification of the file",
            "start" "timestamp" "First `t` over all streams; for ULog, the log header's start time; for ArduPilot, its first timed record (the UTC time of boot is `boot_utc` in `properties`)",
            "end" "timestamp" "Last `t` over all streams",
            "streams" "int" "Number of streams extracted",
            "notes" "text" "What to look at first. The facts found in the recording, the least shared first, with how many peers have each (`(in 2)`, itself included): continuous streams silent (an interval over 5× the median and over 1 s) while most others kept recording, in the middle or until the end, times when nothing was recorded, streams on and off, missing or constant, `t` going backwards, states (fields of 2 to 5 values) that change here and are constant in at least 80% of the peers, and in 10, kinds of warnings and errors logged (their numbers left out) with the time of the first, events. `rare among 1000 …`: at most 2% of the peers (never under 50); `less rare`: at most half; `also logged`: the other errors; `as in most`: only counted. Measured values are not checked. Then ULog logger dropouts and crash dumps, remarks about the extraction (a file cut or damaged, the records kept in the stream `raw`, by kind), the events, counted per kind with their first names (`events (table events): 4 mode (MANUAL, POSCTL…)`), and the metrics (`metrics (table metrics): 210 fields, whole log and 9 phases; catch22 on 64 (skipped: …)`, or `metrics pending` while they are computed): query `events` and `metrics` only for recordings that list them",
        ],
    },
    TableDoc {
        name: "streams",
        description: "One row per stream of each extracted recording: topics (ROS 1 and 2; MCAP protobuf and JSON: one column per field, `bytes` fields as their length), messages (ULog, MAVLink, ArduPilot DataFlash: one stream per message type, `PARM`, `MSG`, `ERR` and `EV` included; units in `notes`), `frames` (CAN logs: `channel` as the log numbers it, `id` (null for error frames), `extended`, `fd`, `remote`, `error`, `rx`, `dlc`, `data` as an array of bytes; candump: also `interface` (`can0`), and `pgn`, `src`, `dst`, `prio` on an NMEA 2000 bus), `sentences` (NMEA 0183: every line, `talker`, `type`, `text`, `valid` checksum) and one stream per sentence type it decodes (`GGA`, `RMC`…), NMEA 2000 `frames` (`pgn`, `src`, `dst`, `prio`, `data`) and one stream per PGN decoded, named as canboat names it (`windData`, type `PGN 130306`; fields in SI units, listed in `notes`; repeating sets as `list`), MDF4 channel groups (named by their acquisition name, else `group_<n>`: one column per channel, physical values; units in `notes`), `<dbc>/<message>` (CAN signals decoded with a confirmed DBC: `channel`, one column per signal, `<signal>_label` for value tables; units in `notes`), or `table` (CSV, JSON Lines, Parquet, Arrow IPC). ULog files also have `parameters` (`name`, `value`, `initial`: true for the values at the start of the log, false for changes during it; `system_default` and `airframe_default` are recorded only when they differ from `value`: `system_default IS NOT NULL` lists the parameters changed from their default), `logged_messages` (`level` EMERGENCY…DEBUG, `message`, `tag`), `dropouts` (`duration_ms`) and `texts` (`name`, `line`, `text`: boot console, crash dump, performance counters; filter with ILIKE, page by `line`) and `formats` (`name`, `fields` as the file declares them, `logged`: false for message types defined but never logged). ROS 2 `/rosout` `level`: 10 DEBUG, 20 INFO, 30 WARN, 40 ERROR, 50 FATAL. Decoded rows of ROS 2 and MCAP messages, MAVLink, NMEA, ASC and candump logs have `raw`, their record as the file holds it: the line, or the bytes (shown in hex; `encode(raw, 'hex')`); images, point clouds and other messages over 64 KiB keep their size only. The records that gave no row are in the stream `raw` (`position`: line number, byte offset or message number; `kind`; `text` or `bytes`).",
        columns: cols![
            "recording" "text" "`root:path`",
            "stream" "text" "Stream name, as given to `stream()`",
            "type" "text" "Message type (`sensor_msgs/msg/Imu`) or file format",
            "encoding" "text" "`cdr`, `ulog`, `table`…",
            "rows" "bigint" "Number of rows (messages)",
            "start" "timestamp" "First `t`",
            "end" "timestamp" "Last `t`",
            "decoded" "boolean" "`false` when only timing and size were kept (images, point clouds, unknown types)",
            "columns" "text" "Comma-separated column names",
            "notes" "text" "Remarks: what was left out and why, and what the extraction checks found (silences with the median interval, streams on and off, `t` going backwards, `t - t_sensor` varying by over 1 s, every float column constant or empty)",
            "qos" "text" "ROS 2 bags: the publishers' QoS in short (`reliable, volatile, depth 10`; ` | ` between publishers)",
        ],
    },
    TableDoc {
        name: "properties",
        description: "Short facts each recording states about itself: ULog info (`ver_hw` board, `ver_sw` firmware, `sys_name`, `sys_os_name`, `time_ref_utc`…), MCAP metadata records (`<record>.<key>`), the MCAP writer (`mcap.profile`, `mcap.library`) and channel metadata (`<topic>.<key>`), what a rosbag2 bag says of itself (`rosbag2.version`, `rosbag2.storage_identifier`, `rosbag2.ros_distro`…), Parquet `parquet.created_by` and key-value metadata (`parquet.<key>`), ArduPilot `VER.<field>`, `firmware` (the first `MSG` naming it) and `boot_utc` (the UTC time of boot, from the GPS), the `date` of a CAN ASC log, and the MDF4 header's `comment` and properties (`HD.<tree>/<name>`).",
        columns: cols![
            "recording" "text" "`root:path`",
            "key" "text" "Name of the fact",
            "value" "text" "Its value, as text",
        ],
    },
    TableDoc {
        name: "findings",
        description: "What the extraction checks found, one row per fact and recording, with how many similar recordings have the same: the facts `recordings.notes` chooses from, without its limit of length. Read a whole fleet by grouping it (Findings recipe). Facts, not faults: rare is not severe, and measured values are not checked (`metrics`).",
        columns: cols![
            "recording" "text" "`root:path`",
            "kind" "text" "`silent` (a continuous stream, while at least half of the others kept recording), `silent_until_end`, `error`, `warning` (kinds of logged messages), `changed` (a field of 2 to 5 values that is constant in at least 80% of the peers), `streams_silent_together`, `nothing_recorded`, `t_backwards`, `on_off`, `missing_stream` (most peers have it), `constant`, `event` (only the rare ones; all are in `events`), `busiest` (the 3 moments of 5 s in which the signals vary most, `n` = 1 for the busiest: often a landing; no peers needed)",
            "stream" "text" "The stream it is about; null when it is about all of them",
            "what" "text" "The message with its numbers left out, the field, or the mode: the same words in every recording, to group by",
            "detail" "text" "The first message as logged, the first change (`false to true`), or how many streams kept recording",
            "t" "timestamp" "When it starts; for several, the first message or change, or the longest silence",
            "seconds" "double" "How long the (longest) silence lasts",
            "n" "bigint" "How many times",
            "in_peers, peers" "bigint" "How many of the recordings compared together have this fact, and how many are compared, this one included in both. At most 2%: rare",
            "compared_with" "text" "Which recordings the peers are: `ulog recordings of the same sys_uuid`",
        ],
    },
    TableDoc {
        name: "events",
        description: "Events and the phases they start: the modes, arming and landing states a recording's files record (ULog `vehicle_status`, `vehicle_land_detected`; ArduPilot `MODE`, `ARM`, `EV`; other formats have none) and the ranges marked with `note` (kind `marked`). A phase lasts until the next event of its kind (a marked range: its own end, else the next range of its name), else the recording's end.",
        columns: cols![
            "recording" "text" "`root:path`",
            "kind" "text" "`mode`, `armed`, `landed` or `marked`",
            "event" "text" "The mode (`POSCTL`, `LOITER`; `mode <n>` when unknown), `armed` or `disarmed`, `landed` or `airborne`, or the range's name",
            "start" "timestamp" "When the event happens, in the `t` clock",
            "end" "timestamp" "End of its phase",
            "source" "text" "The stream it comes from, or `note`",
            "notes" "text" "What was said about a marked range",
        ],
    },
    TableDoc {
        name: "metrics",
        description: "Precomputed statistics of every numeric field of every stream (not `t`, `t_sensor`, `message_bytes`, `raw` or time stamps), for the whole log (`kind` null) and each phase of `events`, so peers and phases compare in one short query. Sorted by recording, stream, field, kind and start.",
        columns: cols![
            "recording" "text" "`root:path`",
            "stream" "text" "Stream name",
            "field" "text" "Column, dotted as in `stream()`",
            "kind, event" "text" "The phase, as in `events`; null for the whole log",
            "start, end" "timestamp" "The phase's (or the recording's) bounds",
            "n" "bigint" "Finite values in the scope",
            "rate_hz, dt_median, gap_max" "double" "Values per second; median and longest interval between values, in seconds",
            "min, max, mean, std, p05, p25, p50, p75, p95, p99" "double" "Statistics of the values (`std`: sample; quantiles exact, linear between ranks)",
            "evenly_sampled" "boolean" "99% of the intervals within 10% of the median, none over 5 medians",
            "mode_5 … dfa" "double" "The 22 catch22 features (`docs/decisions/0038`), on evenly sampled float fields with 100 values or more; null where a feature is undefined. Timescales (`acf_timescale`, `acf_first_min`, `ami_timescale`, `whiten_timescale`, `outlier_timing_*`…) are in samples: × `dt_median` for seconds; `median_freq` is in radians per sample",
            "catch22_skipped" "text" "Why the features are null: `integer values`, `fewer than 100 values`, `constant`, `uneven sampling: …`",
        ],
    },
    TableDoc {
        name: "stream('<name>' [, '<recording LIKE pattern>'])",
        description: "Table function: the rows of one stream across all recordings (or those whose `recording` matches the LIKE pattern). Columns are the union over recordings; missing ones are null.",
        columns: cols![
            "recording" "text" "`root:path` of the row's recording",
            "t" "timestamp" "Receive time (MCAP log time, bag timestamp), ULog `timestamp` (time since boot, shown near 1970; seconds: `date_part('epoch', t)`), the tlog record time, ArduPilot `TimeUS` plus the UTC time of boot from its first GPS fix (time since boot without one), NMEA 0183 UTC times on the date of the latest `RMC` or `ZDA`, NMEA 2000 capture times, MDF4 start time plus the group's time master, CAN frame times (ASC: the log's `date`, read as UTC, plus each frame's time; BLF: the file's start time, read as UTC, plus each frame's offset; candump: UTC as logged), or the table's time column. Nanoseconds",
            "t_sensor" "timestamp" "ROS `header.stamp`, when the message has one",
            "message_bytes" "int" "Size of each message on the wire (bags and MCAP)",
            "<field>" "any" "Message fields, nested names flattened with dots: quote them, `\"linear_acceleration.z\"`. Arrays stay arrays (`unnest`). Table files keep their own columns",
        ],
    },
];

/// SQL recipes shown to the agent: only for what the model cannot know, Wise Bucket's
/// dialect and schema (ADR 0036).
pub const RECIPES: &str = r#"- Gaps (in seconds): SELECT t, (CAST(lead(t) OVER (ORDER BY t) AS BIGINT) - CAST(t AS BIGINT)) / 1e9 AS gap_s FROM stream('/scan') WHERE recording = 'bags:run3' ORDER BY gap_s DESC NULLS LAST LIMIT 10
- Plot (about 150 bins, width = (end - start) / 150 from streams): SELECT date_bin(INTERVAL '1 second', t) AS t, min("linear_acceleration.z") AS lo, avg("linear_acceleration.z") AS mean, max("linear_acceleration.z") AS hi FROM stream('/imu') WHERE recording = 'bags:run3' GROUP BY 1 ORDER BY 1
- Per phase (seconds since its event): SELECT e.event, (CAST(s.t AS BIGINT) - CAST(e.start AS BIGINT)) / 1e9 AS since_s, s."linear_acceleration.z" FROM events e JOIN stream('/imu') s ON s.recording = e.recording AND s.t >= e.start AND s.t < e."end" WHERE e.recording = 'bags:run3' AND e.kind = 'mode' ORDER BY s.t
- Findings of a fleet, the least shared first: SELECT kind, stream, what, count(*) AS recordings, min(peers) AS peers, min(recording) AS example, min(detail) AS detail FROM findings WHERE 2 * in_peers <= peers GROUP BY kind, stream, what ORDER BY recordings, kind LIMIT 200
- Page by time window: SELECT t, "linear_acceleration.z" FROM stream('/imu') WHERE recording = 'bags:run3' AND t >= TIMESTAMP '1970-01-01T00:00:00' AND t < TIMESTAMP '2100-01-01T00:00:00' ORDER BY t"#;

/// The tables, as Markdown (`docs/reference/tables.md`).
pub fn render_reference() -> String {
    let mut out = String::from(
        "<!-- GENERATED by `wisebucket docs gen`. Do not edit by hand. -->\n\n# Tables reference\n\n\
         What the agent's `sql` tool (and `wisebucket sql`) can query. Queries are read-only `SELECT`s \
         run by DataFusion over the store; see [the guide](../guide.md#the-store-and-sql).\n",
    );
    for t in TABLES {
        out.push_str(&format!(
            "\n## `{}`\n\n{}\n\n| Column | Type | Description |\n| --- | --- | --- |\n",
            t.name, t.description
        ));
        for c in t.columns {
            out.push_str(&format!(
                "| `{}` | {} | {} |\n",
                c.name, c.ty, c.description
            ));
        }
    }
    out.push_str("\n## Recipes\n\n");
    for line in RECIPES.lines() {
        let (label, sql) = line
            .trim_start_matches("- ")
            .split_once(": ")
            .unwrap_or(("", line));
        out.push_str(&format!("- **{label}:** `{sql}`\n"));
    }
    out
}

/// The tables, compactly, for the tool description.
pub fn summary() -> String {
    let mut out = String::new();
    for t in TABLES {
        out.push_str(&format!(
            "{}: {} Columns: {}.\n",
            t.name,
            t.description,
            t.columns
                .iter()
                .map(|c| c.name)
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    out
}
