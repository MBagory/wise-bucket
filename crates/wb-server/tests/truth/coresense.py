# /// script
# requires-python = ">=3.11"
# ///
"""Writes coresense.json: ROS 2 bags of three Crazyflie drones, with and without a failure.

The truth is in the bags: the authors cause each failure, and the drones' shared knowledge
base announces it on an event topic. The name of the bag says what was caused. sqlite3
reads the messages, which are plain CDR strings.

    python3 crates/wb-server/tests/truth/coresense.py <folder with the dataset's 3 zips>
"""

import hashlib
import json
import sqlite3
import struct
import sys
import tempfile
import zipfile
from pathlib import Path

RECORD = "https://zenodo.org/records/23243295"
FILES = "https://zenodo.org/api/records/23243295/files/"
ZIPS = ["coverage", "panel_failure", "compound_failure"]
# The events the knowledge base raises for a drone and a panel out of use.
EVENTS = {
    "evt_4e36a7a5a8f927c21f5f308840e3ad60": "drone",
    "evt_8e0a369403ff575c4d331b7c9ef19f58": "panel",
}
# What the bags without a failure are called.
ORDINARY = ("nominal", "no_failure", "fixed_assignment")
WARN = 30


def string(cdr, at):
    at = (at + 3) // 4 * 4
    size = struct.unpack_from("<I", cdr, at)[0]
    return cdr[at + 4 : at + 3 + size].decode(), at + 4 + size


def messages(db, topic):
    query = (
        "SELECT m.timestamp, m.data, t.name FROM messages m JOIN topics t ON m.topic_id = t.id "
        "WHERE t.name LIKE ? ORDER BY m.timestamp"
    )
    first = db.execute("SELECT min(timestamp) FROM messages").fetchone()[0]
    return [((t - first) / 1e9, data, name) for t, data, name in db.execute(query, (topic,))]


def problems(db):
    logged = {}
    for t, data, _ in messages(db, "/rosout"):
        # rcl_interfaces/msg/Log: stamp, level, name, msg…, after 4 bytes of CDR header.
        if data[12] >= WARN:
            _, at = string(data, 16)
            logged.setdefault(" ".join(string(data, at)[0].split()), t)
    out = {}
    for t, data, topic in messages(db, "%/kb/events/%"):
        if what := EVENTS.get(topic.rsplit("/", 1)[1]):
            name = json.loads(string(data, 4)[0])[0][what]
            # Each drone repeats the event: the first one counts.
            out.setdefault(name, t)
    return [
        {
            "what": f"{name} fails",
            "source": "event topic",
            "start": round(t, 2),
            "end": round(t + 10, 2),
            "messages": [m for m, at in logged.items() if t - 1 <= at <= t + 11],
        }
        for name, t in out.items()
    ]


def main(folder):
    archives, recordings = {}, {}
    for name in ZIPS:
        file = f"real_3drone_{name}_rosbags.zip"
        content = (folder / file).read_bytes()
        archives[name] = {
            "url": f"{FILES}{file}/content",
            "sha256": hashlib.sha256(content).hexdigest(),
            "folder": "",
        }
        with zipfile.ZipFile(folder / file) as z, tempfile.TemporaryDirectory() as tmp:
            z.extractall(tmp)
            for bag in sorted(Path(tmp).iterdir()):
                # One bag without failure is in two zips.
                if bag.name in recordings:
                    continue
                db = sqlite3.connect(next(bag.glob("*.db3")))
                known = problems(db)
                db.close()
                assert bool(known) != any(o in bag.name for o in ORDINARY), bag.name
                recordings[bag.name] = {
                    "path": bag.name,
                    "files": {
                        f"{bag.name}/{f.name}": hashlib.sha256(f.read_bytes()).hexdigest()
                        for f in sorted(bag.iterdir())
                    },
                    "archive": name,
                    "problems": known,
                }
    out = {
        "dataset": RECORD,
        "license": "CC-BY-4.0",
        "archives": archives,
        "recordings": list(recordings.values()),
    }
    Path(__file__).with_name("coresense.json").write_text(json.dumps(out, indent=1) + "\n")
    print(len(recordings), "bags,", sum(len(r["problems"]) for r in recordings.values()), "problems")


if __name__ == "__main__":
    main(Path(sys.argv[1]))
