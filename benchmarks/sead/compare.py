"""Compare each tool with the LLM-only baseline (agent-alone), per fleet size.

1. Speed:   wall time, and its ratio to agent-alone.
2. Tokens:  peak context, work context (peak minus first prompt) and API-equivalent
            cost, each as % of agent-alone.
3. Trust:   recall / precision / false-alarm rate against the expert labels, and
            agreement with agent-alone: on how many flights both give the same verdict
            (normal vs not normal; "not mentioned" counts as normal, as in grading).

Usage: python compare.py <agents.jsonl> <graded.jsonl> [summary.md]
Several reps of one setting are reduced to their median.
"""
import json, statistics, sys

BASE = "agent-alone"


def med(xs):
    xs = [x for x in xs if x is not None]
    return statistics.median(xs) if xs else None


def pct(x, base):
    return f"{100 * x / base:.0f}%" if x is not None and base else "–"


def fmt(x, digits=2):
    return "–" if x is None else f"{x:.{digits}f}"


def kilo(x):
    return "–" if x is None else f"{x / 1000:.0f}k"


def main(agents, graded, out=None):
    runs = [json.loads(l) for l in open(agents)]
    grades = {(g["tool"], g["n"], g["rep"]): g for g in map(json.loads, open(graded))}
    tools = list(dict.fromkeys(r["tool"] for r in runs))
    tools.sort(key=lambda t: t != BASE)
    sizes = sorted({r["n"] for r in runs})
    lines = ["# UAV-SEAD: each tool vs the LLM alone", ""]
    for n in sizes:
        rows = {t: [r for r in runs if r["tool"] == t and r["n"] == n] for t in tools}
        m = {t: {k: med([r.get(k) for r in rs if not r["is_error"]])
                 for k in ("wall_s", "peak_context_tokens", "work_context_tokens", "cost_usd")}
             for t, rs in rows.items()}
        # A run that failed or timed out gave no answer, so it has no accuracy either.
        g = {t: [grades.get((t, n, r["rep"])) for r in rs if not r["is_error"]] for t, rs in rows.items()}
        b = m.get(BASE, {})
        lines += [f"## {n} flight{'s' if n > 1 else ''}", "",
                  "| Tool | Runs (errors) | Time | vs alone | Peak ctx | vs alone | Work ctx | vs alone | Cost | vs alone"
                  " | Recall | Precision | False alarms | Same verdict as alone |",
                  "|---|---|---|---|---|---|---|---|---|---|---|---|---|---|"]
        base_v = [x["verdicts"] for x in g.get(BASE, []) if x]
        for t in tools:
            mt, gs = m[t], [x for x in g[t] if x]
            errs = sum(r["is_error"] for r in rows[t])
            agree = None
            if t != BASE and base_v and gs:
                flag = lambda v, i: v.get(i, {}).get("verdict") == "not normal"
                vals = [sum(flag(a, i) == flag(c, i) for i in rows[t][0]["flights"]) / n
                        for a in [x["verdicts"] for x in gs] for c in base_v]
                agree = med(vals)
            lines.append("| " + " | ".join([
                t, f"{len(rows[t])} ({errs})",
                "no answer" if errs == len(rows[t]) else f"{fmt(mt['wall_s'], 0)} s", pct(mt["wall_s"], b.get("wall_s")),
                kilo(mt["peak_context_tokens"]), pct(mt["peak_context_tokens"], b.get("peak_context_tokens")),
                kilo(mt["work_context_tokens"]), pct(mt["work_context_tokens"], b.get("work_context_tokens")),
                "–" if mt["cost_usd"] is None else f"${fmt(mt['cost_usd'])}", pct(mt["cost_usd"], b.get("cost_usd")),
                fmt(med([x["recall"] for x in gs])), fmt(med([x["precision"] for x in gs])),
                fmt(med([x["false_alarm_rate"] for x in gs])),
                "baseline" if t == BASE else (f"{100 * agree:.0f}%" if agree is not None else "–")]) + " |")
        index_s = med([r.get("index_s") for r in rows.get("wisebucket", [])])
        if index_s is not None:
            lines += ["", f"Wise Bucket's one-time indexing of these flights, not in its time above: {index_s:.0f} s."]
        lines.append("")
    lines += ["Time = wall time of the whole agent run. Work ctx = peak context minus the first prompt.",
              "Cost = Claude Code's API-equivalent total_cost_usd."]
    text = "\n".join(lines)
    print(text)
    if out:
        open(out, "w").write(text + "\n")


if __name__ == "__main__":
    main(*sys.argv[1:4])
