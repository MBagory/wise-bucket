# /// script
# requires-python = ">=3.10"
# ///
"""Shows what a change does to the results of the tests on labelled recordings.

    WB_TRUTH_UPDATE=1 cargo test -p wisebucket --test truth -- --ignored
    python3 crates/wb-server/tests/truth/compare.py <branch or commit before the change>

Compares the expected files of this folder, committed or not, with those of the other version.
"""

import json
import subprocess
import sys
from pathlib import Path

FOLDER = Path(__file__).resolve().parent
LEVELS = ["summary", "stream", "missed"]


def change(before, after):
    return str(after) if before == after else f"{before} → {after}"


def main(ref):
    rows, lines = [], []
    for file in sorted(FOLDER.glob("*.expected.json")):
        name = file.name.removesuffix(".expected.json")
        shown = subprocess.run(
            ["git", "show", f"{ref}:./{file.name}"], cwd=FOLDER, capture_output=True, text=True
        )
        if shown.returncode:
            print(f"{name}: not in {ref}", file=sys.stderr)
            continue
        old, new = json.loads(shown.stdout), json.loads(file.read_text())
        noise = change(old["ordinary"]["pointers"], new["ordinary"]["pointers"])
        for part in ["events", "labels"]:
            a, b = old.get(part), new.get(part)
            if a and b:
                rows.append(
                    f"| {name}, {part} | {change(a['problems'], b['problems'])} "
                    f"| {change(a['found'], b['found'])} | {change(a['by_luck'], b['by_luck'])} "
                    f"| {noise if part == 'events' else ''} |"
                )
        for path, now in new["recordings"].items():
            before = old["recordings"].get(path, {})
            for what, level in now.items():
                was = before.get(what)
                if what == "pointers" or was is None or was == level:
                    continue
                better = LEVELS.index(level) < LEVELS.index(was)
                lines.append(f"- {'better' if better else 'WORSE'}: {name}, {path}: {what}: {was} → {level}")
    print("| Dataset | Known problems | Found | Expected by luck | Pointers on ordinary recordings |")
    print("| --- | --- | --- | --- | --- |")
    print("\n".join(rows))
    if lines:
        print("\n" + "\n".join(sorted(lines)))


if __name__ == "__main__":
    if len(sys.argv) != 2:
        sys.exit(__doc__)
    main(sys.argv[1])
