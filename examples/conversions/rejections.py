"""Stream only structured rejection entries for a fixed local input to stdout."""
import argparse
import json
from pathlib import Path
import subprocess
import sys


def stream(path, flags, limit):
    """Re-read a local file for each page. Never emit source names or stderr."""
    if not path.is_file():
        raise ValueError("Select a local file")
    stamp = path.stat()
    cursor, previous, total = 0, 0, None
    while True:
        result = subprocess.run(["relate", "run", "geo-inspect", str(path.resolve()),
                                 "--full", "--validate", "--json", "--report-limit", str(limit),
                                 "--report-offset", str(cursor), *flags],
                                capture_output=True, text=True)
        if result.returncode:
            raise ValueError("Inspection failed. Verify the file, layer, CRS and installed extensions locally.")
        now = path.stat()
        if (stamp.st_size, stamp.st_mtime_ns) != (now.st_size, now.st_mtime_ns):
            raise ValueError("Input changed during inspection. Discard the partial report.")
        page = json.loads(result.stdout)["details"]["rejections"]
        if not page["complete"] or total is not None and page["total"] != total:
            raise ValueError("Incomplete or changed scan. Discard the partial report.")
        total = page["total"]
        for entry in page["entries"]:
            if entry["row"] <= previous:
                raise ValueError("Out-of-order page. Discard the partial report.")
            previous = entry["row"]
            yield entry
        if page["nextOffset"] is None:
            break
        if page["nextOffset"] <= cursor:
            raise ValueError("Non-advancing page. Discard the partial report.")
        cursor = page["nextOffset"]


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("source", type=Path)
    parser.add_argument("--page-size", type=int, default=100)
    for flag in ("key", "wkt-column", "lon-column", "lat-column", "frame", "srid", "layer", "bbox"):
        parser.add_argument("--" + flag)
    args = vars(parser.parse_args())
    source, limit = args.pop("source"), args.pop("page_size")
    flags = [arg for k,v in args.items() if v for arg in ("--" + k.replace("_","-"), v)]
    try:
        for record in stream(source, flags, limit):
            print(json.dumps(record, ensure_ascii=False))
    except (OSError, KeyError, ValueError, TypeError):
        sys.exit("Unable to verify the report. Discard partial output and check the local source and flags.")
