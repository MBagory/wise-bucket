# 0041. Metrics precomputed per log and per phase

**Date:** 2026-12-08 · **Status:** Accepted (updates [0010](0010-metrics-are-sql-written-by-the-agent.md) and [0032](0032-extraction-checks-in-notes.md), reverses the per-column statistics alternative of [0036](0036-recipes-only-for-the-dialect.md); rewords [tenet 4](../tenets.md))

## Context

Every statistic was SQL the agent wrote ([0010](0010-metrics-are-sql-written-by-the-agent.md)). Comparing peers took one aggregate over every recording's stream per question, and the catch22 features ([0038](0038-catch22-features.md)) take seconds per million values: too slow to compute in a query. [0036](0036-recipes-only-for-the-dialect.md) set per-column statistics aside because statistics over a whole recording mix the phases of a test; [0040](0040-events-and-phases.md) gives the phases.

## Decision

- **Statistics of every numeric field of every stream**, for the whole log and each phase of `events`: `n`, `rate_hz`, `dt_median`, `gap_max`, `min`, `max`, `mean`, `std`, `p05`, `p25`, `p50`, `p75`, `p95`, `p99` (exact), `evenly_sampled`. Not `t`, `t_sensor`, `message_bytes`, `raw`, fields named `*stamp*`, booleans, text or lists.
- **Evenly sampled:** 99% of the intervals within 10% of the median, and none over 5 medians. The extraction checks' "periodic" (80% within 50%) is too loose for catch22.
- **catch22 on evenly sampled float fields with 100 values or more**; otherwise `catch22_skipped` gives the reason (`integer values`, `fewer than 100 values`, `constant`, `uneven sampling: …`).
- **Computed in the background**, from the store's Parquet files, by a low-priority child (`wisebucket metrics <root:path>`) once nothing waits for extraction; a new extraction comes first.
- **One file per recording**, `metrics-<hash>.parquet` next to `recording.json`, `<hash>` covering `METRICS_VERSION` and the phases: a marked range makes the metrics pending again without extracting the recording again. `metrics-<hash>.json`, written last, holds the summary; `metrics-<hash>.error.txt` a failure.
- **A `metrics` table**: one row per stream, field and scope, each repeating its phase (`kind`, `event`, `start`, `end`). Only the files of the current phases are read, and only when a query scans them.
- **`recordings.notes` says where they stand**: `metrics (table metrics): 210 fields, whole log and 9 phases; catch22 on 64 (skipped: …)`, `metrics pending` or `metrics failed: …`.
- **Tenet 4** becomes: every recording is stored again as decoded data and precalculated metrics; any other answer is SQL the agent writes.

## Alternatives

- **catch22 as a SQL function:** seconds per field in every query that uses it, under a 30 s limit.
- **Metrics in `recording.json`:** every query reads it; thousands of rows per recording would slow them all.
- **Approximate quantiles:** the values are in memory once sorted for the exact ones.

## Consequences

- Peer and per-phase comparisons are one short query on `metrics`.
- A recording's metrics take about the time to read its streams again, plus catch22 (`docs/spikes/metrics.md`).
- Statistics at other time scales or on joined streams stay SQL the agent writes.
