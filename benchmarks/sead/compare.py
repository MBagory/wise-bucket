"""Compare each tool with the LLM-only baseline, per fleet size. For speed and tokens the
baseline is the median of all the LLM-alone runs (agent-alone and agent-alone-2).

1. Speed:    wall time, and its ratio to agent-alone.
2. Tokens:   peak context, work context (peak minus first prompt) and API-equivalent
             cost, each as % of agent-alone.
3. Findings: problems reported by both, by the LLM alone only and by the tool only
             (grade.py), with the result of checking the one-sided ones in the raw logs.
             Agreement = both / all distinct problems of the two answers ("any-two
             agreement" in usability studies, or Jaccard index). Relative recall = one
             side's problems / that same pool. Problems checked as false leave the pool.

Usage: python compare.py <agents.jsonl> <graded.jsonl> [summary.md] [checks.json]
checks.json, written by hand: {"<tool>:<n>:<rep>:<problem id>": {"verdict": "true" | "false"
| "unclear", "evidence": "..."}}. Several reps of one setting are reduced to their median
for speed and tokens; their findings are listed rep by rep.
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


def findings(rows, checks):
    """One table with the counts and one per comparison with every problem."""
    table = ["| Compared with the LLM alone | Found by both | Only the LLM alone | Only this one | Agreement | Relative recall: LLM alone | Relative recall: this one |",
             "|---|---|---|---|---|---|---|"]
    detail = []
    for r in rows:
        name = f"{r['tool']}, rep {r['rep']}"
        check = lambda p: checks.get(f"{r['tool']}:{r['n']}:{r['rep']}:{p['id']}", {})
        got = {k: [p for p in r["problems"] if p["found_by"] == k] for k in ("both", "only LLM", "only tool")}

        def cell(kind):
            seen = [check(p).get("verdict", "not checked") for p in got[kind]]
            parts = [f"{seen.count(v)} {v}" for v in ("true", "false", "unclear", "not checked") if v in seen]
            return f"{len(seen)} ({', '.join(parts)})" if seen else "0"

        real = {k: sum(check(p).get("verdict") != "false" for p in ps) for k, ps in got.items()}
        both, pool = real["both"], sum(real.values())
        share = lambda x: f"{pct(x, pool)} ({x} of {pool})"
        table.append(f"| {name} | {len(got['both'])} | {cell('only LLM')} | {cell('only tool')} | {share(both)} | {share(both + real['only LLM'])} | {share(both + real['only tool'])} |")
        detail += ["", f"Problems, {name}:", "", "| id | Found by | Problem | Checked in the raw logs |", "|---|---|---|---|"]
        for p in r["problems"]:
            c = check(p)
            note = f"{c['verdict']}: {c['evidence']}" if c else "–" if p["found_by"] == "both" else "not checked"
            where = f" ({', '.join(p['flights'])})" if p["flights"] else ""
            detail.append(f"| {p['id']} | {p['found_by']} | {p['problem']}{where} | {note} |")
    return table + detail


def main(agents, graded, out=None, checks=None):
    runs = [json.loads(l) for l in open(agents)]
    grades = [json.loads(l) for l in open(graded)]
    checks = json.load(open(checks)) if checks else {}
    tools = list(dict.fromkeys(r["tool"] for r in runs))
    tools.sort(key=lambda t: t != BASE)
    sizes = sorted({r["n"] for r in runs})
    lines = ["# UAV-SEAD: each tool vs the LLM alone", ""]
    for n in sizes:
        rows = {t: [r for r in runs if r["tool"] == t and r["n"] == n] for t in tools}
        m = {t: {k: med([r.get(k) for r in rs if not r["is_error"]])
                 for k in ("wall_s", "peak_context_tokens", "work_context_tokens", "cost_usd")}
             for t, rs in rows.items()}
        # The baseline is every answered run of the LLM alone, agent-alone-2 included.
        alone = [r for t in tools if t.startswith(BASE) for r in rows[t] if not r["is_error"]]
        b = {k: med([r.get(k) for r in alone]) for k in m[BASE]} if BASE in m else {}
        lines += [f"## {n} flight{'s' if n > 1 else ''}", "",
                  "| Tool | Runs (errors) | Time | vs alone | Peak ctx | vs alone | Work ctx | vs alone | Cost | vs alone |",
                  "|---|---|---|---|---|---|---|---|---|---|"]
        for t in tools:
            mt = m[t]
            errs = sum(r["is_error"] for r in rows[t])
            lines.append("| " + " | ".join([
                t, f"{len(rows[t])} ({errs})",
                "no answer" if errs == len(rows[t]) else f"{fmt(mt['wall_s'], 0)} s", pct(mt["wall_s"], b.get("wall_s")),
                kilo(mt["peak_context_tokens"]), pct(mt["peak_context_tokens"], b.get("peak_context_tokens")),
                kilo(mt["work_context_tokens"]), pct(mt["work_context_tokens"], b.get("work_context_tokens")),
                "–" if mt["cost_usd"] is None else f"${fmt(mt['cost_usd'])}", pct(mt["cost_usd"], b.get("cost_usd"))]) + " |")
        index_s = med([r.get("index_s") for r in rows.get("wisebucket", [])])
        if index_s is not None:
            lines += ["", f"Wise Bucket's one-time indexing of these flights, not in its time above: {index_s:.0f} s."]
        compared = [g for g in grades if g["n"] == n]
        if compared:
            lines += [""] + findings(compared, checks)
        lines.append("")
    lines += ["Time = wall time of the whole agent run. Work ctx = peak context minus the first prompt.",
              "Cost = Claude Code's API-equivalent total_cost_usd.",
              "vs alone = compared with the median of the LLM-alone runs of that size."]
    text = "\n".join(lines)
    print(text)
    if out:
        open(out, "w").write(text + "\n")


if __name__ == "__main__":
    main(*sys.argv[1:5])
