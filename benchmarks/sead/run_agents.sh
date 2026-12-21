#!/usr/bin/env bash
# UAV-SEAD benchmark, real agent runs: Claude Code answers "Which flights aren't normal, and
# why? Export every flight result in a csv file." on 1, 600 and all 1,252 real PX4 flights.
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

# 3. Wise Bucket in its own state folder, extracted before the runs (timed).
export WB_STATE_DIR="$WORK/wb-state" WB_CONFIG="$WORK/wb-config.toml"
[ -f "$WB_CONFIG" ] || "$WB" setup -y --root "sead=$WORK/flights" > /dev/null 2>&1
python3 - "$WB" "$(python3 -c "import json;print(len(json.load(open('$HERE/manifest.json'))['flights']))")" <<'PY'
import subprocess, sys, time
wb, N = sys.argv[1], int(sys.argv[2])
p = subprocess.Popen([wb, "serve"], stdin=subprocess.PIPE, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
p.stdin.write(b'{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"bench","version":"1"}}}\n'
              b'{"jsonrpc":"2.0","method":"notifications/initialized"}\n'
              b'{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"server_info","arguments":{}}}\n'); p.stdin.flush()
t0 = time.time()
while time.time() - t0 < 3600:
    out = subprocess.run([wb, "sql", "--json", "SELECT count(*) FILTER (WHERE status = 'done' AND notes NOT LIKE '%metrics pending%') FROM recordings"], capture_output=True, text=True).stdout
    if f'[{N}]' in ''.join(out.split()):
        break
    time.sleep(5)
p.terminate()
print(f"Wise Bucket store ready in {time.time() - t0:.0f} s")
PY
unset WB_STATE_DIR WB_CONFIG

# 4. One MCP configuration per tool.
cat > configs/wisebucket.json <<JSON
{"mcpServers":{"wb":{"command":"$WB","args":["serve"],"env":{"WB_STATE_DIR":"$WORK/wb-state","WB_CONFIG":"$WORK/wb-config.toml"}}}}
JSON
cat > configs/bagel.json <<JSON
{"mcpServers":{"bagel":{"command":"$WORK/tools/bagel/bin/bagel-mcp","args":["--transport","stdio"],"env":{"CACHE_DIRECTORY":"$WORK/bagel-cache"}}}}
JSON

# The flights are read-only for the runs: no agent can leave notes or scripts beside them.
chmod -R a-w "$WORK/flights"

# 5. The runs: 3 fleet sizes x 3 tools x REPS. Long answers allowed: up to 150 turns, 1 h each.
OUT="${BENCH_OUT:-results/agents.jsonl}"
BENCH_ALLOW_WRITE=1 BENCH_MAX_TURNS="${BENCH_MAX_TURNS:-150}" BENCH_TIMEOUT_S="${BENCH_TIMEOUT_S:-3600}" \
BAGEL_CACHE="$WORK/bagel-cache" ALONE_PYTHON="$WORK/tools/alone/bin/python" \
  python3 "$HERE/agents_sead.py" "$OUT" "$WORK/flights" "$WORK/configs" "$REPS"
echo "Results: $WORK/$OUT"
