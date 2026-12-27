# UAV-SEAD: each tool vs the LLM alone

## 1 flight

| Tool | Runs (errors) | Time | vs alone | Peak ctx | vs alone | Work ctx | vs alone | Cost | vs alone |
|---|---|---|---|---|---|---|---|---|---|
| agent-alone | 1 (0) | 93 s | 96% | 82k | 88% | 64k | 85% | $0.85 | 89% |
| wisebucket | 1 (0) | 101 s | 104% | 78k | 83% | 63k | 84% | $0.87 | 92% |
| agent-alone-2 | 1 (0) | 101 s | 104% | 106k | 112% | 87k | 115% | $1.05 | 111% |

Wise Bucket's one-time indexing of these flights, not in its time above: 2 s.

| Compared with the LLM alone | Found by both | Only the LLM alone | Only this one | Agreement | Relative recall: LLM alone | Relative recall: this one |
|---|---|---|---|---|---|---|
| wisebucket, rep 0 | 5 | 3 (3 true) | 1 (1 true) | 56% (5 of 9) | 89% (8 of 9) | 67% (6 of 9) |
| agent-alone-2, rep 0 | 5 | 3 (2 true, 1 unclear) | 2 (2 true) | 50% (5 of 10) | 80% (8 of 10) | 70% (7 of 10) |

Problems, wisebucket, rep 0:

| id | Found by | Problem | Checked in the raw logs |
|---|---|---|---|
| 0 | both | Compass disturbed by motor/power interference or local distortion; EKF rejects magnetometer | – |
| 1 | both | In-flight EKF yaw reset to bad compass, corrupting attitude and position estimates | – |
| 2 | both | Conflicting EKF aiding setup; vision yaw never used, leaving heading dependent on compass | – |
| 3 | both | GPS feed appears derived from vision, so not an independent source | – |
| 4 | only LLM | Vision position jumps up to 1.07 m at 21–25 s | true: vehicle_vision_position jumps 1.07 m in 0.12 s |
| 5 | both | Hard touchdown with about 4 g spike | – |
| 6 | only LLM | High vibration in raw horizontal acceleration | true: accelerometer std 3.3 / 2.9 / 2.3 m/s² in flight |
| 7 | only LLM | Rangefinder reads erratically near the ground | true: distance_sensor flickers between 0.00 and 0.8 m on the ground before takeoff |
| 8 | only tool | Front-heavy balance: front motors run higher than rear | true: mean outputs front 1675-1702, rear 1590-1614 |

Problems, agent-alone-2, rep 0:

| id | Found by | Problem | Checked in the raw logs |
|---|---|---|---|
| 0 | both | Compass corrupted, likely by motor current interference; heading estimate bad and rejected for most of flight (1) | – |
| 1 | both | Mid-air EKF yaw reset at 59 s to bad compass, disturbing attitude and position estimates (1) | – |
| 2 | both | EKF aiding misconfigured: vision yaw enabled but never used, so heading relied on compass (1) | – |
| 3 | both | Vision position jumps around 21–25 s, briefly causing EKF position rejection (1) | – |
| 4 | only LLM | GPS feed appears not independent of vision, so same source is likely fused twice (1) | unclear: GPS follows vision within 0.3 m std, 10 satellites and 2.0 m accuracy throughout; the source can't be proven from the log |
| 5 | both | High vibration in horizontal acceleration (1) | – |
| 6 | only LLM | Hard touchdown at 67 s, about 4 g spike (1) | true: 42 m/s² at touchdown |
| 7 | only LLM | Rangefinder reads erratically near the ground (1) | true: distance_sensor flickers between 0.00 and 0.8 m on the ground before takeoff |
| 8 | only tool | Front motors work harder than rear, suggesting nose-heavy balance (1) | true: mean outputs front 1675-1702, rear 1590-1614 |
| 9 | only tool | Limited thrust margin: hover needs about 65% throttle (1) | true: median throttle 0.65 in the air |

## 600 flights

| Tool | Runs (errors) | Time | vs alone | Peak ctx | vs alone | Work ctx | vs alone | Cost | vs alone |
|---|---|---|---|---|---|---|---|---|---|
| agent-alone | 1 (0) | 517 s | 81% | 283k | 88% | 242k | 87% | $3.85 | 85% |
| wisebucket | 1 (0) | 249 s | 39% | 199k | 62% | 162k | 58% | $2.44 | 54% |
| agent-alone-2 | 1 (0) | 765 s | 119% | 357k | 112% | 317k | 113% | $5.24 | 115% |

Wise Bucket's one-time indexing of these flights, not in its time above: 819 s.

| Compared with the LLM alone | Found by both | Only the LLM alone | Only this one | Agreement | Relative recall: LLM alone | Relative recall: this one |
|---|---|---|---|---|---|---|
| wisebucket, rep 0 | 9 | 6 (6 true) | 3 (3 true) | 50% (9 of 18) | 83% (15 of 18) | 67% (12 of 18) |
| agent-alone-2, rep 0 | 14 | 1 (1 true) | 3 (3 true) | 78% (14 of 18) | 83% (15 of 18) | 94% (17 of 18) |

Problems, wisebucket, rep 0:

| id | Found by | Problem | Checked in the raw logs |
|---|---|---|---|
| 0 | both | Octocopter flipped and crashed, apparently after losing front-right thrust (2018-10-04/07_29_45) | – |
| 1 | both | Attitude and position estimate lost in flight, leading to ground impact (2018-10-04/07_14_51) | – |
| 2 | only LLM | Took off with no attitude estimate (2018-08-31-09.01/part2/2018-09-01/19_51_23) | true: no attitude before 30.7 s, 141 m/s² at 30.2 s, already airborne at 21.8 s |
| 3 | only LLM | Sat armed with wound-up rate integrators, then tipped over at takeoff (2018-05-31/15_58_30) | true: armed on the ground with constant roll/pitch/yaw commands of -0.30/0.29/-0.30 until takeoff at 685 s, then 26° of tilt |
| 4 | both | Roll loss of control and crash or kill (2018-10-27/15_51_46) | – |
| 5 | only LLM | Reflown with same fault after crash and hit the ground again (2018-10-27/15_57_23) | true: 15_57_23, right after the crash: 140 m/s² at 71.3 s; mean output of motors 1/7 against 2/8 differs by about 300 µs, against 190 µs in the crash flight |
| 6 | both | Quadcopter lost vision, then upset or drifted and fell to the ground (2023-08/2023-05-24/02_03_16) | – |
| 7 | only LLM | Lost vision during auto-landing and hit hard (2023-08/2022-09-10/01_48_01) | true: companion lost at 8437.6 s, failsafe 'no local position', 172 m/s² at 8441.4 s |
| 8 | only LLM | Lost vision near end of flight and struck the ground (2019-01-08/09_05_30) | true: last vision message at 327.3 s, 177 m/s² at 344.1 s |
| 9 | both | Radio link lost, aircraft descended and hit or tipped on touchdown (2018-07-23/sess012/log001) | – |
| 10 | both | Recurring vision positioning loss, jumps and heading errors (2018-09-27/08_08_56) | – |
| 11 | both | Octocopter short of thrust, motors saturating, hard landings (2018-12-14/07_46_36, 2019-01-08/08_30_41, 2019-01-09/08_32_29, 2018-12-12/08_24_39) | – |
| 12 | both | Recurring octocopter motor/yaw imbalance (2019-01-15/07_28_00) | – |
| 13 | only LLM | Height estimate wrong: aircraft sank while estimator showed little height loss (2019-05-28/07_32_34, 2019-05-28/07_38_10) | true: 07_32_34: rangefinder 3.5 to 1.3 m while the estimate stays at 3.0 m; 07_38_10 the same |
| 14 | both | Quadcopter batteries run too low (2018-05-24/20_01_26) | – |
| 15 | only tool | Impossible velocity estimates (2018-05-26/16_48_10, 2018-05-26/16_50_01, 2018-05-26/16_50_55) | true: local velocity up to 75, 125 and 209 m/s |
| 16 | only tool | High vibration on some flights | true: the ten roughest flights of the 600 are all from 2018-07-04 and 07-09, about 5 times the median |
| 17 | only tool | Logging dropouts in many logs (2018-12-19/08_06_30) | true: logger dropouts total 56.1 s in 2018-12-19/08_06_30; 310 of the 600 logs have some |

Problems, agent-alone-2, rep 0:

| id | Found by | Problem | Checked in the raw logs |
|---|---|---|---|
| 0 | both | Flip from hover, possibly lost front-right thrust or a strike (2018-10-04/07_29_45) | – |
| 1 | both | Attitude and position estimates froze in flight (2018-10-04/07_14_51) | – |
| 2 | both | Failed takeoff with no attitude estimate (2018-08-31-09.01/part2/2018-09-01/19_51_23) | – |
| 3 | both | Tip-over or failed takeoff (2018-05-31/15_58_30) | – |
| 4 | both | Roll or oscillation crash (2018-10-27/15_51_46) | – |
| 5 | both | Repeat ground impact on the next flight with the same fault (2018-10-27/15_57_23) | – |
| 6 | only tool | Attitude oscillation incident (2018-10-27/15_43_51) | true: 2018-10-27/15_43_51: 147 m/s² at 236.1 s, MC_ROLL_P 6.5 |
| 7 | both | Lost vision and offboard control, then fell about 5 m (2023-08/2023-05-24/02_03_16) | – |
| 8 | both | Vision or companion-computer dropouts causing failsafes, blind or hard landings (2023-08/2022-09-10/01_48_01, 2018-09-27/08_08_56) | – |
| 9 | both | Hard ground strike after vision loss or thrust shortfall (2019-01-08/09_05_30) | – |
| 10 | both | RC link lost, then blind descent into ground (2018-07-23/sess012/log001) | – |
| 11 | both | Bad vision positioning: invalid estimates, position jumps, heading disagreement | – |
| 12 | both | Octocopter short on thrust, especially on low battery (2018-12-14/07_46_36) | – |
| 13 | both | Octocopter yaw or motor load imbalance, possibly twisted mounts (2019-01-15/07_28_00) | – |
| 14 | only LLM | Height estimate missed real height loss (2019-05-28/07_32_34, 2019-05-28/07_38_10) | true: 07_32_34: rangefinder 3.5 to 1.3 m while the estimate stays at 3.0 m; 07_38_10 the same |
| 15 | both | Quadcopter batteries run too low | – |
| 16 | only tool | Octocopter low-battery threshold too low to warn | true: no battery warning in any of the 27 flights with 2 s or more at full throttle |
| 17 | only tool | Rangefinder no-reading value 655.35 m reached vision height | true: distance_sensor above 600 m in 11 logs, vision height above 300 m in 5 |

## 1252 flights

| Tool | Runs (errors) | Time | vs alone | Peak ctx | vs alone | Work ctx | vs alone | Cost | vs alone |
|---|---|---|---|---|---|---|---|---|---|
| agent-alone | 1 (0) | 758 s | 112% | 253k | 88% | 235k | 88% | $3.21 | 92% |
| wisebucket | 1 (0) | 316 s | 47% | 233k | 81% | 218k | 81% | $2.81 | 80% |
| agent-alone-2 | 1 (0) | 594 s | 88% | 320k | 112% | 302k | 112% | $3.80 | 108% |

Wise Bucket's one-time indexing of these flights, not in its time above: 2136 s.

| Compared with the LLM alone | Found by both | Only the LLM alone | Only this one | Agreement | Relative recall: LLM alone | Relative recall: this one |
|---|---|---|---|---|---|---|
| wisebucket, rep 0 | 11 | 3 (3 true) | 3 (3 true) | 65% (11 of 17) | 82% (14 of 17) | 82% (14 of 17) |
| agent-alone-2, rep 0 | 9 | 3 (3 true) | 4 (4 true) | 56% (9 of 16) | 75% (12 of 16) | 81% (13 of 16) |

Problems, wisebucket, rep 0:

| id | Found by | Problem | Checked in the raw logs |
|---|---|---|---|
| 0 | only LLM | Attitude estimate freezes when vision drops, causing a crash in one flight (2018-10-04/07_14_51, 2019-01-18/08_16_34) | true: no attitude output for 24.2 s in 07_14_51 and 14.2 s in 2019-01-18/08_16_34; yaw_align drops in 26 of the 34 flights with this setup and in no other |
| 1 | both | Main octocopter lacks thrust margin, sinking at full throttle, with no battery warning (2018-12-14/07_46_36, 2018-12-12/08_24_39, 2019-01-08/08_30_41, 2019-01-08/09_05_30, 2019-01-09/08_32_29) | – |
| 2 | both | Octocopter sudden loss of lift at front-right motors, flipped from about 3 m (2018-10-04/07_29_45) | – |
| 3 | both | Quad fell after losing lift or control about 5 m up (2023-08/2023-05-24/02_03_16) | – |
| 4 | both | Switch to manual with low throttle led to hard impact (2019-01-21/07_57_00) | – |
| 5 | both | Kill switch engaged at about 1.3 m, followed by impact (2019-01-30/18_34_02) | – |
| 6 | only LLM | Kill switch engaged at about 0.9 m while aircraft was swinging (2018-09-01/19_51_23) | true: no attitude before 30.7 s, kill at 30.0 s, 141 m/s² at 30.2 s |
| 7 | both | Growing roll oscillation ending in impact or kill (2018-10-27/15_51_46) | – |
| 8 | only LLM | Aircraft reflown after crash with worsening motor imbalance, ending in hard impacts (2018-10-27/15_51_46) | true: 15_57_23, right after the crash: 140 m/s² at 71.3 s; mean output of motors 1/7 against 2/8 differs by about 300 µs, against 190 µs in the crash flight |
| 9 | both | Recurring in-flight losses of vision, position data or companion computer | – |
| 10 | both | Quad height or position data failure led to failsafe or blind landing (2022-10-22_dhl/03_51_03) | – |
| 11 | both | Quad lost companion computer and came down hard (2022-09-10/01_48_01) | – |
| 12 | only tool | Quad went into blind land, and kill switch was bumped in flight (log_54) | true: kill switch engaged and released at 101.6 s in flight; 'Failsafe: blind land' at 198.8 s |
| 13 | both | Octocopter yaw trim imbalance, jumping between days (2019-01-03, 2019-01-15, 2018-12-12, 2018-12-28) | – |
| 14 | both | Quad batteries run too low, with low-battery action only warning | – |
| 15 | only tool | Quad battery current is not being measured | true: median current under 0.5 A in 173 of 177 quad logs |
| 16 | only tool | December 2018 logs have significant missing data | true: 103 of 107 December 2018 logs lost more than 1 s in total |

Problems, agent-alone-2, rep 0:

| id | Found by | Problem | Checked in the raw logs |
|---|---|---|---|
| 0 | both | Attitude estimate freezes when vision drops out under GPS plus vision-yaw configuration (2018-10-04/07_14_51, 2019-01-18/08_16_34) | – |
| 1 | both | Octocopter has too little thrust margin, sinking or saturating at full throttle (2018-12-14/07_46_36) | – |
| 2 | both | Sudden loss of lift and flip from about 3 m, front-right motors (2018-10-04/07_29_45) | – |
| 3 | both | Quad lost companion computer, then fell from about 4.8 m (2023-05-24/02_03_16) | – |
| 4 | both | Hard impact after manual takeover with throttle stick too low (2019-01-21/07_57_00) | – |
| 5 | both | Motors killed in the air at about 1.3 m, with heading mismatch and drift (2019-01-30/18_34_02) | – |
| 6 | both | Loss of control just after takeoff, motors killed (2018-09-01/19_51_23) | – |
| 7 | both | Roll and yaw control lost, ending in impact (2018-10-27/15_51_46) | – |
| 8 | only LLM | Flown again after crash with worse motor imbalance, ending in hard impacts | true: 15_57_23, right after the crash: 140 m/s² at 71.3 s; mean output of motors 1/7 against 2/8 differs by about 300 µs, against 190 µs in the crash flight |
| 9 | both | Recurring vision tracking dropouts in flight (2022-10-22_dhl/03_51_03, 2022-09-10/01_48_01) | – |
| 10 | only LLM | Octocopter yaw trim jumps between flights, large motor imbalance (2019-01-03, 2019-01-15) | true: clockwise against counter-clockwise outputs differ by 287 µs in 2019-01-03/07_45_20 and -243 µs in 2019-01-15/07_28_00 |
| 11 | only LLM | Quads run batteries low, with low-battery action set to warn only | true: 17 quad flights below 3.0 V per cell at some point; COM_LOW_BAT_ACT=0 in 173 of 177 |
| 12 | only tool | Quads have no working current reading, so battery estimates rely on voltage | true: median current under 0.5 A in 173 of 177 quad logs |
| 13 | only tool | Wrong battery cell count configured, so low-battery warning could not work (2021-10-05/15_10_10) | true: BAT_N_CELLS=4 with a median of 18.1 V (4.5 V per cell, impossible for 4 cells); remaining charge stays at 99.7% or more |
| 14 | only tool | Mid-air reboot with motors running after USB disconnect (2018-07-09/18_56_32) | true: log ends with '[commander] USB disconnected, rebooting.', motor outputs 1526-1800 |
| 15 | only tool | Many flight logs are missing more than 1 s of data | true: 341 flights from September to December 2018 lost more than 1 s in total |

Time = wall time of the whole agent run. Work ctx = peak context minus the first prompt.
Cost = Claude Code's API-equivalent total_cost_usd.
vs alone = compared with the median of the LLM-alone runs of that size.

Notes: Wise Bucket has one run per setting and the LLM alone two, so differences between sizes can
be chance. One match made by `grade.py` was corrected by hand (Wise Bucket, 1,252 flights, id 0;
see `corrected` in `graded.jsonl`): it had credited Wise Bucket with the attitude freeze, which its
answer doesn't report. Library sample files saved by the agents were removed from `agents.jsonl`.
