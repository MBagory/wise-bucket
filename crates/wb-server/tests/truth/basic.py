# /// script
# requires-python = ">=3.10"
# dependencies = ["pymavlink"]
# ///
"""Writes basic.json: simulated ArduCopter flights of BASiC and the sensor failure in each.

The truth is in the logs: the authors cause each failure by changing a parameter of
ArduPilot's simulator (`SIM_GPS_DISABLE`…), and pymavlink, ArduPilot's own reader, gives
the time of the change.

    uv run crates/wb-server/tests/truth/basic.py <the archive "DataFlash Binary Logs.rar"> <empty folder>
"""

import hashlib
import json
import re
import subprocess
import sys
from collections import defaultdict
from concurrent.futures import ProcessPoolExecutor
from pathlib import Path

from pymavlink import mavutil

RECORD = "https://zenodo.org/records/8195068"
URL = "https://zenodo.org/api/records/8195068/files/DataFlash%20Binary%20Logs.rar/content"
FOLDER = "DataFlash Binary Logs"
# Flights per kind of failure, the earliest ones.
PER_KIND = 4
FAILURES = {
    "RC": "SIM_RC_FAIL",
    "GPS": "SIM_GPS_DISABLE",
    "Accelerometer": "SIM_ACCEL1_FAIL",
    "Gyro": "SIM_ACCEL1_FAIL",
    "Compass": "SIM_MAG1_FAIL",
    "Barometer": "SIM_BARO_DISABLE",
}


def kind(file):
    return re.search(r"\((\w+) ?(?:Failure)?\)", file.name)[1]


def sha256(file):
    with file.open("rb") as f:
        return hashlib.file_digest(f, "sha256").hexdigest()


def recording(file):
    log = mavutil.mavlink_connection(str(file))
    values, changes, errors = {}, [], {}
    while m := log.recv_match(type=["PARM", "ERR"]):
        t = m.TimeUS / 1e6
        if m.get_type() == "ERR":
            errors.setdefault(f"Subsys {m.Subsys} ECode {m.ECode}", t)
        else:
            if values.get(m.Name, m.Value) != m.Value and m.Name.startswith("SIM_"):
                changes.append((t, m.Name, m.Value))
            values[m.Name] = m.Value
    problems = []
    if kind(file) == "No":
        assert not changes, file
    else:
        name = FAILURES[kind(file)]
        start = next(t for t, n, v in changes if n == name and v)
        assert start == changes[0][0], (file, changes[:3])
        end = next((t for t, n, v in changes if n == name and not v and t > start), start + 60)
        # First logged in the first seconds of the failure (FIRST_S in truth.rs).
        messages = [m for m, t in errors.items() if start - 1 <= t <= min(end, start + 10) + 1]
        p = {"what": f"{kind(file)} failure", "source": name, "start": round(start, 2), "end": round(end, 2)}
        problems = [p | ({"messages": messages} if messages else {})]
    return {
        "path": file.name,
        "files": {file.name: sha256(file)},
        "archive": "logs",
        "problems": problems,
    }


def main(archive, folder):
    subprocess.run(["bsdtar", "-C", folder, "--include", "*.bin", "-xf", archive], check=True)
    kinds = defaultdict(list)
    for file in sorted((folder / FOLDER).glob("*.bin")):
        kinds[kind(file)].append(file)
    files = sorted(f for k in kinds.values() for f in k[:PER_KIND])
    with ProcessPoolExecutor(4) as pool:
        recordings = list(pool.map(recording, files))
    out = {
        "dataset": RECORD,
        "license": "CC-BY-4.0",
        "archives": {"logs": {"url": URL, "sha256": sha256(archive), "folder": FOLDER}},
        "recordings": recordings,
    }
    Path(__file__).with_name("basic.json").write_text(json.dumps(out, indent=1) + "\n")
    print(len(recordings), "flights,", sum(len(r["problems"]) for r in recordings), "problems")


if __name__ == "__main__":
    main(Path(sys.argv[1]), Path(sys.argv[2]))
