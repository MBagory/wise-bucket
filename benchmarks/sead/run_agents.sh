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

# 1. Tools, pinned. The agent alone gets a Python with pyulog, the usual ULog reader.
[ -x tools/bagel/bin/bagel-mcp ] || { uv venv -q -p 3.12 tools/bagel && uv pip install -q -p tools/bagel/bin/python "bagel-mcp[px4]==2.5.6"; }
[ -x tools/alone/bin/python ] || { uv venv -q -p 3.12 tools/alone && uv pip install -q -p tools/alone/bin/python pyulog numpy pandas; }
WB="${WB:-$(command -v wisebucket || echo "$HOME/.cargo/bin/wisebucket")}"

# 2. Data: the flights of manifest.json, from Hugging Face (CC BY 4.0).
"$HERE/download.sh" "$WORK/flights"

# 3. One folder of flights and one Wise Bucket store per fleet size, indexed before the runs (timed).
export BENCH_N="${BENCH_N:-1,600,all}"
python3 "$HERE/prepare.py" "$WB" "$WORK" "$BENCH_N"

# 4. Bagel's MCP configuration (prepare.py writes Wise Bucket's).
cat > configs/bagel.json <<JSON
{"mcpServers":{"bagel":{"command":"$WORK/tools/bagel/bin/bagel-mcp","args":["--transport","stdio"],"env":{"CACHE_DIRECTORY":"$WORK/bagel-cache"}}}}
JSON

# The flights are read-only for the runs: no agent can leave notes or scripts beside them.
chmod -R a-w "$WORK/flights" "$WORK/sets"

# 5. The runs: 3 fleet sizes x 3 tools x REPS. Long answers allowed: up to 150 turns, 1 h each.
OUT="${BENCH_OUT:-results/agents.jsonl}"
BENCH_MAX_TURNS="${BENCH_MAX_TURNS:-150}" BENCH_TIMEOUT_S="${BENCH_TIMEOUT_S:-3600}" \
BAGEL_CACHE="$WORK/bagel-cache" ALONE_PYTHON="$WORK/tools/alone/bin/python" \
  python3 "$HERE/agents_sead.py" "$OUT" "$WORK/sets" "$WORK/configs" "$REPS"
echo "Results: $WORK/$OUT"
