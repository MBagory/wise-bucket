"""Prepare each fleet size of the UAV-SEAD benchmark.

For each size N it makes <work>/sets/N with only those N flights (hard links, no extra
space) and indexes them in a Wise Bucket store of their own. No tool can then see, or
compare with, flights outside its question, and the indexing time is known per size.
Writes <work>/configs/wisebucket-N.json (the MCP config) and index-N.json (the time).

Usage: python prepare.py <wisebucket binary> <work_dir> <sizes, e.g. 1,600,all>
"""
import json, os, pathlib, subprocess, sys, time

HERE = pathlib.Path(__file__).parent
MAX_WAIT_S = 7200
DONE = "SELECT count(*) FILTER (WHERE status = 'done' AND notes NOT LIKE '%metrics pending%') FROM recordings"
CALLS = [
    {"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
        "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "bench", "version": "1"}}},
    {"jsonrpc": "2.0", "method": "notifications/initialized"},
    {"jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": {"name": "server_info", "arguments": {}}},
]


def manifest_ids():
    return [f["id"] for f in json.load(open(HERE / "manifest.json"))["flights"]]


def parse_sizes(text, total):
    return [{"all": total, "half": total // 2}.get(n) or int(n) for n in text.split(",")]


def link_flights(work, ids):
    folder = work / "sets" / str(len(ids))
    for i in ids:
        dst = folder / f"{i}.ulg"
        if not dst.exists():
            dst.parent.mkdir(parents=True, exist_ok=True)
            os.link(work / "flights" / f"{i}.ulg", dst)
    return folder


def index(wb, work, folder, n):
    env = {"WB_STATE_DIR": str(work / f"wb-state-{n}"), "WB_CONFIG": str(work / f"wb-config-{n}.toml")}
    full = {**os.environ, **env}
    if not pathlib.Path(env["WB_CONFIG"]).exists():
        subprocess.run([wb, "setup", "-y", "--root", f"sead={folder}"], env=full, check=True, capture_output=True)
    (work / "configs" / f"wisebucket-{n}.json").write_text(
        json.dumps({"mcpServers": {"wb": {"command": wb, "args": ["serve"], "env": env}}}))
    timing = work / "configs" / f"index-{n}.json"
    if timing.exists():  # already indexed by an earlier run in this work dir
        return json.loads(timing.read_text())["index_s"]
    # Extraction runs while the server is open.
    p = subprocess.Popen([wb, "serve"], env=full, stdin=subprocess.PIPE, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    t0 = time.monotonic()
    try:
        p.stdin.write("".join(json.dumps(c) + "\n" for c in CALLS).encode())
        p.stdin.flush()
        while True:
            out = subprocess.run([wb, "sql", "--json", DONE], env=full, capture_output=True, text=True).stdout
            if f"[{n}]" in "".join(out.split()):
                seconds = round(time.monotonic() - t0, 1)
                break
            if time.monotonic() - t0 > MAX_WAIT_S:
                sys.exit(f"Wise Bucket did not finish indexing {n} flights in {MAX_WAIT_S} s: {out[-300:]}")
            time.sleep(1)
    finally:
        p.stdin.close()  # the server only exits once its input is closed
        p.terminate()
        try:
            p.wait(timeout=30)
        except subprocess.TimeoutExpired:
            p.kill()
    timing.write_text(json.dumps({"index_s": seconds}))
    return seconds


def main(wb, work, sizes):
    work, ids = pathlib.Path(work), manifest_ids()
    for n in dict.fromkeys(parse_sizes(sizes, len(ids))):
        seconds = index(wb, work, link_flights(work, ids[:n]), n)
        print(f"Wise Bucket store ready for {n} flights in {seconds:.0f} s", flush=True)


if __name__ == "__main__":
    main(*sys.argv[1:])
