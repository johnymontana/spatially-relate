"""Summarize the offline training controls. Never infer physical support."""

import argparse
from collections import defaultdict
from hashlib import sha256
import json
import math
from pathlib import Path
from statistics import median


def p95(values):
    return sorted(values)[math.ceil(0.95 * len(values)) - 1]


def summarize(path):
    groups = defaultdict(list)
    samples = [json.loads(line) for line in path.read_text().splitlines() if line.strip()]
    if len(samples) != 80 or {row["round"] for row in samples} != set(range(1, 81)):
        raise ValueError("need exactly 80 distinct launches")
    for row in samples:
        n = row["round"]
        file = "warehouse1.json" if n % 2 else "region1.json"
        tier = "full" if n % 4 in (1, 2) else "visits"
        if (row["file"], row["tier"]) != (file, tier):
            raise ValueError("unexpected workload order")
        if (
            any(len(row[k]) != 10 for k in ["selections", "reroutes"])
            or not 0 < row["retained"] <= 131072
        ):
            raise ValueError("missing observations or oversized cache")
        if any(
            not math.isfinite(v) or v <= 0 for v in [row["rssKiB"], row["ms"], row["reopenMs"]]
        ) or any(not math.isfinite(v) or v < 0 for v in row["selections"] + row["reroutes"]):
            raise ValueError("invalid metric")
        groups[(file, tier)].append(row)

    print("Samples SHA-256", sha256(path.read_bytes()).hexdigest())
    print(
        "File,mode,runs,cold median ms,cold max ms,reopen median ms,p95 pick ms,p95 reroute ms,max reroute ms,median peak MiB,max peak MiB,input B,cache B,timing"
    )
    for key, rows in sorted(groups.items()):
        if len({r["sha256"] for r in rows}) != 1:
            raise ValueError("mixed revisions")
        cold = [r["ms"] for r in rows]
        rss = [r["rssKiB"] / 1024 for r in rows]
        pick = [v for r in rows for v in r["selections"]]
        route = [v for r in rows for v in r["reroutes"]]
        passed = max(cold) <= 5000 and p95(pick) <= 200 and max(route) <= 1000
        print(
            *key,
            len(rows),
            median(cold),
            max(cold),
            median(r["reopenMs"] for r in rows),
            p95(pick),
            p95(route),
            max(route),
            round(median(rss), 1),
            round(max(rss), 1),
            rows[0]["input"],
            max(r["retained"] for r in rows),
            "pass" if passed else "fail",
            sep=",",
        )


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("path", type=Path)
    summarize(parser.parse_args().path)
