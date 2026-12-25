"""How much do the results vary? Compares all the runs of one fleet size with each other.

Needs several runs of each tool (REPS=5). Two parts:
1. Time, context and cost: mean, spread (coefficient of variation) and range per tool, and
   Wise Bucket / LLM alone as a ratio of geometric means with its 95% confidence interval
   (Welch's t on the logarithms).
2. Findings: a fixed prompt (PROMPT) reads all the answers at once, under neutral names and
   in a shuffled order, and lists every distinct problem with the answers that report it.
   One common list keeps the matching the same for every pair. Then, for every pair of
   runs, agreement = problems both report / problems either reports, averaged for
   Wise Bucket with the LLM, the LLM with itself and Wise Bucket with itself.
   Read the list against the answers before publishing: the matching is a model's.

Usage: python repeat.py <agents.jsonl> <out_dir> [n]     (needs `claude` signed in for part 2)
Writes <out_dir>/problems-<n>.json (kept if it exists, so it can be corrected by hand and
the report made again) and <out_dir>/repeat-<n>.md. n defaults to the largest size.
"""
import itertools, json, math, pathlib, random, statistics, sys
sys.path.insert(0, str(pathlib.Path(__file__).parent))
from grade import ask_json  # noqa: E402

MODEL = "opus"  # one long matching task, so the stronger model
NAMES = {"wisebucket": "Wise Bucket", "agent-alone": "LLM alone"}
# Two-sided 95% quantiles of Student's t, by degrees of freedom.
T95 = {1: 12.706, 2: 4.303, 3: 3.182, 4: 2.776, 5: 2.571, 6: 2.447, 7: 2.365, 8: 2.306, 9: 2.262, 10: 2.228,
       12: 2.179, 15: 2.131, 20: 2.086, 30: 2.042}
METRICS = {"wall_s": ("Time", "{:.0f} s"), "cost_usd": ("Cost", "${:.2f}"), "peak_context_tokens": ("Peak context", "{:,.0f} tokens")}
PROMPT = """{k} analysts were each given the same {n} flight logs and the question "{question}".
Their answers are below. List every distinct PROBLEM reported by at least one of them, and which analysts report it.

Rules:
- A problem is something wrong with the vehicle, its setup or a flight. Advice, method notes, limits of the analysis and things the analyst calls harmless are not problems.
- A crash or other incident in one flight is one problem. The same fault recurring over several flights is ONE problem, and flights given as examples of it are not separate problems.
- Reports match when they describe the same flight's incident or the same recurring fault, even if the cause, severity or wording differs.
- An analyst who only mentions a flight in passing, without saying what went wrong, does not report its problem.
- Go through the answers one by one, so that no problem is left out. Do not judge whether a report is right.

Reply with JSON only, no prose:
{{"problems": [{{"problem": "<max 20 words>", "flights": ["<flight ids named, at most 5>"], "reported_by": {{"<analyst>": "<quote, max 12 words>", ...}}}}, ...]}}

{answers}"""


def label(row):
    return f"{NAMES['agent-alone'] if row['tool'].startswith('agent-alone') else NAMES[row['tool']]} {row['run']}"


def find_problems(rows):
    order = rows[:]
    random.Random(0).shuffle(order)
    names = {f"R{i + 1}": label(r) for i, r in enumerate(order)}
    answers = "\n\n".join(f"=== ANALYST {name} ===\n{r['result']}" for name, r in zip(names, order))
    reply = ask_json(PROMPT.format(k=len(rows), n=rows[0]["n"], question=rows[0]["question"], answers=answers), MODEL)
    problems = []
    for p in reply["problems"]:
        found = {names[a]: quote for a, quote in p["reported_by"].items() if a in names and quote}
        if found:
            problems.append({"id": len(problems), "problem": p["problem"], "flights": p.get("flights") or [], "reported_by": found})
    return problems


def ratio(a, b):
    """Geometric mean of a over that of b, with its 95% confidence interval."""
    la, lb = [math.log(x) for x in a], [math.log(x) for x in b]
    va, vb = statistics.variance(la) / len(la), statistics.variance(lb) / len(lb)
    diff = statistics.mean(la) - statistics.mean(lb)
    if va + vb == 0:
        return (math.exp(diff),) * 3
    df = (va + vb) ** 2 / (va ** 2 / (len(la) - 1) + vb ** 2 / (len(lb) - 1))
    half = T95[max(d for d in T95 if d <= max(df, 1))] * math.sqrt(va + vb)  # rounded down: slightly wider
    return math.exp(diff), math.exp(diff - half), math.exp(diff + half)


def speed_table(groups):
    lines = ["| | Tool | Runs | Mean | Lowest to highest | Variation (CV) | Wise Bucket / LLM alone (95% interval) |", "|---|---|---|---|---|---|---|"]
    for key, (title, form) in METRICS.items():
        values = {g: [r[key] for r in rows] for g, rows in groups.items()}
        for g, v in values.items():
            cv = f"{100 * statistics.stdev(v) / statistics.mean(v):.0f}%" if len(v) > 1 else "–"
            cell = ""
            if g == NAMES["wisebucket"] and min(map(len, values.values())) > 1 and len(values) == 2:
                cell = "{:.0f}% ({:.0f}% to {:.0f}%)".format(*(100 * x for x in ratio(v, values[NAMES["agent-alone"]])))
            lines.append(f"| {title} | {g} | {len(v)} | {form.format(statistics.mean(v))} | {form.format(min(v))} to {form.format(max(v))} | {cv} | {cell} |")
    return lines


def agreement(problems, a, b):
    in_a = {p["id"] for p in problems if a in p["reported_by"]}
    in_b = {p["id"] for p in problems if b in p["reported_by"]}
    return len(in_a & in_b) / len(in_a | in_b) if in_a | in_b else None


def missed(problems, a, b):
    """Share of the pair's problems that a reports and b doesn't."""
    in_a = {p["id"] for p in problems if a in p["reported_by"]}
    in_b = {p["id"] for p in problems if b in p["reported_by"]}
    return len(in_a - in_b) / len(in_a | in_b) if in_a | in_b else None


def label_test(problems, a, b):
    """Do the two tools' answers differ more than answers of one tool do? Permutation test:
    how often a random split of the runs separates them at least as much as the real one."""
    def gap(x, y):
        inside = [agreement(problems, *pair) or 0 for side in (x, y) for pair in itertools.combinations(side, 2)]
        return statistics.mean(inside) - statistics.mean(agreement(problems, i, j) or 0 for i in x for j in y)
    runs = a + b
    splits = [gap(list(x), [r for r in runs if r not in x]) for x in itertools.combinations(runs, len(a))]
    return gap(a, b), sum(g >= gap(a, b) - 1e-12 for g in splits) / len(splits)


def agreement_table(problems, groups):
    wb, llm = ([label(r) for r in groups.get(NAMES[t], [])] for t in ("wisebucket", "agent-alone"))
    kinds = {"Wise Bucket with the LLM alone": list(itertools.product(wb, llm)),
             "LLM alone with itself": list(itertools.combinations(llm, 2)),
             "Wise Bucket with itself": list(itertools.combinations(wb, 2))}
    lines = ["| Agreement of | Pairs | Mean | Lowest to highest |", "|---|---|---|---|"]
    for kind, pairs in kinds.items():
        v = [x for x in (agreement(problems, a, b) for a, b in pairs) if x is not None]
        if v:
            lines.append(f"| {kind} | {len(v)} | {100 * statistics.mean(v):.0f}% | {100 * min(v):.0f}% to {100 * max(v):.0f}% |")
    if wb and llm:
        only_wb, only_llm = (100 * statistics.mean(missed(problems, *pair) or 0 for pair in itertools.product(*sides)) for sides in ((wb, llm), (llm, wb)))
        lines += ["", f"The rest of an average Wise Bucket and LLM pair: {only_wb:.0f}% only in Wise Bucket's answer, {only_llm:.0f}% only in the LLM's."]
        size = lambda runs: statistics.mean(sum(r in p["reported_by"] for p in problems) for r in runs)
        lines += [f"Problems per answer: Wise Bucket {size(wb):.1f}, LLM alone {size(llm):.1f}."]
    if len(wb) > 2 and len(llm) > 2:
        gap, p_value = label_test(problems, wb, llm)
        lines += [f"Two answers of the same tool agree {100 * gap:.0f} points more than answers of different tools (permutation test, p = {p_value:.3f})."]
    lines += ["", "| Problem | Wise Bucket runs | LLM alone runs |", "|---|---|---|"]
    count = lambda p, runs: sum(r in p["reported_by"] for r in runs)
    for p in sorted(problems, key=lambda p: -len(p["reported_by"])):
        where = f" ({', '.join(p['flights'])})" if p["flights"] else ""
        lines.append(f"| {p['id']}. {p['problem']}{where} | {count(p, wb)} of {len(wb)} | {count(p, llm)} of {len(llm)} |")
    return lines


def main(src, out_dir, n=None):
    rows = [json.loads(line) for line in open(src)]
    n = int(n) if n else max(r["n"] for r in rows)
    failed = sum(r["n"] == n and r["is_error"] for r in rows)
    groups = {}
    for r in rows:
        if r["n"] == n and not r["is_error"] and (r["tool"] in NAMES or r["tool"].startswith("agent-alone")):
            group = groups.setdefault(label({**r, "run": 0})[:-2], [])
            r["run"] = len(group) + 1
            group.append(r)
    out = pathlib.Path(out_dir)
    lines = [f"# {n} flights: how much do the results vary?", "", f"Runs without an answer, left out: {failed}.", ""] + speed_table(groups)
    report = out / f"repeat-{n}.md"
    report.write_text("\n".join(lines) + "\n")  # kept even if the matching below fails
    kept = out / f"problems-{n}.json"
    if not kept.exists():
        kept.write_text(json.dumps(find_problems([r for g in groups.values() for r in g]), indent=1, ensure_ascii=False))
    lines += [""] + agreement_table(json.loads(kept.read_text()), groups)
    report.write_text("\n".join(lines) + "\n")
    print("\n".join(lines))


if __name__ == "__main__":
    main(*sys.argv[1:4])
