"""Real agent runs: Claude Code answers the same questions with each tool, and we
record its own numbers: wall time, turns, tokens, and the peak context per turn.

Usage: python agents.py <out.jsonl> <bags_dir> <configs_dir> [reps]
Needs `claude` on PATH, signed in. Each run uses a fresh empty working directory,
only the MCP server under test (--strict-mcp-config), and only its tools; the
"agent alone" run gets Bash, Read and Write and a Python with rosbags instead.
"""
import json, os, pathlib, re, subprocess, sys, tempfile, time

MODEL = os.environ.get("BENCH_MODEL", "sonnet")
MAX_TURNS = os.environ.get("BENCH_MAX_TURNS", "60")
# Same for every tool. Headless runs have nobody to answer, so an agent that stops to ask
# permission (Bagel's tool guidance asks for approval before writing outputs) never answers.
UNATTENDED = ("You are running unattended, as part of a benchmark. Nobody will answer questions "
              "or approve steps before you finish, so do not stop to ask. You are authorized to use "
              "every tool you have, including tools that write to their own output or cache folders, "
              "but do not modify the input log files. Save any file you produce in the current working "
              "directory. Do the whole task and give your final answer.")
# Lets MCP-only agents save files (e.g. a CSV export) with the Write tool, but still not
# read logs or run code themselves. agent-alone always has Write.
ALLOW_WRITE = os.environ.get("BENCH_ALLOW_WRITE") == "1"
MAX_FILE_BYTES = 2_000_000
TIMEOUT_S = int(os.environ.get("BENCH_TIMEOUT_S", "1800"))
# BENCH_TOOLS=rosbag-mcp,mcap-mcp-server re-runs only those tools.
ONLY = [t for t in os.environ.get("BENCH_TOOLS", "").split(",") if t]

QUESTIONS = {
    "peak_vertical_accel": "In run {single}, what was the peak vertical acceleration (IMU linear_acceleration.z)? Give the number in m/s².",
    "max_yaw_rate": "In run {single}, what was the largest absolute yaw rate (IMU angular_velocity.z)? Give the number in rad/s.",
    "longest_imu_gap": "In run {single}, what was the longest gap between two consecutive IMU messages? Give it in milliseconds.",
    "run_with_peak_accel": "Across all runs, which run had the highest peak vertical acceleration (IMU linear_acceleration.z)? List each run with its peak.",
    "mean_yaw_rate_per_run": "Compare the mean absolute yaw rate (IMU angular_velocity.z) across all runs. List each run with its value.",
}
PREAMBLE = ("The recordings are ROS 2 bags (MCAP) of a Unitree Go2 quadruped, one folder per run, in {bags}. "
            "The IMU topic is /imu_measurement. Answer the question below with exact numbers computed from the data. "
            "Question: ")

# The default set: one open question, asked on the first N runs (same wording, only
# the list changes), and one exact question as a correctness anchor. BENCH_SET=precise
# runs the 5 precise questions above instead.
TRIAGE_N = (1, 3, 6, 9)
TRIAGE = ("Here {what} from a Unitree Go2 robot: ROS 2 bags (MCAP), one folder each: {paths}. "
          "What happened in these runs? Is it normal?")
EXACT = ("The recordings are ROS 2 bags (MCAP) of a Unitree Go2 quadruped, one folder per run, in {bags}. "
         "The IMU topic is /imu_measurement. Answer with exact numbers computed from the data. Question: "
         + QUESTIONS["mean_yaw_rate_per_run"])


def prompts(bags):
    runs = sorted(p for p in pathlib.Path(bags).iterdir() if (p / "metadata.yaml").exists())
    if os.environ.get("BENCH_SET") == "precise":
        single = runs[2].name
        return [(q, PREAMBLE.format(bags=bags) + t.format(single=single)) for q, t in QUESTIONS.items()]
    out = [(f"triage@{n}", TRIAGE.format(what="is 1 recording" if n == 1 else f"are {n} recordings", paths=", ".join(str(r) for r in runs[:n]))) for n in TRIAGE_N if n <= len(runs)]
    return out + [("mean_yaw_rate_per_run", EXACT.format(bags=bags))]


TOOLS = {
    # name: (mcp config file or None, allowed tools)
    "wisebucket": ("wisebucket.json", "mcp__wb"),
    "bagel": ("bagel.json", "mcp__bagel"),
    "mcap-mcp-server": ("mcap-mcp-server.json", "mcp__mcap"),
    "rosbag-mcp": ("rosbag-mcp.json", "mcp__rosbag"),
    "agent-alone": (None, "Bash,Read,Write"),
}


def run_one(tool, q, prompt, configs, alone_python):
    cfg, allowed = TOOLS[tool]
    # Every run starts blank: a new working dir and a new Claude Code config dir, so no
    # memory, session history, settings or files from an earlier run can carry over.
    with tempfile.TemporaryDirectory() as cwd, tempfile.TemporaryDirectory() as config_dir:
        cmd = ["claude", "-p", prompt, "--model", MODEL, "--max-turns", MAX_TURNS,
               "--output-format", "stream-json", "--verbose", "--allowedTools", allowed,
               "--strict-mcp-config", "--append-system-prompt", UNATTENDED]
        if cfg:
            cmd += ["--mcp-config", str(pathlib.Path(configs) / cfg)]
            blocked = "Bash,Read,Write,Edit,Glob,Grep,WebFetch,WebSearch,Task,NotebookEdit"
            if ALLOW_WRITE:
                blocked = blocked.replace("Write,", "")
                cmd[cmd.index("--allowedTools") + 1] = allowed + ",Write"
            cmd += ["--disallowedTools", blocked]
        else:
            cmd += ["--mcp-config", '{"mcpServers":{}}']
            prompt_env = {"PATH": f"{pathlib.Path(alone_python).parent}:{os.environ['PATH']}"}
        # Claude Code gives an MCP server 30 s to start by default. Python servers can
        # take longer on a cold Mac, so allow 2 min: a slow start is timed, not a failure.
        env = {"MCP_TIMEOUT": "120000", **os.environ, **(prompt_env if not cfg else {}),
               "CLAUDE_CONFIG_DIR": config_dir}
        t0 = time.monotonic()
        try:
            p = subprocess.run(cmd, cwd=cwd, capture_output=True, text=True, env=env, timeout=TIMEOUT_S)
        except subprocess.TimeoutExpired as e:
            # Keep what was streamed so far; the row is marked as an error (no result record).
            p = subprocess.CompletedProcess(cmd, -1, (e.stdout or b"").decode() if isinstance(e.stdout, bytes) else (e.stdout or ""),
                                            f"timeout after {TIMEOUT_S} s")
        wall = time.monotonic() - t0
        # Files the agent saved (e.g. the CSV export), kept before the dir is deleted.
        files = {}
        for f in sorted(pathlib.Path(cwd).rglob("*.csv")):
            if f.is_file():
                files[str(f.relative_to(cwd))] = f.read_bytes()[:MAX_FILE_BYTES].decode("utf-8", "replace")
    # first = the first prompt: Claude Code's instructions, the tool definitions and the
    # question, before any tool ran. peak - first = what the work itself added.
    peak, first, turns, tool_calls, tool_result_bytes, final = 0, None, 0, 0, 0, None
    for line in p.stdout.splitlines():
        try:
            ev = json.loads(line)
        except ValueError:
            continue
        if ev.get("type") == "assistant":
            u = ev["message"].get("usage", {})
            ctx = u.get("input_tokens", 0) + u.get("cache_creation_input_tokens", 0) + u.get("cache_read_input_tokens", 0)
            peak = max(peak, ctx)
            first = ctx if first is None else first
            tool_calls += sum(1 for c in ev["message"].get("content", []) if c.get("type") == "tool_use")
        elif ev.get("type") == "user":
            for c in ev.get("message", {}).get("content", []):
                if isinstance(c, dict) and c.get("type") == "tool_result":
                    body = c.get("content")
                    tool_result_bytes += len(json.dumps(body).encode()) if not isinstance(body, str) else len(body.encode())
        elif ev.get("type") == "result":
            final = ev
    u = (final or {}).get("usage", {})
    return {
        "tool": tool, "q": q, "model": MODEL, "wall_s": round(wall, 2),
        "duration_ms": (final or {}).get("duration_ms"), "turns": (final or {}).get("num_turns"),
        "tool_calls": tool_calls, "tool_result_bytes": tool_result_bytes, "peak_context_tokens": peak,
        "first_context_tokens": first, "work_context_tokens": peak - (first or 0),
        "input_tokens": u.get("input_tokens"), "cache_creation_input_tokens": u.get("cache_creation_input_tokens"),
        "cache_read_input_tokens": u.get("cache_read_input_tokens"), "output_tokens": u.get("output_tokens"),
        "cost_usd": (final or {}).get("total_cost_usd"), "is_error": (final or {}).get("is_error", True),
        "result": (final or {}).get("result", p.stderr[-800:]),
        "files": files,
    }


LIMIT_WAIT_S, LIMIT_MAX_WAIT_S = 900, 8 * 3600
# e.g. "You've hit your 5-hour limit · resets 8:10pm (UTC)", "Claude AI usage limit reached".
LIMIT_RE = re.compile(r"hit your .{0,20}limit|usage limit|limit reached|rate.?limit|overloaded", re.I)


def hit_limit(text):
    """True when Claude refused for quota or capacity, not because the task failed."""
    return bool(LIMIT_RE.search(text or ""))


def run_until_answered(*args):
    """run_one, but a run stopped by the subscription's usage limit is thrown away and
    started again after a pause (every 15 min, for up to 8 h), so it is never scored."""
    waited = 0
    while True:
        row = run_one(*args)
        if not (row["is_error"] and hit_limit(row["result"])) or waited >= LIMIT_MAX_WAIT_S:
            row["limit_wait_s"] = waited
            return row
        print(f"  usage limit hit ({row['result'][:120]!r}); retrying in {LIMIT_WAIT_S // 60} min", flush=True)
        time.sleep(LIMIT_WAIT_S)
        waited += LIMIT_WAIT_S


def main(out, bags, configs, reps="2"):
    alone_python = os.environ["ALONE_PYTHON"]
    with open(out, "a") as f:
        for r in range(int(reps)):
            for q, prompt in prompts(bags):
                for tool in [t for t in TOOLS if not ONLY or t in ONLY]:
                    row = run_one(tool, q, prompt, configs, alone_python)
                    row["rep"] = r
                    f.write(json.dumps(row) + "\n"); f.flush()
                    print(f"{q:24} {tool:16} {row['wall_s']:7.1f}s turns={row['turns']} peak_ctx={row['peak_context_tokens']} err={row['is_error']}", flush=True)


if __name__ == "__main__":
    main(*sys.argv[1:])
