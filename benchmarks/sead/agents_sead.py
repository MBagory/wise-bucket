"""Real agent runs on UAV-SEAD: Claude Code answers "Which flights aren't normal, and
why?" about the first flight of manifest.json, the first 600 and all of them, with each tool.

Reuses the runner of the ROS benchmark (../ros/agents.py): same measurements (wall
time, turns, tokens, peak and first-prompt context, cost reported by Claude Code).
Bagel's decoded-topic cache is emptied before each Bagel run, so every run starts
from the raw logs, like the agent alone; Wise Bucket's one-time indexing is timed
separately by run_agents.sh.

Usage: python agents_sead.py <out.jsonl> <flights_dir> <configs_dir> [reps]
Env: ALONE_PYTHON (python with pyulog), BAGEL_CACHE, BENCH_MODEL, BENCH_TOOLS, BENCH_N.
"""
import json, os, pathlib, shutil, sys
sys.path.insert(0, str(pathlib.Path(__file__).parent.parent / "ros"))
import agents  # noqa: E402

HERE = pathlib.Path(__file__).parent
QUESTION = os.environ.get("BENCH_QUESTION", "Which flights aren't normal, and why? Export every flight result in a csv file.")
agents.TOOLS = {
    "wisebucket": ("wisebucket.json", "mcp__wb"),
    "bagel": ("bagel.json", "mcp__bagel"),
    "agent-alone": (None, "Bash,Read,Write"),
}


def prompt(flights_dir, ids, everything=False):
    if everything:  # the whole folder: name it instead of listing 1,252 paths
        return f"Here are {len(ids)} PX4 flight logs, in {flights_dir} and its subfolders.\n\n{QUESTION}"
    paths = "\n".join(str(pathlib.Path(flights_dir) / f"{i}.ulg") for i in ids)
    return f"Here are {len(ids)} PX4 flight logs:\n{paths}\n\n{QUESTION}"


def main(out, flights_dir, configs, reps="2"):
    ids = [f["id"] for f in json.load(open(HERE / "manifest.json"))["flights"]]
    sizes = [{"all": len(ids), "half": len(ids) // 2}.get(n) or int(n) for n in os.environ.get("BENCH_N", "1,600,all").split(",")]
    only = [t for t in os.environ.get("BENCH_TOOLS", "").split(",") if t]
    cache = pathlib.Path(os.environ.get("BAGEL_CACHE", "")) / "data"
    with open(out, "a") as f:
        for r in range(int(reps)):
            for n in sizes:
                for tool in [t for t in agents.TOOLS if not only or t in only]:
                    if tool == "bagel":
                        shutil.rmtree(cache, ignore_errors=True)
                    row = agents.run_until_answered(tool, f"not_normal@{n}", prompt(flights_dir, ids[:n], n == len(ids)), configs, os.environ["ALONE_PYTHON"])
                    row.update(rep=r, n=n, flights=ids[:n])
                    f.write(json.dumps(row) + "\n"); f.flush()
                    print(f"n={n:<4} {tool:12} {row['wall_s']:7.1f}s turns={row['turns']} peak={row['peak_context_tokens']} "
                          f"cost=${row['cost_usd'] or 0:.2f} err={row['is_error']}", flush=True)


if __name__ == "__main__":
    main(*sys.argv[1:])
