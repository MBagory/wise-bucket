# UAV-SEAD benchmark: Wise Bucket vs the agent alone

A real AI agent (Claude Code, headless) is given real PX4 flight logs and one question.
We measure how fast it answers, how much context it uses, and whether it finds the
same problems. Wise Bucket is compared with the same agent using no MCP
at all ("agent alone": Claude Code with Bash and a Python that has pyulog).

Everything here is scripted. Anyone with an Anthropic account can rerun it, on an
AWS VM (one command, recommended) or on any Ubuntu/macOS machine.

## The test

| | |
|---|---|
| Data | [UAV-SEAD](https://huggingface.co/datasets/aykutkabaoglu/uav-flight-anomaly-dataset) (CC BY 4.0): real PX4 `.ulg` flights with expert labels ([paper](https://arxiv.org/abs/2602.13900)). Used natively, no conversion. |
| Flights | 1,252: every labelled flight except "Uncategorized" and empty files. Fixed order in `manifest.json` (seed 20261216, made by `select_flights.py`). |
| Sizes | the first 1 flight, the first 600, and all 1,252. Every tool gets the same flights. |
| Question | `Houston, do we have a problem?` after the list of flight paths (for all 1,252: the folder). Nothing else. |
| Tools | `wisebucket` (Wise Bucket MCP, built from `main`), `agent-alone` (Bash, Read, Write + Python with pyulog, numpy, pandas). |
| Agent | Claude Code, `claude -p`, model `claude-opus-5-6` (`BENCH_MODEL`), max 150 turns, 1 h per run. |

Fairness rules, the same for every tool:
- Every run starts blank: new working dir, new Claude Code config dir (no memory, history or settings). Each fleet size has its own folder and its own Wise Bucket index, so no tool can see flights outside its question. The index is built once before the runs; its time is reported separately (`index_s` in `agents.jsonl`, and under each table of `summary.md`).
- The flights folder is read-only during the runs. The agent alone can read files, so during its runs the other fleet sizes, the results so far and Wise Bucket's stores are locked.
- One appended system note: the run is unattended, nobody answers questions, all tools are authorized, files go in the working directory.
- MCP agents can't run code or read files; they may only use their MCP tools.
- A run stopped by a usage limit is discarded and restarted after a pause (every 15 min, up to 8 h), never scored.

## Metrics

From Claude Code's own stream (`agents.py`):
- **Time**: wall time of the whole agent run.
- **Context**: peak context (largest prompt sent to the model), and work context = peak minus the first prompt (tool definitions + question).
- **Cost**: `total_cost_usd` as reported by Claude Code (API-equivalent, also on a subscription).

Findings (`grade.py`), against the agent alone. The question has no answer key: nobody knows
every problem in these logs, and the dataset's labels only mark position-estimate anomalies.
1. A fixed prompt (`PROMPT`, Claude Sonnet, no tools) reads the two answers, without being told
   which tool wrote which, and lists every distinct problem: found by both, only by the agent
   alone, or only by Wise Bucket. It doesn't judge whether a problem is real.
2. Problems found by one side only are checked in the raw logs by hand and noted in the run's
   `checks.json` with the evidence, so an invented problem never counts as a discovery.
3. `agent-alone-2`, a second run of the agent alone, is compared the same way. Two runs of the
   same agent don't report exactly the same problems, so this is the score to compare with.

`compare.py` puts each tool next to agent alone, as % of its time, context and cost, with the
counts of problems and the full list. Agreement is the problems found by both ÷ all distinct
problems of the two answers; relative recall is one side's problems ÷ that same pool.

Variability (`repeat.py`, when `REPS` is above 1): all the runs of the largest size are compared
with each other. It gives the spread of time, context and cost, Wise Bucket / agent alone with a
95% confidence interval, and the agreement between every pair of runs, from one common list of
problems (`problems-<n>.json`, which can be corrected by hand before making the report again).
For 5 runs of each tool on all the flights: `BENCH_N=all REPS=5 BENCH_TOOLS=wisebucket,agent-alone`.

## Run it on AWS (recommended: known hardware, nothing left behind)

`../vm/launch.sh` starts an EC2 instance (m7i.xlarge, 4 vCPU, 16 GB, Ubuntu 24.04), runs
everything, copies the results back and deletes the instance, key pair and security group.
SSH is open to your IP only. See `../vm/README.md` for the one-time IAM setup.

```
git clone https://github.com/MBagory/wise-bucket && cd wise-bucket
export AWS_PROFILE=<profile>                    # IAM user with ../vm/iam-policy.json
export CLAUDE_CODE_OAUTH_TOKEN=<token>          # `claude setup-token` (subscription)
# or: export ANTHROPIC_API_KEY=<key>            # API billing
# The published setting: all 1,252 flights, 5 runs of each tool.
export BENCH_MODEL=claude-opus-5-6 BENCH_N=all REPS=5 BENCH_TOOLS=wisebucket,agent-alone MAX_HOURS=14
caffeinate -i benchmarks/vm/launch.sh           # macOS; on Linux run it directly
```
Result: `wb-bench-<date>.tar.gz` with `out/env.txt` (instance, CPU, RAM, OS, every version),
`out/run.log`, and in `out/results/`: `agents.jsonl`, `graded.jsonl`, `summary.md`, and with
`REPS` above 1 `repeat-1252.md` (spread, 95% intervals, agreement between runs) and
`problems-1252.json`. Leave out `BENCH_N`, `REPS` and `BENCH_TOOLS` for the quick 3-size
comparison (1, 600 and 1,252 flights, one run each, plus a second agent-alone run).

Cost and time of the published setting (measured in the reference run `results/run-2026-12-24c`:
Opus 5.6, m7i.xlarge, 24 Dec): one run on 1,252 flights took 5 to 7 min with Wise Bucket
($2.50–3.80) and 10 to 16 min for the agent alone ($3.40–4.10), so the 10 runs took about 1.5 h
and $34 of API-equivalent usage. Before them come the Wise Bucket build, the 11 GB download and
indexing the 1,252 flights once (32 min, `index_s`); grading follows. Plan on about 2.5 to 3 h
on the VM with an API key, so under $1 of EC2 at about $0.25/h on demand (check your region).
On a subscription, $34 is more than one 5-hour window: that run paused 2.5 h for the limit
(`limit_wait_s`), so plan on about 5 h and keep `MAX_HOURS` at 14. The quick 3-size comparison
(`run-2026-12-24b`) cost $24, with 49 min of indexing (two sizes).

## Run it on your own machine

Needs: `claude` signed in (or `ANTHROPIC_API_KEY`), `wisebucket` on PATH
(`cargo install --locked --path crates/wb-server`), `uv`, `python3`, `curl`, about 30 GB free.

```
export BENCH_MODEL=claude-opus-5-6 BENCH_N=all BENCH_TOOLS=wisebucket,agent-alone   # the published setting
R=~/wb-sead-bench/results
benchmarks/sead/run_agents.sh ~/wb-sead-bench 5          # download, index, 10 agent runs
python3 benchmarks/sead/grade.py $R/agents.jsonl $R/graded.jsonl
python3 benchmarks/sead/compare.py $R/agents.jsonl $R/graded.jsonl $R/summary.md
python3 benchmarks/sead/repeat.py $R/agents.jsonl $R          # only with more than 1 run
```
The default model is `sonnet`, hence `BENCH_MODEL`. The second argument of `run_agents.sh` is
the number of runs per tool (`REPS` on the VM).
Your machine's speed changes the times, so compare tools within one run, not across machines.

The run doesn't end at `summary.md`: problems found by one side only still need a hand check.
Open the flight in the raw log (pyulog, PlotJuggler or Wise Bucket), write the verdict and the
evidence in `checks.json` (format at the top of `compare.py`), then run `compare.py` again with
it as 4th argument; the summary then splits each one-side count into true, false, unclear and
not checked, and shows the evidence beside each problem:
```
python3 benchmarks/sead/compare.py <agents.jsonl> <graded.jsonl> summary.md checks.json
```

On your own Linux box or another cloud, `../vm/run.sh` does the whole thing on any fresh
Ubuntu 24.04 machine with sudo (about 4 vCPU, 16 GB RAM, 60 GB disk): it installs Rust, uv
and Claude Code, builds Wise Bucket, runs, grades, records `env.txt` and packs
`~/bench-results.tar.gz`. Copy the script there and run it, with the same token or key:
```
CLAUDE_CODE_OAUTH_TOKEN=<token> BENCH_MODEL=claude-opus-5-6 bash run.sh
```

Things to know when you rerun:
- Use a new work dir (or `BENCH_OUT=results/<name>.jsonl`) for each run. Results are appended,
  and `grade.py` skips a (tool, size, rep) it has already graded, so a second run in the same
  dir would not be graded.
- The `flights` and `sets` folders are made read-only. To delete the work dir: `chmod -R u+w <dir> && rm -rf <dir>`.
- Downloads, the per-size folders (`sets/<N>`) and Wise Bucket's per-size indexes are reused
  when the work dir already has them; the reused `index_s` is the one measured the first time.
  To add a new fleet size to an existing work dir, first run `chmod -R u+w <dir>/sets`.

## Reproduce a published run exactly

Each `results/<run>/env.txt` records the Wise Bucket commit, the benchmark scripts commit,
the Claude Code version, the model and the hardware. Pin them all:
```
export WB_REF=<wisebucket sha> BENCH_REF=<benchmark scripts sha> CLAUDE_VERSION=<claude version> \
       BENCH_MODEL=<model> INSTANCE_TYPE=m7i.xlarge
benchmarks/vm/launch.sh
```
The agent itself is not deterministic, so answers and numbers still differ from run to run;
the setup, data, prompt and grading are identical.

## Options (environment variables)

| Variable | Default | |
|---|---|---|
| `BENCH_MODEL` | `sonnet` | model for the agent (`claude-opus-5-6` from 24 Dec; earlier runs used `claude-opus-5-5`, see each `env.txt`) |
| `BENCH_N` | `1,600,all` | fleet sizes (numbers, `half` or `all`) |
| `BENCH_TOOLS` | all three | `wisebucket,agent-alone` to skip the second run of the agent alone |
| `REPS` | `1` | runs per setting; use 5 for 95% confidence intervals |
| `BENCH_QUESTION` | see above | replace the question |
| `BENCH_MAX_TURNS`, `BENCH_TIMEOUT_S` | `150`, `3600` | per-run limits |
| `WB_REF`, `BENCH_REF` | `main`, this branch | git refs built/used on the VM |
| `CLAUDE_VERSION` | latest | Claude Code version installed on the VM (e.g. `2.1.353`) |
| `MAX_HOURS` | `10` | the VM powers off after this, whatever happens |
| `INSTANCE_TYPE`, `DISK_GB` | `m7i.xlarge`, `60` | VM size (AWS only) |
| `AWS_PROFILE`, `AWS_REGION` | your AWS CLI defaults | account and region of the VM (AWS only) |
| `OUT_DIR` | current dir | where `launch.sh` saves the results tarball |

`grade.py … --redo tool:n,…` regrades chosen rows (e.g. after a grading failure).

## Results

Each run's raw files are in `results/<run>/`. Agents vary from run to run, even on the
same flights: with one run per setting, treat accuracy differences as noise.
The December 2026 runs up to `run-2026-12-20b` asked "Which flights aren't normal, and why?",
so don't compare them with runs of the current question. Runs up to `run-2026-12-24` also
included Bagel; the benchmark now compares Wise Bucket with the agent alone only.

`run-2026-12-24c` is the reference run: 5 runs of each tool on all 1,252 flights, Opus 5.6
(`repeat-1252.md`). Wise Bucket took 48% of the agent alone's time (95% interval 35% to 65%)
and 79% of its cost (65% to 96%), without its one-time indexing (32 min). Problems found in
common: 43% between the tools, 48% between two runs of the same tool. Five problems, four of
them crashes, are in all 10 answers. Wise Bucket named the in-flight attitude freeze in 1 of
5 runs, the agent alone in 4 of 5.
