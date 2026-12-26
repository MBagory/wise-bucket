# 0046. Notes lead with what few peers share

**Date:** 2026-12-26 · **Status:** Proposed (would update [0032](0032-extraction-checks-in-notes.md) and [0020](0020-abnormality-and-similarity-as-sql-recipes.md))

## Context

`recordings.notes` is what the agent reads first. Its summary quoted the first warning, the longest gap and the earliest stop of each recording, looked at alone. On 1,252 PX4 flights (UAV-SEAD), 982 notes quoted the same stream's gap and 1,132 the same kill switch message. Two flights in which the attitude estimate stopped for 14 and 24 s were detected, but their notes named only the longer gap that the other 980 notes also quote.

## Decision

- **Facts, not a summary.** Extraction keeps, per recording: streams with a gap, ending early, going backwards or constant (from the existing checks), each kind of warning or error (its text without the numbers; error codes keep theirs), and events.
- **A gap is read against the other streams.** When at least half of the periodic streams alive around it kept recording, the stream stopped; otherwise the recorder paused. Streams that stopped together are one fact.
- **Peers** are the recordings of the same format and `hardware` (`note`), else `sys_uuid`, else `ver_hw`, else the same root: the closest group with 20 recordings or more.
- **Least shared first,** each with the number of peers that have it: `rare` up to 2% of the peers (or this recording alone), at most 5; then `less rare` up to half, at most 3; the others are only counted.
- **Under 20 peers,** every fact is listed without counts, stopped streams first, at most 5.
- **Made at query time,** like the events note: the counts follow new recordings and `note` at once, and nothing is stored.
- **Nothing says "abnormal".** The instructions say that rare is not severe and that signal values are not checked.
- `EXTRACTOR_VERSION` 13: every recording is extracted again, for the kinds of messages.

## Alternatives

- **An LLM writing the notes:** breaks "Wise Bucket never calls an LLM", costs tokens per recording and changes from run to run.
- **Only a 2% cut:** on 70 ArduPilot flights where each failure was injected in 10, no failure was rare, and the notes named none of the error codes. Hence the counts and the `less rare` part.
- **Rarity of how long a gap lasts:** something always is the longest; one recording in fifty would be flagged for each stream.
- **Writing the counts at extraction:** they would be wrong after the next recording.

## Consequences

- Measured on the 1,252 flights: 24% of the notes start with `rare`; both attitude stops come first there, and first or second when the flight is the only recording. The median length without the events and metrics is unchanged (348 characters, 344 before); the longest is 853 (569 before).
- On 70 ArduPilot flights (BASiC, simulated sensor failures), the notes name the error codes of the remote control, GPS, accelerometer, gyro and compass failures (50 of 50) and nothing for the 10 barometer failures, as before.
- No agent has been run with these notes yet: that they are read better is still to be measured.
- Small groups mislead: drawn from 1,000 flights of one board, of what looks rare in the draw, 40% is shared by at most 2% of all of them when the draw has 10 flights, 63% with 20, 73% with 30, 83% with 50 and 88% with 100. Counting up to 5% of them: 58%, 83%, 93%, 97% and 99%.
- A note changes as recordings arrive: played back in date order, 390 of the 453 facts rare on arrival were still rare at the end.
- Every query costs about 0.03 s more on 1,252 recordings (0.4 s in all).
- A problem the notes' facts don't cover stays out of them: a hard landing, a motor at its limit. Those are signal values, for `metrics`.
- Formats that name no machine compare within a root, which can mix machines until the engineer names them.
