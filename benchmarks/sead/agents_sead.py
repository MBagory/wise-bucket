"""Real agent runs on UAV-SEAD: Claude Code answers "Houston, do we have a problem?"
about the first flight of manifest.json, the first 600 and all of them, with each tool.

Reuses the runner of the ROS benchmark (../ros/agents.py): same measurements (wall
time, turns, tokens, peak and first-prompt context, cost reported by Claude Code).
Bagel's decoded-topic cache is emptied before each Bagel run, so every run starts
from the raw logs, like the agent alone. Wise Bucket's one-time indexing is timed by
prepare.py and kept in its rows as index_s, outside wall_s.

Usage: python agents_sead.py <out.jsonl> <sets_dir> <configs_dir> [reps]
Env: ALONE_PYTHON (python with pyulog), BAGEL_CACHE, BENCH_MODEL, BENCH_TOOLS, BENCH_N,
BENCH_QUESTION.
"""
import json, os, pathlib, shutil, sys
sys.path.insert(0, str(pathlib.Path(__file__).parent.parent / "ros"))
import agents  # noqa: E402
from prepare import manifest_ids, parse_sizes  # noqa: E402

QUESTION = os.environ.get("BENCH_QUESTION", "Houston, do we have a problem?")
agents.TOOLS = {
    "wisebucket": (None, "mcp__wb"),  # config set per fleet size in main()
    "bagel": ("bagel.json", "mcp__bagel"),
    "agent-alone": (None, "Bash,Read,Write"),
}


def prompt(flights_dir, ids, everything=False):
    if everything:  # the whole folder: name it instead of listing 1,252 paths
        return f"Here are {len(ids)} PX4 flight logs, in {flights_dir} and its subfolders.\n\n{QUESTION}"
    paths = "\n".join(str(pathlib.Path(flights_dir) / f"{i}.ulg") for i in ids)
    return f"Here are {len(ids)} PX4 flight logs:\n{paths}\n\n{QUESTION}"


def main(out, sets_dir, configs, reps="1"):
    ids = manifest_ids()
    sizes = parse_sizes(os.environ.get("BENCH_N", "1,600,all"), len(ids))
    only = [t for t in os.environ.get("BENCH_TOOLS", "").split(",") if t]
    cache = pathlib.Path(os.environ.get("BAGEL_CACHE", "")) / "data"
    with open(out, "a") as f:
        for r in range(int(reps)):
            for n in sizes:
                flights_dir = pathlib.Path(sets_dir) / str(n)
                agents.TOOLS["wisebucket"] = (f"wisebucket-{n}.json", "mcp__wb")
                for tool in [t for t in agents.TOOLS if not only or t in only]:
                    if tool == "bagel":
                        shutil.rmtree(cache, ignore_errors=True)
                    row = agents.run_until_answered(tool, f"not_normal@{n}", prompt(flights_dir, ids[:n], n == len(ids)), configs, os.environ["ALONE_PYTHON"])
                    row.update(rep=r, n=n, question=QUESTION, flights=ids[:n])
                    if tool == "wisebucket":
                        row["index_s"] = json.loads((pathlib.Path(configs) / f"index-{n}.json").read_text())["index_s"]
                    f.write(json.dumps(row) + "\n"); f.flush()
                    print(f"n={n:<4} {tool:12} {row['wall_s']:7.1f}s turns={row['turns']} peak={row['peak_context_tokens']} "
                          f"cost=${row['cost_usd'] or 0:.2f} err={row['is_error']}", flush=True)


if __name__ == "__main__":
    main(*sys.argv[1:])
