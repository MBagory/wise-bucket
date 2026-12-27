#!/usr/bin/env bash
# UAV-SEAD benchmark, real agent runs: Claude Code answers "Houston, do we have a
# problem?" on 1, 600 and all 1,252 real PX4 flights.
# Runs on your own machine with your signed-in `claude`. Needs curl, uv, python3, about 30 GB free.
# Usage: benchmarks/sead/run_agents.sh [work_dir=~/wb-sead-bench] [reps=1]
# Env: WB (wisebucket binary), BENCH_MODEL, BENCH_TOOLS, BENCH_N, BENCH_OUT.
set -euo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"
WORK="$(mkdir -p "${1:-$HOME/wb-sead-bench}" && cd "${1:-$HOME/wb-sead-bench}" && pwd)"
REPS="${2:-1}"
cd "$WORK"
mkdir -p flights configs results tools

# 1. The agent alone gets a Python with pyulog, the usual ULog reader.
[ -x tools/alone/bin/python ] || { uv venv -q -p 3.12 tools/alone && uv pip install -q -p tools/alone/bin/python pyulog numpy pandas; }
WB="${WB:-$(command -v wisebucket || echo "$HOME/.cargo/bin/wisebucket")}"

# 2. Data: the flights of manifest.json, from Hugging Face (CC BY 4.0).
"$HERE/download.sh" "$WORK/flights"

# 3. One folder of flights, Wise Bucket store and MCP configuration per fleet size, indexed before the runs (timed).
export BENCH_N="${BENCH_N:-1,600,all}"
python3 "$HERE/prepare.py" "$WB" "$WORK" "$BENCH_N"

# The flights are read-only for the runs: no agent can leave notes or scripts beside them.
chmod -R a-w "$WORK/flights" "$WORK/sets"

# 4. The runs: 3 fleet sizes x (Wise Bucket, agent alone, agent alone again) x REPS. Long answers allowed: up to 150 turns, 1 h each.
OUT="${BENCH_OUT:-results/agents.jsonl}"
BENCH_MAX_TURNS="${BENCH_MAX_TURNS:-150}" BENCH_TIMEOUT_S="${BENCH_TIMEOUT_S:-3600}" \
ALONE_PYTHON="$WORK/tools/alone/bin/python" \
  python3 "$HERE/agents_sead.py" "$OUT" "$WORK/sets" "$WORK/configs" "$REPS"
echo "Results: $WORK/$OUT"
