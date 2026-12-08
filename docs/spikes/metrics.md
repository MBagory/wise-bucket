# Spike: precomputed metrics on the demo logs

For [ADR 0041](../decisions/0041-metrics-per-log-and-phase.md), 2026-12-08: `wisebucket metrics` (release build, macOS x86_64) on the `ulog` and `dataflash` demo sets, with the starting thresholds: evenly sampled when 99% of the intervals are within 10% of the median and none over 5 medians; catch22 from 100 values.

| Recording | Fields | Phases | catch22 | Constant | Under 100 values | Integer | Uneven | Time | File |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| `ulog/sample_px4_events.ulg` | 1,002 | 11 | 147 | 74 | 344 | 363 | 22 | 1.1 s | 329 KB |
| `ulog/sample_appended.ulg` | 280 | 3 | 89 | 108 | 0 | 52 | 27 | 0.8 s | 54 KB |
| `ulog/sample_logging_tagged_and_default_params.ulg` | 1,438 | 3 | 74 | 180 | 705 | 377 | 43 | 3.7 s | |
| `ulog/sample_log_small.ulg` | 845 | 6 | 0 | 50 | 334 | 283 | 94 | 0.9 s | |
| `ulog/sample.ulg` | 255 | 2 | 0 | 123 | 2 | 38 | 56 | 0.5 s | |
| `dataflash/test.BIN` | 370 | 1 | 0 | 0 | 200 | 169 | 1 | 3.1 s | |

Counts are over the whole log. Findings:

- **The thresholds hold:** in `sample_px4_events.ulg`, 18 streams get catch22 (`sensor_combined`, `vehicle_attitude`, `vehicle_angular_velocity`, `vehicle_local_position`, `actuator_motors`…). The uneven ones are topics the logger writes at alternating intervals (`vehicle_attitude_setpoint`, `vehicle_rates_setpoint`: about a third of the intervals more than 10% off; `vehicle_air_data`, `vehicle_magnetometer`: half), `parameters` (values sharing a time) and `trajectory_setpoint` (a gap of 37 medians).
- **Time:** about a second per recording; the 89 catch22 fields of `sample_appended.ulg` (up to 28,584 values) fit in its 0.8 s.
- **Size:** 10,958 rows in 329 KB for `sample_px4_events.ulg`, about 30 bytes per row.
- **Query time:** a peer score over five recordings on `metrics` returns in 60 ms.
