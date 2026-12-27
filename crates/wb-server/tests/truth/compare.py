# /// script
# requires-python = ">=3.10"
# ///
"""Shows what a change does to the results of the tests on labelled recordings.

    WB_TRUTH_UPDATE=1 cargo test -p wisebucket --test truth -- --ignored
    python3 crates/wb-server/tests/truth/compare.py <branch or commit before the change>

Compares the expected files of this folder, committed or not, with those of the other version.
CI posts the result on a pull request that changes them, so it prints nothing when none changed.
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
    rows, lost, other = [], [], []
    for file in sorted(FOLDER.glob("*.expected.json")):
        name = file.name.removesuffix(".expected.json")
        shown = subprocess.run(
            ["git", "show", f"{ref}:./{file.name}"], cwd=FOLDER, capture_output=True, text=True
        )
        new = json.loads(file.read_text())
        old = new if shown.returncode else json.loads(shown.stdout)
        note = " (new dataset)" if shown.returncode else ""
        for part in ["events", "labels"]:
            a, b = old.get(part), new.get(part)
            if a and b:
                cells = [change(a[k], b[k]) for k in ("problems", "found", "by_luck")]
                rows.append(f"| {name}, {part}{note} | {' | '.join(cells)} |")
        a, b = old["ordinary"], new["ordinary"]
        rows.append(
            f"| {name}, ordinary recordings: {change(a['recordings'], b['recordings'])} "
            f"| | {change(a['pointers'], b['pointers'])} pointers | |"
        )
        if shown.returncode:
            other.append(f"- new dataset: {name}")
        for path in sorted({*old["recordings"], *new["recordings"]}):
            before, now = old["recordings"].get(path, {}), new["recordings"].get(path, {})
            for what in sorted({*before, *now} - {"pointers"}):
                was, level = before.get(what), now.get(what)
                line = f"{name}, `{path}`: {what}: {was or 'not tested'} → {level or 'not tested'}"
                if was == level:
                    continue
                if level is None or was and LEVELS.index(level) > LEVELS.index(was):
                    lost.append(f"- **worse** {line}")
                else:
                    other.append(f"- {'better' if was else 'new'} {line}")
    if not lost and not other and not any("→" in r for r in rows):
        return
    print(f"**{len(lost)} known problem(s) lost or less visible.**\n")
    print("| Dataset | Known problems | Found | Expected by luck |")
    print("| --- | --- | --- | --- |")
    print("\n".join(rows))
    if lost:
        print("\n" + "\n".join(lost))
    if other:
        print(f"\n<details><summary>{len(other)} other change(s)</summary>\n")
        print("\n".join(other) + "\n\n</details>")


if __name__ == "__main__":
    if len(sys.argv) != 2:
        sys.exit(__doc__)
    main(sys.argv[1])
