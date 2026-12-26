"""Convert and verify the two local, synthetic v1 field surveys."""
import argparse
import json
from pathlib import Path
import subprocess
from tempfile import TemporaryDirectory

import geopandas as gpd
import pyogrio
import shapely

ROOT = Path(__file__).resolve().parents[2]
FIXTURES = ROOT / "fixtures/geometry"
CASES = {
    "kml": (4326, "Name", "description", {"K-01": "Entrance", "K-02": "Exit"}),
    "esrijson": (3857, "asset", "purpose", {"A-01": "Valve", "A-02": "Meter"}),
}


def convert(kind, folder):
    crs, identifier, description, expected = CASES[kind]
    path = FIXTURES / ("survey." + kind)
    if path.stat().st_size > 65536:
        raise ValueError("Expected a small offline fixture")
    frame = pyogrio.read_dataframe(path)
    assert frame.crs.to_epsg() == crs
    assert len(frame) == 2 and frame[identifier].is_unique
    assert frame.geometry.is_valid.all() and (frame.geom_type == "Point").all()
    # The KML drivers use different casing for description.
    names = {key.lower(): key for key in frame.columns}
    text = names[description.lower()]
    assert dict(zip(frame[identifier], frame[text])) == expected
    result = frame[[identifier, text, "geometry"]].rename(columns={identifier:"asset", text:"purpose"}).copy()
    result["revision"] = kind + "-survey-v1"
    if kind == "kml":
        assert list(shapely.get_z(frame.geometry)) == [12.5, 7]
        losses = ["Z ordinates and KML altitudeMode omitted", "KML style and display fields omitted"]
    else:
        assert frame.inspection.iloc[0] == 2 and frame.inspection.isna().sum() == 1
        losses = ["inspection omitted (one value, one null)", "original EPSG:3857 coordinates transformed"]
    result = result.to_crs(4326)
    result.geometry = shapely.force_2d(result.geometry)
    output = folder / (kind + ".geojson")
    with output.open("x") as f:
        f.write(result.to_json(drop_id=True))
    back = gpd.read_file(output, engine="pyogrio")
    assert back.crs.to_epsg() == 4326 and len(back) == len(frame)
    assert dict(zip(back.asset, back.purpose)) == expected
    assert list(back.revision) == list(result.revision)
    assert shapely.equals_exact(back.geometry, result.geometry, 1e-9).all()
    report = dict(input=path.name, revision=kind + "-survey-v1", sourceEPSG=crs,
                  targetEPSG=4326, count=len(back), ids=sorted(expected), losses=losses)
    with (folder / (kind + ".loss.json")).open("x") as f:
        json.dump(report, f, indent=2)
    return output, report


def verify(path, report):
    with TemporaryDirectory() as tmp:
        def cli(*args):
            return subprocess.check_output(["relate", *args, "-d", Path(tmp) / "check"], text=True, cwd=path.parent)

        summary = json.loads(cli("run", "geo-import", path.name, "--key", "asset", "--label", "Survey", "--json"))
        assert summary["recorded"] and summary["status"] == "complete" and summary["skipped"] == 0
        assert summary["source"] == path.name and summary["rowsSent"] == report["count"]
        ids = report["ids"]
        rows = [json.loads(line) for line in cli("query", "--mode", "jsonl",
                "MATCH (n:Survey) RETURN n.key AS id, n.geom AS wkt, n.purpose AS purpose, "
                "n.revision AS revision ORDER BY id").splitlines()]
        expected = CASES[path.stem][-1]
        assert [r["id"] for r in rows] == ids
        assert {r["id"]: r["purpose"] for r in rows} == expected
        assert all(r["revision"] == report["revision"] for r in rows)
        assert [r["wkt"] for r in rows] == ["POINT(1 0)", "POINT(2 0)"]
        stored = json.loads(cli("query", "--mode", "jsonl", "MATCH (r:GeoImportRun) RETURN r.source AS source"))
        assert stored == {"source":path.name}


def main(folder):
    folder.mkdir(parents=True, exist_ok=False)
    for kind in CASES:
        path, report = convert(kind, folder)
        verify(path, report)
        print(json.dumps(report))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("folder", type=Path, help="new destination directory")
    main(parser.parse_args().folder.resolve())
