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

Usage: python grade.py <agents.jsonl> <graded.jsonl>   (needs `claude` signed in)
"""
import json, pathlib, subprocess, sys

HERE = pathlib.Path(__file__).parent
MODEL = "sonnet"
EXTRACT = """You are grading an answer to the question "Which flights aren't normal, and why?" about these flight logs:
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


def extract_chunk(ids, answer):
    for attempt in range(3):
        try:
            p = subprocess.run(["claude", "-p", EXTRACT.format(ids="\n".join(ids), answer=answer), "--model", MODEL,
                                "--output-format", "json", "--tools", ""], capture_output=True, text=True, timeout=900)
            txt = json.loads(p.stdout)["result"]
            return json.loads(txt[txt.index("{"): txt.rindex("}") + 1])
        except Exception as e:  # a bad reply is retried, then those flights count as not mentioned
            print(f"  extraction failed ({e!r}), attempt {attempt + 1}", file=sys.stderr, flush=True)
    return {}


def extract(ids, answer):
    """The whole answer is read for every chunk of flights; verdicts are merged."""
    verdicts = {}
    for k in range(0, len(ids), CHUNK):
        verdicts.update(extract_chunk(ids[k:k + CHUNK], answer))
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


def main(src, dst):
    labels = {f["id"]: f for f in json.load(open(HERE / "manifest.json"))["flights"]}
    done = set()
    if pathlib.Path(dst).exists():
        done = {(r["tool"], r["n"], r["rep"]) for r in map(json.loads, open(dst))}
    with open(dst, "a") as out:
        for row in map(json.loads, open(src)):
            key = (row["tool"], row["n"], row["rep"])
            if key in done:
                continue
            ids = row["flights"]
            verdicts = extract(ids, row["result"] or "") if not row["is_error"] else {}
            # The model sees ids with or without ".ulg"; normalise.
            verdicts = {k.removesuffix(".ulg"): v for k, v in verdicts.items()}
            s = score(ids, verdicts, labels)
            out.write(json.dumps({"tool": row["tool"], "n": row["n"], "rep": row["rep"], **s, "verdicts": verdicts}) + "\n")
            out.flush()
            print(row["tool"], row["n"], row["rep"], {k: (round(v, 2) if isinstance(v, float) else v) for k, v in s.items()}, flush=True)


if __name__ == "__main__":
    main(*sys.argv[1:3])
