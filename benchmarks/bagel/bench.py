"""Tool-level benchmark: Wise Bucket vs Bagel on public PX4 logs, no LLM.

Both servers are driven over MCP stdio exactly as an agent's harness would,
with the same questions. For each call we record wall time and the size of
the text the tool returns (what would enter the agent's context).

Usage:
  python bench.py single  <out.json> <log_dir> <wb_state> <wb_config> <n_logs>
  python bench.py fleet   <out.json> <log_dir> <wb_state> <wb_config>
  python bench.py context <out.json> <log_dir> <wb_state> <wb_config>

Environment: WB (wisebucket binary), BAGEL (bagel-mcp binary),
BAGEL_CACHE (Bagel's CACHE_DIRECTORY; its data/ subfolder is cleared for cold runs).
"""
import asyncio, json, os, pathlib, shutil, statistics, sys, time
from mcp import ClientSession, StdioServerParameters
from mcp.client.stdio import stdio_client

WB = os.environ["WB"]
BAGEL = os.environ["BAGEL"]
BAGEL_CACHE = pathlib.Path(os.environ["BAGEL_CACHE"])
REPS = 3

# Each single-log question: the Wise Bucket SQL ({rec} = the recording) and
# the Bagel call that answers it. Same field, same aggregate.
QUESTIONS = {
    "min_battery_voltage": {
        "ask": "What was the lowest battery voltage?",
        "wb": "SELECT min(voltage_v) AS vmin FROM stream('battery_status', '{rec}')",
        "bagel": ("query_messages", {"topic": "battery_status_0",
                  "sql_statement": "SELECT min(battery_status_0.voltage_v) AS vmin FROM battery_status_0"}),
    },
    "max_altitude": {
        "ask": "How high did it climb above the local origin?",
        "wb": "SELECT max(-z) AS alt FROM stream('vehicle_local_position', '{rec}')",
        "bagel": ("query_messages", {"topic": "vehicle_local_position_0",
                  "sql_statement": "SELECT max(-vehicle_local_position_0.z) AS alt FROM vehicle_local_position_0"}),
    },
    "max_vibration": {
        "ask": "What was the worst accelerometer vibration?",
        "wb": "SELECT max(accel_vibration_metric) AS vib FROM stream('vehicle_imu_status', '{rec}')",
        "bagel": ("query_messages", {"topic": "vehicle_imu_status_0",
                  "sql_statement": "SELECT max(vehicle_imu_status_0.accel_vibration_metric) AS vib FROM vehicle_imu_status_0"}),
    },
    "warnings_errors": {
        "ask": "How many warnings and errors did it log?",
        "wb": "SELECT level, count(*) AS n FROM stream('logged_messages', '{rec}') WHERE level IN ('WARNING','ERROR','CRITICAL','ALERT','EMERGENCY') GROUP BY level ORDER BY level",
        # Bagel's tool for text logs returns every message; the agent counts them.
        "bagel": ("read_loggings", {}),
    },
}

# Fleet questions: Wise Bucket answers with one query over every recording;
# Bagel takes one call per log (its query tools take one path).
FLEET = {
    "max_vibration_per_flight": {
        "ask": "Which flights had the worst vibration?",
        "wb": "SELECT recording, max(accel_vibration_metric) AS vib FROM stream('vehicle_imu_status') GROUP BY recording ORDER BY vib DESC LIMIT 10",
        "wb_metrics": "SELECT recording, max AS vib FROM metrics WHERE stream = 'vehicle_imu_status' AND field = 'accel_vibration_metric' AND kind IS NULL ORDER BY vib DESC LIMIT 10",
        "bagel": QUESTIONS["max_vibration"]["bagel"],
    },
    "errors_per_flight": {
        "ask": "Which flights logged errors, and how many?",
        "wb": "SELECT recording, count(*) AS errors FROM stream('logged_messages') WHERE level = 'ERROR' GROUP BY recording ORDER BY errors DESC",
        "bagel": ("read_loggings", {}),
    },
}


def text_of(res):
    return "".join(getattr(c, "text", "") for c in res.content)


class Server:
    def __init__(self, cmd, env):
        self.params = StdioServerParameters(command=cmd[0], args=cmd[1:], env=env)

    async def __aenter__(self):
        t0 = time.monotonic()
        self._cm = stdio_client(self.params)
        r, w = await self._cm.__aenter__()
        self._s = ClientSession(r, w)
        await self._s.__aenter__()
        self.init = await self._s.initialize()
        self.startup_s = time.monotonic() - t0
        return self

    async def __aexit__(self, *a):
        await self._s.__aexit__(*a)
        await self._cm.__aexit__(*a)

    async def call(self, name, args):
        t0 = time.monotonic()
        res = await self._s.call_tool(name, args)
        el = time.monotonic() - t0
        txt = text_of(res)
        return {"s": el, "bytes": len(txt.encode()), "error": bool(res.isError), "text": txt}


def wb_env(state, config):
    return {**os.environ, "WB_STATE_DIR": state, "WB_CONFIG": config}


def bagel_env():
    return {**os.environ, "CACHE_DIRECTORY": str(BAGEL_CACHE)}


def clear_bagel_data_cache():
    # Keep repos/ (Bagel's one-time PX4 message-definition checkout, reported
    # separately); drop the per-log decoded topic cache.
    shutil.rmtree(BAGEL_CACHE / "data", ignore_errors=True)


def wb_value(txt):
    try:
        return json.loads(txt)["rows"]
    except Exception:
        return txt[:200]


def bagel_value(name, txt):
    if name == "read_loggings":
        # Count the WARNING-or-worse records, as an agent would.
        dec = json.JSONDecoder(); i = 0; levels = {}
        while i < len(txt):
            while i < len(txt) and txt[i].isspace():
                i += 1
            if i >= len(txt):
                break
            obj, i = dec.raw_decode(txt, i)
            lvl = obj.get("message", {}).get("log_level", "?")
            levels[lvl] = levels.get(lvl, 0) + 1
        return levels
    try:
        return json.loads(txt)
    except Exception:
        return txt[:200]


def logs(log_dir):
    return sorted(pathlib.Path(log_dir).glob("*.ulg"))


def rec_of(path):
    return f"flights:{path.name}"


async def single(out, log_dir, state, config, n):
    results = []
    for path in logs(log_dir)[:n]:
        for qid, q in QUESTIONS.items():
            row = {"log": path.name, "q": qid}
            # Wise Bucket: fresh process, store already built.
            async with Server([WB, "serve"], wb_env(state, config)) as s:
                sql = q["wb"].format(rec=rec_of(path))
                runs = [await s.call("sql", {"query": sql}) for _ in range(REPS)]
            row["wb"] = {"first_s": runs[0]["s"], "warm_s": statistics.median(r["s"] for r in runs[1:]),
                         "bytes": runs[0]["bytes"], "error": runs[0]["error"], "value": wb_value(runs[0]["text"])}
            # Bagel: fresh process and empty topic cache (cold), then repeats (warm).
            clear_bagel_data_cache()
            name, args = q["bagel"]
            async with Server([BAGEL, "--transport", "stdio"], bagel_env()) as s:
                runs = [await s.call(name, {**args, "path": str(path)}) for _ in range(REPS)]
            row["bagel"] = {"first_s": runs[0]["s"], "warm_s": statistics.median(r["s"] for r in runs[1:]),
                            "bytes": runs[0]["bytes"], "error": runs[0]["error"],
                            "value": bagel_value(name, runs[0]["text"])}
            print(json.dumps({k: (v if k in ("log", "q") else {kk: vv for kk, vv in v.items() if kk != "value"}) for k, v in row.items()}), flush=True)
            results.append(row)
    json.dump(results, open(out, "w"), indent=1)


async def fleet(out, log_dir, state, config):
    paths = logs(log_dir)
    results = {"n_logs": len(paths), "questions": {}}
    for qid, q in FLEET.items():
        r = {}
        async with Server([WB, "serve"], wb_env(state, config)) as s:
            for key in ("wb", "wb_metrics"):
                if key not in q:
                    continue
                runs = [await s.call("sql", {"query": q[key]}) for _ in range(REPS)]
                r[key] = {"first_s": runs[0]["s"], "warm_s": statistics.median(x["s"] for x in runs[1:]),
                          "calls": 1, "bytes": runs[0]["bytes"], "error": runs[0]["error"],
                          "value": wb_value(runs[0]["text"])}
        name, args = q["bagel"]
        for phase in ("cold", "warm"):
            if phase == "cold":
                clear_bagel_data_cache()
            tot = {"s": 0.0, "bytes": 0, "errors": 0, "calls": 0}
            per = {}
            t0 = time.monotonic()
            async with Server([BAGEL, "--transport", "stdio"], bagel_env()) as s:
                for p in paths:
                    x = await s.call(name, {**args, "path": str(p)})
                    tot["s"] += x["s"]; tot["bytes"] += x["bytes"]; tot["calls"] += 1
                    tot["errors"] += x["error"]
                    per[p.name] = bagel_value(name, x["text"]) if not x["error"] else {"error": x["text"][:300]}
            tot["wall_s"] = time.monotonic() - t0
            r[f"bagel_{phase}"] = tot
            if phase == "cold":
                r["bagel_values"] = per
        results["questions"][qid] = r
        print(qid, json.dumps({k: {kk: vv for kk, vv in v.items() if kk != "value"} for k, v in r.items() if k != "bagel_values"}), flush=True)
    json.dump(results, open(out, "w"), indent=1)


async def context(out, log_dir, state, config):
    """What an agent reads before it can write its first query on one log."""
    path = logs(log_dir)[0]
    res = {}
    async with Server([WB, "serve"], wb_env(state, config)) as s:
        tl = await s._s.list_tools()
        res["wb_tools_bytes"] = len(json.dumps([t.model_dump(exclude_none=True) for t in tl.tools]))
        res["wb_instructions_bytes"] = len(s.init.instructions or "")
        a = await s.call("server_info", {})
        b = await s.call("sql", {"query": f"SELECT recording, status, notes FROM recordings WHERE recording = '{rec_of(path)}'"})
        c = await s.call("sql", {"query": f"SELECT stream, columns FROM streams WHERE recording = '{rec_of(path)}' AND stream = 'battery_status'"})
        res["wb_discovery"] = {"server_info": a["bytes"], "recording_notes": b["bytes"], "stream_columns": c["bytes"]}
    async with Server([BAGEL, "--transport", "stdio"], bagel_env()) as s:
        tl = await s._s.list_tools()
        res["bagel_tools_bytes"] = len(json.dumps([t.model_dump(exclude_none=True) for t in tl.tools]))
        res["bagel_instructions_bytes"] = len(s.init.instructions or "")
        a = await s.call("describe_data_source", {"path": str(path)})
        b = await s.call("describe_topic", {"path": str(path), "topic": "battery_status_0"})
        res["bagel_discovery"] = {"describe_data_source": a["bytes"], "describe_topic": b["bytes"]}
        res["bagel_discovery_s"] = {"describe_data_source": a["s"], "describe_topic": b["s"]}
    res["log"] = path.name
    print(json.dumps(res, indent=1))
    json.dump(res, open(out, "w"), indent=1)


if __name__ == "__main__":
    mode, out, log_dir, state, config = sys.argv[1:6]
    if mode == "single":
        asyncio.run(single(out, log_dir, state, config, int(sys.argv[6])))
    elif mode == "fleet":
        asyncio.run(fleet(out, log_dir, state, config))
    else:
        asyncio.run(context(out, log_dir, state, config))
