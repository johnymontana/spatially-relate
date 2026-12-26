"""Compare two local GeoJSON or WKT CSV layers in a disposable CLI store."""
import argparse
import json
from pathlib import Path
import subprocess
import sys
import tempfile

MAX_BYTES = 2 * 1024 * 1024
MAX_ROWS = 256
PREDICATES = ("intersects", "within", "contains", "touches", "covers", "coveredBy", "equals", "crosses", "overlaps")


def preview(left, right, *, predicate="intersects", sample=MAX_ROWS, frame=None, key="name",
            wkt="shape", from_where=None, to_where=None, cancelled=lambda: False):
    if predicate not in PREDICATES or type(sample) is not int or not 1 <= sample <= MAX_ROWS:
        raise ValueError("Choose a topology predicate and a sample of 1–256 per file")

    def checkpoint():
        if cancelled():
            raise InterruptedError("Preview cancelled")

    with tempfile.TemporaryDirectory() as directory:
        def run(command, *args):
            checkpoint()
            proc = subprocess.run(["relate", "run", command, *args, "--json", "-d", Path(directory) / "graph"],
                                  text=True, capture_output=True)
            if proc.returncode:
                raise RuntimeError(proc.stderr or proc.stdout)
            report = json.loads(proc.stdout)
            if report["status"] not in ("complete", "window", "dry-run") or report["skipped"]:
                raise RuntimeError(report["message"])
            checkpoint()
            return report

        layers = []
        for label, source in (("LeftLayer", Path(left)), ("RightLayer", Path(right))):
            checkpoint()
            suffix = source.suffix.lower()
            if not source.is_file() or suffix not in (".geojson", ".csv"):
                raise ValueError("Select local GeoJSON or CSV files")
            # Stage the capped bytes under a neutral name. No URL, glob,
            # directory recursion or reopened source can bypass the check.
            with source.open("rb") as stream:
                data = stream.read(MAX_BYTES + 1)
            if len(data) > MAX_BYTES:
                raise ValueError("File exceeds 2 MiB budget")
            staged = Path(directory) / (label + suffix)
            staged.write_bytes(data)
            args = ["--wkt-column", wkt] if suffix == ".csv" else []
            if frame:
                args += ["--frame", frame]
            report = run("geo-import", staged, "--key", key, "--label", label, "--strict",
                         "--limit", str(sample), *args)
            layers.append(dict(bytes=len(data), rows=report["rowsSent"], atLimit=report["status"] == "window"))
        filters = []
        if from_where:
            filters += ["--from-where", from_where]
        if to_where:
            filters += ["--to-where", to_where]
        report = run("geo-enrich", "--from", "LeftLayer", "--to", "RightLayer", "--predicate",
                     predicate, "--tolerance-m", "0", "--dry-run", *filters)
        details = report["details"]
        search = details["search"]
        total = details["fromNodes"] * search["toNodes"]
        count = details["pairs"]
        density = count / total if total else 0
        return dict(layers=layers, limit=sample, predicate=predicate, **search,
                    fromNodes=details["fromNodes"], possible=total, pairs=count,
                    samplePairs=details["samplePairs"], density=density, dense=density >= 0.25,
                    scope="loaded keys only" if any(row["atLimit"] for row in layers) else "all loaded keys")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("left")
    parser.add_argument("right")
    parser.add_argument("--predicate", choices=PREDICATES, default="intersects")
    parser.add_argument("--sample", type=int, default=MAX_ROWS)
    parser.add_argument("--frame")
    parser.add_argument("--key", default="name")
    parser.add_argument("--wkt", default="shape")
    parser.add_argument("--from-where")
    parser.add_argument("--to-where")
    try:
        output = preview(**vars(parser.parse_args()))
    except (RuntimeError, OSError, ValueError) as error:
        parser.error(str(error))
    print(json.dumps(output, indent=2))
    if output["dense"]:
        print("Dense result (at least 25%) — filter or reduce the sample before writing.", file=sys.stderr)
