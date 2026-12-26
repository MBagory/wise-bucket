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
export BENCH_MODEL=claude-opus-5-6             # optional; also BENCH_N, REPS, INSTANCE_TYPE…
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

## One-time AWS setup, step by step

With an admin profile (or in the IAM console), create a user that can only do what
`launch.sh` needs, and give it an access key:
```
aws iam create-user --user-name wb-bench
aws iam put-user-policy --user-name wb-bench --policy-name wb-bench \
  --policy-document file://benchmarks/vm/iam-policy.json
aws iam create-access-key --user-name wb-bench          # note AccessKeyId and SecretAccessKey
aws configure --profile wb-bench                        # paste them; pick a region, e.g. ap-southeast-1
```
The account needs a default VPC in that region (new accounts have one) and room for
4 on-demand standard vCPUs (the default quota allows it).

## Check that nothing was left behind

After a run, or if the Mac slept or the script was killed:
```
aws ec2 describe-instances --filters "Name=tag:Name,Values=wb-bench-*" \
  "Name=instance-state-name,Values=pending,running,stopping,stopped" \
  --query 'Reservations[].Instances[].[InstanceId,State.Name]' --output text
aws ec2 describe-key-pairs --filters "Name=key-name,Values=wb-bench-*" --query 'KeyPairs[].KeyName' --output text
aws ec2 describe-security-groups --filters "Name=group-name,Values=wb-bench-*" --query 'SecurityGroups[].GroupId' --output text
```
All three should print nothing. Delete anything listed with `aws ec2 terminate-instances
--instance-ids …`, `aws ec2 delete-key-pair --key-name …` and `aws ec2 delete-security-group
--group-id …`. The disk is deleted with the instance. The `wb-bench` policy allows all three checks.
If you created the user with an older copy of `iam-policy.json`, update it once with the same
`aws iam put-user-policy` command as above (from an admin profile).
