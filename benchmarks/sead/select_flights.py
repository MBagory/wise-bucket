"""Pick the fixed UAV-SEAD subset used by this benchmark and write manifest.json.

UAV-SEAD (Kabaoglu & Sariel, CC BY 4.0): 1,396 real PX4 flights, each labelled
Normal or with an anomaly class by human experts.
https://huggingface.co/datasets/aykutkabaoglu/uav-flight-anomaly-dataset

Every scorable flight is kept: "Uncategorized" flights are left out (their label
says something is off but not what, so they can't be scored), and so are the few
empty files. The order is fixed with a seed: the first 200 are 100 Normal + 100
anomalous, interleaved, so the 10 and 100 prefixes are each half normal;
the rest follow in shuffled order, making the "all" size.

Usage: python select_flights.py <mapping.json> <tree.json>   (both from the HF repo API)
"""
import json, random, sys

SEED, N_NORMAL, N_ANOM = 20261216, 100, 100

def main(mapping_path, tree_path):
    mapping = json.load(open(mapping_path))
    sizes = {x["path"][len("ulg_files/"):-4]: x["size"] for x in json.load(open(tree_path))
             if x["type"] == "file" and x["path"].endswith(".ulg")}
    flights = {}
    for key, v in mapping.items():
        classes = sorted({a["class"] for a in v["annotations"]})
        # Skip flights whose file is missing or empty in the repository (a few are 0 bytes).
        if sizes.get(key, 0) < 1000 or "Uncategorized" in classes:
            continue
        flights[key] = {"classes": classes, "normal": classes == ["Normal"], "bytes": sizes[key],
                        "ranges": [r for a in v["annotations"] for r in a["ranges"]]}
    rnd = random.Random(SEED)
    normal = sorted(k for k, f in flights.items() if f["normal"])
    anom = sorted(k for k, f in flights.items() if not f["normal"])
    pick = rnd.sample(normal, N_NORMAL) + rnd.sample(anom, N_ANOM)
    # Interleave so every prefix is about half normal.
    n, a = pick[:N_NORMAL], pick[N_NORMAL:]
    rnd.shuffle(n); rnd.shuffle(a)
    order = [x for pair in zip(n, a) for x in pair]
    rest = sorted(set(flights) - set(order))
    rnd.shuffle(rest)
    order += rest
    out = [{"id": k, "file": f"ulg_files/{k}.ulg", **flights[k]} for k in order]
    json.dump({"dataset": "aykutkabaoglu/uav-flight-anomaly-dataset", "seed": SEED, "flights": out},
              open("manifest.json", "w"), indent=1)
    from collections import Counter
    print(len(out), "flights,", round(sum(f["bytes"] for f in out) / 1e9, 2), "GB")
    print(Counter(c for f in out for c in f["classes"]))

if __name__ == "__main__":
    main(*sys.argv[1:3])
