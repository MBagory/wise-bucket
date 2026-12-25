# Benchmarks on a short-lived AWS VM

One command on your Mac starts an EC2 instance, runs the benchmark with your Claude
subscription, copies the results back, and deletes the instance, its throwaway key
pair and security group (also on error or Ctrl-C). Nothing is public.

Once:
- AWS CLI v2 and a dedicated IAM user with only the rights in `iam-policy.json`
  (EC2 instances, key pairs, security groups, and reading the public Ubuntu image ID):
  `aws configure --profile wb-bench`, then `export AWS_PROFILE=wb-bench` before each run.
- `claude setup-token` on your Mac: prints a long-lived token for your subscription.

Each run:
```
export CLAUDE_CODE_OAUTH_TOKEN=<token>
export BENCH_MODEL=claude-opus-5-5             # optional; also BENCH_N, REPS, INSTANCE_TYPE…
benchmarks/vm/launch.sh
```
It prints the last log line every minute and ends with `Results: ./wb-bench-<date>.tar.gz`.
Keep the Mac awake while it runs (`caffeinate -i benchmarks/vm/launch.sh`). If the Mac
sleeps or the script is killed, the instance still powers itself off and is terminated
after `MAX_HOURS` (10 by default); the key pair and security group then stay behind
(named `wb-bench-…`, delete them in the EC2 console).

Defaults: Ubuntu 24.04, m7i.xlarge (4 vCPU, 16 GB), 60 GB gp3. `out/env.txt` in the
tarball records the instance type, CPU, RAM, OS and every version used.

`run.sh` is what runs on the instance; it also works by hand on any fresh Ubuntu VM.
