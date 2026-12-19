#!/usr/bin/env bash
# Download the flights listed in manifest.json from Hugging Face into <dir>/<id>.ulg.
# Usage: benchmarks/sead/download.sh <dir>
set -euo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"
DIR="${1:?target dir}"
BASE="https://huggingface.co/datasets/aykutkabaoglu/uav-flight-anomaly-dataset/resolve/main"
python3 -c "import json;[print(f['file']) for f in json.load(open('$HERE/manifest.json'))['flights']]" |
  xargs -P 8 -I{} sh -c 'f="$1"; o="$2/${f#ulg_files/}"; [ -s "$o" ] || { mkdir -p "$(dirname "$o")"; curl -sfL --retry 4 -o "$o.part" "$3/$f" && mv "$o.part" "$o"; }' _ {} "$DIR" "$BASE"
echo "$(find "$DIR" -name '*.ulg' -size +0 | wc -l) flights in $DIR"
