"""Compare what each tool found with what the LLM alone found (agent-alone).

"Houston, do we have a problem?" has no answer key: nobody knows every problem in
these logs. So the answers are compared with each other, problem by problem:
  both       reported by the tool and by the LLM alone
  only LLM   reported by the LLM alone, missed by the tool
  only tool  reported by the tool, missed by the LLM alone
Problems found by one side only are then checked in the raw logs by hand and noted in
checks.json (see compare.py), so an invented problem never counts as a discovery.
agent-alone-2, a second run of the LLM alone, goes through the same comparison: two
runs of the LLM don't report exactly the same problems either, and how much they share
is the score to compare a tool's with.

A fixed prompt (PROMPT below) reads both answers, called A and B so the model isn't
told which tool wrote which, and lists every distinct problem. It only groups what the
answers say; it doesn't judge whether it is true.

Usage: python grade.py <agents.jsonl> <graded.jsonl> [--redo tool:n,...]   (needs `claude` signed in)
Rows already in graded.jsonl are skipped; --redo grades the named ones again.
"""
import json, pathlib, subprocess, sys, time
sys.path.insert(0, str(pathlib.Path(__file__).parent.parent / "ros"))
from agents import hit_limit  # noqa: E402

BASE = "agent-alone"
MODEL = "sonnet"
PROMPT = """Two analysts, A and B, were given the same {n} flight logs and the question "{question}".
Compare the PROBLEMS they report. List every distinct problem reported by A, by B or by both.

Rules:
- A problem is something wrong with the vehicle, its setup or a flight. Advice, method notes, limits of the analysis and things the analyst calls harmless are not problems.
- A crash or other incident in one flight is one problem. The same fault recurring over several flights is ONE problem, and flights given as examples of it are not separate problems.
- Two reports match when they describe the same flight's incident or the same recurring fault, even if the cause, severity or wording differs. A flight one analyst calls a crash and the other lists as "to review" for the same event is a match.
- When unsure whether two reports are the same problem, look at the flights and times they name.
- Do not judge whether a report is right.

Reply with JSON only, no prose:
{{"problems": [{{"problem": "<max 20 words>", "flights": ["<flight ids named, at most 5>"], "a": "<short quote from A, or empty if A doesn't report it>", "b": "<short quote from B, or empty>"}}, ...]}}

=== ANALYST A ===
{a}

=== ANALYST B ===
{b}"""


def ask_json(prompt, model=MODEL):
    """A reply that isn't JSON is retried 3 times; a usage-limit refusal waits 15 min and
    retries for up to 8 h. If it still fails, main() leaves the row out and goes on."""
    attempt, waited = 0, 0
    while True:
        out = ""
        try:
            # The prompt goes through stdin: Linux refuses a command-line argument over 128 KB.
            p = subprocess.run(["claude", "-p", "--model", model, "--output-format", "json", "--tools", ""],
                               input=prompt, capture_output=True, text=True, timeout=900)
            out = p.stdout + p.stderr
            txt = json.loads(p.stdout)["result"]
            return json.loads(txt[txt.index("{"): txt.rindex("}") + 1])
        except Exception as e:
            print(f"  grading failed ({e!r}): {out[:200]!r}", file=sys.stderr, flush=True)
            if hit_limit(out) and waited < 8 * 3600:
                time.sleep(900); waited += 900
                continue
            attempt += 1
            if attempt >= 3:
                raise RuntimeError("grading failed 3 times")


def compare(base, other, swap):
    """The distinct problems of two answers. A is the LLM alone, or the tool when swapped
    (every other rep), so neither always comes first."""
    a, b = (other, base) if swap else (base, other)
    reply = ask_json(PROMPT.format(n=base["n"], question=base["question"], a=a["result"], b=b["result"]))
    problems = []
    for k, p in enumerate(reply["problems"]):
        quote_a, quote_b = (p.get("a") or "").strip(), (p.get("b") or "").strip()
        in_a, in_b = bool(quote_a), bool(quote_b)
        in_base, in_tool = (in_b, in_a) if swap else (in_a, in_b)
        if not (in_a or in_b):
            continue
        found = "both" if in_base and in_tool else "only LLM" if in_base else "only tool"
        problems.append({"id": k, "found_by": found, "problem": p["problem"], "flights": p.get("flights") or [],
                         "llm_says": quote_b if swap else quote_a, "tool_says": quote_a if swap else quote_b})
    return problems


def main(src, dst, *opts):
    redo = set()
    if opts and opts[0] == "--redo":
        redo = {(t, int(n)) for t, n in (x.split(":") for x in opts[1].split(","))}
    done = set()
    if pathlib.Path(dst).exists():
        kept = [r for r in map(json.loads, open(dst)) if (r["tool"], r["n"]) not in redo]
        done = {(r["tool"], r["n"], r["rep"]) for r in kept}
        with open(dst, "w") as f:
            f.writelines(json.dumps(r) + "\n" for r in kept)
    # A run without an answer can't be compared.
    rows = [r for r in map(json.loads, open(src)) if not r["is_error"] and r["result"]]
    base = {(r["n"], r["rep"]): r for r in rows if r["tool"] == BASE}
    failed = []
    with open(dst, "a") as out:
        for row in rows:
            key = (row["tool"], row["n"], row["rep"])
            if row["tool"] == BASE or key in done or key[1:] not in base:
                continue
            try:
                problems = compare(base[key[1:]], row, swap=row["rep"] % 2 == 1)
            except RuntimeError:
                failed.append(key)
                continue
            out.write(json.dumps({"tool": key[0], "n": key[1], "rep": key[2], "problems": problems}) + "\n")
            out.flush()
            print(*key, {k: sum(p["found_by"] == k for p in problems) for k in ("both", "only LLM", "only tool")}, flush=True)
    if failed:
        print(f"Not graded: {failed}. Rerun grade.py to try them again; graded rows are kept.", flush=True)


if __name__ == "__main__":
    main(*sys.argv[1:])
