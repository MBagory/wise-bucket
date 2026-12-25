# 1252 flights: how much do the results vary?

Runs without an answer, left out: 0.

| | Tool | Runs | Mean | Lowest to highest | Variation (CV) | Wise Bucket / LLM alone (95% interval) |
|---|---|---|---|---|---|---|
| Time | Wise Bucket | 5 | 345 s | 279 s to 441 s | 23% | 48% (35% to 65%) |
| Time | LLM alone | 5 | 718 s | 593 s to 932 s | 20% |  |
| Cost | Wise Bucket | 5 | $3.05 | $2.48 to $3.82 | 16% | 79% (65% to 96%) |
| Cost | LLM alone | 5 | $3.83 | $3.41 to $4.11 | 9% |  |
| Peak context | Wise Bucket | 5 | 239,855 tokens | 196,965 tokens to 298,193 tokens | 15% | 79% (65% to 97%) |
| Peak context | LLM alone | 5 | 301,802 tokens | 267,003 tokens to 360,422 tokens | 13% |  |

| Agreement of | Pairs | Mean | Lowest to highest |
|---|---|---|---|
| Wise Bucket with the LLM alone | 25 | 43% | 27% to 60% |
| LLM alone with itself | 10 | 48% | 35% to 62% |
| Wise Bucket with itself | 10 | 48% | 32% to 58% |

The rest of an average Wise Bucket and LLM pair: 35% only in Wise Bucket's answer, 21% only in the LLM's.
Problems per answer: Wise Bucket 20.8, LLM alone 17.2.
Two answers of the same tool agree 5 points more than answers of different tools (permutation test, p = 0.024).

| Problem | Wise Bucket runs | LLM alone runs |
|---|---|---|
| 0. X8 octocopter lacks thrust margin; sinks at or near full throttle, sometimes hitting the ground hard (2018-12-14/07_46_36, 2019-01-08/08_30_41, 2019-01-09/08_32_29, 2019-01-08/09_05_30, 2019-01-15/07_40_31) | 5 of 5 | 5 of 5 |
| 1. X8 flipped from hover after losing thrust at the front-right arm and crashed (2018-10-04/07_29_45) | 5 of 5 | 5 of 5 |
| 2. Quad lost offboard link and vision, then jolted or lost thrust, flipped and fell about 5 m (2023-08/2023-05-24/02_03_16) | 5 of 5 | 5 of 5 |
| 3. X8 fell about 5 m after switching from offboard to manual with the throttle stick too low (2019-01-21/07_57_00) | 5 of 5 | 5 of 5 |
| 4. X8 lost roll and yaw control in a growing oscillation in manual mode and crashed (2018-10-27/15_51_46) | 5 of 5 | 5 of 5 |
| 12. X8 was killed in the air at about 1.4 m, with position disagreement, and fell hard (2019-01-30/18_34_02) | 5 of 5 | 4 of 5 |
| 28. Quad battery current reads near zero or is not used, so charge estimate relies on voltage alone | 5 of 5 | 4 of 5 |
| 7. Quad dropped from about 1.5 m and hit hard after throttle was cut (22_00_49) | 3 of 5 | 5 of 5 |
| 23. Low-battery warning is set too low and comes too late or never | 4 of 5 | 4 of 5 |
| 9. Octocopter hit the ground hard after vision dropped out, with frozen attitude estimate, and manual takeover (2018-10-04/07_14_51) | 3 of 5 | 4 of 5 |
| 13. Radio control loss led to a failsafe descent and hard touchdown (2018-07-23/sess012/log001) | 4 of 5 | 3 of 5 |
| 18. Recurring in-flight vision or local position dropouts, some triggering failsafe descents (2018-09-27/08_08_56, 2022-10-22_dhl/03_51_03) | 4 of 5 | 2 of 5 |
| 26. Quad batteries are repeatedly discharged too deeply (2023-08/2021-10-06/00_11_41) | 4 of 5 | 2 of 5 |
| 41. Some log dates are wrong, notably logs dated 2018-10-04 that were flown around January 2019 (2018-10-04/07_14_51) | 2 of 5 | 4 of 5 |
| 5. Other flights on 27 October 2018 showed the same motor imbalance or poor roll control as the crash (2018-10-27/15_57_23) | 3 of 5 | 2 of 5 |
| 8. Quad hit hard after throttle was cut at about 0.7 m (2023-08/2022-06-15/08_23_52) | 3 of 5 | 2 of 5 |
| 10. Attitude/position estimator freezes in flight when vision drops out (2019-01-18/08_16_34, 2018-10-04/07_14_51) | 1 of 5 | 4 of 5 |
| 24. Low-battery action on the quads is set to warn only, with no protective response | 4 of 5 | 1 of 5 |
| 25. Octocopter batteries are repeatedly discharged too deeply | 3 of 5 | 2 of 5 |
| 35. Flight logs have dropouts and data gaps, worst from September to December 2018 (2018-09-21/08_04_59) | 4 of 5 | 1 of 5 |
| 16. Vision position runs away or jumps by large distances, misleading the position estimate (2021-10-06--/12_14_56, 2023-08/2022-09-08/01_07_35, 2019-02-13/08_10_10, 2019-02-14/07_31_47) | 3 of 5 | 1 of 5 |
| 17. Quad lost companion computer or vision while landing, leading to a blind descent or hard landing (2023-08/2022-09-10/01_48_01) | 1 of 5 | 3 of 5 |
| 22. Persistent octocopter yaw imbalance between motor groups, reversing around 28 December 2018 (2019-01-03/07_45_20) | 2 of 5 | 2 of 5 |
| 15. Recurring altitude drops because the throttle stick is below hover at manual takeover (2019-01-04/08_01_09, 2018-09-10/07_33_01, 2018-11-28/08_47_22) | 0 of 5 | 3 of 5 |
| 33. Invalid rangefinder value of about 655 m leaks into the vision height | 3 of 5 | 0 of 5 |
| 36. About 194 logs failed to record or subscribe to some topics | 3 of 5 | 0 of 5 |
| 6. Flight before the 2018-10-04 flip already showed abnormal yaw or roll correction effort (2018-10-04/07_12_50) | 1 of 5 | 1 of 5 |
| 11. Estimator continuously loses about 14% of its time on 26 flights with GPS fusion | 0 of 5 | 2 of 5 |
| 14. Octocopter sank at over 2 m/s with a motor saturated and hit hard (2018-07-__/sess013/log003) | 2 of 5 | 0 of 5 |
| 19. Offboard link lost in the air on multiple flights | 1 of 5 | 1 of 5 |
| 27. Flight reached "DANGEROUS BATTERY LEVEL" (2018-07-25/sess006/log001) | 2 of 5 | 0 of 5 |
| 30. Kill switch briefly cut the motors in flight on two quad flights (log_54_2022-4-19-18-17-42, 2023-08/2021-10-05/13_00_37) | 1 of 5 | 1 of 5 |
| 32. Aircraft handled or tilted while still armed, with only the kill switch stopping the motors | 1 of 5 | 1 of 5 |
| 20. Vision position and position estimate drift more than 3 m apart on many flights | 0 of 5 | 1 of 5 |
| 21. Position estimate diverged on six May 2018 flights, showing impossible speeds | 1 of 5 | 0 of 5 |
| 29. Wrong battery cell count configured, so the pack reported 100% remaining (2023-08/2021-10-05/15_10_10) | 1 of 5 | 0 of 5 |
| 31. Kill switch is routinely used to stop motors after landing, making in-air kills easier | 1 of 5 | 0 of 5 |
| 34. USB disconnect reboots the X8 autopilot, once with motors running at about 0.5 m (2018-07-09/18_56_32) | 1 of 5 | 0 of 5 |
| 37. Octocopter autopilot memory use is very high | 1 of 5 | 0 of 5 |
| 38. Hover throttle parameter MPC_THR_HOVER is set below the actual hover throttle | 1 of 5 | 0 of 5 |
| 39. Magnetometer heading disagrees strongly with the estimator on about 30 flights (2018-12-20/08_46_30, 2019-10-09) | 1 of 5 | 0 of 5 |
| 40. Nine quad flights show a very strong magnetic field and higher hover throttle, suggesting a particular payload (2023-05-24/02_03_16, 2022-09-10/01_48_01) | 0 of 5 | 1 of 5 |
