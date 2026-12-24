"""Score the agent answers of agents_sead.py against UAV-SEAD's expert labels.

Step 1 (extraction): a fixed prompt (EXTRACT below, published with the results) asks
Claude to read one answer and say, for each flight it was given, whether the answer
calls it normal, not normal, or doesn't say. Nothing else is judged by the model.
Step 2 (scoring, plain code): a flight is "flagged" when the answer calls it not
normal. Against the labels (Normal vs any anomaly class):
  recall      = flagged anomalous / all anomalous
  precision   = flagged anomalous / all flagged
  false alarm = flagged normal / all normal
A flight the answer doesn't mention counts as not flagged.

Usage: python grade.py <agents.jsonl> <graded.jsonl> [--redo tool:n,...]   (needs `claude` signed in)
Rows already in graded.jsonl are skipped; --redo grades the named ones again.
"""
import json, pathlib, subprocess, sys, time
sys.path.insert(0, str(pathlib.Path(__file__).parent.parent / "ros"))
from agents import hit_limit  # noqa: E402

HERE = pathlib.Path(__file__).parent
MODEL = "sonnet"
EXTRACT = """You are grading an answer to the question "{question}" about these flight logs:
{ids}

Read the answer below. For EACH flight listed above, decide what the answer says about it:
- "not normal" if the answer says or clearly implies the flight has a problem or anomaly,
- "normal" if the answer says or clearly implies the flight is fine,
- "not mentioned" if the answer says nothing about that flight.
If the answer names a group (for example "all other flights look normal"), apply it to the flights it covers.
Do not judge whether the answer is right. Reply with JSON only, no prose:
{{"<flight id>": {{"verdict": "normal" | "not normal" | "not mentioned", "reason": "<the answer's reason, max 15 words, or empty>"}}, ...}}

ANSWER:
{answer}"""


CHUNK = 50  # flights per extraction call, so the JSON reply stays well under the output limit


def extract_chunk(ids, question, answer):
    """A reply that isn't JSON is retried 3 times; a usage-limit refusal waits 15 min and
    retries for up to 8 h. If it still fails the grading stops, rather than scoring the
    flights as not mentioned, and a rerun picks up where it stopped."""
    attempt, waited = 0, 0
    while True:
        out = ""
        try:
            # The prompt goes through stdin: Linux refuses a command-line argument over 128 KB.
            p = subprocess.run(["claude", "-p", "--model", MODEL, "--output-format", "json", "--tools", ""],
                               input=EXTRACT.format(ids="\n".join(ids), question=question, answer=answer),
                               capture_output=True, text=True, timeout=900)
            out = p.stdout + p.stderr
            txt = json.loads(p.stdout)["result"]
            return json.loads(txt[txt.index("{"): txt.rindex("}") + 1])
        except Exception as e:
            print(f"  extraction failed ({e!r}): {out[:200]!r}", file=sys.stderr, flush=True)
            if hit_limit(out) and waited < 8 * 3600:
                time.sleep(900); waited += 900
                continue
            attempt += 1
            if attempt >= 3:
                raise RuntimeError("extraction failed 3 times; fix and rerun grade.py, graded rows are kept")


def extract(ids, question, answer):
    """The whole answer is read for every chunk of flights; verdicts are merged."""
    verdicts = {}
    for k in range(0, len(ids), CHUNK):
        verdicts.update(extract_chunk(ids[k:k + CHUNK], question, answer))
    return verdicts


def score(ids, verdicts, labels):
    flagged = {i for i in ids if verdicts.get(i, {}).get("verdict") == "not normal"}
    anom = {i for i in ids if not labels[i]["normal"]}
    normal = set(ids) - anom
    tp = len(flagged & anom)
    return {"n": len(ids), "anomalous": len(anom), "flagged": len(flagged), "true_pos": tp,
            "recall": tp / len(anom) if anom else None,
            "precision": tp / len(flagged) if flagged else None,
            "false_alarm_rate": len(flagged & normal) / len(normal) if normal else None,
            "not_mentioned": sum(1 for i in ids if verdicts.get(i, {}).get("verdict", "not mentioned") == "not mentioned")}


def main(src, dst, *opts):
    redo = set()
    if opts and opts[0] == "--redo":
        redo = {(t, int(n)) for t, n in (x.split(":") for x in opts[1].split(","))}
    labels = {f["id"]: f for f in json.load(open(HERE / "manifest.json"))["flights"]}
    done = set()
    if pathlib.Path(dst).exists():
        kept = [r for r in map(json.loads, open(dst)) if (r["tool"], r["n"]) not in redo]
        done = {(r["tool"], r["n"], r["rep"]) for r in kept}
        with open(dst, "w") as f:
            f.writelines(json.dumps(r) + "\n" for r in kept)
    with open(dst, "a") as out:
        for row in map(json.loads, open(src)):
            key = (row["tool"], row["n"], row["rep"])
            if key in done:
                continue
            ids = row["flights"]
            # Only the final answer is graded: files the agent saved may be its working data.
            question = row.get("question", "Which flights aren't normal, and why?")
            verdicts = extract(ids, question, row["result"] or "") if not row["is_error"] else {}
            # The model sees ids with or without ".ulg"; normalise.
            verdicts = {k.removesuffix(".ulg"): v for k, v in verdicts.items()}
            s = score(ids, verdicts, labels)
            out.write(json.dumps({"tool": row["tool"], "n": row["n"], "rep": row["rep"], **s, "verdicts": verdicts}) + "\n")
            out.flush()
            print(row["tool"], row["n"], row["rep"], {k: (round(v, 2) if isinstance(v, float) else v) for k, v in s.items()}, flush=True)


if __name__ == "__main__":
    main(*sys.argv[1:])
