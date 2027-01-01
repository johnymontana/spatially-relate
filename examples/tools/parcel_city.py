#!/usr/bin/env python3
"""Rehearse the city tour locally using only the generated public parcel fixtures."""

import argparse
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile

from dump_pack import dump

ROOT = Path(__file__).resolve().parents[2]
QUERIES = ROOT / "crates/relate-geo-child/src/statements/parcels/city.json"
CITY = "parcel-city"


def build(binaries: Path, scratch: Path):
    store = scratch / CITY
    env = dict(
        os.environ,
        XDG_CONFIG_HOME=str(scratch / "config"),
        RELATE_AGENT_MODE="0",
        RELATE_MAX_ROWS="0",
    )

    def relate(*args):
        return subprocess.run(
            ["relate", *args],
            cwd=ROOT,
            env=env,
            check=True,
            text=True,
            stdin=subprocess.DEVNULL,
            stdout=subprocess.PIPE,
        ).stdout

    def run(name, *args):
        out = relate("run", name, *args, "--json", "-d", store)
        summary = json.loads(out.strip().splitlines()[-1])
        if summary["status"] != "complete":
            raise RuntimeError(f"{name} did not finish")
        return summary

    relate("telemetry", "off")
    for name in ("parcel-to-graph", "geo-enrich"):
        package = scratch / name
        package.mkdir()
        shutil.copy2(binaries / name, package)
        shutil.copy2(ROOT / "extensions" / name / "package/extension.json", package)
        relate("extension", "install", name, "--from", package)

    city = run(
        "parcel-to-graph", "fixtures/parcels/normalised", "--area", "us/place/9900100"
    )
    if city["nodesCreated"] != 34:
        raise RuntimeError("expected 34 synthetic parcels in the fixture city")
    lead = json.loads(QUERIES.read_text())["lead"]
    links = run(
        "geo-enrich",
        "--from",
        "Parcel",
        "--to",
        "Parcel",
        "--from-where",
        lead,
        "--to-where",
        lead,
        "--predicate",
        "touches",
        "--props",
        "sharedBoundaryM",
    )
    if not links["relationshipsCreated"]:
        raise RuntimeError("expected neighbours in the fixture city")

    out = ROOT / "web/public/stores" / CITY
    manifest = dump(
        str(store),
        str(out),
        curated=True,
        rewrite_paths=[(str(ROOT) + "/", ""), (str(scratch) + "/", "")],
    )
    print(
        f"{out}: {manifest['nodes']} nodes, {manifest['relationships']} relationships"
    )


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binaries", type=Path, default=ROOT / "target/debug")
    args = parser.parse_args()
    with tempfile.TemporaryDirectory() as directory:
        build(args.binaries, Path(directory))
