"""Build and independently check small adjacent regions in DuckDB Spatial."""

import argparse
import csv
from hashlib import sha256
import heapq
import json
from pathlib import Path
import subprocess
from time import perf_counter

import duckdb

HERE = Path(__file__).parent
REGIONS = {"west": (500000, 500100), "east": (500100, 500200)}


def route(edges):
    pending = [(0, "a")]
    seen = set()
    while pending:
        cost, node = heapq.heappop(pending)
        if node in seen:
            continue
        if node == "d":
            return cost
        seen.add(node)
        for row in edges:
            if row["src"] == node:
                heapq.heappush(pending, (cost + int(row["lengthM"]), row["dst"]))
    return None


def merge(target, key, value):
    if target.setdefault(key, value) != value:
        raise ValueError(f"Conflicting copy of {key}")


def build(root, margin):
    start = perf_counter()
    root.mkdir()
    inputs = {
        name: sha256((HERE / name).read_bytes()).hexdigest()
        for name in ["features.csv", "links.csv"]
    }
    db = duckdb.connect(
        config={"threads": 1, "memory_limit": "256MB", "autoinstall_known_extensions": False}
    )
    db.execute("LOAD spatial")
    # Only the projected source columns cross the boundary into staging.
    db.execute(
        """CREATE TEMP TABLE f AS SELECT layer,id,'survey/'||layer||'/'||id AS k,
      x::DOUBLE AS x, y::DOUBLE AS y, revision, ST_Point(x::DOUBLE,y::DOUBLE) AS geom
      FROM read_csv(?,all_varchar=true)""",
        [str(HERE / "features.csv")],
    )
    if db.execute("SELECT count(*)<>count(DISTINCT k) FROM f").fetchone()[0]:
        raise ValueError("Duplicate feature")
    with open(HERE / "links.csv", encoding="utf8") as stream:
        links = list(csv.DictReader(stream))
    query = """SELECT a.k,h.k FROM {table} a JOIN {table} h ON ST_DWithin(a.geom,h.geom,12)
       WHERE a.layer='Asset' AND h.layer='Hub' AND a.x>=? AND a.x<? AND a.y>=5000000 AND a.y<5000100
       ORDER BY a.k,h.k"""
    truth = db.execute(query.format(table="f"), [500000, 500200]).fetchall()
    regions = {}
    results = []
    features = {}
    arcs = {}
    for part, (lo, hi) in REGIONS.items():
        db.execute(
            """CREATE OR REPLACE TEMP TABLE local_rows AS SELECT * FROM f WHERE
          CASE WHEN layer='Junction' THEN ST_Intersects(geom,ST_MakeEnvelope(?,?,?,?))
          ELSE ST_Intersects(geom,ST_MakeEnvelope(?,?,?,?)) END""",
            [
                lo - margin,
                5000000 - margin,
                hi + margin,
                5000100 + margin,
                lo - 12,
                4999988,
                hi + 12,
                5000112,
            ],
        )
        candidates = db.execute(
            """SELECT count(*) FROM local_rows a CROSS JOIN local_rows h
          WHERE a.layer='Asset' AND h.layer='Hub' AND a.x>=? AND a.x<?""",
            [lo, hi],
        ).fetchone()[0]
        pairs = db.execute(query.format(table="local_rows"), [lo, hi]).fetchall()
        results.extend(pairs)
        ids = set()
        keys = []
        for layer, raw, k, rev, geom in db.execute("""SELECT layer,id,k,revision,
          ST_AsGeoJSON(ST_Transform(geom,'EPSG:32618','EPSG:4326',always_xy:=true))
          FROM local_rows ORDER BY k""").fetchall():
            merge(
                features,
                k,
                {
                    "type": "Feature",
                    "id": k,
                    "geometry": json.loads(geom),
                    "properties": {
                        "sourceKey": raw,
                        "revision": rev,
                        "source": "survey",
                        "layer": layer,
                    },
                },
            )
            keys.append(k)
            if layer == "Junction":
                ids.add(raw)
        local = [e for e in links if e["src"] in ids and e["dst"] in ids]
        cut = any((e["src"] in ids) != (e["dst"] in ids) for e in links)
        for link in local:
            merge(arcs, "survey/SEGMENT/" + link["id"], link)
        regions[part] = {
            "candidates": candidates,
            "ownedPairs": pairs,
            "features": keys,
            "arcs": [e["id"] for e in local],
            "cut": cut,
            "localCostM": route(local) if {"a", "d"} <= ids else None,
        }
    db.close()
    assert sorted(results) == truth and len(set(results)) == len(results) == 4
    # Deliberately span the seam in both directions. Half-open ownership
    # gives 002 (on the seam) to east, while its hub lies west.
    assert ("survey/Asset/001", "survey/Hub/001") in regions["west"]["ownedPairs"]
    assert ("survey/Asset/002", "survey/Hub/002") in regions["east"]["ownedPairs"]
    length = route(arcs.values())
    control = route(links)
    assert control == 130 and (margin < 25 or length == control)
    for layer in ["Asset", "Hub", "Junction"]:
        selected = [v for _, v in sorted(features.items()) if v["properties"]["layer"] == layer]
        (root / (layer + ".geojson")).write_text(
            json.dumps({"type": "FeatureCollection", "features": selected})
        )
    (root / "arcs.json").write_text(
        json.dumps(
            [
                dict(
                    key=k,
                    source="survey/Junction/" + e["src"],
                    target="survey/Junction/" + e["dst"],
                    revision=e["revision"],
                    lengthM=float(e["lengthM"]),
                )
                for k, e in sorted(arcs.items())
            ]
        )
    )
    report = {
        "version": 1,
        "sources": inputs,
        "crs": "EPSG:32618",
        "edition": "survey-1",
        "haloM": 12,
        "marginM": margin,
        "partitions": regions,
        "ownedPairs": truth,
        "referenceM": control,
        "routeM": length,
        "incomplete": length != control or len(arcs) != len(links),
        "features": len(features),
        "links": len(arcs),
        "payloadBytes": sum(p.stat().st_size for p in root.iterdir()),
        "preparationMs": round(1000 * (perf_counter() - start), 1),
    }
    (root / "manifest.json").write_text(json.dumps(report, indent=2))
    return report


def load(root, report):
    db = str(root / "graph")

    def run(tool, *args):
        return json.loads(
            subprocess.check_output(["relate", "run", tool, *args, "-d", db, "--json"])
        )

    def query(statement, *params):
        output = subprocess.check_output(
            ["relate", "query", "--mode", "jsonl", statement, *params, "-d", db], text=True
        )
        return [json.loads(line) for line in output.splitlines()]

    for label in ["Asset", "Hub", "Junction"]:
        path = root / (label + ".geojson")
        assert "private_note" not in path.read_text()
        args = [str(path), "--label", label]
        plan = run("geo-import", *args, "--plan")
        assert not plan["recorded"]
        data = run(
            "geo-import",
            *args,
            "--max-transfer-bytes",
            str(path.stat().st_size),
            "--max-decoded-bytes",
            "1048576",
            "--max-features",
            "50",
        )
        assert data["status"] == "complete" and not data["skipped"]
    assert query(
        "MATCH (a:Asset {key:'survey/Asset/001'}) RETURN a.sourceKey AS id,a.revision AS rev"
    ) == [{"id": "001", "rev": "1"}]
    links = json.loads((root / "arcs.json").read_text())
    assert query(
        """UNWIND $rows AS r MATCH (a:Junction {key:r.source}) MATCH (b:Junction {key:r.target})
        MERGE (a)-[s:SEGMENT {key:r.key}]->(b) SET s.lengthM=r.lengthM,s.revision=r.revision
        RETURN count(s) AS n""",
        "--param",
        "rows=" + json.dumps(links),
    ) == [{"n": report["links"]}]
    if report["marginM"] == 40:
        assert query(
            "MATCH ()-[r:SEGMENT {key:'survey/SEGMENT/04'}]->() RETURN r.revision AS rev"
        ) == [{"rev": "2"}]
    run(
        "geo-enrich",
        "--from",
        "Asset",
        "--to",
        "Hub",
        "--predicate",
        "dwithin",
        "--distance-m",
        "12",
        "--type",
        "NEAR",
    )
    pairs = query("MATCH (a:Asset)-[:NEAR]->(h:Hub) RETURN a.key AS a,h.key AS b ORDER BY a,h")
    assert [(p["a"], p["b"]) for p in pairs] == report["ownedPairs"]
    result = run(
        "geo-route",
        "--mode",
        "waypoints",
        "--network-revision",
        "survey-1",
        "--coverage",
        "clipped",
        "--request",
        json.dumps({"stops": ["survey/Junction/a", "survey/Junction/d"]}),
    )
    if report["incomplete"]:
        assert not result["details"]["result"]["ok"]
    else:
        assert result["details"]["result"]["cost"] == 130


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("output", type=Path)
    args = parser.parse_args()
    args.output.mkdir()
    for margin in [0, 40]:
        root = args.output / str(margin)
        report = build(root, margin)
        load(root, report)
        print(
            margin,
            {
                key: report[key]
                for key in [
                    "features",
                    "links",
                    "incomplete",
                    "routeM",
                    "payloadBytes",
                    "preparationMs",
                ]
            },
        )
