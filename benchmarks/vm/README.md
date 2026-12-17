# Benchmarks on a short-lived AWS VM

Runs a benchmark on a fresh EC2 instance with your Claude subscription, then you
copy one tarball back and delete the instance. Nothing is public.

1. On your Mac, once: `claude setup-token` (prints a long-lived token for your
   subscription; revoke it later from your Claude account settings).
2. Launch an instance: Ubuntu 24.04, **m7i.xlarge** (4 vCPU, 16 GB), **60 GB gp3** disk,
   SSH from your IP only.
3. SSH in, then:
   ```
   export CLAUDE_CODE_OAUTH_TOKEN=<token>
   export BENCH_MODEL=claude-opus-5-5          # optional
   curl -fsSLO https://raw.githubusercontent.com/MBagory/wise-bucket/claude/ros-benchmark/benchmarks/vm/run.sh
   nohup bash run.sh > /dev/null 2>&1 &        # survives a dropped SSH session; log in ~/bench/run.log
   ```
4. When `~/bench/run.log` ends with `Done`, copy `~/bench-results.tar.gz` back
   (`scp ubuntu@<ip>:bench-results.tar.gz .`) and terminate the instance.

`out/env.txt` in the tarball records the instance type, CPU, RAM, OS, and the
Wise Bucket, benchmark-script and Claude Code versions.
