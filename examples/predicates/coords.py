"""Coordinate, precision and network checks for the predicate guide."""
import json
from pathlib import Path
from tempfile import TemporaryDirectory

import relate
from check import DATA, join, query, run


def rejected(message, operation):
    try:
        operation()
    except RuntimeError as error:
        assert message in str(error), error
        print(str(error).splitlines()[0])
    else:
        raise AssertionError(f"Expected rejection for {message}")


def coordinates(store):
    gps = run(store, "geo-import", DATA / "gps.csv", key="name", label="GPS",
              lon_column="longitude", lat_column="latitude", srid=4326)
    projected = run(store, "geo-import", DATA / "mercator.csv", key="name",
                    label="Projected", wkt_column="shape", srid=3857)
    assert gps["details"]["sourceCrs"] == "EPSG:4326"
    assert projected["details"]["sourceCrs"] == "EPSG:3857"
    east = query(store, "MATCH (g:GPS {key:'east'}), (p:Projected {key:'east'}) "
                        "RETURN g.geom AS degrees, p.geom AS transformed")
    assert east == [{"degrees": "POINT(1 0)", "transformed": "POINT(1 0)"}]
    print("EPSG:4326 · longitude, latitude · degrees", east)
    rejected("unsupported CRS", lambda: run(store, "geo-import", DATA / "mercator.csv",
             label="Unknown", key="name", wkt_column="shape", srid=99999))
    run(store, "geo-import", DATA / "local.csv", key="name", label="Survey",
        wkt_column="shape", frame="Bench")
    rejected("never joins two spaces", lambda: join(store, "GPS", "Survey", "intersects"))
    for label, axes, statement, expected in [
        ("GPS", "longitude, latitude (degrees)", "MATCH (n:GPS)", ["POINT(0.0008983 0)", "POINT(0.0008984 0)"]),
        ("Survey", "Bench x, y (m)", "MATCH (n:Survey)", ["POINT(100 0)", "POINT(100.001 0)"]),
    ]:
        rows = query(store, statement + " WHERE n.key IN ['near','far'] RETURN n.key AS id, n.geom AS wkt")
        actual = {r["id"]: r["wkt"] for r in rows}
        assert actual == dict(zip(["near", "far"], expected))
        preview = join(store, label, label, "dwithin", from_where="n.key = 'origin'",
                       distance_m=100, directed=True, dry_run=True)
        print(axes, actual, preview["details"]["samplePairs"])
        assert preview["details"]["samplePairs"] == [["origin", "near"]]


def network(store):
    def apply(filename):
        db = relate.connect(str(store))
        try:
            db.execute((DATA / filename).read_text()).fetchall()
        finally:
            db.close()

    def walk(start, end):
        report = run(store, "geo-route", mode="waypoints", profile="walk",
                     request=json.dumps({"stops": [start, end]}))
        return report["details"]["result"]

    run(store, "geo-import", DATA / "items.csv", label="Item", frame="Bench", key="name", wkt_column="shape")
    apply("network.cypher")
    run(store, "geo-route", mode="snap", snap_label="Item", profile="walk", max_snap_m=20)
    snap = query(store, "MATCH (:Item {key:'gate'})-[r:NEAREST_NODE]->(j:Junction) "
                        "RETURN r.distanceM AS offset, r.alongM AS along, j.key AS target")
    print("Gate snap (m)", snap)
    assert snap == [{"offset": 2, "along": 0, "target": "ground"}]
    assert walk("west", "east")["lengthM"] == 12
    trips = [("west", "north", 36), ("lobby", "upper", 6)]
    for start, end, _ in trips:
        result = walk(start, end)
        assert not result["ok"] and result["reason"] == "unreachable", result
        print(start, end, result["reason"])
    apply("connectors.cypher")
    for start, end, length in trips:
        assert walk(start, end)["lengthM"] == length
        assert walk(end, start)["reason"] == "unreachable"
        print(start, end, length, "m one way")


if __name__ == "__main__":
    with TemporaryDirectory() as tmp:
        coordinates(Path(tmp) / "coordinates")
        network(Path(tmp) / "grading")
