"""Only publish verified GeoJSON, then load it into a fresh regional graph."""

from pathlib import Path
import argparse
import json
import subprocess
from tempfile import TemporaryDirectory

from recording import Recording, BIG
from spatially_relate.collections import capture


def publish(work):
    folder = work / "published"
    if folder.exists():
        raise FileExistsError(folder)
    road = {
        "type": "FeatureCollection",
        "features": [
            {
                "type": "Feature",
                "id": "streets/road/1",
                "properties": {
                    "provider": "streets",
                    "sourceId": "1",
                    "sourceRevision": "edition-1",
                },
                "geometry": {
                    "type": "LineString",
                    "coordinates": [[0.0017, 0.00015], [0.0024, 0.00015]],
                },
            }
        ],
    }
    data = {"Road": road}
    for kind, layer in [("ogc", "Parcel"), ("arcgis", "Closure")]:
        r = Recording(kind)
        collection = capture(work / (layer + ".sqlite"), r.spec, r.metadata, r)
        print(layer, collection["audit"])
        data[layer] = collection

    with TemporaryDirectory(dir=work) as tmp:
        stage = Path(tmp) / "stage"
        stage.mkdir()
        db = stage / "graph"

        def run(*args):
            return json.loads(subprocess.check_output(["relate", "run", *args, "-d", db, "--json"]))

        def query(text):
            out = subprocess.check_output(
                ["relate", "query", "--mode", "jsonl", text, "-d", db], text=True
            )
            return [json.loads(line) for line in out.splitlines()]

        for label, collection in data.items():
            path = stage / (label + ".geojson")
            path.write_text(json.dumps(collection), encoding="utf8")
            args = ["geo-import", path, "--label", label]
            if run(*args, "--plan")["recorded"]:
                raise ValueError("Unexpected write during planning")
            result = run(
                *args,
                "--max-features",
                "10",
                "--max-transfer-bytes",
                str(path.stat().st_size),
                "--max-decoded-bytes",
                "1048576",
            )
            if not (
                result["status"] == "complete"
                and result["rowsSent"] == len(collection["features"])
                and not result["skipped"]
            ):
                raise ValueError("Incomplete local collection")
        join = run(
            "geo-enrich",
            "--from",
            "Closure",
            "--to",
            "Road",
            "--predicate",
            "intersects",
            "--type",
            "CLOSES",
        )
        if join["status"] != "complete" or join["skipped"]:
            raise ValueError("Incomplete spatial join")
        links = query(
            "MATCH (c:Closure)-[:CLOSES]->(r:Road) RETURN c.key AS closure, r.key AS road"
        )
        if links != [{"closure": "city/4/" + str(BIG), "road": "streets/road/1"}]:
            raise ValueError("Wrong closure endpoint")
        keys = query("MATCH (n) WHERE n.sourceId='1' RETURN n.key AS k ORDER BY k")
        if [row["k"] for row in keys] != ["city/4/1", "streets/road/1", "survey/parcel/1"]:
            raise ValueError("Source identity collision")
        log = json.dumps(query("MATCH (n:GeoImportRun) RETURN properties(n) AS props"))
        if any(word in log for word in ["do-not-record", "https:", "internal"]):
            raise ValueError("Unexpected upstream fields in run history")
        stage.rename(folder)
        print(links)


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("work", type=Path)
    args = parser.parse_args()
    args.work.mkdir(exist_ok=True)
    publish(args.work)
