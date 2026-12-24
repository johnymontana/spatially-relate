"""Project a published PDX store pack or load the checked-in benchmark fixture."""

import argparse
import gzip
import json
import lzma
from pathlib import Path

FIXTURE = Path(__file__).with_name("fixtures") / "pdx.json.xz"
# Column order is part of this test fixture. A node's row number is its
# local ID. Only the Stop keys are referenced by the benchmark Cypher.
NODES = {
    "Building": ("height", "numFloors", "name"),
    "Connector-Junction": (),
    "Division": ("name", "subtype"),
    "GeoImportRun": ("tool", "toolVersion", "status", "startedAtMs"),
    "Isochrone": ("areaM2", "band"),
    "Parcel": ("areaM2", "LANDUSE", "OWNERTYPE", "TOTALVAL", "YEARBUILT", "SITEADDR"),
    "Place": ("category", "basic_category", "confidence", "name"),
    "Stop": ("key", "name"),
    "StopTime": ("departsS", "arrivesS", "routeKey"),
}
EDGES = {
    "Building-IN_WALKSHED-Isochrone": (),
    "Connector-REACHABLE-Isochrone": ("cost",),
    "Division-PART_OF-Division": (),
    "Parcel-IN_WALKSHED-Isochrone": (),
    "Parcel-WITHIN-Division": (),
    "Place-IN_WALKSHED-Isochrone": (),
    "Stop-NEXT_STOP-Stop": ("routeKey",),
    "Stop-WALK-Connector": (),
    "StopTime-AT-Stop": (),
    "StopTime-RIDE-StopTime": (),
}
# Only the public sites referenced by ct08, ct09 and wa08.
SITES = {"1000 SW BROADWAY", "1120 SW 5TH AVE", "1621 SW TAYLOR ST"}


def project(source: Path):
    """Preserve input row order, numeric precision and directed endpoints."""
    def rows(part):
        with gzip.open(source / (part + ".jsonl.gz"), "rt", encoding="utf-8") as stream:
            yield from map(json.loads, stream)

    ids, data = {}, {}
    for group, columns in NODES.items():
        label = group.split("-")[0]
        index = ids[label] = {}
        projected = data[group] = []
        for ordinal, row in enumerate(rows("n-" + group)):
            if row["key"] in index:
                raise ValueError(f"Duplicate {label} key")
            index[row["key"]] = ordinal
            if label == "Parcel" and row.get("SITEADDR") not in SITES:
                row.pop("SITEADDR", None)
            if label == "Place" and row.get("category") != "pharmacy":
                row.pop("name", None)
            if label == "Building" and (row.get("height") or 0) < 80 and (row.get("numFloors") or 0) < 25:
                row.pop("name", None)
            projected.append([row.get(col) for col in columns])
    for group, columns in EDGES.items():
        src, _, dst = group.split("-")
        data[group] = [
            [ids[src][edge["a"]], ids[dst][edge["b"]], *(edge["p"].get(col) for col in columns)]
            for edge in rows("r-" + group)
        ]
    encoded = json.dumps(data, separators=(",", ":"), allow_nan=False).encode()
    FIXTURE.write_bytes(lzma.compress(encoded))
    print(f"Wrote {FIXTURE} ({FIXTURE.stat().st_size:,} bytes)")


def load(store: Path):
    """Build a new on-disk graph without touching any existing store."""
    import relate

    if store.exists():
        raise FileExistsError(f"Choose a new store path. {store} exists.")
    data = json.loads(lzma.decompress(FIXTURE.read_bytes()))
    store.parent.mkdir(parents=True, exist_ok=True)
    conn = relate.connect(str(store))

    def execute(statement, records):
        batch = 5000
        for i in range(0, len(records), batch):
            conn.execute("UNWIND $rows AS row " + statement, {"rows": records[i:i + batch]})

    try:
        for group, columns in NODES.items():
            label = group.split("-")[0]
            records = [dict(zip(columns, values, strict=True), _seq=i) for i, values in enumerate(data[group])]
            execute(f"CREATE (n:{group.replace('-', ':')}) SET n = row", records)
            conn.execute(f"CREATE INDEX {label}_seq FOR (n:{label}) ON (n._seq)")
        for group, columns in EDGES.items():
            src, kind, dst = group.split("-")
            records = [
                {"a": a, "b": b, "p": dict(zip(columns, values, strict=True))}
                for a, b, *values in data[group]
            ]
            execute(
                f"MATCH (a:{src} {{_seq: row.a}}), (b:{dst} {{_seq: row.b}}) "
                f"CREATE (a)-[r:{kind}]->(b) SET r = row.p",
                records,
            )
            count = conn.execute(f"MATCH (:{src})-[r:{kind}]->(:{dst}) RETURN count(r) AS n").fetchone()["n"]
            if count != len(records):
                raise ValueError(f"Loaded {count} of {len(records)} {group} edges")
    finally:
        conn.close()


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    action = parser.add_mutually_exclusive_group(required=True)
    action.add_argument("store", nargs="?", type=Path, help="new output database")
    action.add_argument("--project", type=Path, metavar="PACK", help="regenerate the fixture from a PDX pack")
    args = parser.parse_args()
    if args.project:
        project(args.project)
    else:
        load(args.store)
