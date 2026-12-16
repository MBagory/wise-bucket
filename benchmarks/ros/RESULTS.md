# Wise Bucket vs ROS bag MCP servers: results

Data: 9 indoor runs of a Unitree Go2 quadruped (ROS 2 Humble, Zenodo record
[19336009](https://zenodo.org/records/19336009), CC BY 4.0), converted to MCAP with
only `/imu_measurement` (sensor_msgs/Imu, about 1 kHz, 2.04 M messages, 722 MB).
Questions 1 to 3 are about run L03, questions 4 and 5 about all 9 runs.

## Summary

Real agent runs: Claude Code (`claude -p`, model sonnet) answers each question with one
tool, 2 repetitions, on a MacBook (Apple silicon). Medians.

| Tool | Time, 1 run | Time, 9 runs | Peak context, 1 run | Peak context, 9 runs |
|---|---|---|---|---|
| Wise Bucket | 9 s | 11 s | 21.0k tokens | 22.5k tokens |
| rosbag-mcp | 15 s | 98 s | 21.6k tokens | 26.3k tokens |
| mcap-mcp-server | 22 s | 163 s | 25.8k tokens | 29.4k tokens |
| Agent alone (Python + rosbags) | 28 s | 47 s | 25.3k tokens | 24.6k tokens |

Peak context is the largest prompt Claude Code sent in one turn (input + cache reads +
cache writes), so it includes Claude Code's own system prompt and the tool definitions.

## Correct answers

Reference values come from `agent_alone.py` (rosbags, every message) and agree with all
tools to the last digit shown.

| Tool | Correct | Notes |
|---|---|---|
| Wise Bucket | 10/10 | |
| mcap-mcp-server | 10/10 | |
| Agent alone | 10/10 | installs or finds an `mcap` reader first |
| rosbag-mcp | 8/10 | no tool gives a mean of absolute values; the agent gave bounds instead (both reps) |

rosbag-mcp gives values rounded to 4 decimals (its `analyze_imu` summary); counted as correct.

## Other measurements

**Agent runs** (medians, same runs as above):

| Tool | Turns, 1 run / 9 runs | Tool output, 1 run / 9 runs | Cost, 10 runs |
|---|---|---|---|
| Wise Bucket | 4 / 5.5 | 0.5 KB / 3.6 KB | $0.82 |
| rosbag-mcp | 4 / 12.5 | 4.1 KB / 12.0 KB | $0.90 |
| mcap-mcp-server | 7 / 15 | 9.7 KB / 13.5 KB | $1.21 |
| Agent alone | 6 / 6 | 2.2 KB / 1.2 KB | $1.01 |

**Tool level, no LLM** (`bench_ros.py`, 4 vCPU Linux cloud machine, scripted calls,
seconds / bytes returned):

| Question | Wise Bucket | mcap-mcp-server | rosbag-mcp | Agent alone script |
|---|---|---|---|---|
| peak_vertical_accel | 0.12 s / 716 B | 4.97 s / 2.0 KB | 3.75 s / 1.1 KB | 1.38 s |
| max_yaw_rate | 0.02 s / 717 B | 4.96 s / 2.0 KB | 3.76 s / 1.1 KB | 1.38 s |
| longest_imu_gap | 0.04 s / 720 B | 4.94 s / 2.0 KB | 0.26 s / 754 B | 1.37 s |
| run_with_peak_accel | 0.05 s / 1.0 KB | 63.6 s / 5.1 KB | 43.1 s / 7.6 KB | 15.0 s |
| mean_yaw_rate_per_run | 0.08 s / 1.0 KB | 62.5 s / 5.2 KB | not possible | 15.4 s |

**Tool definitions** sent to the agent: Wise Bucket 17.5 KB, rosbag-mcp 18.0 KB
(27 tools), mcap-mcp-server 4.8 KB.

**Indexing** (Wise Bucket only, done once before any question): 7.4 s to extract the
9 runs, 9.4 s with metrics, on the cloud machine. The other tools read the bags at
question time, which is what their time above includes.

## Caveats

- Both Python servers need `mcp<2`; with mcp 2.x they crash at start.
- Claude Code gives an MCP server 30 s to start. In a first run on the Mac,
  rosbag-mcp missed that in all 10 runs and mcap-mcp-server in 1, so `agents.py` now
  sets `MCP_TIMEOUT=120000`. Their results above come from the re-run with that limit
  (`results/agents-2.jsonl`); Wise Bucket and agent alone from the first run
  (`results/agents-1.jsonl`).
- 2 repetitions per question and tool; times vary by about ±20 % between repetitions.
- The agent-alone runs had Bash, Read and Write, and a Python with rosbags on PATH.
  MCP runs had only their server's tools.
- Home paths in the result files are replaced with `~`.
