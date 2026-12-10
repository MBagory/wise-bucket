"""Turn the raw result files into the tables of RESULTS.md and a correctness check.
Usage: python analyze.py <results_dir>"""
import json, math, pathlib, statistics as st, sys

d = pathlib.Path(sys.argv[1])
J = lambda n: json.load(open(d / n))
ref = J("reference.json")
single = J("single.json")
tok = lambda b: round(b / 4)  # rough: ~4 bytes per token for JSON-ish text


def close(a, b):
    if a is None or b is None:
        return a is None and b is None
    return math.isclose(float(a), float(b), rel_tol=1e-5, abs_tol=1e-5)


def wb_scalar(v):
    return v[0][0] if isinstance(v, list) and v and v[0] else None


def bagel_scalar(v):
    if isinstance(v, dict):
        return next(iter(v.values()), None)
    return None


WARN_UP = ("WARNING", "ERROR", "CRITICAL", "ALERT", "EMERGENCY")
out = []
P = out.append

# Correctness, single log
checks = {"wb": [0, 0], "bagel": [0, 0]}
mismatches = []
for r in single:
    exp = ref[r["log"]]
    if r["q"] == "warnings_errors":
        e = {k: v for k, v in exp["levels"].items() if k in WARN_UP}
        w = {row[0]: row[1] for row in r["wb"]["value"]} if isinstance(r["wb"]["value"], list) else None
        b = {k: v for k, v in r["bagel"]["value"].items() if k in WARN_UP} if isinstance(r["bagel"]["value"], dict) else None
        okw, okb = w == e, b == e
    else:
        e = exp[r["q"]]
        okw, okb = close(wb_scalar(r["wb"]["value"]), e), close(bagel_scalar(r["bagel"]["value"]), e)
    for k, ok in (("wb", okw), ("bagel", okb)):
        checks[k][0] += ok; checks[k][1] += 1
        if not ok:
            mismatches.append((k, r["log"], r["q"], r[k]["value"], e))

P("## Single log (10 logs × 4 questions)\n")
P("| Question | Wise Bucket first call | Wise Bucket repeat | Bagel first call | Bagel repeat | Wise Bucket answer size | Bagel answer size |")
P("| --- | --- | --- | --- | --- | --- | --- |")
for q in ("min_battery_voltage", "max_altitude", "max_vibration", "warnings_errors"):
    rs = [r for r in single if r["q"] == q]
    m = lambda k, f: st.median(r[k][f] for r in rs)
    P(f"| {q} | {m('wb','first_s'):.2f} s | {m('wb','warm_s'):.2f} s | {m('bagel','first_s'):.2f} s | {m('bagel','warm_s'):.2f} s | "
      f"{m('wb','bytes'):.0f} B | {m('bagel','bytes'):.0f} B (max {max(r['bagel']['bytes'] for r in rs):,} B) |")
P("\nMedians over the 10 logs. First call: a fresh server process; for Bagel also an empty topic cache. Repeat: median of 2 more calls in the same process.\n")
P(f"Answers matching pyulog: Wise Bucket {checks['wb'][0]}/{checks['wb'][1]}, Bagel {checks['bagel'][0]}/{checks['bagel'][1]}.\n")
if mismatches:
    P("Mismatches:\n")
    for m in mismatches:
        P(f"- {m[0]} · {m[1]} · {m[2]}: got `{json.dumps(m[3])[:160]}`, pyulog `{json.dumps(m[4])[:160]}`")
    P("")

# Context
c = J("context.json")
desc = J("describe_survey.json")
db = [v["bytes"] for v in desc.values()]
P("## What the agent reads before its first query\n")
P("| | Wise Bucket | Bagel |")
P("| --- | --- | --- |")
P(f"| Tool definitions (sent with every request) | {c['wb_tools_bytes']:,} B (+ {c.get('wb_instructions_bytes',0):,} B server instructions) | {c['bagel_tools_bytes']:,} B (+ {c.get('bagel_instructions_bytes',0):,} B) |")
P(f"| Discovery calls on one log | server_info {c['wb_discovery']['server_info']} B, recording notes {c['wb_discovery']['recording_notes']} B, stream columns {c['wb_discovery']['stream_columns']} B | describe_data_source {c['bagel_discovery']['describe_data_source']:,} B, describe_topic {c['bagel_discovery']['describe_topic']:,} B |")
P(f"| describe_data_source over {len(db)} logs | | median {st.median(db):,.0f} B (≈ {tok(st.median(db)):,} tokens), min {min(db):,} B, max {max(db):,} B |")
P("")

# Fleet
P("## Across many logs\n")
P("| Logs | Question | Wise Bucket | Wise Bucket (precomputed metrics) | Bagel, first pass | Bagel, again | Wise Bucket answer | Bagel answers, total |")
P("| --- | --- | --- | --- | --- | --- | --- | --- |")
fleet_checks = {"wb": [0, 0], "wb_metrics": [0, 0], "bagel": [0, 0]}
for n in (10, 50, 200):
    p = d / f"fleet{n}.json"
    if not p.exists():
        continue
    f = json.load(open(p))
    for q, r in f["questions"].items():
        wm = r.get("wb_metrics")
        P(f"| {n} | {q} | 1 call, {r['wb']['warm_s']:.2f} s | {'1 call, %.2f s' % wm['warm_s'] if wm else '–'} | "
          f"{r['bagel_cold']['calls']} calls, {r['bagel_cold']['s']:.1f} s | {r['bagel_warm']['s']:.1f} s | "
          f"{r['wb']['bytes']:,} B | {r['bagel_cold']['bytes']:,} B (≈ {tok(r['bagel_cold']['bytes']):,} tokens) |")
        # Correctness of the fleet answers on the logs each returns
        if q == "max_vibration_per_flight":
            exp = sorted(((k, v["max_vibration"]) for k, v in ref.items() if k in r["bagel_values"] and v["max_vibration"] is not None), key=lambda x: -x[1])[:10]
            for key in ("wb", "wb_metrics"):
                got = [(row[0].split(":", 1)[1], row[1]) for row in r[key]["value"]]
                # Same values in the same order; logs tied on a value may come in any order.
                ok = len(got) == len(exp) and all(close(a[1], b[1]) for a, b in zip(got, exp)) and \
                    {k for k, _ in got} <= {k for k, v in ref.items() if v["max_vibration"] is not None and v["max_vibration"] >= exp[-1][1] - 1e-6}
                fleet_checks[key][0] += ok; fleet_checks[key][1] += 1
            # A log without the topic is an error from Bagel and None in pyulog: both say "absent".
            okb = all((ref[k]["max_vibration"] is None and "error" in v) or close(bagel_scalar(v), ref[k]["max_vibration"])
                      for k, v in r["bagel_values"].items())
            fleet_checks["bagel"][0] += okb; fleet_checks["bagel"][1] += 1
        else:
            exp = {k: v["levels"].get("ERROR", 0) for k, v in ref.items() if k in r["bagel_values"]}
            exp = {k: v for k, v in exp.items() if v}
            got = {row[0].split(":", 1)[1]: row[1] for row in r["wb"]["value"]}
            ok = got == exp
            fleet_checks["wb"][0] += ok; fleet_checks["wb"][1] += 1
            gotb = {k: v.get("ERROR", 0) for k, v in r["bagel_values"].items() if isinstance(v, dict) and v.get("ERROR")}
            okb = gotb == exp
            fleet_checks["bagel"][0] += okb; fleet_checks["bagel"][1] += 1
P("\nBagel times are the sum of its per-log calls in one server process (the agent's own time between calls not counted). Wise Bucket times are the median of 2 repeat calls; first calls are in the raw results.\n")
P("Fleet answers matching pyulog: " + ", ".join(f"{k} {v[0]}/{v[1]}" for k, v in fleet_checks.items()) + "\n")

# Setup
s = J("setup.json")
P("## Setup cost\n")
P("| | Wise Bucket | Bagel |")
P("| --- | --- | --- |")
for row in s["rows"]:
    P(f"| {row[0]} | {row[1]} | {row[2]} |")
print("\n".join(out))
