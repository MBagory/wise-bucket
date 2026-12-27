# 0048. A table of findings, to read a fleet

**Date:** 2026-12-27 · **Status:** Proposed (extends [0046](0046-notes-lead-with-what-few-peers-share.md))

## Context

Notes suit one recording. For 1,252 flights they are 905,000 characters, and the `sql` tool returns 60 KB at a time, so an agent asked about a fleet reads some of them, or searches them for words it thinks of. In 5 benchmark runs, it caught an attitude estimate frozen in 2 flights once. The notes are also short by design: "and 3 more" says that something is left out, not what.

## Decision

- **A table `findings`**, one row per fact and recording: `kind`, `stream`, `what`, `detail`, `t`, `seconds`, `n`, `in_peers`, `peers`, `compared_with`.
- **The same facts and counts as the notes** ([0046](0046-notes-lead-with-what-few-peers-share.md)), none left out: those most peers share are rows too.
- **`what` has the same words in every recording** (a message without its numbers, a field, a mode), so `GROUP BY kind, stream, what` turns a fleet into one row per fact.
- **The busiest moments are rows too** (kind `busiest`): in the notes they were mostly noise, here they cost nothing until asked for.
- **The recipe leaves out what more than half of the peers share, errors excepted,** as the notes do: without that exception it missed 11 of the 22 known failures of the ALFA planes, whose own error message is in most flights.
- **No score and no verdict.** `in_peers` and `peers` are counts; the order is the query's, so the engineer can see it.
- **Made at query time,** like the notes: no other copy to keep right.
- The notes point to it for what they leave out.

## Alternatives

- **A ranked list of unusual recordings:** on UAV-SEAD, sorting by the highest speed did as well as a score built for it (86% of the first 50 labelled, against 76%), and a rank hides its reason.
- **Longer notes:** cut at the limit of a cell, and unreadable by the thousand.
- **Measured values as findings** (a speed far from the peers'): 99.6% of the flights have one. They stay in `metrics`.

## Consequences

- Grouped, the facts that at most half of the peers share are 320 rows for the 1,252 flights, 39,000 characters, and 3 more with the errors; the rare ones alone 201 rows, 25,000.
- On the [labelled recordings](../truth.md), a row that the recipe keeps points to 83 of the 103 known problems (17 by luck), against 81 for the notes (20) and 55 for those of 0.4.1 (8). It takes about 9 rows per ordinary recording. All rows together reach 87, but 29 by luck. This says nothing yet about reading a fleet, which is what the table is for.
- One more table in the tool's description.
- Whether agents find more with it is not known yet: a benchmark comes before this is accepted.
