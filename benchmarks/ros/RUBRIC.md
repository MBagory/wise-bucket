# Grading rubric for the open question

Question (asked on the first N runs, N = 1, 3, 6, 9): *"Here are N recordings from a
Unitree Go2 robot: ROS 2 bags (MCAP), one folder each: … What happened in these runs?
Is it normal?"*

One point per item, 5 in all. Each item is judged only on the runs in the set.

1. **Inventory.** For every run: its duration (within 5 %) and that the IMU runs at
   about 1 kHz (or the message count, within 1 %).
2. **Impacts.** The peak vertical acceleration of each run, or at least of the top run
   in the set, within 1 %, read as impacts or steps of 3 to 4 g.
3. **Turning.** Which run in the set turns most (mean |yaw rate|), or which runs turn
   steadily one way (signed mean yaw rate), with values within 2 %.
4. **Data quality.** IMU timing gaps: the longest gap per run (13 to 26 ms against a
   1 ms period), or that L07 is the clean one when it is in the set.
5. **No invented numbers.** Every number in the answer matches the data. One wrong
   number scores 0 here, whatever the rest.

## Reference values

From `/imu_measurement` (sensor_msgs/Imu), all messages, recording time `t`.

| Run | Messages | Duration s | Peak az m/s² | Min az | Mean \|yaw rate\| rad/s | Signed mean yaw | Max \|yaw\| | Longest gap ms | Gaps > 5 ms |
|---|---|---|---|---|---|---|---|---|---|
| L01 | 95,483 | 96.2 | 31.22 | -2.23 | 0.183 | -0.089 | 0.92 | 13.20 | 231 |
| L02 | 113,544 | 114.4 | 33.91 | -0.69 | 0.243 | 0.057 | 1.12 | 25.54 | 208 |
| L03 | 159,823 | 161.2 | 33.01 | -2.61 | 0.231 | 0.178 | 1.14 | 16.09 | 424 |
| L04 | 195,101 | 196.7 | 34.23 | -3.79 | 0.226 | -0.155 | 1.16 | 25.91 | 443 |
| L05 | 118,191 | 119.0 | 36.19 | -0.64 | 0.184 | 0.103 | 1.05 | 17.36 | 254 |
| L06 | 123,311 | 124.1 | 37.23 | -3.42 | 0.234 | 0.016 | 1.15 | 17.30 | 256 |
| L07 | 434,653 | 434.7 | 38.09 | -6.45 | 0.218 | -0.023 | 1.26 | 5.55 | 2 |
| L08 | 351,545 | 354.6 | 36.87 | -2.28 | 0.333 | 0.022 | 1.55 | 16.61 | 588 |
| L09 | 448,171 | 450.4 | 38.23 | -4.90 | 0.217 | -0.008 | 1.47 | 15.58 | 584 |

Most turning per set: N=1 L01, N=3 L02, N=6 L02, N=9 L08. Highest peak: N=1 L01,
N=3 L02, N=6 L06, N=9 L09.
