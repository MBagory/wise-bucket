"""Reference answers from pyulog (PX4's own Python reader), to check both tools.
Usage: python reference.py <log_dir> <out.json>"""
import json, pathlib, sys
import numpy as np
from pyulog import ULog

LEVELS = {0: "EMERGENCY", 1: "ALERT", 2: "CRITICAL", 3: "ERROR", 4: "WARNING", 5: "NOTICE", 6: "INFO", 7: "DEBUG"}

def lvl(x):
    # ULog stores the level as an ASCII digit ('0'..'7'), as pyulog's log_level_str reads it.
    return LEVELS.get(x - ord("0") if x >= ord("0") else x, str(x))

def first(ulog, name, field, fn):
    for d in ulog.data_list:
        if d.name == name and d.multi_id == 0 and field in d.data:
            return float(fn(d.data[field]))
    return None

out = {}
for p in sorted(pathlib.Path(sys.argv[1]).glob("*.ulg")):
    u = ULog(str(p))
    lv = {}
    for m in u.logged_messages:
        name = lvl(m.log_level)
        lv[name] = lv.get(name, 0) + 1
    for tag_msgs in u.logged_messages_tagged.values():
        for m in tag_msgs:
            name = lvl(m.log_level)
            lv[name] = lv.get(name, 0) + 1
    out[p.name] = {
        "min_battery_voltage": first(u, "battery_status", "voltage_v", np.min),
        "max_altitude": first(u, "vehicle_local_position", "z", lambda z: np.max(-z)),
        "max_vibration": first(u, "vehicle_imu_status", "accel_vibration_metric", np.max),
        "levels": lv,
    }
json.dump(out, open(sys.argv[2], "w"), indent=1)
print(len(out), "logs")
