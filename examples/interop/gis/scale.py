"""Measure the real snapshot export, separately from fixture generation."""

import argparse
import json
from pathlib import Path
import resource
import sys
from tempfile import TemporaryDirectory
import time

import psutil
import relate
from spatially_relate.exchange import export_snapshot


def measure(work, count):
    db = str(work / "points")
    conn = relate.connect(db)
    for start in range(0, count, 1000):
        rows = [
            {"key": str(2**53 + i), "wkt": f"POINT({i % 1000 / 10000} {i // 1000 / 10000})"}
            for i in range(start, min(start + 1000, count))
        ]
        conn.execute(
            """UNWIND $rows AS row CREATE (:Station {key:row.key, srid:4326, geom:row.wkt})""",
            {"rows": rows},
        )
    conn.close()
    # A fresh interpreter reports ru_maxrss for the reader and writer only.
    import subprocess

    subprocess.run([sys.executable, __file__, "--read", db, "--rows", str(count)], check=True)


def replay(db, count):
    conn = relate.connect(db, read_only=True)
    baseline = psutil.Process().memory_info().rss
    start = time.perf_counter()
    result = export_snapshot(
        conn,
        Path(db).parent / "out",
        edition="bench-1",
        layers={"Station": {}},
        page=512,
        buffer_bytes=1048576,
    )
    elapsed = time.perf_counter() - start
    peak = resource.getrusage(resource.RUSAGE_SELF).ru_maxrss
    info = result["files"]["Station.parquet"]
    assert info["rows"] == count and info["maxArrowBytes"] <= 1048576
    print(
        json.dumps(
            dict(
                rows=count,
                seconds=round(elapsed, 3),
                baselineRss=baseline,
                peakRss=peak * (1 if sys.platform == "darwin" else 1024),
                outputBytes=info["bytes"],
                maxArrowBytes=info["maxArrowBytes"],
            )
        )
    )
    conn.close()


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--rows", type=int, default=100000)
    parser.add_argument("--read")
    args = parser.parse_args()
    if args.read:
        replay(args.read, args.rows)
    else:
        with TemporaryDirectory() as folder:
            measure(Path(folder), args.rows)
