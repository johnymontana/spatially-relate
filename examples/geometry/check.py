"""Check the installed native derivatives against independent GEOS and PROJ operations."""
import json
import math
import os
from pathlib import Path
import subprocess
from tempfile import TemporaryDirectory

from pyproj import Transformer
from shapely import from_wkt, union_all, transform
from shapely.geometry import Point

HERE = Path(__file__).parent


def fixture(op):
    return json.loads((HERE / f"{op}.json").read_text())


def verify(db):
    def cli(*args):
        return subprocess.check_output([os.environ.get("RELATE_BIN", "relate"), *args, "-d", db], text=True)

    def run(op, **kwargs):
        data = {**fixture(op), **kwargs}
        report = json.loads(cli("run", "geo-analyze", "--operation", op,
                                "--request", json.dumps(data), "--json"))
        assert report["status"] == "complete" and not report["recorded"] and report["rowsSent"] == 0
        result = report["details"]["result"]
        assert result["operation"] == op and result["frame"] == data["features"][0]["frame"]
        for row in result["results"]:
            for index, part in enumerate(row["parts"]):
                assert json.loads(part["id"]) == [row["id"], index]
                geom = from_wkt(part["geom"])
                assert geom.is_valid and len(part["geom"].encode()) == part["bytes"]
                if result["frame"] == "Lab":
                    for field, reference in [("lengthM", geom.length), ("areaM2", geom.area),
                                             ("perimeterM", geom.length)]:
                        if part[field] is not None:
                            assert math.isclose(reference, part[field], abs_tol=1e-8)
        return {row["id"]: row for row in result["results"]}

    def actual(row):
        return union_all([from_wkt(p["geom"]) for p in row["parts"]])

    cli("query", "CREATE (:Asset {key:'source',geom:'LINESTRING(0 0,1 1)'})")
    original = cli("query", "--jsonl", "MATCH (a) RETURN a.key,a.geom")
    buffered = run("buffer")
    for item in fixture("buffer")["features"]:
        expected = from_wkt(item["geom"]).buffer(2, quad_segs=256)
        assert actual(buffered[item["id"]]).hausdorff_distance(expected) < 0.003
    lot = fixture("buffer")["features"][-1]
    for radius in [-2, -6]:
        yard = run("buffer", features=[lot], radiusM=radius)["yard"]
        assert actual(yard).equals(from_wkt(lot["geom"]).buffer(radius))
    pin = {"id": "portland", "frame": "WGS84", "geom": "POINT(-122.67 45.52)"}
    projection = Transformer.from_crs("EPSG:4326", "+proj=aeqd +lon_0=-122.67 +lat_0=45.52 +ellps=WGS84",
                                      always_xy=True)
    outline = actual(run("buffer", features=[pin], radiusM=100)["portland"])
    in_metres = transform(outline, projection.transform, interleaved=False)
    error = in_metres.hausdorff_distance(Point(0, 0).buffer(100, quad_segs=256))
    assert error < 0.05, error
    print("100 m radius · AEQD reference error", round(error, 4), "m")

    groups = run("union")
    members = fixture("union")["features"]
    assert groups == run("union", features=members[::-1])
    for name, row in groups.items():
        inputs = [f for f in members if f["group"] == name]
        assert row["contributors"] == sorted(f["id"] for f in inputs)
        assert actual(row).equals(union_all([from_wkt(f["geom"]) for f in inputs]))
        print(name, actual(row).area, "m²", row["contributors"])

    for op in ("difference", "clip"):
        inputs = fixture(op)
        mask = union_all([from_wkt(m["geom"]) for m in inputs["masks"]])
        output = run(op)
        for item in inputs["features"]:
            geom = from_wkt(item["geom"])
            expected = geom.difference(mask) if op == "difference" else geom.intersection(mask)
            kept = actual(output[item["id"]])
            if item["id"] == "touch":
                assert kept.is_empty and expected.geom_type == "Point"
            else:
                assert kept.equals(expected), (item, kept, expected)
        if op == "clip":
            assert [(p["startM"], p["endM"]) for p in output["road"]["parts"]] == [(2, 6), (8, 12)]
            assert output["fence"]["parts"][0]["contact"] == "boundary"
        else:
            assert actual(output["parcel"]).area == 80
            assert len(output["strip"]["parts"]) == 2
            assert output["removed"]["emptyReason"] == "removed"

    reduced = run("simplify")
    for item in fixture("simplify")["features"]:
        row = reduced[item["id"]]
        stats, part = row["display"], row["parts"][0]
        before, after = from_wkt(item["geom"]), actual(row)
        assert part["bytes"] < stats["beforeBytes"] and part["vertices"] < stats["beforeVertices"]
        assert before.hausdorff_distance(after) <= 0.1 and stats["maxVertexDisplacementM"] <= 0.1
        if before.geom_type == "LineString":
            assert before.coords[0] == after.coords[0] and before.coords[-1] == after.coords[-1]
        else:
            assert len(after.interiors) == len(before.interiors)
        print(item["id"], stats["beforeVertices"], "→", part["vertices"], "vertices",
              stats["beforeBytes"], "→", part["bytes"], "bytes", stats["maxVertexDisplacementM"], "m")
    assert original == cli("query", "--jsonl", "MATCH (a) RETURN a.key,a.geom")


if __name__ == "__main__":
    with TemporaryDirectory() as root:
        verify(Path(root) / "graph")
