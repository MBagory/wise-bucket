#!/usr/bin/env bash
# Run a benchmark on a short-lived EC2 instance, from your Mac, end to end:
# creates a throwaway key pair and security group (SSH from your IP only), starts the
# instance, runs run.sh on it, waits, copies the results back, then terminates the
# instance and deletes the key pair and security group, also on error or Ctrl-C.
# As a last safety net the instance powers itself off (and is terminated) after MAX_HOURS.
#
# Needs: AWS CLI v2 configured (`aws configure`), and
#   export CLAUDE_CODE_OAUTH_TOKEN=...   (from `claude setup-token`), or ANTHROPIC_API_KEY=...
# Usage: benchmarks/vm/launch.sh
# Env (optional): AWS_REGION, INSTANCE_TYPE (m7i.xlarge), DISK_GB (60), MAX_HOURS (10),
#   OUT_DIR (where the tarball goes), and what run.sh takes: BENCH, BENCH_REF, WB_REF, BENCH_MODEL,
#   BENCH_N, BENCH_TOOLS, REPS, CLAUDE_VERSION, BENCH_QUESTION, BENCH_MAX_TURNS, BENCH_TIMEOUT_S.
set -euo pipefail
: "${CLAUDE_CODE_OAUTH_TOKEN:=}" "${ANTHROPIC_API_KEY:=}"
[ -n "$CLAUDE_CODE_OAUTH_TOKEN$ANTHROPIC_API_KEY" ] || { echo "export CLAUDE_CODE_OAUTH_TOKEN (claude setup-token, subscription) or ANTHROPIC_API_KEY (API billing) first"; exit 1; }
HERE="$(cd "$(dirname "$0")" && pwd)"
TYPE="${INSTANCE_TYPE:-m7i.xlarge}" DISK="${DISK_GB:-60}" MAX_HOURS="${MAX_HOURS:-10}"
NAME="wb-bench-$(date +%Y%m%d-%H%M%S)"
OUT="${OUT_DIR:-$PWD}/$NAME.tar.gz"
TMP="$(mktemp -d)"; KEY="$TMP/key.pem"
SSH=(ssh -i "$KEY" -o StrictHostKeyChecking=no -o UserKnownHostsFile=/dev/null -o LogLevel=ERROR -o ConnectTimeout=10)
ID="" SG=""

cleanup() {
  echo "Cleaning up…"
  [ -n "$ID" ] && aws ec2 terminate-instances --instance-ids "$ID" > /dev/null && aws ec2 wait instance-terminated --instance-ids "$ID" && echo "Instance $ID terminated."
  [ -n "$SG" ] && aws ec2 delete-security-group --group-id "$SG" && echo "Security group deleted."
  aws ec2 delete-key-pair --key-name "$NAME" 2> /dev/null || true
  rm -rf "$TMP"
}
trap cleanup EXIT

# 1. Throwaway key pair and security group (SSH from this machine's public IP only).
aws ec2 create-key-pair --key-name "$NAME" --query KeyMaterial --output text > "$KEY"; chmod 600 "$KEY"
MYIP="$(curl -fsS https://checkip.amazonaws.com)"
SG="$(aws ec2 create-security-group --group-name "$NAME" --description "Wise Bucket benchmark, temporary" --query GroupId --output text)"
aws ec2 authorize-security-group-ingress --group-id "$SG" --protocol tcp --port 22 --cidr "$MYIP/32" > /dev/null

# 2. The instance: latest Ubuntu 24.04, gp3 disk, terminates itself when it powers off.
AMI="$(aws ssm get-parameter --name /aws/service/canonical/ubuntu/server/24.04/stable/current/amd64/hvm/ebs-gp3/ami-id --query Parameter.Value --output text)"
ID="$(aws ec2 run-instances --image-id "$AMI" --instance-type "$TYPE" --key-name "$NAME" --security-group-ids "$SG" \
  --instance-initiated-shutdown-behavior terminate \
  --block-device-mappings "DeviceName=/dev/sda1,Ebs={VolumeSize=$DISK,VolumeType=gp3,DeleteOnTermination=true}" \
  --tag-specifications "ResourceType=instance,Tags=[{Key=Name,Value=$NAME}]" --query 'Instances[0].InstanceId' --output text)"
echo "Instance $ID ($TYPE) starting…"
aws ec2 wait instance-running --instance-ids "$ID"
IP="$(aws ec2 describe-instances --instance-ids "$ID" --query 'Reservations[0].Instances[0].PublicIpAddress' --output text)"
until "${SSH[@]}" "ubuntu@$IP" true 2> /dev/null; do sleep 5; done
echo "Connected to $IP."

# 3. Start the run, detached; the safety net powers the instance off after MAX_HOURS.
scp -q -i "$KEY" -o StrictHostKeyChecking=no -o UserKnownHostsFile=/dev/null "$HERE/run.sh" "ubuntu@$IP:run.sh"
ENVV=""
for v in BENCH BENCH_REF WB_REF BENCH_MODEL BENCH_N BENCH_TOOLS REPS CLAUDE_VERSION BENCH_QUESTION BENCH_MAX_TURNS BENCH_TIMEOUT_S; do
  [ -n "${!v:-}" ] && ENVV+="$v=$(printf %q "${!v}") "
done
"${SSH[@]}" "ubuntu@$IP" "sudo shutdown -h +$((MAX_HOURS * 60)) > /dev/null 2>&1; \
  CLAUDE_CODE_OAUTH_TOKEN=$(printf %q "$CLAUDE_CODE_OAUTH_TOKEN") ANTHROPIC_API_KEY=$(printf %q "$ANTHROPIC_API_KEY") $ENVV nohup bash run.sh > run.out 2>&1 < /dev/null & echo started"

# 4. Wait for the end, showing the last log line every minute.
while true; do
  sleep 60
  # One call: 0 = results ready, 1 = still running, 2 = run.sh gone; 255 = SSH itself
  # failed (network down, e.g. just after the Mac wakes up): just try again later.
  set +e
  "${SSH[@]}" "ubuntu@$IP" "test -f bench-results.tar.gz && exit 0; pgrep -f '[b]ash run.sh' > /dev/null && exit 1; exit 2" 2> /dev/null
  st=$?
  set -e
  if [ "$st" = 0 ]; then break; fi
  if [ "$st" = 255 ]; then echo "$(date +%H:%M) (VM not reachable, retrying)"; continue; fi
  if [ "$st" = 2 ]; then
    echo "run.sh stopped without results. Last lines:"; "${SSH[@]}" "ubuntu@$IP" "tail -20 run.out" || true
    scp -q -i "$KEY" -o StrictHostKeyChecking=no -o UserKnownHostsFile=/dev/null "ubuntu@$IP:run.out" "${OUT%.tar.gz}.log" || true
    exit 1
  fi
  echo "$(date +%H:%M) $("${SSH[@]}" "ubuntu@$IP" "tail -1 bench/run.log 2>/dev/null | cut -c1-120" 2> /dev/null || echo '(no log yet)')"
done

# 5. Results back; the trap terminates the instance.
scp -q -i "$KEY" -o StrictHostKeyChecking=no -o UserKnownHostsFile=/dev/null "ubuntu@$IP:bench-results.tar.gz" "$OUT"
echo "Results: $OUT"
