"""Tool-level benchmark on ROS 2 recordings (MCAP): Wise Bucket, Bagel, mcap-mcp-server,
rosbag-mcp, and the agent alone (a Python script with the rosbags library).

Fleet questions are asked on the first N runs, N in FLEET_N, so the same question
shows how each tool scales with the number of recordings.

For each question and each tool, the call sequence an agent needs is run in a
fresh process: discovery calls the tool's own instructions ask for, then the
calls that answer. Recorded: time of each call, bytes each call returns (what
enters the agent's context), and the answer, checked against a reference.

Usage: python bench_ros.py <out.json> <bags_dir> <wb_state> <wb_config> <single_bag>
Env: WB, BAGEL, MCAPSRV, ROSBAGMCP (server binaries), BAGEL_CACHE, ROSBAGS_PY (python with rosbags).
"""
import asyncio, json, os, pathlib, subprocess, sys, time
sys.path.insert(0, os.path.join(os.path.dirname(__file__), "..", "bagel"))
for _k in ("BAGEL", "BAGEL_CACHE"):
    os.environ.setdefault(_k, "unused")
from bench import Server  # the MCP client of the Bagel benchmark
import shutil

WB, BAGEL, MCAPSRV, ROSBAGMCP, ROSBAGS_PY = (os.environ[k] for k in ("WB", "BAGEL", "MCAPSRV", "ROSBAGMCP", "ROSBAGS_PY"))
BAGEL_CACHE = pathlib.Path(os.environ["BAGEL_CACHE"])
FLEET_N = (1, 3, 6, 9)
TOPIC = "/imu_measurement"
HERE = pathlib.Path(__file__).parent


def bags(d):
    return sorted(p for p in pathlib.Path(d).iterdir() if (p / "metadata.yaml").exists())


def mcap_of(bag):
    return str(next(bag.glob("*.mcap")))


# --- Questions -------------------------------------------------------------
# single: one bag. fleet: every bag. Each tool gives the calls that answer it.
SINGLE = {
    "peak_vertical_accel": "What was the peak vertical acceleration?",
    "max_yaw_rate": "What was the largest absolute yaw rate?",
    "longest_imu_gap": "What was the longest gap between IMU messages?",
}
FLEET = {
    "run_with_peak_accel": "Which run had the highest peak vertical acceleration?",
    "mean_yaw_rate_per_run": "Compare the mean absolute yaw rate across runs.",
}

WB_SQL = {
    "peak_vertical_accel": "SELECT max(\"linear_acceleration.z\") AS v FROM stream('/imu_measurement', '{rec}')",
    "max_yaw_rate": "SELECT max(abs(\"angular_velocity.z\")) AS v FROM stream('/imu_measurement', '{rec}')",
    "longest_imu_gap": "SELECT max(dt) AS v FROM (SELECT (t - lag(t) OVER (ORDER BY t)) AS dt FROM stream('/imu_measurement', '{rec}'))",
    "run_with_peak_accel": "SELECT recording, max(\"linear_acceleration.z\") AS v FROM stream('/imu_measurement') WHERE recording IN ({recs}) GROUP BY recording ORDER BY v DESC",
    "mean_yaw_rate_per_run": "SELECT recording, avg(abs(\"angular_velocity.z\")) AS v FROM stream('/imu_measurement') WHERE recording IN ({recs}) GROUP BY recording ORDER BY recording",
}
MCAP_SQL = {
    "peak_vertical_accel": "SELECT max(linear_acceleration_z) AS v FROM {t}",
    "max_yaw_rate": "SELECT max(abs(angular_velocity_z)) AS v FROM {t}",
    "longest_imu_gap": "SELECT max(dt) AS v FROM (SELECT timestamp_us - lag(timestamp_us) OVER (ORDER BY timestamp_us) AS dt FROM {t})",
    "run_with_peak_accel": "max(linear_acceleration_z)",
    "mean_yaw_rate_per_run": "avg(abs(angular_velocity_z))",
}

# Bagel: one topic of one file per query_messages call; the table is the topic name.
_B = '"/imu_measurement"'
BAGEL_SQL = {
    "peak_vertical_accel": f'SELECT max({_B}.linear_acceleration.z) AS v FROM {_B}',
    "max_yaw_rate": f'SELECT max(abs({_B}.angular_velocity.z)) AS v FROM {_B}',
    "longest_imu_gap": f'SELECT max(dt) * 1000 AS v_ms FROM (SELECT timestamp_seconds - lag(timestamp_seconds) OVER (ORDER BY timestamp_seconds) AS dt FROM {_B})',
    "run_with_peak_accel": f'SELECT max({_B}.linear_acceleration.z) AS v FROM {_B}',
    "mean_yaw_rate_per_run": f'SELECT avg(abs({_B}.angular_velocity.z)) AS v FROM {_B}',
}

SCRIPT = HERE / "agent_alone.py"   # what an agent without a log tool would write


async def run_wb(state, config, q, bag, all_bags):
    env = {**os.environ, "WB_STATE_DIR": state, "WB_CONFIG": config}
    calls = []
    async with Server([WB, "serve"], env) as s:
        calls.append(("server_info", await s.call("server_info", {})))
        calls.append(("sql:columns", await s.call("sql", {"query": "SELECT stream, columns FROM streams WHERE stream = '/imu_measurement' LIMIT 1"})))
        rec = f"robot:{bag.name}" if bag else None
        recs = ", ".join(f"'robot:{b.name}'" for b in all_bags)
        calls.append(("sql", await s.call("sql", {"query": WB_SQL[q].format(rec=rec, recs=recs)})))
    return calls


async def run_bagel(q, bag, all_bags):
    # Cold: Bagel decodes a topic into its Arrow cache on first query; start empty,
    # as for a recording it has not seen yet.
    shutil.rmtree(BAGEL_CACHE / "data", ignore_errors=True)
    calls = []
    async with Server([BAGEL, "--transport", "stdio"], {**os.environ, "CACHE_DIRECTORY": str(BAGEL_CACHE)}) as s:
        targets = [bag] if bag else all_bags
        calls.append(("describe_data_source", await s.call("describe_data_source", {"path": mcap_of(targets[0])})))
        calls.append(("describe_topic", await s.call("describe_topic", {"path": mcap_of(targets[0]), "topic": TOPIC})))
        for b in targets:
            calls.append(("query_messages", await s.call("query_messages", {"path": mcap_of(b), "topic": TOPIC, "sql_statement": BAGEL_SQL[q]})))
    return calls


async def run_mcapsrv(q, bag, all_bags):
    calls = []
    async with Server([MCAPSRV], dict(os.environ)) as s:
        targets = [bag] if bag else all_bags
        calls.append(("get_schema", await s.call("get_schema", {"file": mcap_of(targets[0])})))
        if bag:
            calls.append(("load_recording", await s.call("load_recording", {"file": mcap_of(bag), "topics": [TOPIC]})))
            calls.append(("query", await s.call("query", {"sql": MCAP_SQL[q].format(t="imu_measurement")})))
        else:
            parts = []
            for b in targets:
                alias = b.name.lower()
                calls.append(("load_recording", await s.call("load_recording", {"file": mcap_of(b), "alias": alias, "topics": [TOPIC]})))
                parts.append(f"SELECT '{b.name}' AS run, {MCAP_SQL[q]} AS v FROM {alias}_imu_measurement")
            order = "v DESC" if q == "run_with_peak_accel" else "run"
            calls.append(("query", await s.call("query", {"sql": " UNION ALL ".join(parts) + f" ORDER BY {order}"})))
    return calls


async def run_rosbagmcp(q, bag, all_bags):
    calls = []
    async with Server([ROSBAGMCP], dict(os.environ)) as s:
        targets = [bag] if bag else all_bags
        calls.append(("bag_info", await s.call("bag_info", {"bag_path": str(targets[0])})))
        for b in targets:
            if q == "longest_imu_gap":
                calls.append(("analyze_topic_stats", await s.call("analyze_topic_stats", {"topic": TOPIC, "bag_path": str(b)})))
            else:
                calls.append(("analyze_imu", await s.call("analyze_imu", {"imu_topic": TOPIC, "bag_path": str(b)})))
    return calls


def run_script(args):
    t0 = time.monotonic()
    p = subprocess.run([ROSBAGS_PY, "-I", str(SCRIPT), *args], capture_output=True, text=True)
    return {"s": time.monotonic() - t0, "bytes": len(p.stdout.encode()), "error": p.returncode != 0, "text": p.stdout or p.stderr[-500:]}


async def run_alone(q, bag, all_bags):
    # The agent first looks at what a bag holds, then writes one script per question.
    targets = [bag] if bag else all_bags
    calls = [("script:topics", run_script(["topics", str(targets[0])]))]
    calls.append(("script:" + q, run_script([q, *map(str, targets)])))
    return calls


def script_source_bytes(q):
    """Bytes of the code the agent writes for question q (it enters its context as tool input)."""
    import ast
    src = SCRIPT.read_text()
    fns = {n.name: ast.get_source_segment(src, n) for n in ast.parse(src).body if isinstance(n, ast.FunctionDef)}
    return sum(len(fns[f].encode()) for f in ("topics", "imu_values", q))


def summarize(calls, extra_ctx=0):
    return {
        "s": sum(c["s"] for _, c in calls),
        "calls": len(calls),
        "bytes": sum(c["bytes"] for _, c in calls) + extra_ctx,
        "errors": sum(c["error"] for _, c in calls),
        "answer": calls[-1][1]["text"] if calls else None,
        "detail": [(n, round(c["s"], 3), c["bytes"]) for n, c in calls],
    }


async def tool_defs():
    out = {}
    for name, cmd, env in (("wisebucket", [WB, "serve"], {**os.environ, "WB_STATE_DIR": sys.argv[3], "WB_CONFIG": sys.argv[4]}),
                           ("bagel", [BAGEL, "--transport", "stdio"], {**os.environ, "CACHE_DIRECTORY": str(BAGEL_CACHE)}),
                           ("mcap-mcp-server", [MCAPSRV], dict(os.environ)),
                           ("rosbag-mcp", [ROSBAGMCP], dict(os.environ))):
        async with Server(cmd, env) as s:
            tl = await s._s.list_tools()
            out[name] = len(json.dumps([t.model_dump(exclude_none=True) for t in tl.tools])) + len(s.init.instructions or "")
    # The agent alone writes its scripts: their source enters its context too.
    out["agent-alone"] = 0
    return out


async def main(out, bags_dir, state, config, single):
    all_bags = bags(bags_dir)
    bag = next(b for b in all_bags if b.name == single)
    res = {"tool_defs_bytes": await tool_defs(), "single_bag": single, "n_bags": len(all_bags), "questions": {}}
    runners = {
        "wisebucket": lambda q, b, sub: run_wb(state, config, q, b, sub),
        "bagel": lambda q, b, sub: run_bagel(q, b, sub),
        "mcap-mcp-server": lambda q, b, sub: run_mcapsrv(q, b, sub),
        "rosbag-mcp": lambda q, b, sub: run_rosbagmcp(q, b, sub),
        "agent-alone": lambda q, b, sub: run_alone(q, b, sub),
    }
    only = [t for t in os.environ.get("BENCH_TOOLS", "").split(",") if t]
    jobs = [(q, q, bag, all_bags) for q in SINGLE]
    jobs += [(f"{q}@{n}", q, None, all_bags[:n]) for q in FLEET for n in FLEET_N if n <= len(all_bags)]
    for key, q, target, sub in jobs:
        res["questions"][key] = {}
        for tool, fn in runners.items():
            if only and tool not in only:
                continue
            calls = await fn(q, target, sub)
            r = summarize(calls, script_source_bytes(q) if tool == "agent-alone" else 0)
            res["questions"][key][tool] = r
            print(key, tool, round(r["s"], 2), "s", r["calls"], "calls", r["bytes"], "B", "err" if r["errors"] else "", flush=True)
    json.dump(res, open(out, "w"), indent=1)

if __name__ == "__main__":
    asyncio.run(main(*sys.argv[1:6]))
