# 0040. Events and phases

**Date:** 2026-12-08 · **Status:** Accepted (extends the notes of [0032](0032-extraction-checks-in-notes.md))

## Context

A flight or a test has parts: modes, armed or not, on the ground or airborne, and steps the engineer knows of (a gust, a payload drop). Statistics over a whole recording mix them ([0036](0036-recipes-only-for-the-dialect.md) set per-column statistics aside for that reason). ULog and ArduPilot logs record the modes and states; the engineer's parts are in no file.

## Decision

- **An event starts a phase**, which lasts until the next event of the same kind, else the recording's end.
- **File events at extraction**, kept in `recording.json`: the first value, then each change, of
  - ULog `vehicle_status.nav_state` (kind `mode`, PX4 names; `mode <n>` for values whose meaning changed across versions), `arming_state` (`armed`: 2 is armed in the old and new enums) and `vehicle_land_detected.landed` (`landed`);
  - ArduPilot `MODE` (named with the mavlink crate's mode enums for the vehicle the `firmware` property names), `ARM`, and `EV` 10, 11, 15 (`armed`) and 18, 28 (`landed`).
- **Marked ranges through `note`**, not a new tool: an `events` list on a recording target (`name`, `start`, optional `end` and `notes`; times in seconds from the recording's start or as timestamps in its `t` clock), kept in `context.toml` as `[["root:path".events]]`. Same name and start replaces a range; `remove` removes it. A range ends at its own end, else at the next range of its name, else at the recording's end.
- **An `events` table**, built at query time from both: `recording`, `kind` (`mode`, `armed`, `landed`, `marked`), `event`, `start`, `end` (of the phase), `source` (the stream, or `note`), `notes`.
- **`recordings.notes` counts the events per kind**, with up to three names (`events (table events): 5 mode (AUTO_LOITER, AUTO_TAKEOFF, AUTO_RTL)`), so the agent queries `events` only for recordings that have some. Made at query time: a marked range shows at once.
- `EXTRACTOR_VERSION` 11: every recording is extracted again.

## Alternatives

- **A `mark` tool:** one more tool description in every session (tenet 2), for what `note` already does for a target.
- **Events only, without phases:** each query would compute the next event of the same kind with a window function; the phase end is a column instead.
- **tlog events** (`HEARTBEAT` modes and arming, `EXTENDED_SYS_STATE` landing): left out until a sample with them confirms the encoding of their fields.

## Consequences

- Per-phase statistics are one join of `events` and `stream()` on `recording` and `t`.
- PX4 modes whose numbers were reused across versions are shown as numbers.
- A note on events takes about 125 characters of a recording's notes.
