#!/usr/bin/env bash
# Run a benchmark end to end on a fresh, short-lived Ubuntu 24.04 VM (made for AWS EC2),
# so the hardware and every tool version are known and written down with the results.
#
# On the VM:
#   export CLAUDE_CODE_OAUTH_TOKEN=...      # from `claude setup-token` on your own machine
#   curl -fsSLO https://raw.githubusercontent.com/MBagory/wise-bucket/<branch>/benchmarks/vm/run.sh
#   bash run.sh                             # then copy ~/bench-results.tar.gz back and delete the VM
#
# Env (all optional):
#   BENCH       sead (default)              which benchmark to run
#   BENCH_REF   claude/ros-benchmark        git ref of the benchmark scripts
#   WB_REF      main                        git ref of Wise Bucket to build (main has the 0.4.1 fix)
#   CLAUDE_VERSION  (latest)                Claude Code version to install
#   BENCH_MODEL, BENCH_N, BENCH_TOOLS, REPS (default 1)   passed to the benchmark
set -euo pipefail
: "${CLAUDE_CODE_OAUTH_TOKEN:=}" "${ANTHROPIC_API_KEY:=}"
[ -n "$CLAUDE_CODE_OAUTH_TOKEN$ANTHROPIC_API_KEY" ] || { echo "export CLAUDE_CODE_OAUTH_TOKEN (claude setup-token, subscription) or ANTHROPIC_API_KEY (API billing) first"; exit 1; }
[ -n "$ANTHROPIC_API_KEY" ] || unset ANTHROPIC_API_KEY
[ -n "$CLAUDE_CODE_OAUTH_TOKEN" ] || unset CLAUDE_CODE_OAUTH_TOKEN
BENCH="${BENCH:-sead}" BENCH_REF="${BENCH_REF:-claude/ros-benchmark}" WB_REF="${WB_REF:-main}" REPS="${REPS:-1}"
REPO=https://github.com/MBagory/wise-bucket
W="$HOME/bench"; mkdir -p "$W"; cd "$W"
exec > >(tee -a "$W/run.log") 2>&1

# 1. System packages, Rust, uv, Claude Code.
sudo apt-get update -qq
sudo DEBIAN_FRONTEND=noninteractive apt-get install -y -qq build-essential pkg-config libssl-dev git curl unzip jq python3 python3-venv
command -v cargo >/dev/null || { curl -fsSL https://sh.rustup.rs | sh -s -- -y --profile minimal; }
. "$HOME/.cargo/env"
command -v uv >/dev/null || { curl -fsSL https://astral.sh/uv/install.sh | sh; }
export PATH="$HOME/.local/bin:$PATH"
command -v claude >/dev/null || { curl -fsSL https://claude.ai/install.sh | bash -s ${CLAUDE_VERSION:-}; }
export PATH="$HOME/.local/bin:$PATH"

# 2. Wise Bucket at WB_REF, and the benchmark scripts at BENCH_REF.
[ -d wise-bucket ] || git clone -q "$REPO" wise-bucket
git -C wise-bucket fetch -q origin "$WB_REF" && git -C wise-bucket checkout -q FETCH_HEAD
WB_SHA=$(git -C wise-bucket rev-parse HEAD)
cargo install -q --locked --path wise-bucket/crates/wb-server --root "$W/wb"
export WB="$W/wb/bin/wisebucket"
[ -d scripts ] || git clone -q "$REPO" scripts
git -C scripts fetch -q origin "$BENCH_REF" && git -C scripts checkout -q FETCH_HEAD

# 3. Write down the machine and versions.
mkdir -p "$W/out"
{
  echo "date: $(date -u +%FT%TZ)"
  echo "instance: $(curl -s -m 2 -H "X-aws-ec2-metadata-token: $(curl -s -m 2 -X PUT http://169.254.169.254/latest/api/token -H 'X-aws-ec2-metadata-token-ttl-seconds: 60')" http://169.254.169.254/latest/meta-data/instance-type || echo unknown)"
  echo "cpu: $(lscpu | sed -n 's/^Model name: *//p') x $(nproc)"
  echo "ram: $(free -g | awk '/Mem:/{print $2}') GB"
  echo "disk free: $(df -h "$W" | awk 'NR==2{print $4}')"
  echo "os: $(. /etc/os-release; echo "$PRETTY_NAME")"
  echo "wisebucket: $("$WB" --version) ($WB_SHA)"
  echo "benchmark scripts: $(git -C scripts rev-parse HEAD) ($BENCH_REF)"
  echo "claude: $(claude --version)"
  echo "model: ${BENCH_MODEL:-sonnet}"
} | tee "$W/out/env.txt"

# 4. The benchmark, then the grading.
case "$BENCH" in
  sead)
    bash scripts/benchmarks/sead/run_agents.sh "$W/sead" "$REPS"
    # A grading failure must not lose the runs: they are packed anyway and can be graded again.
    { python3 scripts/benchmarks/sead/grade.py "$W/sead/results/agents.jsonl" "$W/sead/results/graded.jsonl" &&
      python3 scripts/benchmarks/sead/compare.py "$W/sead/results/agents.jsonl" "$W/sead/results/graded.jsonl" "$W/sead/results/summary.md" &&
      if [ "$REPS" -gt 1 ]; then python3 scripts/benchmarks/sead/repeat.py "$W/sead/results/agents.jsonl" "$W/sead/results"; fi
    } || echo "Grading failed; agents.jsonl is still in the results, rerun grade.py on it"
    cp -r "$W/sead/results" "$W/out/" ;;
  *) echo "unknown BENCH=$BENCH"; exit 1 ;;
esac

# 5. One file to copy back.
cp "$W/run.log" "$W/out/"
tar -czf "$HOME/bench-results.tmp" -C "$W" out && mv "$HOME/bench-results.tmp" "$HOME/bench-results.tar.gz"
echo "Done: $HOME/bench-results.tar.gz"
