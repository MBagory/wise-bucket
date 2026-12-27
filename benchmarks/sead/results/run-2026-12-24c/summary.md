# UAV-SEAD: each tool vs the LLM alone

## 1252 flights

| Tool | Runs (errors) | Time | vs alone | Peak ctx | vs alone | Work ctx | vs alone | Cost | vs alone |
|---|---|---|---|---|---|---|---|---|---|
| agent-alone | 5 (0) | 692 s | 100% | 290k | 100% | 271k | 100% | $4.01 | 100% |
| wisebucket | 5 (0) | 300 s | 43% | 236k | 81% | 221k | 82% | $2.93 | 73% |

Wise Bucket's one-time indexing of these flights, not in its time above: 1893 s.

| Compared with the LLM alone | Found by both | Only the LLM alone | Only this one | Agreement | Relative recall: LLM alone | Relative recall: this one |
|---|---|---|---|---|---|---|
| wisebucket, rep 0 | 9 | 3 (3 not checked) | 4 (4 not checked) | 56% (9 of 16) | 75% (12 of 16) | 81% (13 of 16) |
| wisebucket, rep 1 | 13 | 1 (1 not checked) | 2 (2 not checked) | 81% (13 of 16) | 88% (14 of 16) | 94% (15 of 16) |
| wisebucket, rep 2 | 7 | 3 (3 not checked) | 9 (9 not checked) | 37% (7 of 19) | 53% (10 of 19) | 84% (16 of 19) |
| wisebucket, rep 3 | 11 | 3 (3 not checked) | 5 (5 not checked) | 58% (11 of 19) | 74% (14 of 19) | 84% (16 of 19) |
| wisebucket, rep 4 | 10 | 2 (2 not checked) | 4 (4 not checked) | 62% (10 of 16) | 75% (12 of 16) | 88% (14 of 16) |

Problems, wisebucket, rep 0:

| id | Found by | Problem | Checked in the raw logs |
|---|---|---|---|
| 0 | both | Vision dropout and attitude freeze or manual takeover ended in hard impact (2018-10-04/07_14_51) | – |
| 1 | both | Lost front-right arm thrust, flipped and crashed (2018-10-04/07_29_45) | – |
| 2 | both | Loss of control from growing roll/yaw divergence, crashed (2018-10-27/15_51_46, 15_57_23) | – |
| 3 | both | Took over from offboard with low throttle and fell (2019-01-21/07_57_00) | – |
| 4 | both | GPS/vision position disagreement, killed in air and fell (2019-01-30/18_34_02) | – |
| 5 | both | Offboard/companion link dropped, then fell from about 5 m (2023-08/2023-05-24/02_03_16) | – |
| 6 | only tool | Hard landing after losing RC link (2018-07-23/sess012/log001) | not checked |
| 7 | both | Octocopters run out of lift at full throttle and sink (2018-12-14/07_46_36, 2019-01-08/08_30_41, 2019-01-08/09_05_30, 2019-01-09/08_32_29) | – |
| 8 | both | Octocopter batteries run too low; low-battery warnings inadequate | – |
| 9 | only tool | 2021–23 quad over-discharges packs; no current sensing, warning-only action | not checked |
| 10 | only LLM | Attitude estimate froze for 14 s as vision dropped, then recovered (2019-01-18/08_16_34) | not checked |
| 11 | both | Vision position unreliable: drifts, jumps or drops out versus estimate (2019-02-13/08_10_10, 2019-02-14/07_31_47) | – |
| 12 | only LLM | Offboard link and local position lost in flight | not checked |
| 13 | only LLM | Low throttle at takeover or landing caused other hard drops (22_00_49, 2023-08/2022-06-15/08_23_52, 2018-11-28/08_47_22) | not checked |
| 14 | only tool | Invalid rangefinder value 655.34 m leaks into vision height | not checked |
| 15 | only tool | Logging dropouts and unrecorded topics (2018-09-21/08_04_59) | not checked |

Problems, wisebucket, rep 1:

| id | Found by | Problem | Checked in the raw logs |
|---|---|---|---|
| 0 | both | Octocopter runs out of thrust and sinks at high or full throttle, sometimes hitting hard (2018-07-__/sess013/log003, 2018-12-14/07_46_36, 2019-01-08/08_30_41, 2019-01-09/08_32_29, 2019-01-03/07_45_20) | – |
| 1 | both | Estimator freezes attitude and position in flight after vision stops (2018-10-04/07_14_51, 2019-01-18/08_16_34) | – |
| 2 | both | Low-battery warning late or absent; packs flown deeply discharged (2023-08/2021-10-06/00_11_41) | – |
| 3 | both | Quad current sensor reads near zero, making capacity figures unreliable | – |
| 4 | both | Octocopter flipped from about 3 m and crashed (2018-10-04/07_29_45) | – |
| 5 | both | Quad lost vision and companion link, then flipped and fell (2023-05-24/02_03_16, 2022-09-10/01_48_01) | – |
| 6 | both | Fall after pilot took over with throttle stick at zero (2019-01-21/07_57_00) | – |
| 7 | both | Loss of roll and yaw control with motors at limits, ending hard (2018-10-27/15_51_46) | – |
| 8 | both | Motors killed in flight at about 1.4 m (2019-01-30/18_34_02) | – |
| 9 | both | Radio loss triggered automatic descent ending in impact (2018-07-23/sess012/log001) | – |
| 10 | only LLM | Throttle cut at 1.5 m (22_00_49) | not checked |
| 11 | only tool | Vision position jumps or drifts by large distances (2019-02-13/08_10_10, 2019-02-14/07_31_47, 2021-10-06--/12_14_56, 2023-08/2022-09-08/01_07_35) | not checked |
| 12 | only tool | Vision height glitches to −655.33 m during quad landings | not checked |
| 13 | both | Aircraft tilted or handled while still armed after kill switch | – |
| 14 | both | Logging dropouts and missing data, worst September to December 2018 | – |
| 15 | both | Some log folder dates are wrong (2018-10-04/07_14_51) | – |

Problems, wisebucket, rep 2:

| id | Found by | Problem | Checked in the raw logs |
|---|---|---|---|
| 0 | both | X8 octocopter runs short of thrust, sinking at full throttle with hard impacts (2018-12-14/07_46_36, 2019-01-08/08_30_41, 2019-01-08/09_05_30, 2019-01-09/08_32_29, 2019-01-15/07_40_31) | – |
| 1 | both | X8 flipped and crashed after losing front-right thrust (2018-10-04/07_29_45, 07_12_50) | – |
| 2 | both | Quad flipped and fell about 5 m (2023-08/2023-05-24/02_03_16) | – |
| 3 | both | Switched to manual with zero throttle; X8 fell and hit hard (2019-01-21/07_57_00) | – |
| 4 | both | Growing roll and yaw oscillation ending in a crash (2018-10-27/15_51_46) | – |
| 5 | both | Throttle cut in manual at low height, hard ground impact (22_00_49) | – |
| 6 | only tool | Pilot cut throttle at 0.7 m, hard impact (2023-08/2022-06-15/08_23_52) | not checked |
| 7 | only LLM | Height drops at manual takeover because throttle stick was below hover | not checked |
| 8 | both | Low-battery protection inadequate; flights run batteries deeply low (2018-07-25/sess006/log001) | – |
| 9 | only LLM | Visual tracking position runaway (2021-10-06--/12_14_56, 2023-08/2022-09-08/01_07_35) | not checked |
| 10 | only tool | Position estimate diverged to impossible speeds, 24–26 May 2018 | not checked |
| 11 | only LLM | Lost companion computer led to a hard landing (2023-08/2022-09-10/01_48_01) | not checked |
| 12 | only tool | Recurring in-air vision dropouts, some leading to failsafes | not checked |
| 13 | only tool | Vision lost, manual takeover with large pitch swings, hard impact (2018-10-04/07_14_51) | not checked |
| 14 | only tool | Vision and position estimate disagreed; vehicle killed and dropped (2019-01-30/18_34_02) | not checked |
| 15 | only tool | RC lost; automatic descent tipped over on touchdown (2018-07-23/sess012/log001) | not checked |
| 16 | only tool | Sank with saturated motor and hit hard, July 2018 (2018-07-__/sess013/log003) | not checked |
| 17 | only tool | Quad current sensor reads implausibly low, consumption figures unusable | not checked |
| 18 | only tool | Logging dropouts and failed topic subscriptions in many logs | not checked |

Problems, wisebucket, rep 3:

| id | Found by | Problem | Checked in the raw logs |
|---|---|---|---|
| 0 | both | X8 lacks thrust margin: high throttle, motors saturating, sinking at full throttle (2018-12-14/07_46_36, 2019-01-08/08_30_41, 2019-01-09/08_32_29, 2018-12-12/08_24_39, 2019-02-05/11_35_05) | – |
| 1 | both | X8 yaw imbalance, one spin direction working harder, later reversing | – |
| 2 | both | X8 flipped from loss of lift at front right (2018-10-04/07_29_45) | – |
| 3 | both | 5S quad lost offboard and vision, then rolled or flipped (2023-08/2023-05-24/02_03_16) | – |
| 4 | both | Manual takeover with low throttle stick causes drops (2019-01-21/07_57_00, 2019-01-04/08_01_09, 2018-09-10/07_33_01) | – |
| 5 | both | Kill switch used in air, causing hard impact (2019-01-30/18_34_02) | – |
| 6 | both | Kill switch habits or bumps cut motors in the air (log_54_2022-4-19-18-17-42, 2023-08/2021-10-05/13_00_37) | – |
| 7 | both | X8 roll loss of control, weak right side recurring in later flights (2018-10-27/15_51_46, 15_57_23) | – |
| 8 | both | Quad hard impact after throttle cut at low height (22_00_49) | – |
| 9 | only tool | Second quad hard impact after low-height throttle cut (2023-08/2022-06-15/08_23_52) | not checked |
| 10 | both | Low-battery protection too late or absent, leading to deep discharge | – |
| 11 | both | Quad current not used in battery estimate, which relies on voltage alone | – |
| 12 | only tool | Wrong battery cell count configured, falsely reporting 100% remaining (2023-08/2021-10-05/15_10_10) | not checked |
| 13 | only tool | Vision and offboard link dropouts force descent without position (2018-09-27/08_08_56, 2022-10-22_dhl/03_51_03, 2023-08/2022-09-10/01_48_01) | not checked |
| 14 | only LLM | Attitude estimate froze when vision dropped out, causing a crash once (2018-10-04/07_14_51, 2019-01-18/08_16_34) | not checked |
| 15 | only tool | Logs missing topics that failed to record | not checked |
| 16 | only tool | Magnetometer heading disagrees strongly with estimator (2018-12-20/08_46_30, 2019-10-09) | not checked |
| 17 | only LLM | Radio loss brought vehicle down; landing not detected, motors kept running (2018-07-23/sess012/log001) | not checked |
| 18 | only LLM | Some log dates are wrong (2018-10-04/07_14_51) | not checked |

Problems, wisebucket, rep 4:

| id | Found by | Problem | Checked in the raw logs |
|---|---|---|---|
| 0 | both | Octocopter (X8) lacks thrust margin; motors saturate, causing hard impacts at full throttle (2018-12-12/08_24_39, 2018-12-14/07_46_36, 2019-01-08/08_30_41, 2019-01-09/08_32_29, 2019-01-15/07_40_31) | – |
| 1 | only LLM | Attitude estimator lags and freezes in flight with GPS fusion, preceding a crash (2018-10-04/07_14_51, 2019-01-18/08_16_34) | not checked |
| 2 | both | Loss of lift on one arm; vehicle flipped and crashed (2018-10-04/07_29_45) | – |
| 3 | both | Loss of roll/yaw control in manual flight, ending in impact (2018-10-27/15_51_46) | – |
| 4 | both | Pilot takeover with low throttle stick caused a fall from about 5 m (2019-01-21/07_57_00) | – |
| 5 | both | Kill switch used in the air, causing a drop (2019-01-30/18_34_02) | – |
| 6 | both | Radio control lost, then hard failsafe landing (2018-07-23/sess012/log001) | – |
| 7 | both | Vision lost, then sudden jolt and tumble from about 4.8 m (2023-08/2023-05-24/02_03_16) | – |
| 8 | only LLM | Vision lost while landing, leading to a blind descent (2023-08/2022-09-10/01_48_01) | not checked |
| 9 | both | Throttle cut too early near the ground, causing drops (22_00_49, 2023-08/2022-06-15/08_23_52) | – |
| 10 | both | Recurring vision position dropouts and divergence in flight (2021-10-06--/12_14_56, 2023-08/2022-09-08/01_07_35) | – |
| 11 | both | Weak battery monitoring and protection: bad current sensing, warning-only action, deep discharge (2018-07-25/sess006/log001) | – |
| 12 | only tool | Autopilot reboots on USB disconnect, once in flight (2018-07-09/18_56_32) | not checked |
| 13 | only tool | Brief kill switch triggers during flight (log_54_2022-4-19-18-17-42, 2023-08/2021-10-05/13_00_37) | not checked |
| 14 | only tool | Bad 655.34 m rangefinder readings cause jumps in vision height | not checked |
| 15 | only tool | Logging gaps lose flight data | not checked |

Time = wall time of the whole agent run. Work ctx = peak context minus the first prompt.
Cost = Claude Code's API-equivalent total_cost_usd.
vs alone = compared with the median of the LLM-alone runs of that size.
