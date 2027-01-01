# Spike: proptest, TLA+ and Lean 4

**Date:** 2026-12-31 · **Outcome:** proptest adopted for the readers and pure functions; TLA+ kept for changes to the store's protocol, outside CI; Lean 4 not used.

## Question

Which of the three finds real bugs in Wise Bucket, and at what cost to keep?

## What was found

1. **proptest** (random inputs on the real code), with two properties of tenet 1: damage never loses the readable part of a file, and where a batch is cut changes nothing.
   - A cut or damaged MCAP was refused whole.
   - MCAP JSON topics took their columns from the first 8,192 messages.
   - A byte that is not ASCII after the `$` of an NMEA 0183 sentence made the reader panic.
   - `stream()` missed recordings with a `%` in their name.
   - `blf_asc` 0.2.0 loops forever in `BlfReader::parse_container` on an object of size 0: its position does not advance. Not reported upstream yet.
2. **TLA+** (every order of events, on a 70-line model of one recording and two sessions):
   - Two sessions never extract the same recording at once.
   - A failure recorded without the lock could replace another session's good extraction. Reproduced, and fixed by taking the lock.
   - Two installed versions with different `EXTRACTOR_VERSION`s delete each other's extractions, each time a session looks for recordings. Reproduced, and settled by [ADR 0049](../decisions/0049-newest-version-wins.md).
   - Extracted files are not synced before they are published: a power cut just after could leave empty files that look complete. From the code, fixed with the same ADR.
   - A query can lose its files when the recording is extracted again meanwhile. From the model, open.
3. **Lean 4:** a copy of `merge_types` was proved independent of the order of batches, while the real code still failed: Arrow's own inference disagreed with it. Most risks here are at such borders (libraries, files, processes), which a proof of our code does not cover.

## Decision

- The properties live next to the code they check, and in `crates/wb-data/src/damaged.rs` for the readers.
- A change to how sessions share the store (the open points above, for instance) is modelled in TLA+ before it is written.
