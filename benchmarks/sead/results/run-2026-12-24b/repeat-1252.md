# 1252 flights: how much do the results vary?

Runs without an answer, left out: 0.

| | Tool | Runs | Mean | Lowest to highest | Variation (CV) | Wise Bucket / LLM alone (95% interval) |
|---|---|---|---|---|---|---|
| Time | Wise Bucket | 1 | 316 s | 316 s to 316 s | – |  |
| Time | LLM alone | 2 | 676 s | 594 s to 758 s | 17% |  |
| Cost | Wise Bucket | 1 | $2.81 | $2.81 to $2.81 | – |  |
| Cost | LLM alone | 2 | $3.51 | $3.21 to $3.80 | 12% |  |
| Peak context | Wise Bucket | 1 | 232,774 tokens | 232,774 tokens to 232,774 tokens | – |  |
| Peak context | LLM alone | 2 | 286,842 tokens | 253,438 tokens to 320,246 tokens | 16% |  |

| Agreement of | Pairs | Mean | Lowest to highest |
|---|---|---|---|
| Wise Bucket with the LLM alone | 2 | 57% | 50% to 65% |
| LLM alone with itself | 1 | 50% | 50% to 50% |

| Problem | Wise Bucket runs | LLM alone runs |
|---|---|---|
| 1. Main octocopter lacks thrust margin and sinks at full throttle, December 2018 to March 2019 (2018-12-14/07_46_36) | 1 of 1 | 2 of 2 |
| 2. Crash: front-right thrust lost, flipped from about 3 m (2018-10-04/07_29_45) | 1 of 1 | 2 of 2 |
| 3. Crash: quad fell from nearly 5 m after losing its companion computer and vision (2023-08/2023-05-24/02_03_16) | 1 of 1 | 2 of 2 |
| 4. Crash: switched to manual with the throttle stick too low (2019-01-21/07_57_00) | 1 of 1 | 2 of 2 |
| 5. Kill switch used at about 1.3 m, then a hard impact (2019-01-30/18_34_02) | 1 of 1 | 2 of 2 |
| 7. Crash: growing roll and yaw oscillation (2018-10-27/15_51_46) | 1 of 1 | 2 of 2 |
| 9. Recurring loss of vision or companion computer in flight | 1 of 1 | 2 of 2 |
| 0. Attitude estimate freezes in flight when vision drops out (2018-10-04/07_14_51, 2019-01-18/08_16_34) | 0 of 1 | 2 of 2 |
| 6. Crash just after a takeoff without attitude estimate (2018-09-01/19_51_23) | 0 of 1 | 2 of 2 |
| 10. Quad position failsafe with a wrong or timed-out height (2022-10-22_dhl/03_51_03) | 1 of 1 | 1 of 2 |
| 11. Quad lost its companion computer and landed hard (2022-09-10/01_48_01) | 1 of 1 | 1 of 2 |
| 13. Octocopter yaw trim jumps between flights (2019-01-03, 2019-01-15) | 1 of 1 | 1 of 2 |
| 14. Quad batteries run too low, low-battery action only warns | 1 of 1 | 1 of 2 |
| 15. Quad battery current is not measured | 1 of 1 | 1 of 2 |
| 16. Logs miss data, September to December 2018 | 1 of 1 | 1 of 2 |
| 8. Flown again after that crash with a worse motor imbalance (2018-10-27/15_57_23) | 0 of 1 | 1 of 2 |
| 12. Quad blind landing, and kill switch bumped in flight (log_54) | 1 of 1 | 0 of 2 |
| 17. Battery configured with the wrong cell count (2021-10-05/15_10_10) | 0 of 1 | 1 of 2 |
| 18. Reboot with motors running after USB disconnect (2018-07-09/18_56_32) | 0 of 1 | 1 of 2 |
