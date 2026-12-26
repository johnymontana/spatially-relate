"""One independent process per engine, workload and trial. Use an empty output path."""
import argparse
from hashlib import sha256
import importlib.metadata
import json
import os
from pathlib import Path
import platform
import shutil
import subprocess
import sys
from tempfile import TemporaryDirectory
from time import perf_counter, sleep

import psutil

from grid import plan

HERE = Path(__file__).resolve().parent
MIB = 1024**2


def metadata():
    cpu = platform.processor()
    if Path("/proc/cpuinfo").exists():
        cpu = next((s.split(":")[-1].strip() for s in Path("/proc/cpuinfo").read_text().splitlines()
                    if s.startswith("model name")), cpu)
    return {
        "schema": 1, "revision": "cartesian-v2", "release": "npm 0.4.0",
        "os": platform.system(), "kernel": platform.release(), "arch": platform.machine(),
        "python": platform.python_version(), "cpu": cpu, "logical": psutil.cpu_count(),
        "memoryBytes": psutil.virtual_memory().total, "freeDisk": shutil.disk_usage(HERE).free,
        "cgroup": {k: Path("/sys/fs/cgroup",k).read_text().strip() for k in ("cpu.max","memory.max") if Path("/sys/fs/cgroup",k).is_file()},
        "power": os.environ.get("BENCH_POWER", "unknown"), "disk": os.environ.get("BENCH_DISK", "unknown"),
        "profile": "published WASM and DuckDB wheels", "browser": None,
        "command": ["python", "run.py", *sys.argv[1:]],
        "locks": {f: sha256((HERE/f).read_bytes()).hexdigest()
                  for f in ["package-lock.json", "requirements.txt", "graph.mjs", "grid.py", "spatial_sql.py"]},
        "pythonPackages": {p: importlib.metadata.version(p) for p in ["duckdb", "psutil"]},
    }


def monitor(command, path, limits):
    started = perf_counter()
    peak = dict(host=0, children=0, combined=0)
    reason = None
    with (path/"log").open("w") as log:
        proc = psutil.Popen(command, stdout=log, stderr=log)
        while proc.poll() is None:
            try:
                children = proc.children(recursive=True)
                own = proc.memory_info().rss
                extra = sum(c.memory_info().rss for c in children)
                peak["host"] = max(peak["host"], own)
                peak["children"] = max(peak["children"], extra)
                peak["combined"] = max(peak["combined"], own+extra)
                if peak["combined"] > limits.rss * MIB:
                    reason = "RSS limit"
                elif perf_counter() - started > limits.seconds:
                    reason = "time limit"
                if reason:
                    for c in children:
                        try:
                            c.kill()
                        except psutil.NoSuchProcess:
                            pass
                    proc.kill()
                    break
            except psutil.NoSuchProcess:
                pass
            sleep(.01)
        code = proc.wait()
    return dict(peakBytes=peak, wallMs=(perf_counter()-started)*1000, exit=code, stop=reason)


def execute(args, n, trial, emit):
    count = 2*n - 100 - n//100
    # Preflight upper bounds before allocating source arrays. A fully
    # connected undirected sample has n*(n-1)/2 edges before any export.
    for density, pairs in [("coincident", n*(n-1)//2), ("grid",count)]:
        if pairs+n + (n//100 if density=="grid" else 0) > args.edges or n > args.sites:
            emit(dict(size=n, density=density, pairs=pairs, trial=trial,
                      state="skipped", reason="output or site ceiling"))
        elif density == "coincident":
            emit(dict(size=n, density=density, pairs=pairs, trial=trial,
                      state="skipped", reason="quadratic forecast only"))
        else:
            with TemporaryDirectory() as folder:
                path = Path(folder)
                grid = plan(path, n)
                engines = [("graph", ["node", "graph.mjs"]), ("sql", [sys.executable, "spatial_sql.py"])]
                for engine, command in (engines if trial % 2 == 0 else reversed(engines)):
                    run = monitor([*command, str(path)], path, args)
                    row = dict(engine=engine, trial=trial, size=n, density=density, pairs=pairs,
                               polygonPairs=n, editedPairs=grid["checks"]["edited"]["pairs"],
                               vertices=n+50, sitesPerHectare=100, checksums=grid["inputs"],
                               inputBytes=sum((path/f).stat().st_size for f in ("sites.csv","yards.csv")), **run)
                    if run["exit"]:
                        reason = run["stop"] or "process failed"
                        print((path/"log").read_text()[-1500:], file=sys.stderr)
                        emit(dict(row, state="stopped" if run["stop"] else "failed", reason=reason))
                    else:
                        data = json.loads((path/(engine+".json")).read_text())
                        emit(dict(row, state="verified", **data))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("output", type=Path)
    parser.add_argument("--sizes", nargs="+", type=int, default=[1000,10000,25000,100000,1000000])
    parser.add_argument("--trials", type=int, default=3)
    parser.add_argument("--sites", type=int, default=25000)
    parser.add_argument("--edges", type=int, default=100000)
    parser.add_argument("--rss", type=int, default=1536)
    parser.add_argument("--seconds", type=int, default=180)
    args = parser.parse_args()
    if min(args.trials, args.rss, args.sites, args.edges, args.seconds) <= 0:
        parser.error("all resource limits and trials must be positive")
    if any(n < 100 or n > 1000000 or n % 100 for n in args.sizes):
        parser.error("sizes must be multiples of 100 through 1000000")
    failed = False
    with args.output.absolute().open("x") as output:
        def emit(row):
            nonlocal failed
            failed |= row.get("state") == "failed"
            print(json.dumps(row, separators=(",", ":")), file=output, flush=True)
            if "state" in row:
                print(row["size"], row.get("engine",row["density"]), row["trial"], row["state"], flush=True)
        emit(dict(metadata=metadata(), limits=dict(sites=args.sites, edges=args.edges, rssMiB=args.rss, seconds=args.seconds)))
        os.chdir(HERE)
        for trial in range(args.trials):
            for n in args.sizes:
                execute(args, n, trial, emit)
    if failed:
        raise SystemExit(1)


if __name__ == "__main__":
    main()
