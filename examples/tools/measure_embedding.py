"""Measure a prepared four-place graph on a host that CAN launch commands.

Run from the repo root after preparing the quick start. No cache eviction.
The extension probe includes column construction. Only the three traversal
paths return identical results. All times are elapsed milliseconds.
"""

import argparse
import json
import platform
import statistics
import subprocess
import time
from importlib.metadata import version

import relate
from read_prepared import NEIGHBOURS, neighbours, read


def measure(call, repetitions):
    def once():
        start = time.perf_counter_ns()
        result = call()
        return (time.perf_counter_ns() - start) / 1e6, result

    first, reference = once()
    times = []
    for _ in range(repetitions):
        elapsed, result = once()
        if reference != result:
            raise ValueError("results changed between runs")
        times.append(elapsed)
    return {"firstMs": round(first, 4), "medianMs": round(statistics.median(times), 4),
            "maxMs": round(max(times), 4)}, reference


def report(path, repetitions):
    origin = "Pioneer Square"

    def cli():
        # The literal is fixed, never supplied by a user.
        output = subprocess.check_output(["relate", "query", "-d", path, "--mode", "jsonl",
                                          "--read-only", NEIGHBOURS.replace("$key", "'Pioneer Square'")])
        return [json.loads(row)["id"] for row in output.splitlines()]

    def extension():
        value = json.loads(subprocess.check_output([
            "relate", "run", "geo-analyze", "--operation", "feature-page", "-d", path, "--json",
            "--request", '{"label":"Place","properties":["name"],"limit":4}',
        ]))
        if value["status"] != "complete" or value["recorded"]:
            raise ValueError("expected a complete read-only page")
        return value["details"]["result"]["keys"]

    process, a = measure(cli, repetitions)
    native, keys = measure(extension, repetitions)
    reopen, b = measure(lambda: read(path, origin)["nearby"], repetitions)
    db = relate.connect(path, read_only=True)
    try:
        reused, c = measure(lambda: neighbours(db, origin), repetitions)
    finally:
        db.close()
    if not a == b == c == ["Pioneer Courthouse"] or len(keys) != 4:
        raise ValueError("prepare the four-place quick start in an empty store first")
    return {"platform": platform.machine(), "os": platform.system(), "python": platform.python_version(),
            "relateDb": version("relate-db"), "repetitions": repetitions, "ids": a, "pageKeys": keys,
            "queryProcess": process, "extensionPage": native, "reopen": reopen, "reused": reused}


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("store")
    parser.add_argument("--repetitions", type=int, default=30)
    options = parser.parse_args()
    if options.repetitions < 1:
        parser.error("provide at least one repetition")
    print(json.dumps(report(options.store, options.repetitions), indent=2))
