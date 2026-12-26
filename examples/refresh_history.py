"""Build two independent Relate stores and check a historical spatial decision."""
import json
import os
from pathlib import Path
import subprocess
from tempfile import TemporaryDirectory

from spatially_relate.history import SourceHistory


def point(x):
    return {"type": "Point", "coordinates": [x, 0]}


def feature(key, x, **attributes):
    return {"type": "Feature", "id": key, "geometry": point(x), "properties": attributes}


def graph(root, name, snapshot):
    source = root / f"{name}.geojson"
    source.write_text(json.dumps(snapshot))
    store = root / name

    def cli(*args):
        return subprocess.check_output([os.environ.get("RELATE_BIN", "relate"), *args, "-d", store], text=True)

    for tool, args in [("geo-import", [source, "--label", "Asset"]),
                       ("geo-enrich", ["--from", "Asset", "--predicate", "dwithin",
                                       "--distance-m", "100", "--props", "distanceM"])]:
        report = json.loads(cli("run", tool, *args, "--json"))
        if report["status"] != "complete" or report["skipped"] or report["warnings"]:
            raise RuntimeError(report["message"])
    nodes = cli("query", "--jsonl", "MATCH (a:Asset) RETURN a.key,a.geom,a.kind,a.height ORDER BY a.key")
    edges = cli("query", "--jsonl", "MATCH (a)-[r:NEAR]->(b) RETURN a.key AS src,b.key AS dst,r.distanceM AS m "
                "ORDER BY src,dst")
    return [json.loads(row) for row in nodes.splitlines()], [json.loads(row) for row in edges.splitlines()]


def exercise(root):
    history = SourceHistory(root / "changes.sqlite")
    first = {"source": "survey", "partition": "west", "revision": 1, "base": 0, "complete": True,
             "dependencies": {}, "validFrom": "2027-01-01T00:00:00Z", "count": 3, "changes": [
                 {"op": "insert", "id": "A", "geometry": point(0), "properties": {"kind": "depot"}},
                 {"op": "insert", "id": "B", "geometry": point(0.0005),
                  "properties": {"kind": "shed", "height": 6}},
                 {"op": "insert", "id": "D", "geometry": point(1)}]}
    history.apply(first)
    second = {**first, "base": 1, "revision": 2, "validFrom": "2027-01-02T00:00:00Z", "changes": [
        {"op": "update", "id": "B", "geometry": point(0.1), "properties": {"height": None}},
        {"op": "insert", "id": "C", "geometry": point(0.1002), "properties": {"kind": "pump"}},
        {"op": "delete", "id": "D"}]}
    print(history.apply(second, preview=True))
    history.apply(second)
    older = history.snapshot("survey", at="2027-01-01T12:00:00Z")
    current = history.snapshot("survey")
    expected = {"type": "FeatureCollection", "features": [
        feature("A", 0, kind="depot"), feature("B", 0.1, kind="shed"), feature("C", 0.1002, kind="pump")]}
    assert current["features"] == expected["features"]
    old_nodes, old_pairs = graph(root, "prior", older)
    nodes, pairs = graph(root, "current", current)
    assert (nodes, pairs) == graph(root, "independent", expected)
    assert len(old_nodes) == len(nodes) == 3
    assert [(p["src"], p["dst"]) for p in old_pairs] == [("A", "B")]
    assert [(p["src"], p["dst"]) for p in pairs] == [("B", "C")]
    print(older["revision"], old_pairs, "→", current["revision"], pairs)


if __name__ == "__main__":
    with TemporaryDirectory() as temp:
        exercise(Path(temp))
