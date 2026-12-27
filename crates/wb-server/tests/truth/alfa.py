# /// script
# requires-python = ">=3.11"
# dependencies = ["rosbags"]
# ///
"""Writes alfa.json: ROS 1 bags of a fixed-wing plane whose engine or control surfaces fail.

The truth is in the bags: the authors disable the engine or a surface in flight, and
/failure_status/* says what is disabled. rosbags reads the messages. Only the raw bags are
used: the processed ones are cut, and hold that topic only once the failure has begun.

    uv run crates/wb-server/tests/truth/alfa.py <raw.zip>
"""

import hashlib
import json
import struct
import sys
import tempfile
import zipfile
from pathlib import Path

from rosbags.rosbag1 import Reader

DATASET = "https://doi.org/10.1184/R1/12707963.v1"
RAW = "https://ndownloader.figshare.com/files/24095969"
# Larger bags are left out, to keep the test short.
LARGEST = 130_000_000
STATUS = "/failure_status/"
AILERON = {1: "right aileron fails", 2: "left aileron fails", 3: "both ailerons fail"}
RUDDER = {1: "rudder stuck at zero", 2: "rudder stuck left", 3: "rudder stuck right"}
FAILS = {
    "engines": {1: "engine fails"},
    "engine": {1: "engine fails"},
    "elevator": {1: "elevator fails"},
    "aileron": AILERON,
    "rudder": RUDDER,
}
WARN = 4


def text(data, at):
    size = struct.unpack_from("<I", data, at)[0]
    return data[at + 4 : at + 4 + size].decode(errors="replace"), at + 4 + size


def problems(bag):
    """None when the bag cannot tell: no status, or a failure already set when it starts."""
    status = [c for c in bag.connections if c.topic.startswith(STATUS)]
    if not status:
        return None
    logged, last, out = {}, {}, []
    seconds = lambda t: (t - bag.start_time) / 1e9
    rosout = [c for c in bag.connections if c.topic == "/rosout"]
    for _, t, data in bag.messages(rosout) if rosout else ():
        # rosgraph_msgs/Log: seq, stamp, frame, level, node, message…
        _, at = text(data, 12)
        if data[at] >= WARN:
            _, at = text(data, at + 1)
            logged.setdefault(" ".join(text(data, at)[0].split()), seconds(t))
    for c, t, data in bag.messages(status):
        part, value = c.topic.removeprefix(STATUS), data[0]
        before, last[part] = last.get(part, None), value
        if value and before is not None and before != value:
            out.append((seconds(t), FAILS[part][value]))
        elif value and before is None:
            last["set at start"] = True
    if not out and "set at start" in last:
        return None
    return [
        {
            "what": what,
            "source": "failure status topic",
            "start": round(t, 2),
            "end": round(t + 10, 2),
            "messages": [m for m, at in logged.items() if m and t - 1 <= at <= t + 11],
        }
        for t, what in sorted(out)
    ]


def main(archive):
    recordings = []
    with zipfile.ZipFile(archive) as z, tempfile.TemporaryDirectory() as tmp:
        for entry in sorted(z.infolist(), key=lambda e: e.filename):
            if entry.is_dir() or entry.file_size > LARGEST:
                continue
            path = Path(z.extract(entry, tmp))
            with Reader(path) as bag:
                known = problems(bag)
            if known is not None:
                with path.open("rb") as f:
                    sha256 = hashlib.file_digest(f, "sha256").hexdigest()
                recordings.append(
                    {
                        "path": path.name,
                        "files": {path.name: sha256},
                        "archive": "raw",
                        "problems": known,
                    }
                )
            path.unlink()
    with open(archive, "rb") as f:
        sha256 = hashlib.file_digest(f, "sha256").hexdigest()
    out = {
        "dataset": DATASET,
        "license": "CC-BY-4.0",
        "archives": {"raw": {"url": RAW, "sha256": sha256, "folder": "raw"}},
        "recordings": recordings,
    }
    Path(__file__).with_name("alfa.json").write_text(json.dumps(out, indent=1) + "\n")
    print(len(recordings), "bags,", sum(len(r["problems"]) for r in recordings), "problems")


if __name__ == "__main__":
    main(sys.argv[1])
