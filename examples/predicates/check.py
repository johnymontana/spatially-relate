"""Run the local predicate matrix against Relate 1.7 and Shapely."""
import csv
import json
from pathlib import Path
from tempfile import TemporaryDirectory

import relate
import shapely
import spatially_relate as sr

ROOT = Path(__file__).resolve().parents[2]
DATA = ROOT / "fixtures/predicates"
CONFIG = ROOT / "examples/data/xdg"
EXPECTED = json.loads((DATA / "expected.json").read_text())
INVERSE = {"contains", "covers"}


def shapes(name):
    with (DATA / name).open() as source:
        return {row["name"]: shapely.from_wkt(row["shape"]) for row in csv.DictReader(source)}


def run(store, command, *args, **options):
    report = sr.run(command, store, *args, config_home=CONFIG, **options)
    assert report["status"] in ("complete", "dry-run") and not report["skipped"], report["message"]
    return report


def query(store, text, params=None):
    db = relate.connect(str(store), read_only=True)
    try:
        return db.execute(text, params or {}).fetchall()
    finally:
        db.close()


def join(store, source, target, predicate, **flags):
    return run(store, "geo-enrich", **{"from": source, "to": target}, predicate=predicate, **flags)


def check():
    zone = shapes("zone.csv")["yard"]
    items = shapes("items.csv")
    assert zone.is_valid and all(g.is_valid for g in items.values())
    matrix = {}
    with TemporaryDirectory() as tmp:
        store = Path(tmp) / "graph"
        for filename, label in [("zone.csv", "Zone"), ("items.csv", "Item")]:
            run(store, "geo-import", DATA / filename, label=label, frame="Bench", key="name", wkt_column="shape")
        for name, expected in EXPECTED.items():
            reverse = name in INVERSE
            a, b = ("Zone", "Item") if reverse else ("Item", "Zone")
            predicate = "touches" if name == "tolerant" else name
            options = {"type": "SOFT_TOUCH"} if name == "tolerant" else {"tolerance_m": "0"}
            report = join(store, a, b, predicate, **options)
            kind = {"coveredBy": "COVERED_BY", "tolerant": "SOFT_TOUCH"}.get(name, name.upper())
            statement = ("MATCH (i:Item)<-[r]-(:Zone)" if reverse else "MATCH (i:Item)-[r]->(:Zone)")
            rows = query(store, statement + " WHERE type(r) = $kind RETURN i.key AS key", {"kind": kind})
            actual = {r["key"] for r in rows}
            if name == "tolerant":
                # Shapely's touches is exact. The only near miss within 5 cm
                # here is the parallel five-metre face on gap03.
                reference = set(EXPECTED["touches"]) | {"gap03"}
                assert abs(zone.distance(items["gap03"]) - 0.03) < 1e-9
                assert abs(zone.distance(items["gap06"]) - 0.06) < 1e-9
            else:
                function = getattr(shapely, "covered_by" if name == "coveredBy" else name)
                reference = {key for key, g in items.items()
                             if (function(zone, g) if reverse else function(g, zone))}
            missing, extra = reference - actual, actual - reference
            print(name, sorted(actual), "missing", sorted(missing), "extra", sorted(extra))
            assert sorted(reference) == expected and not missing and not extra
            assert report["relationshipsCreated"] == len(reference)
            matrix[name] = actual

        assert matrix["coveredBy"] == matrix["covers"]
        assert matrix["within"] == matrix["contains"]
        filters = {"from_where": "n.key = 'gate'", "to_where": "n.key = 'same'"}
        preview = join(store, "Item", "Item", "coveredBy", dry_run=True, **filters)
        assert preview["details"]["samplePairs"] == [["gate", "same"]]
        join(store, "Item", "Item", "coveredBy", **filters)
        assert query(store, "MATCH (a:Item)-[:COVERED_BY]->(b:Item) RETURN a.key AS a,b.key AS b") == [
            {"a": "gate", "b": "same"}]
        for geometry in (False, True):
            result = join(store, "Item", "Zone", "dwithin", from_where="n.key = 'road'",
                          distance_m=2, geometry=geometry, props=["distanceM"])
            assert result["relationshipsCreated"] == int(geometry)
        measurement = query(store, "MATCH (:Item {key:'road'})-[r:NEAR]->(:Zone) RETURN r.distanceM AS m")
        assert abs(measurement[0]["m"] - zone.distance(items["road"])) < 1e-9
        print("Nearest wall", measurement[0]["m"], "m · point outside")
    return matrix


if __name__ == "__main__":
    check()
