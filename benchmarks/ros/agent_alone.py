"""What an agent without a log tool writes: short rosbags scripts, one per question.
Each function below is the code the agent would type; its output is what it reads back.
Usage: python agent_alone.py <question> <bag_dir> [<bag_dir> ...]"""
import sys
from pathlib import Path


def topics(paths):
    from rosbags.highlevel import AnyReader
    with AnyReader([Path(paths[0])]) as r:
        for c in r.connections:
            print(c.topic, c.msgtype, c.msgcount)


def imu_values(path, field):
    from rosbags.highlevel import AnyReader
    with AnyReader([Path(path)]) as r:
        conns = [c for c in r.connections if c.topic == "/imu_measurement"]
        for c, t, raw in r.messages(connections=conns):
            m = r.deserialize(raw, c.msgtype)
            yield t, field(m)


def peak_vertical_accel(paths):
    print(max(v for _, v in imu_values(paths[0], lambda m: m.linear_acceleration.z)))


def max_yaw_rate(paths):
    print(max(abs(v) for _, v in imu_values(paths[0], lambda m: m.angular_velocity.z)))


def longest_imu_gap(paths):
    ts = [t for t, _ in imu_values(paths[0], lambda m: None)]
    print(max(b - a for a, b in zip(ts, ts[1:])) / 1e6, "ms")


def run_with_peak_accel(paths):
    peaks = {Path(p).name: max(v for _, v in imu_values(p, lambda m: m.linear_acceleration.z)) for p in paths}
    for k, v in sorted(peaks.items(), key=lambda kv: -kv[1]):
        print(k, v)


def mean_yaw_rate_per_run(paths):
    for p in paths:
        vals = [abs(v) for _, v in imu_values(p, lambda m: m.angular_velocity.z)]
        print(Path(p).name, sum(vals) / len(vals))


if __name__ == "__main__":
    globals()[sys.argv[1]](sys.argv[2:])
