# Benchmark: Wise Bucket and Bagel

A tool-level comparison of Wise Bucket and [Bagel](https://github.com/Extelligence-ai/bagel), the other open-source MCP server that answers questions about PX4 logs with SQL. No LLM is involved: a script calls each server's tools over MCP stdio, as an agent's harness would, and records the time of each call and the size of what it returns.

**Results: [RESULTS.md](RESULTS.md).**

## What it measures

1. **Setup:** install time and size; Wise Bucket's one-time extraction (time, store size) for 10, 50 and 200 logs.
2. **Context before the first query:** the size of each server's tool definitions, and of the discovery calls its tools ask for on one log.
3. **One log, one question:** 4 questions on 10 logs. For Bagel, a first call (fresh process, empty topic cache) and repeats.
4. **Across many logs:** 2 questions over 10, 50 and 200 logs: one Wise Bucket query against one Bagel call per log.
5. **Correctness:** every answer is checked against [pyulog](https://github.com/PX4/pyulog), PX4's Python ULog reader.

## Files

| File | What it does |
| --- | --- |
| `run.sh` | Runs everything: install, download, extraction, benchmarks, reference, tables |
| `manifest.json` | The 200 Flight Review logs used (ID, upload date, board, PX4 version, duration) |
| `select_logs.py` | How `manifest.json` was picked from Flight Review's public list |
| `ingest_wb.py` | Times Wise Bucket's extraction of a folder |
| `bench.py` | The questions, and the `context`, `single` and `fleet` runs |
| `survey_describe.py` | Size of Bagel's `describe_data_source` on each log |
| `reference.py` | The same answers from pyulog |
| `analyze.py` | Checks answers against pyulog and prints the tables |
| `results/` | The raw results of the run in RESULTS.md |

## Rerun it

```sh
benchmarks/bagel/run.sh /tmp/wb-bagel-bench
```

It needs `curl`, [uv](https://docs.astral.sh/uv/) and about 15 GB of free disk (4.9 GB of logs, the Wise Bucket stores, Bagel's 1.1 GB PX4-Autopilot checkout), and takes about 45 minutes on 4 cores. The logs come from [Flight Review](https://review.px4.io), uploaded there as public by their owners; they are downloaded, not stored in this repository. Run nothing else on the machine meanwhile: the timings are wall-clock.

## Choices that affect the numbers

- **Same fields, same aggregates.** Each question reads the same ULog message (instance 0) and field with both tools, for example `min(voltage_v)` of `battery_status`.
- **Bagel's cache.** Bagel caches each topic it decodes. "First call" clears that cache (`$BAGEL_CACHE/data`) and starts a new server process; "repeat" calls the same tool again in the same process. Bagel's PX4-Autopilot checkout is kept between runs and reported once, as a setup cost.
- **Wise Bucket's store** is built before the queries, and its cost is reported separately. Single-log questions run on the 200-log store, filtered to one recording.
- **Counting log messages:** Bagel's tool for log messages, `read_loggings`, returns them all, so the agent counts them; that is what is measured.
- **Sizes** are the bytes of the text each tool returns. Token figures divide by 4 and are only a rough guide.
