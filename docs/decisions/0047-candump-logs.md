# 0047. candump logs, read with canbus-log

**Date:** 2026-12-27 · **Status:** Accepted (updates [0030](0030-formats-of-0-2-0.md))

## Context

`candump` is how CAN is logged on Linux, and how public car and boat datasets are published. [0030](0030-formats-of-0-2-0.md) listed it as possible, without saying what it waited for. Such files end in `.log`, which Wise Bucket skipped without a word. The same format carries any CAN bus: a car's, whose signals need a DBC, or a boat's (NMEA 2000), whose messages canboat decodes.

Read on real files: [ROAD](https://zenodo.org/records/10462796) (a car, 11-bit identifiers) and [Project Haris](https://zenodo.org/records/21994503) (a ship, 1.8 GB of 29-bit identifiers) both use the layout of `candump -l`, `(1785908025.329696) can0 09F80110#A0BB70233127BC0E`. ROAD writes one anonymized identifier `FFF`, which is not a CAN identifier.

## Decision

- **Recognized** by a first line in that layout, in a `.log` or `.candump` file. Kind: `can_candump`.
- **Decoder:** `canbus-log`, for each line. Its version is pinned exactly.
- **`frames`** as for the Vector logs ([0029](0029-can-signals-from-confirmed-dbc.md)), DBC files included, plus `interface`. `channel` is the number the interface's name ends with, so that a DBC bound to a channel holds whichever bus speaks first. `rx` is empty when the log does not say.
- **NMEA 2000** is recognized bus by bus from the first 10,000 lines: more than half of its frames are messages canboat names at PGN 126976 or above. J1939 (trucks) has the same identifiers with lower PGNs, and is left to a DBC. A DBC the engineer confirmed comes first, on the channels it is for, and the notes say when it replaces canboat.
- **Nothing lost** ([0035](0035-raw-records-next-to-decoded-data.md)): a frame keeps its line in `raw`, and a line `canbus-log` refuses goes to the stream `raw`. A field added after the frame, such as a dataset's label, is counted in the notes without its value.

## Alternatives

- **`candump-parse`**, named in 0030: no CAN FD, remote or error frames, and it does not tell 11-bit identifiers from 29-bit ones.
- **`socketcan`**, the most used: it refuses to build on macOS.
- **`canboat`** alone, already a dependency: milliseconds only, no CAN FD, remote or error frames, and the interface is dropped.
- **The on-screen layout** (`can0  123   [2]  01 02`): often without times. Not read until someone has such files.

## Consequences

- The 1.8 GB ship log failed on an older fault: the columns of a decoded stream came from its first 8,192 rows. They now grow as the log is read, for every format decoded to rows (NMEA, MAVLink). Every recording is extracted again (extractor version 13).
- `canbus-log` was published on 2026-12-22 and has few users. Its candump code was read before it was added: no `unsafe`, no build script. The values are checked against python-can on real files.
- Of a frame's DLC above 8 (`_E`), only the line keeps a trace.
- PGNs are guessed to be a boat's from the traffic: a bus with fewer than half of its frames in that range, or silent in the first 10,000 lines, asks for a DBC.
