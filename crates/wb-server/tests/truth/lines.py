"""Writes a truth file with one line per recording, so that a change to one shows as one line."""

import json
from pathlib import Path


def write(name, dataset):
    *head, recordings = dataset.items()
    assert recordings[0] == "recordings"
    lines = [f" {json.dumps(k)}: {json.dumps(v)}" for k, v in head]
    listed = ",\n".join(f"  {json.dumps(r)}" for r in recordings[1])
    lines.append(f' "recordings": [\n{listed}\n ]')
    Path(__file__).with_name(f"{name}.json").write_text("{\n" + ",\n".join(lines) + "\n}\n")
    known = sum(len(r["problems"]) for r in recordings[1])
    print(len(recordings[1]), "recordings,", known, "problems")
