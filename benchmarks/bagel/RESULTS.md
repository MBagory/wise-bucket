# Wise Bucket and Bagel on 200 public PX4 logs

Run on 2026-12-10. Wise Bucket 0.4.0, bagel-mcp 2.5.6 (`[px4]` extra), pyulog 1.4.0 as the reference. Linux, 4 vCPU (Intel Xeon), 16 GB RAM, local disk. How it was run and how to rerun it: [README.md](README.md). Raw numbers: [results/](results/).

This compares the two MCP servers **at the tool level, without an LLM**: the same questions, asked through each server's own tools over MCP stdio, as an agent's harness would call them. It measures time per call, and the size of what each call returns, which is what lands in the agent's context. It doesn't measure an agent's own reasoning, turns or token bill.

## In short

- **One log, one question:** both answer correctly (40 of 40 against pyulog). Wise Bucket answers in about 0.12 s; Bagel in about 1.2 s the first time a log is read and 0.3 s after. Bagel's answers are smaller for a single number (31 bytes against 92: Wise Bucket also returns column names and types).
- **Across many logs:** Wise Bucket answers "which flights vibrated most?" over 200 logs in one call (0.3 s from its precomputed metrics, 2.0 s from the raw samples). Bagel takes one call per log: 200 calls, 125 s of tool time, and the agent ranks the 200 answers itself.
- **Context:** Bagel's first recommended call on a log, `describe_data_source`, returns 212 to 245 KB (about 58,000 tokens) on these logs, mostly the full parameter set. Counting log messages through `read_loggings` returned 1.8 MB over 200 logs; Wise Bucket's one query returned 3 KB.
- **What Wise Bucket pays for this:** it decodes every log ahead of time. For 200 logs (4.9 GB): 93 s to extract, 11 min until all per-field metrics are computed, and a 2.9 GB store on disk. Bagel needs nothing ahead of time.

## Setup

| | Wise Bucket | Bagel |
| --- | --- | --- |
| Install | 3.4 s: one static binary, 196 MB | 3.4 s with uv: 63 packages, a 702 MB virtualenv, and Python 3.10 to 3.12 |
| First use | nothing more | about 20 s and 1.1 GB: a git clone of PX4-Autopilot, for message definitions, on the first `describe_topic` |
| Before the first query, 10 logs (215 MB) | 6 s to extract, 30 s with all metrics; store 134 MB | nothing |
| Before the first query, 50 logs (747 MB) | 20 s to extract, 143 s with all metrics; store 625 MB | nothing |
| Before the first query, 200 logs (4.9 GB) | 93 s to extract, 11.4 min with all metrics; store 2.9 GB | nothing |

Wise Bucket extracts in the background while an agent session is open, one log at a time at low priority; questions on logs already extracted can be asked meanwhile. Its store is derived data that can be deleted.

## What the agent reads before its first query

| | Wise Bucket | Bagel |
| --- | --- | --- |
| Tool definitions, sent with every request | 11.3 KB (4 tools) + 6.2 KB server instructions | 29.8 KB (25 tools) + 0.7 KB |
| Discovery on one log | `server_info` 150 B, the recording's notes 591 B, a stream's columns 966 B | `describe_data_source` 245 KB, `describe_topic` 8.7 KB |
| `describe_data_source` over 10 logs | | median 231 KB (≈ 58,000 tokens), from 212 to 245 KB |

Bagel's tool descriptions ask the agent to call `describe_data_source`, then `describe_topic`, before `query_messages`. An agent that skips them and guesses topic names avoids that cost; one that follows them pays it once per log.

## One log, one question

10 logs × 4 questions. Medians over the 10 logs.

| Question | Wise Bucket, first call | Wise Bucket, repeat | Bagel, first call | Bagel, repeat | Wise Bucket answer | Bagel answer |
| --- | --- | --- | --- | --- | --- | --- |
| Lowest battery voltage | 0.14 s | 0.11 s | 1.22 s | 0.38 s | 93 B | 31 B |
| Highest altitude | 0.14 s | 0.12 s | 1.23 s | 0.35 s | 92 B | 31 B |
| Worst accelerometer vibration | 0.13 s | 0.12 s | 1.12 s | 0.34 s | 92 B | 31 B |
| Warnings and errors logged | 0.14 s | 0.12 s | 0.51 s | 0.30 s | 109 B | 2.0 KB (up to 133 KB) |

- **First call:** a fresh server process; for Bagel, an empty topic cache too. **Repeat:** the median of 2 more calls in the same process.
- Bagel's repeat calls stay at 0.1 to 0.8 s because each call parses the whole ULog again with pyulog before reading its cache; the time grows with the file.
- Wise Bucket's times are on the 200-log store, filtered to one recording.
- For warnings and errors, Bagel's `read_loggings` returns every log message and the agent counts them; Wise Bucket counts them in SQL. One log with 761 warnings gave a 133 KB answer from Bagel.
- **Correct answers against pyulog:** Wise Bucket 40 of 40, Bagel 40 of 40.

## Across many logs

The same two questions over 10, 50 and 200 logs. Wise Bucket answers each with one SQL query over every log. Bagel's query tools take one log path, so the agent calls them once per log and combines the answers itself. Bagel's `run_pipeline_batch` takes many paths, but it keeps or drops time windows rather than answering a question, so it isn't used here.

| Logs | Question | Wise Bucket | Wise Bucket, from precomputed metrics | Bagel, first pass | Bagel, again | Wise Bucket answer | Bagel answers, total |
| --- | --- | --- | --- | --- | --- | --- | --- |
| 10 | Worst vibration per flight | 1 call, 0.03 s | 1 call, 0.05 s | 10 calls, 8.3 s | 7.6 s | 729 B | 306 B |
| 10 | Errors per flight | 1 call, 0.01 s | | 10 calls, 3.8 s | 3.6 s | 155 B | 187 KB |
| 50 | Worst vibration per flight | 1 call, 0.20 s | 1 call, 0.09 s | 50 calls, 26 s | 26 s | 728 B | 1.5 KB |
| 50 | Errors per flight | 1 call, 0.08 s | | 50 calls, 17 s | 17 s | 765 B | 395 KB |
| 200 | Worst vibration per flight | 1 call, 2.0 s | 1 call, 0.33 s | 200 calls, 125 s | 119 s | 728 B | 6.4 KB |
| 200 | Errors per flight | 1 call, 0.39 s | | 200 calls, 83 s | 82 s | 3.0 KB | 1.8 MB |

- Bagel's times add up its tool calls only. A real agent adds a model turn, or at least a tool-call round trip, per call.
- Wise Bucket returns the 10 worst flights already ranked; Bagel returns one number per flight. 12 of the 200 logs have no `vehicle_imu_status`: Bagel returns an error for each, Wise Bucket leaves them out. Both match pyulog.
- **Correct answers against pyulog:** Wise Bucket 6 of 6 (and 3 of 3 from metrics), Bagel 6 of 6. Three logs tie on the same vibration value; their order is not checked.

## Fair to say

- **Bagel does more than this.** Live data (ROS bridges, MQTT), edge reduction pipelines, Betaflight logs, exports to PlotJuggler, Lichtblick and LeRobot. This only measures questions about recorded PX4 logs.
- **Wise Bucket's speed is bought with disk and time up front:** a store about 60% of the size of the logs here, and minutes of background work after new logs arrive.
- **Byte sizes are not tokens.** The ≈ figures divide bytes by 4, a rough rule for JSON text.
- **The questions were chosen by Wise Bucket's maintainer.** They are common log-review questions with one clear answer each, and the queries for both tools use the same fields and aggregates (see `QUESTIONS` and `FLEET` in [bench.py](bench.py)). Other questions may favour Bagel; contributions welcome.
- **Logs:** the 200 newest public Flight Review uploads up to 2026-12-09 that are quadrotors on real hardware (not SITL), PX4 v1.14 or later, 2 to 20 minutes long. 15.8 flight hours, 32 board types. IDs in [manifest.json](manifest.json).
