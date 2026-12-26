# Engineering tenets

Ranked: when two conflict, the higher one wins. Changing a tenet takes a new [decision record](decisions/README.md).

## 1. Nothing lost in decoding

Every record of a recording is decoded or kept raw, the notes count what wasn't decoded, and each format is cross-checked against its reference decoder.

*Gives up:* disk space, extraction time, longer notes. · [0035]

## 2. Point, don't conclude

Wise Bucket chooses what to show first, by a stated rule the engineer can check. It never says what a finding means: the agent may suggest causes, and the engineer concludes.

*Gives up:* ready-made diagnoses, and any claim to be neutral. · [0045]

## 3. Frugal and efficient with the agent's context

Return the least data that answers, in the fewest calls.

*Gives up:* future-proofing and backward compatibility. · [0017], [0024], [0026]

## 4. Context stays attached to the data

What the files and the engineer say about a recording sits where the agent already looks, and a missing piece is stated.

*Gives up:* slower extraction, a longer first result. · [0022], [0024], [0025]

## 5. Decode once, query fast

Every recording is stored again as decoded data and precalculated metrics; any other answer is SQL the agent writes.

*Gives up:* disk space, background computing time. · [0010], [0012], [0021], [0041]

## 6. Decision records are history, not precedent

An ADR may be edited until the release that ships it, then never again: a released ADR is a historical record. New designs are judged on these tenets, and a new ADR may update or reverse any earlier one.

*Gives up:* past decisions as an argument, and fixing a released record in place. · [0011], [0021], [0025]

## 7. Spike findings are versioned

A spike's findings are written in Markdown in [`spikes/`](spikes/) and committed with the change they inform.

*Gives up:* throwaway local notes. · [0003]

[0003]: decisions/0003-managed-postgresql.md
[0010]: decisions/0010-metrics-are-sql-written-by-the-agent.md
[0011]: decisions/0011-no-database.md
[0012]: decisions/0012-trade-storage-for-query-speed.md
[0017]: decisions/0017-result-size-and-paging.md
[0021]: decisions/0021-parquet-for-streams.md
[0022]: decisions/0022-unreadable-formats-are-listed.md
[0024]: decisions/0024-recording-context-from-the-files.md
[0025]: decisions/0025-context-from-the-engineer.md
[0026]: decisions/0026-column-types-and-ulog-formats.md
[0035]: decisions/0035-raw-records-next-to-decoded-data.md
[0041]: decisions/0041-metrics-per-log-and-phase.md
[0045]: decisions/0045-point-dont-conclude.md
