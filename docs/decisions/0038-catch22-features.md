# 0038. catch22 features from catch22-rs

**Date:** 2026-12-08 · **Status:** Accepted

## Context

Wise Bucket's statistics describe a signal's level and spread (min, max, mean, percentiles). Comparing recordings and phases also needs the signal's shape and dynamics: autocorrelation, spectrum, fluctuations, symbolic patterns. catch22 is a set of 22 such features, selected from 4,791 candidates in Lubba et al., *catch22: Canonical Time-series Characteristics*, Data Mining and Knowledge Discovery 33 (2019). The agent cannot write them in SQL.

## Decision

- **The 22 features come from [catch22-rs](https://github.com/MBagory/catch22-rs)** ([0037](0037-own-crates-as-git-dependencies.md)), `catch22::compute`, in addition to the existing statistics.
- **Only on evenly sampled signals:** the features count in samples, so uneven intervals make them meaningless. The sampling rule and the minimum length are set with the precomputed metrics.
- **A feature the signal cannot define is null** (for example `rs_range` below 40 values), never a fixed stand-in value that would read as a measurement.
- **Timescale features are in samples** (multiply by the median interval for seconds); `median_freq` is in radians per sample.
- **Values are checked in catch22-rs:** its tests compare every feature with reference values on 38 series (100 to 10,000 values, and edge cases), within 1e-9 relative.

## Alternatives

- **Features computed by the agent in SQL:** each needs an FFT, histograms or fits over the whole signal; not expressible in one query, and too slow per question.
- **A larger feature set** (hundreds of features): more columns for the agent to read, many redundant; catch22 was selected to keep the most informative ones.
- **The masked values** (`catch22::compute_masked`, fixed numbers where a feature is undefined): kept for comparison with published catch22 values, not stored.

## Consequences

- One million samples take about 2.5 s on one core: long, high-rate signals may need a cap, decided with the metrics.
- A new catch22-rs release changes values only through a new tag ([0037](0037-own-crates-as-git-dependencies.md)).
