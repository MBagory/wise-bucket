#!/usr/bin/env bash
# Reproduce the Wise Bucket vs Bagel benchmark (tool level, no LLM).
# Needs: curl, uv, about 15 GB free. Takes about 45 minutes on 4 cores.
# Usage: benchmarks/bagel/run.sh [work_dir]
set -euo pipefail

HERE="$(cd "$(dirname "$0")" && pwd)"
WORK="$(mkdir -p "${1:-/tmp/wb-bagel-bench}" && cd "${1:-/tmp/wb-bagel-bench}" && pwd)"
cd "$WORK"
mkdir -p install logs/ulg results

# 1. Install both tools, each in its own folder.
curl --proto '=https' --tlsv1.2 -LsSf https://github.com/MBagory/wise-bucket/releases/download/v0.4.0/wisebucket-installer.sh \
  | env CARGO_HOME="$WORK/install/wb-home" WISEBUCKET_NO_MODIFY_PATH=1 sh
uv venv -q -p 3.12 install/bagel-venv
uv pip install -p install/bagel-venv/bin/python "bagel-mcp[px4]==2.5.6"
PY="$WORK/install/bagel-venv/bin/python"   # Bagel's venv also brings the MCP client and pyulog
export WB="$WORK/install/wb-home/bin/wisebucket" BAGEL="$WORK/install/bagel-venv/bin/bagel-mcp" BAGEL_CACHE="$WORK/bagel-cache"

# 2. The 200 public Flight Review logs listed in manifest.json.
"$PY" -I -c 'import json,sys; [print(x["id"]) for x in json.load(open(sys.argv[1]))]' "$HERE/manifest.json" > logs/ids.txt
xargs -P 3 -I{} sh -c 'test -s logs/ulg/{}.ulg || curl -sSfL -o logs/ulg/{}.ulg "https://review.px4.io/download?log={}"' < logs/ids.txt
for n in 10 50 200; do
  mkdir -p "logs/fleet$n"
  head -"$n" logs/ids.txt | while read -r i; do ln -f "logs/ulg/$i.ulg" "logs/fleet$n/$i.ulg"; done
done

# 3. Wise Bucket's one-time extraction, one store per fleet size.
for n in 10 50 200; do
  export WB_STATE_DIR="$WORK/wb$n" WB_CONFIG="$WORK/wb$n.toml"
  "$WB" setup -y --root "flights=$WORK/logs/fleet$n" > /dev/null
  "$PY" -I "$HERE/ingest_wb.py" "$WB" "results/ingest$n.json" "$n"
done
unset WB_STATE_DIR WB_CONFIG

# 4. Queries. Nothing else should run on the machine meanwhile.
"$PY" -I "$HERE/bench.py" context results/context.json logs/fleet10 "$WORK/wb200" "$WORK/wb200.toml"
"$PY" -I "$HERE/survey_describe.py" logs/fleet10 results/describe_survey.json
"$PY" -I "$HERE/bench.py" single results/single.json logs/fleet10 "$WORK/wb200" "$WORK/wb200.toml" 10
for n in 10 50 200; do
  "$PY" -I "$HERE/bench.py" fleet "results/fleet$n.json" "logs/fleet$n" "$WORK/wb$n" "$WORK/wb$n.toml"
done

# 5. Reference answers from pyulog, then the tables.
"$PY" -I "$HERE/reference.py" logs/fleet200 results/reference.json
cp "$HERE/results/setup.json" results/   # install and indexing figures: fill in from step 1 and results/ingest*.json
python3 -I "$HERE/analyze.py" results
