# /// script
# requires-python = ">=3.10"
# dependencies = ["pyulog", "numpy"]
# ///
"""Writes uav-sead.json: flights of UAV-SEAD and the problems known in them.

The truth never comes from Wise Bucket: it is the dataset's expert labels, or what
pyulog (PX4's own reader) finds in the raw log.

    uv run crates/wb-server/tests/truth/uav_sead.py <cache folder>
"""

import hashlib
import json
import sys
import urllib.request
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

import numpy as np
from pyulog import ULog

REPO = "aykutkabaoglu/uav-flight-anomaly-dataset"
BASE = f"https://huggingface.co/datasets/{REPO}/resolve/774a336a1d1d06b248927a35c2ea1f6869e9e1a4/"

# The attitude estimate stops for seconds while the sensors go on.
FREEZES = [
    "2018-10-04/07_14_51",
    "2019-01-18/08_16_34",
]
# Crashes and hard landings, checked by hand in the raw log.
IMPACTS = [
    "2018-10-04/07_29_45",
    "2023-08/2023-05-24/02_03_16",
    "2019-01-21/07_57_00",
    "2018-10-27/15_51_46",
    "2019-01-30/18_34_02",
]
# `vehicle_status.failsafe` becomes true: 8 flights drawn from the 38 that have one.
FAILSAFES = [
    "log_13_2021-10-3-16-05-24",
    "2019-01-29/17_18_55",
    "2018-09-06/14_16_08",
    "2019-01-28/16_26_32",
    "2019-02-08/08_00_53",
    "2018-08-31-09.01/part2/2018-09-01/19_43_56",
    "2023-08/2022-09-08/01_07_35",
    "2018-09-05/14_21_31",
]
# A position input stops for good while the motors are armed: all the flights under 5.5 MB
# (625 of 1,396) where it happens, without a copy of the last one under another name.
STOPS = [
    "2018-05-24/19_55_16",
    "2018-06-02/15_27_56",
    "2018-07-09/18_56_32",
    "2018-09-05/14_21_31",
    "2018-09-07/13_10_36",
    "2019-01-08/09_05_30",
    "2019-01-28/16_06_14",
    "2019-01-31/16_55_09",
    "2019-02-08/08_49_45",
    "2019-02-12/08_26_49",
    "2019-02-14/08_09_04",
    "2019-03-04/08_02_19",
    "2023-08/2022-06-15/08_23_52",
]
POSITION_INPUTS = {
    "vehicle_vision_position": "vision position",
    "vehicle_visual_odometry": "visual odometry",
    "vehicle_mocap_odometry": "motion capture",
    "vehicle_gps_position": "GPS",
}
# Drawn at random from the anomalous flights: 3 per class, one per day of flights, under 5.5 MB.
LABELLED = [
    "2018-09-06/13_26_57",
    "2018-09-07/12_39_45",
    "2019-01-01/15_39_02",
    "2019-03-04/08_38_53",
    "2018-09-11/07_31_37",
    "2019-05-21/07_40_35",
    "2019-01-07/08_40_52",
    "2019-01-03/07_45_20",
    "2019-01-15/07_28_00",
    "2018-10-04/07_22_10",
    "2019-01-25/16_41_38",
    "2019-01-15/08_46_05",
]
# Drawn the same way from the flights labelled Normal, without failsafe, crash or input that stops.
ORDINARY = [
    "2018-07-__/sess013/log001",
    "2019-02-13/07_41_19",
    "2023-08/2022-09-09/03_47_04",
    "2019-03-20/07_32_29",
    "2019-02-27/08_11_21",
    "2018-09-03/2018-09-03/13_46_06",
    "2019-02-12/08_36_32",
    "2019-05-21/07_23_26",
    "2018-12-20/07_28_32",
    "2023-08/2022-09-06/14_21_59",
    "2019-01-18/08_37_09",
    "2019-04-12/10_12_17",
    "2018-09-07/14_43_50",
]


def fetch(path, cache):
    dest = cache / path
    if not dest.is_file():
        dest.parent.mkdir(parents=True, exist_ok=True)
        with urllib.request.urlopen(BASE + path, timeout=120) as r:
            dest.write_bytes(r.read())
    return dest


def problem(log, what, source, start, end, stream=None):
    p = {"what": what, "source": source, "start": round(float(start), 2), "end": round(float(end), 2)}
    if stream:
        p["stream"] = stream
    if messages := first_messages(log, start, end):
        p["messages"] = messages
    return p


def first_messages(log, start, end):
    """Warnings and errors first logged in the first seconds of a problem (FIRST_S in truth.rs)."""
    first = {}
    for m in log.logged_messages:
        if m.log_level_str() in ("EMERGENCY", "ALERT", "CRITICAL", "ERROR", "WARNING"):
            first.setdefault(m.message.strip(), m.timestamp / 1e6)
    return [m for m, t in first.items() if start - 1 <= t <= min(end, start + 10) + 1]


def stops(data):
    """(input, its last time, the end of the log): at least 1 Hz until then, and 5 s missing."""
    end = max(data[n]["timestamp"][-1] for n in ("sensor_combined", "vehicle_attitude") if n in data) / 1e6
    for name in POSITION_INPUTS:
        t = data[name]["timestamp"] / 1e6 if name in data else []
        if len(t) < 30 or np.median(np.diff(t)) > 1 or t[-1] - t[0] < 10 or end - t[-1] < 5:
            continue
        # ARMING_STATE_ARMED is 2.
        status = data["vehicle_status"]
        i = np.searchsorted(status["timestamp"] / 1e6, t[-1], side="right") - 1
        if status["arming_state"][max(i, 0)] == 2:
            yield name, t[-1], end


def problems(flight, log, labels):
    data = {d.name: d.data for d in log.data_list if d.multi_id == 0}
    out = []
    if flight in FREEZES:
        t = data["vehicle_attitude"]["timestamp"] / 1e6
        i = int(np.diff(t).argmax())
        sensors = np.diff(data["sensor_combined"]["timestamp"] / 1e6).max()
        assert t[i + 1] - t[i] > 5 and sensors < 1, flight
        out.append(problem(log, "attitude estimate stops", "pyulog", t[i], t[i + 1], "vehicle_attitude"))
    if flight in IMPACTS:
        s = data["sensor_combined"]
        g = np.sqrt(sum(s[f"accelerometer_m_s2[{k}]"] ** 2 for k in range(3)))
        i = int(g.argmax())
        t = s["timestamp"][i] / 1e6
        assert g[i] > 150, flight
        out.append(problem(log, "impact", "pyulog", t, t))
    if flight in FAILSAFES:
        s = data["vehicle_status"]
        t = s["timestamp"][np.flatnonzero(s["failsafe"])[0]] / 1e6
        out.append(problem(log, "failsafe", "pyulog", t, t))
    stopped = list(stops(data))
    assert bool(stopped) >= (flight in STOPS), flight
    for name, last, end in stopped:
        p = problem(log, f"{POSITION_INPUTS[name]} stops", "pyulog", last, end, name)
        if name == "vehicle_vision_position":
            # The other half of the same input.
            p["also"] = ["vehicle_vision_attitude"]
        out.append(p)
    # Label ranges are in microseconds since boot, as the log's own times.
    for name, ranges in labels:
        for start, end in ranges:
            out.append(problem(log, name, "expert label", start / 1e6, end / 1e6))
    return out


def main(cache):
    mapping = json.loads(fetch("mapping.json", cache).read_text())
    flights = sorted({*FREEZES, *IMPACTS, *FAILSAFES, *STOPS, *LABELLED, *ORDINARY})
    with ThreadPoolExecutor(8) as pool:
        files = list(pool.map(lambda f: fetch(f"ulg_files/{f}.ulg", cache), flights))
    recordings = []
    for flight, file in zip(flights, files):
        labels = [r for a in mapping[flight]["annotations"] for r in a["ranges"]]
        known = problems(flight, ULog(str(file)), labels)
        assert bool(known) != (flight in ORDINARY), flight
        recordings.append(
            {
                "path": f"{flight}.ulg",
                "files": {f"{flight}.ulg": hashlib.sha256(file.read_bytes()).hexdigest()},
                "problems": known,
            }
        )
    out = {
        "dataset": f"https://huggingface.co/datasets/{REPO}",
        "license": "CC-BY-4.0",
        "base": BASE + "ulg_files/",
        "recordings": recordings,
    }
    Path(__file__).with_name("uav-sead.json").write_text(json.dumps(out, indent=1) + "\n")
    print(len(recordings), "flights,", sum(len(r["problems"]) for r in recordings), "problems")


if __name__ == "__main__":
    main(Path(sys.argv[1]))
