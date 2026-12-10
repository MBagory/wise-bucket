"""Pick public Flight Review logs for the benchmark, deterministically.
Rule: Quadrotor, real hardware (not SITL), PX4 v1.14 or later, 2 to 20 min,
uploaded on or before CUTOFF; newest first; first N."""
import json, re, sys, glob
CUTOFF = "2026-12-09"
N = int(sys.argv[2]) if len(sys.argv) > 2 else 200
rows = []
for f in sorted(glob.glob(sys.argv[1] + "/page_*.json")):
    rows += json.load(open(f))["data"]
def dur(s):
    return sum(int(v) * {"h": 3600, "m": 60, "s": 1}[u] for v, u in re.findall(r"(\d+)([hms])", s))
seen, sel = set(), []
for r in rows:
    m = re.search(r'log=([0-9a-f-]+)">(\d{4}-\d\d-\d\d)', r[1])
    lid, up = m.group(1), m.group(2)
    mv = re.match(r"v1\.(\d+)", r[6])
    if lid in seen or up > CUTOFF: continue
    if r[3] == "Quadrotor" and "SITL" not in r[5] and mv and int(mv.group(1)) >= 14 and 120 <= dur(r[7]) <= 1200:
        seen.add(lid); sel.append({"id": lid, "uploaded": up, "hardware": r[5], "px4": r[6], "duration_s": dur(r[7])})
sel.sort(key=lambda x: (x["uploaded"], x["id"]), reverse=True)
json.dump(sel[:N], sys.stdout, indent=1)
print(f"\n{len(sel)} eligible, kept {min(N,len(sel))}", file=sys.stderr)
