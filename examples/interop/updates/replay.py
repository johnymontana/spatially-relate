"""Compare normalized edits with clean CLI imports and rehearse recovery."""

from pathlib import Path
import argparse
import json
import subprocess
from tempfile import TemporaryDirectory

import osmium
from scenarios import osm, overture, SUCCESSORS
from spatially_relate.updates import apply_osm, compare, digest, publish, require


def run(folder, *args):
    proc = subprocess.run(
        ["relate", "run", *args, "-d", folder / "graph", "--json"], capture_output=True
    )
    require(proc.returncode == 0, "failed import")
    result = json.loads(proc.stdout)
    require(
        result["status"] == "complete" and not result["skipped"] and not result["warnings"],
        "incomplete import",
    )


def query(folder, text):
    output = subprocess.check_output(
        ["relate", "query", "-d", folder / "graph", "--mode", "jsonl", text], text=True
    )
    return [json.loads(line) for line in output.splitlines()]


def current(root):
    return root / json.loads((root / "current.json").read_text())


def topology(folder):
    nodes = query(folder, "MATCH (n:Junction) RETURN n.key AS k, n.geom AS geom ORDER BY k")
    arcs = query(
        folder,
        "MATCH (a:Junction)-[r:SEGMENT|NO_TURN|ONLY_TURN]->(b:Junction) RETURN a.key AS a, type(r) AS kind, b.key AS b, r.key AS k, properties(r) AS data ORDER BY k",
    )
    return nodes, arcs


def build_osm(folder, objects):
    pbf = folder / "harbour.osm.pbf"
    m = osmium.osm.mutable
    with osmium.SimpleWriter(str(pbf)) as writer:
        for k, row in sorted(
            objects.items(), key=lambda kv: ("nwr".index(kv[0][0]), int(kv[0][1:]))
        ):
            args = {"id": int(k[1:]), "version": row["version"]}
            if k.startswith("n"):
                writer.add_node(m.Node(**args, location=tuple(row["xy"])))
            elif k.startswith("w"):
                writer.add_way(
                    m.Way(
                        **args,
                        nodes=[int(n[1:]) for n in row["nodes"]],
                        tags={"highway": "residential", "oneway": row["oneway"]},
                    )
                )
            else:
                members = [(row[r][0], int(row[r][1:]), r) for r in ["from", "via", "to"]]
                writer.add_relation(
                    m.Relation(
                        **args,
                        members=members,
                        tags={"type": "restriction", "restriction": row["rule"]},
                    )
                )
    run(folder, "osm-to-graph", pbf, "--turn-restrictions")
    return topology(folder)


def replay_osm(root):
    base, batch, clean = osm()
    first = publish(root, base, lambda folder: build_osm(folder, base["objects"]))
    old = topology(first)
    updated, affected = apply_osm(base, batch)
    require(
        updated["objects"] == clean and apply_osm(updated, batch) == (updated, []),
        "inconsistent replay",
    )
    with TemporaryDirectory() as check:
        expected = build_osm(Path(check), clean)

    def by_key(snapshot):
        return {r["k"]: r for r in snapshot[1]}

    left, right = map(by_key, [old, expected])
    stale = sorted(k for k in left.keys() | right.keys() if left.get(k) != right.get(k))
    require(
        left["r90"]["kind"] == "NO_TURN" and right["r90"]["kind"] == "ONLY_TURN",
        "restriction drift",
    )
    require(
        "n6" not in {r["k"] for r in old[0]} and "n6" in {r["k"] for r in expected[0]},
        "missing split",
    )
    dependencies = {
        "route:delivery": ["w10", "r90"],
        "snap:depot": ["w13"],
        "join:frontage": ["w11"],
    }
    invalid = [k for k, refs in dependencies.items() if set(refs) & set(affected)]
    manifest = {**updated, "affected": affected, "changedArcsAndTurns": stale, "stale": invalid}

    def check_graph(stage):
        require(build_osm(stage, updated["objects"]) == expected, "rebuild mismatch")

    def interrupted(stage):
        check_graph(stage)
        raise InterruptedError()

    try:
        publish(root, manifest, interrupted)
    except InterruptedError:
        require(topology(current(root)) == old, "lost previous graph")
    second = publish(root, manifest, check_graph)
    require(topology(current(root)) == expected and second != first, "activation failed")
    require(publish(root, manifest, interrupted) == second, "duplicate publication")
    print("OSM", len(left), "→", len(right), "changed keys", stale, "stale", invalid)


LABELS = {"buildings": "Building", "transportation": "Road", "places": "Place"}


def region_graph(folder, features):
    folder.mkdir()
    for theme, label in LABELS.items():
        rows = [
            {
                "type": "Feature",
                "id": r["region"] + "/" + theme + "/" + r["id"],
                "properties": r["properties"],
                "geometry": r["geometry"],
            }
            for r in features
            if r["theme"] == theme
        ]
        if rows:
            path = folder / (theme + ".geojson")
            path.write_text(json.dumps({"type": "FeatureCollection", "features": rows}))
            run(folder, "geo-import", path, "--label", label)
    if (folder / "buildings.geojson").exists() and (folder / "transportation.geojson").exists():
        run(
            folder,
            "geo-enrich",
            "--from",
            "Building",
            "--to",
            "Road",
            "--type",
            "FRONTS",
            "--predicate",
            "intersects",
        )


def read_region(folder):
    return (
        query(
            folder,
            "MATCH (n) WHERE n.key IS NOT NULL AND n.geom IS NOT NULL RETURN n.key AS k, n.geom AS geom, n.name AS name ORDER BY k",
        ),
        query(
            folder,
            "MATCH (a:Building)-[:FRONTS]->(b:Road) RETURN a.key AS k,b.key AS road ORDER BY k,road",
        ),
    )


def replay_overture(root):
    base = overture("fixture-01")
    latest = overture("fixture-02")
    plan = compare(base, latest, successors=SUCCESSORS)
    require(not plan["ambiguous"], "review unresolved succession")

    def materialize(edition, previous=None, change=None):
        old = previous or {}
        regional = {}
        for region in sorted(edition["selection"]["coverage"]):
            rows = [row for row in edition["features"] if row["region"] == region]
            if not rows:
                continue
            key = digest(sorted(rows, key=lambda r: (r["theme"], r["id"])))
            if region in old and region not in change["staleRegions"]:
                require(old[region].name == key and old[region].is_dir(), "missing prior scope")
                regional[region] = str(old[region].relative_to(root))
            else:
                regional[region] = key
        manifest = {
            "regions": regional,
            "plan": change,
            "selection": edition["selection"],
            "release": edition["release"],
            "attribution": edition["attribution"],
        }

        def stage(folder):
            for region, key in regional.items():
                if "/" in key:
                    continue
                rows = [row for row in edition["features"] if row["region"] == region]
                region_graph(folder / key, rows)
                require(len(read_region(folder / key)[0]) == len(rows), "lost feature")
            with TemporaryDirectory() as check:
                for region, key in regional.items():
                    target = Path(check) / region
                    rows = [row for row in edition["features"] if row["region"] == region]
                    region_graph(target, rows)
                    source = root / key if "/" in key else folder / key
                    require(read_region(target) == read_region(source), "regional rebuild mismatch")

        owner = publish(root, manifest, stage)
        refs = json.loads((owner / "manifest.json").read_text())["regions"]
        return {r: (root / key if "/" in key else owner / key) for r, key in refs.items()}

    paths = materialize(base)
    require(
        read_region(paths["west"])[1]
        == [{"k": "west/buildings/a", "road": "west/transportation/b"}],
        "missing base link",
    )
    current_paths = materialize(latest, paths, plan)
    require(
        paths["east"] == current_paths["east"] and not read_region(current_paths["west"])[1],
        "stale result",
    )
    require(materialize(latest, paths, plan) == current_paths, "duplicate publication")
    print("Overture", plan)


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("work", type=Path)
    args = parser.parse_args()
    args.work.mkdir()
    replay_osm(args.work / "osm")
    replay_overture(args.work / "overture")
