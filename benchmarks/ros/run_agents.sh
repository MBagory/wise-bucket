#!/usr/bin/env bash
# Real agent runs for the ROS benchmark: Claude Code answers the same questions with each tool.
# Runs on your own machine with your signed-in `claude`. Needs curl, uv, unzip, about 8 GB free.
# Usage: benchmarks/ros/run_agents.sh [work_dir] [reps]
set -euo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"
WORK="$(mkdir -p "${1:-$HOME/wb-ros-bench}" && cd "${1:-$HOME/wb-ros-bench}" && pwd)"
REPS="${2:-2}"
cd "$WORK"
mkdir -p dl raw bags configs results tools

# 1. Tools, pinned. Both competitors need mcp<2: with today's mcp 2.x they don't start.
[ -x tools/mcap/bin/mcap-mcp-server ] || { uv venv -q -p 3.12 tools/mcap && uv pip install -q -p tools/mcap/bin/python "mcap-mcp-server[all]==0.5.1" "mcp<2"; }
[ -x tools/rosbag/bin/rosbag-mcp ] || { uv venv -q -p 3.12 tools/rosbag && uv pip install -q -p tools/rosbag/bin/python "rosbag-mcp==0.2.0" "mcp<2"; }
[ -x tools/bagel/bin/bagel-mcp ] || { uv venv -q -p 3.12 tools/bagel && uv pip install -q -p tools/bagel/bin/python "bagel-mcp[ros]==2.5.6"; }
[ -x tools/alone/bin/python ] || { uv venv -q -p 3.12 tools/alone && uv pip install -q -p tools/alone/bin/python rosbags numpy; }
WB="${WB:-$(command -v wisebucket || echo "$HOME/.cargo/bin/wisebucket")}"

# 2. Data: the 9 indoor runs of the Unitree Go2 dataset (CC BY 4.0), IMU topic as MCAP.
[ -s dl/indoors.zip ] || curl -L -C - -o dl/indoors.zip "https://zenodo.org/api/records/19336009/files/indoors.zip/content"
[ -d raw/indoors ] || unzip -q dl/indoors.zip -d raw
i=0
for b in $(ls raw/indoors); do
  i=$((i+1)); n=$(printf "L%02d" "$i")
  [ -d "bags/$n" ] || tools/rosbag/bin/rosbags-convert --src "raw/indoors/$b" --dst "bags/$n" --dst-storage mcap \
    --src-typestore ros2_humble --include-msgtype sensor_msgs/msg/Imu > /dev/null
done

# 3. Wise Bucket in its own state folder (your own store and settings are not touched), extracted before the runs.
export WB_STATE_DIR="$WORK/wb-state" WB_CONFIG="$WORK/wb-config.toml"
[ -f "$WB_CONFIG" ] || "$WB" setup -y --root "robot=$WORK/bags" > /dev/null 2>&1
python3 - "$WB" "$WORK" <<'PY'
import json, subprocess, sys, time
wb, work = sys.argv[1], sys.argv[2]
p = subprocess.Popen([wb, "serve"], stdin=subprocess.PIPE, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
p.stdin.write(b'{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"bench","version":"1"}}}\n'
              b'{"jsonrpc":"2.0","method":"notifications/initialized"}\n'
              b'{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"server_info","arguments":{}}}\n'); p.stdin.flush()
t0 = time.time()
while time.time() - t0 < 900:
    out = subprocess.run([wb, "sql", "--json", "SELECT count(*) FILTER (WHERE status = 'done' AND notes NOT LIKE '%metrics pending%') FROM recordings"], capture_output=True, text=True).stdout
    if '[9]' in ''.join(out.split()):
        break
    time.sleep(3)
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
cat > configs/mcap-mcp-server.json <<JSON
{"mcpServers":{"mcap":{"command":"$WORK/tools/mcap/bin/mcap-mcp-server","args":[]}}}
JSON
cat > configs/rosbag-mcp.json <<JSON
{"mcpServers":{"rosbag":{"command":"$WORK/tools/rosbag/bin/rosbag-mcp","args":[]}}}
JSON

# 5. How long each MCP server takes to answer its first request (cold start).
INIT='{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2024-11-05","capabilities":{},"clientInfo":{"name":"bench","version":"0"}}}'
for s in "wisebucket:$WB serve" "bagel:$WORK/tools/bagel/bin/bagel-mcp --transport stdio" "mcap-mcp-server:$WORK/tools/mcap/bin/mcap-mcp-server" "rosbag-mcp:$WORK/tools/rosbag/bin/rosbag-mcp"; do
  name=${s%%:*}; cmd=${s#*:}
  python3 - "$name" $cmd <<PY
import subprocess, sys, time, os
env = {**os.environ, "WB_STATE_DIR": "$WORK/wb-state", "WB_CONFIG": "$WORK/wb-config.toml"}
t0 = time.time()
p = subprocess.Popen(sys.argv[2:], stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, env=env)
p.stdin.write(b'$INIT\n'); p.stdin.flush(); p.stdout.readline()
print(f"{sys.argv[1]:16} starts in {time.time() - t0:.1f} s")
p.kill()
PY
done

# 6. The runs: 5 questions x 4 tools x REPS. BENCH_TOOLS limits the tools, BENCH_OUT the file.
OUT="${BENCH_OUT:-results/agents.jsonl}"
ALONE_PYTHON="$WORK/tools/alone/bin/python" python3 "$HERE/agents.py" "$OUT" "$WORK/bags" "$WORK/configs" "$REPS"
echo "Results: $WORK/$OUT"
