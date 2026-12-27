# 0046. Notes lead with what few peers share

**Date:** 2026-12-26 · **Status:** Proposed (would update [0032](0032-extraction-checks-in-notes.md) and [0020](0020-abnormality-and-similarity-as-sql-recipes.md))

## Context

`recordings.notes` is what the agent reads first. Its summary quoted the first warning, the longest gap and the earliest stop of each recording, looked at alone. On 1,252 PX4 flights (UAV-SEAD), 982 notes quoted the same stream's gap and 1,132 the same kill switch message. Two flights in which the attitude estimate stopped for 14 and 24 s were detected, but their notes named only the longer gap that the other 980 notes also quote.

A first version named what few recordings share, with rules set on these flights. A frozen test on five other sets then showed them too specific: on a swarm of ROS 2 drones, 51 of the 62 streams said to have stopped are only sent during tasks, and two robots in one folder were compared together. The rules below apply [how notes are written](../notes-rules.md) and are general: each was written down with its reason before it was measured, and none names a format or a stream.

## Decision

- **Facts, not a summary.** Extraction keeps, per recording: silent streams, those on and off, going backwards or constant, each kind of warning or error with the time of the first (its text without the numbers; error codes keep theirs), and events.
- **Only a continuous stream can fall silent.** It keeps to its median interval by number (80% of its intervals within ±50%) and by time (two thirds of its time, the longest interval left out, since a silence is no evidence that silences are usual). Arrivals at random reach 35% by number and half by time. A stream regular only while it records is `on and off`.
- **The rhythm is the sensor's, not the network's:** a stream whose every row has a `t_sensor`, and that keeps its interval on it, has its silences judged on it, placed on the clock of `t`. A late message can hide a silence or make one up. When a stream ends and when nothing was recorded stay judged on `t`, the recorder's clock. A sensor clock that is set, forward or back, is not a silence.
- **A silence needs a witness:** at least half of the other continuous streams recorded through it. When nothing was recorded, the recorder paused or the clock jumped: that time is taken out before a stream is judged.
- **A stream that ends while most others go on is silent until the end:** same rule, same rank, and a time like the others.
- **A pause of all or most streams comes before the silence of some:** nothing else was seen then.
- **`silent`, not `stopped`:** the file shows that samples are missing, not why.
- **Peers** are the recordings of the same format and `hardware` (`note`), else `sys_uuid`. When no machine is named: the same `ver_hw`, else the same root, and at least half of all their streams in common. The closest group with 50 recordings, else the widest.
- **Least shared first,** each fact with the number of peers that have it, from 2 recordings on. `rare` is at most 2% of the peers, so nothing is among fewer than 50. What is not rare goes by share, up to 20% then the rest, and by kind before the count: in a group of 50, "in 3" and "in 6" differ by chance. Facts shared by more than half are only counted.
- **Alone,** a stream silent once comes before one silent many times.
- **What the recording itself calls an error is always quoted,** whoever shares it: a failure that repeats must not vanish.
- **The longest silence is named too when most peers share it:** missing data is worth a look even when the whole fleet has it. The others are counted.
- **A state that changes here and is constant elsewhere is a fact.** Machines publish their own health, failsafe and failure flags. A state is a field that takes 2 to 5 values in the recording; its change counts when the field keeps one value in at least 80% of the peers that have it, and in at least 10: after 10 recordings without a change, it may still change in 30% of all. No name is known to the rule.
- **Short:** at most 5 facts and 400 characters, then 200 of errors, the rest counted: the `sql` tool cuts a cell at 1,500, raised from 1,000 so that no note of the 1,252 flights is cut before its events and metrics.
- **Made at query time,** like the events note: the counts follow new recordings and `note` at once, and nothing is stored.
- **Nothing says "abnormal".** The instructions say that rare is not severe and that measured values are not checked.
- `EXTRACTOR_VERSION` 14: every recording is extracted again.

## Alternatives

- **An LLM writing the notes:** breaks "Wise Bucket never calls an LLM", costs tokens per recording and changes from run to run.
- **Only a 2% cut:** on 70 ArduPilot flights where each failure was injected in 10, no failure was rare, and the notes named none of the error codes. Hence the counts and the `less rare` part.
- **A floor of 20 recordings to say rare:** drawn from 1,000 flights of one board, 63% of what looks rare among 20 is rare in all of them, 83% among 50.
- **Firmware in the choice of peers:** a problem brought by an update would look normal among the flights that have it.
- **Rarity of how long a silence lasts:** something always is the longest; one recording in fifty would be flagged for each stream.
- **Always giving the 3 busiest moments** (the 5 s where the signals vary most): 63 known events found instead of 61, but 5 of them more by luck, and 61% more times on ordinary recordings.
- **Writing the counts at extraction:** they would be wrong after the next recording.

## Consequences

Known problems the notes point to, on the [tests on labelled recordings](../truth.md), and the streams and times they name on ordinary recordings:

| Dataset | Known problems | Notes of 0.4.1 (by luck) | These rules (by luck) | Ordinary recordings |
| --- | --- | --- | --- | --- |
| ALFA (ROS 1) | 22 | 11 (0.6) | 13 (1.0) | 16 → 12 |
| BASiC (ArduPilot) | 24 | 20 (1.2) | 24 (2.7) | 16 → 8 |
| CoreSense (ROS 2) | 9 | 9 (3.2) | 9 (5.2) | 25 → 38 |
| UAV-SEAD (PX4) | 31 | 14 (2.5) | 27 (6.4) | 73 → 84 |
| ROAD (car, CAN) | 17 | 1 (0.1) | 8 (4.9) | 24 → 13 |

- ROAD was added after the rules were frozen: little is gained there beyond luck, since its attacks change values, which the notes do not read. A gap of 18 s without any message is named.
- Two lost position inputs of UAV-SEAD are named in the notes of their stream only, not of the recording any more: 15 of the 40 test flights lose one, so it is not rare among them (11 of 1,000 in the whole fleet).
- Those sets were seen while the rules were written. Six recordings of a set nobody had opened ([ForEnt](https://zenodo.org/records/24692078), a walking robot) were then read once: every silence named is in the authors' own list, but the notes point to 4 of its 44 entrapments, as those of 0.4.1 do, and they hid an outage that 4 of the 6 share. Hence the rule on shared silences. Six more, read once with that rule: every silence named is real (6 of 6), but the longest outage is missed in 4 of 6, because messages arrive unevenly. Hence the rule on `t_sensor`, which changes no result above. Its first version, on the last four, took a recorder that fell behind for a pause; the version here is corrected for that. On seven of these recordings every silence it names is real (14 of 14), but they were seen by then: no recording of the set is left to confirm it.
- More times in a note also hit more problems by luck.
- On the 1,252 flights of UAV-SEAD, 27% of the notes start with `rare`, and both attitude silences come first there. Notes are longer: 659 characters at the median without the events and metrics, 344 before.
- On the ROS 2 swarm, no stream sent only during tasks is called silent any more.
- No agent has been run with these notes yet: that they are read better is still to be measured.
- A note changes as recordings arrive.
- A problem the notes' facts don't cover stays out of them: a hard landing, a motor at its limit. Those are measured values, for `metrics`.
- A state that is wrong from start to end, or that changes in more than 20% of the peers, is not told. BASiC's barometer failures are in 17% of its flights: near that limit.
- The overlap of streams tells kinds of robot apart, not two robots of the same kind: a mixed fleet stays mixed until the engineer names them.
