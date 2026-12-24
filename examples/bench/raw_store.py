#!/usr/bin/env python3
"""Derive the "raw features" view of a store: what the importers wrote, and
nothing geo-enrich or geo-route added.

    python examples/bench/raw_store.py                       # pdx -> examples/bench/stores/pdx-raw
    python examples/bench/raw_store.py --out /some/where/pdx-raw

The source store is never modified: `relate clone` copies it, and the copy is
edited. From the copy this removes, and prints the count of each:

- every relationship of a type geo-enrich writes (`WITHIN`, `TOUCHES`, `NEAR`,
  ... and the build's own `--type`, `IN_WALKSHED`),
- every relationship of a type geo-route writes (`REACHABLE`, `ISOCHRONE_OF`,
  `NEAREST_NODE`, ...),
- every node geo-route or geo-enrich creates (`Isochrone`, `RoutePath`,
  `H3Cell`),
- the `GeoImportRun` records of those two packages (they describe results
  that are no longer there).

What stays is everything an importer wrote, including structure an importer
derived itself: `SEGMENT` arcs, division and station `PART_OF`, the timetable
(`AT`, `RIDE`, `WAIT`, `NEXT_STOP`), `TRANSFER` (some by proximity) and the
stop-to-junction `WALK` that `gtfs-to-graph --walk-to` snaps. The measures on
nodes (`loc`, `bbox`, `areaM2`, `lengthM`) stay too. So the raw view is "the
store before the first geo-enrich or geo-route run", not "geometry only".
"""

from __future__ import annotations

import argparse
import os
from pathlib import Path
import shutil
import subprocess
import sys

import questions as qs


def _counts(conn) -> tuple[dict, dict]:
    labels = {
        r["label"]: r["n"]
        for r in conn.execute("MATCH (n) UNWIND labels(n) AS label RETURN label, count(*) AS n").fetchall()
    }
    rels = {r["t"]: r["n"] for r in conn.execute("MATCH ()-[r]->() RETURN type(r) AS t, count(*) AS n").fetchall()}
    return labels, rels


def derive(source: str, out: str) -> dict:
    """Clone `source` to `out` (which must not exist) and strip the
    enrichment from the clone. Returns what was removed and what is left:
    `{"removed": {"relationships": {...}, "nodes": {...}, "runs": n},
    "kept": {"relationships": {...}, "nodes": {...}}}`."""
    import relate

    relate_bin = shutil.which("relate")
    if relate_bin is None:
        raise RuntimeError("the relate binary is not on PATH")
    if os.path.exists(out):
        raise FileExistsError(f"{out} exists; remove it first (a raw view is always derived fresh)")
    os.makedirs(os.path.dirname(os.path.abspath(out)), exist_ok=True)
    done = subprocess.run([relate_bin, "clone", source, out], capture_output=True, text=True)
    if done.returncode != 0:
        raise RuntimeError(done.stderr.strip() or done.stdout.strip())

    conn = relate.connect(out)
    try:
        labels_before, rels_before = _counts(conn)
        # The type and the label travel as parameters, matched with
        # type() and labels(): a scan, which is fine for a one-off on a
        # clone, and nothing is spliced into a statement.
        for rel_type in qs.ENRICH_RELATIONSHIPS + qs.ROUTE_RELATIONSHIPS:
            if rel_type in rels_before:
                conn.execute("MATCH ()-[r]->() WHERE type(r) = $type DELETE r", {"type": rel_type})
        for label in qs.DERIVED_LABELS:
            if label in labels_before:
                conn.execute("MATCH (n) WHERE $label IN labels(n) DETACH DELETE n", {"label": label})
        runs = conn.execute(
            "MATCH (r:GeoImportRun) WHERE r.tool IN $tools RETURN count(r) AS n", {"tools": list(qs.DERIVED_TOOLS)}
        ).fetchall()[0]["n"]
        conn.execute("MATCH (r:GeoImportRun) WHERE r.tool IN $tools DETACH DELETE r", {"tools": list(qs.DERIVED_TOOLS)})
        labels_after, rels_after = _counts(conn)
    finally:
        conn.close()

    # A clone inherits the enriched ontology. The raw view has its own
    # profile without the routing and enrichment outputs removed above.
    installer = Path(__file__).resolve().parents[1] / "tools/install_ontology.mjs"
    subprocess.run(["node", str(installer), out, "pdx-raw"], check=True)

    def removed(before: dict, after: dict) -> dict:
        return {k: before[k] - after.get(k, 0) for k in sorted(before) if before[k] != after.get(k, 0)}

    nodes_removed = removed(labels_before, labels_after)
    nodes_removed.pop("GeoImportRun", None)
    return {
        "source": source,
        "out": out,
        "removed": {"relationships": removed(rels_before, rels_after), "nodes": nodes_removed, "runs": runs},
        "kept": {"relationships": dict(sorted(rels_after.items())), "nodes": dict(sorted(labels_after.items()))},
    }


def describe(result: dict) -> str:
    lines = [f"raw view of {result['source']} at {result['out']}", "removed:"]
    for name, n in result["removed"]["relationships"].items():
        lines.append(f"  {n:>7} :{name} relationships")
    for name, n in result["removed"]["nodes"].items():
        lines.append(f"  {n:>7} :{name} nodes")
    lines.append(f"  {result['removed']['runs']:>7} :GeoImportRun records of {' and '.join(qs.DERIVED_TOOLS)}")
    lines.append("kept:")
    lines.append("  nodes          " + ", ".join(f"{k} {v}" for k, v in result["kept"]["nodes"].items()))
    lines.append("  relationships  " + ", ".join(f"{k} {v}" for k, v in result["kept"]["relationships"].items()))
    return "\n".join(lines)


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    parser.add_argument("--store", default=qs.STORE, help="the enriched store to start from (default: examples/data/pdx)")
    parser.add_argument("--out", default=qs.RAW_STORE, help="where to put the raw view (must not exist)")
    args = parser.parse_args(argv)
    print(describe(derive(args.store, args.out)))
    return 0


if __name__ == "__main__":
    sys.exit(main())
