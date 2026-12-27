# /// script
# requires-python = ">=3.11"
# ///
"""Writes road.json: candump logs of a real car, with messages injected at known times.

The truth is the dataset's capture_metadata.json, except the time of the one natural problem
it describes (a gap in an ordinary drive), read from the log. The masquerade captures are
left out, because they were edited, and so are the accelerator attacks, which began before
the capture.

    uv run crates/wb-server/tests/truth/road.py <road.zip>
"""

import hashlib
import io
import json
import sys
import zipfile
from pathlib import Path

from lines import write

URL = "https://zenodo.org/api/records/10462796/files/road.zip/content"
DBC = "signal_extractions/DBC/anonymized.dbc"
# Larger drives are left out, to keep the test short.
LARGEST = 36_000_000
GAP_NOTED = "brief gap"


def longest_gap(content):
    """(start, end) of the longest time without a message, in seconds since the first one."""
    t = [float(line[1 : line.index(")")]) for line in io.StringIO(content.decode())]
    size, i = max((b - a, i) for i, (a, b) in enumerate(zip(t, t[1:])))
    return t[i] - t[0], t[i] - t[0] + size


def problem(what, source, start, end):
    return {"what": what, "source": source, "start": round(start, 2), "end": round(end, 2)}


def main(archive):
    recordings = []
    with zipfile.ZipFile(archive) as z:
        dbc = hashlib.sha256(z.read(f"road/{DBC}")).hexdigest()
        for folder in ["ambient", "attacks"]:
            metadata = json.loads(z.read(f"road/{folder}/capture_metadata.json"))
            for name, about in sorted(metadata.items()):
                path = f"{folder}/{name}.log"
                interval = about.get("injection_interval")
                if folder == "attacks" and (about["modified"] or not interval):
                    continue
                if z.getinfo(f"road/{path}").file_size > LARGEST:
                    continue
                content = z.read(f"road/{path}")
                known = []
                if interval:
                    what = name.rsplit("_attack", 1)[0].replace("_", " ")
                    known = [problem(f"{what} attack", "injection interval", *interval)]
                elif GAP_NOTED in about["description"]:
                    known = [problem("no messages", "description", *longest_gap(content))]
                recordings.append(
                    {
                        "path": path,
                        "files": {path: hashlib.sha256(content).hexdigest(), DBC: dbc},
                        "archive": "road",
                        "problems": known,
                    }
                )
    out = {
        "dataset": "https://zenodo.org/records/10462796",
        "license": "CC-BY-4.0",
        "archives": {
            "road": {
                "url": URL,
                "sha256": hashlib.sha256(Path(archive).read_bytes()).hexdigest(),
                "folder": "road",
            }
        },
        "dbc": DBC,
        "recordings": recordings,
    }
    write("road", out)


if __name__ == "__main__":
    main(sys.argv[1])
