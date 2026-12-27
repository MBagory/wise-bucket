# UAV-SEAD: each tool vs the LLM alone

## 1 flight

| Tool | Runs (errors) | Time | vs alone | Peak ctx | vs alone | Work ctx | vs alone | Cost | vs alone |
|---|---|---|---|---|---|---|---|---|---|
| agent-alone | 1 (0) | 93 s | 100% | 83k | 100% | 65k | 100% | $0.82 | 100% |
| wisebucket | 1 (0) | 87 s | 93% | 79k | 96% | 65k | 100% | $0.83 | 101% |
| bagel | 1 (0) | 175 s | 188% | 110k | 132% | 96k | 149% | $1.27 | 154% |

| Compared with the LLM alone | Found by both | Only the LLM alone | Only this one | Agreement | Relative recall: LLM alone | Relative recall: this one |
|---|---|---|---|---|---|---|
| wisebucket, rep 0 | 3 | 2 (2 true) | 2 (1 true, 1 unclear) | 43% (3 of 7) | 71% (5 of 7) | 71% (5 of 7) |

Problems, wisebucket, rep 0:

| id | Found by | Problem | Checked in the raw logs |
|---|---|---|---|
| 0 | both | Compass disturbed by motor current; the EKF resets its heading about 53-55 degrees to the bad compass (2018-09-03/2018-09-03/13_13_56) | – |
| 1 | both | Vision heading requested by EKF2_AID_MASK=25 but never used | – |
| 2 | both | Firm touchdown, about 42 m/s² (4 g) | – |
| 3 | only LLM | Vision position glitches, including 1.1 m in 0.12 s | true: vehicle_vision_position jumps 1.07 m in 0.12 s |
| 4 | only LLM | Vibration 2.3-3.3 m/s² standard deviation | true: accelerometer std 3.3 / 2.9 / 2.3 m/s² in flight |
| 5 | only tool | Front motors run about 90 µs above the rear ones: nose-heavy | true: mean outputs front 1675-1702, rear 1590-1614 |
| 6 | only tool | GPS feed looks synthetic: always 10 satellites and 2.0 m accuracy | unclear: satellites_used always 10, eph always 2.0 m; whether it is synthetic can't be proven from the log |

## 600 flights

| Tool | Runs (errors) | Time | vs alone | Peak ctx | vs alone | Work ctx | vs alone | Cost | vs alone |
|---|---|---|---|---|---|---|---|---|---|
| agent-alone | 1 (0) | 781 s | 100% | 349k | 100% | 309k | 100% | $4.86 | 100% |
| wisebucket | 1 (0) | 350 s | 45% | 207k | 59% | 172k | 55% | $2.64 | 54% |
| bagel | 1 (1) | no answer | – | – | – | – | – | – | – |

| Compared with the LLM alone | Found by both | Only the LLM alone | Only this one | Agreement | Relative recall: LLM alone | Relative recall: this one |
|---|---|---|---|---|---|---|
| wisebucket, rep 0 | 7 | 4 (4 true) | 2 (2 true) | 54% (7 of 13) | 85% (11 of 13) | 69% (9 of 13) |

Problems, wisebucket, rep 0:

| id | Found by | Problem | Checked in the raw logs |
|---|---|---|---|
| 0 | both | Octocopter runs out of thrust from December 2018 to March 2019, with no battery warning | true: 27 flights with 2 s or more of continuous full throttle in the air, 25 of them this octocopter from December 2018 to March 2019; median hover throttle 0.68 before, 0.77-0.80 after; no battery warning in any |
| 1 | both | Crash: vision lost, attitude estimate stops, impact at 210 m/s² (2018-10-04/07_14_51) | true: attitude gap of 24.2 s from 208.9 s, 209.7 m/s² at 216.5 s, no failsafe |
| 2 | both | Crash: front-right thrust lost, hits the ground inverted (2018-10-04/07_29_45) | – |
| 3 | both | Crash: rear-left thrust lost after companion computer and vision dropouts (2023-08/2023-05-24/02_03_16) | – |
| 4 | both | Oscillation up to about 50 degrees in manual flight, then ground hit (2018-10-27/15_51_46) | – |
| 5 | both | Tipped to about 26 degrees at takeoff, hard hit (2018-05-31/15_58_30) | – |
| 6 | both | RC lost, hard hit during the failsafe descent (2018-07-23/sess012/log001) | – |
| 7 | only LLM | Crash: takeoff before the EKF had aligned, no attitude output (2018-08-31-09.01/part2/2018-09-01/19_51_23) | true: no attitude before 30.7 s, 141 m/s² at 30.2 s, already airborne at 21.8 s |
| 8 | only LLM | Uncommanded re-takeoff after a failsafe landing, throttle stick at zero (2019-01-28/16_10_47) | true: failsafe, landed at 203.1 s, then throttle 0.72-0.77 and climb with the stick at 0.0 |
| 9 | only LLM | Yaw-alignment dropouts in 15 other flights, all with EKF2_MAG_TYPE=4 | true: yaw_align flag drops repeatedly in 16 flights (07_14_51 and 15 others), all with EKF2_MAG_TYPE=4 |
| 10 | only LLM | Quad battery sags below 3.2 V per cell, low-battery action off, current reads 0 A | true: 26 of 75 quad flights spend over 1% of air time below 3.2 V per cell; COM_LOW_BAT_ACT=0; median current 0.0 A |
| 11 | only tool | Companion computer and vision lost, blind landing hits hard (2023-08/2022-09-10/01_48_01) | true: companion lost at 8437.6 s, failsafe 'no local position', 172 m/s² at 8441.4 s |
| 12 | only tool | Low battery and hard landing at about 2 m/s (2018-05-24/20_01_26) | true: sinking at 1.8 m/s, 158 m/s² at 1352.0 s, low-battery message at 1352.6 s |

Time = wall time of the whole agent run. Work ctx = peak context minus the first prompt.
Cost = Claude Code's API-equivalent total_cost_usd.

Known limits of this run: one run per setting; Wise Bucket's store held all 1,252 flights at every
size (2,014 s to index), so at 600 flights it could compare with flights outside the question.
Fixed since in `prepare.py`: one store per size. The problems were matched by hand from the two
answers; later runs use `grade.py`. `graded-labels.jsonl` holds the earlier scores against the
dataset's labels, which mark position-estimate anomalies and don't fit this question.
