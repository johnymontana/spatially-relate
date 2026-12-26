"""Offline comparison on the synthetic ladder, or explicitly supplied private inputs."""
import hashlib
import json
from pathlib import Path
import tempfile

import numpy as np
import pandas as pd
import relate
import spatially_relate as sr
from pyproj import Geod

HERE = Path(__file__).resolve().parent


def evaluate(missing=False, config=None, folder=HERE):
    folder = Path(folder).resolve()
    case = json.loads((folder / "case.json").read_text())
    if folder != HERE and (case.get("rightsReviewed") is not True or case.get("endpointsRemoved") is not True):
        raise ValueError("Verify data rights and remove identifying endpoints before local use")
    network = case["network"]
    if Path(network).name != network or not network.endswith(".osm.pbf"):
        raise ValueError("Expected a local OSM PBF filename")
    reference = set(case["reference"])
    if not reference or not case["missing"].endswith("/") or not any(
            k.startswith(case["missing"]) for k in reference):
        raise ValueError("Choose a missing piece on a reviewed route")
    for file in ("fixes.csv", network):
        digest = case["sha256"][file]
        if hashlib.sha256((folder / file).read_bytes()).hexdigest() != digest:
            raise ValueError("Review a changed source before comparing " + file)
    fixes = pd.read_csv(folder / "fixes.csv")
    points = fixes[["longitude", "latitude"]].to_numpy()
    if (list(fixes.columns) != ["second","longitude","latitude"] or
            not np.issubdtype(fixes.second.dtype, np.integer) or
            not np.all(np.diff(fixes.second) > 0) or not np.isfinite(points).all() or
            np.any(np.abs(points) > [180, 90])):
        raise ValueError("Expected ordered integer seconds and WGS84 coordinates")
    distances = Geod(ellps="WGS84").inv(*points[:-1].T, *points[1:].T)[2]
    moving = np.flatnonzero(distances >= 10)
    if not len(moving):
        raise ValueError("No moving intervals")
    with tempfile.TemporaryDirectory() as directory:
        store = str(Path(directory) / "ladder")

        def run(tool, *args, **options):
            return sr.run(tool, store, *args, config_home=config, **options)

        def route(mode, **options):
            return run("geo-route", mode=mode, profile="drive", max_snap_m=24, **options)["details"]

        run("osm-to-graph", str(folder / network), network="drive")
        db = relate.connect(store, read_only=True)
        try:
            available = {r["key"] for r in db.execute(
                "MATCH ()-[r:SEGMENT]->() WHERE r.car RETURN r.key AS key").fetchall()}
            if not reference <= available:
                raise ValueError("Review reference keys against the pinned drive network")
        finally:
            db.close()
        if missing:
            db = relate.connect(store)
            db.execute("MATCH ()-[r:SEGMENT]->() WHERE r.key STARTS WITH $prefix DELETE r",
                       {"prefix": case["missing"]})
            db.close()
        run("geo-import", str(folder / "fixes.csv"), label="Fix", key="second")
        route("snap", snap_label="Fix")
        db = relate.connect(store, read_only=True)
        try:
            roads = sr.relationships(db, "SEGMENT")
            snapped = {int(r["s"]): r["node"] for r in db.execute(
                "MATCH (f:Fix)-[:NEAREST_NODE]->(j:Junction) RETURN f.key AS s, j.key AS node"
            ).fetchall()}
        finally:
            db.close()

        direct = {}
        for a in roads[roads.car].itertuples():
            direct.setdefault((a.source, a.target), []).append(a.key)
        def request(mode, data):
            path = Path(directory) / "request.json"
            path.write_text(json.dumps(data))
            return route(mode, request="@" + str(path))["result"]

        part = request("match-track", {
            "track": {"type": "LineString", "coordinates": points.tolist()},
            "radiusM": 24, "maxJumpM": 190, "ambiguityM": 3,
        })["parts"][0]
        paths = {"snap": {}, "rebuild": {}, "matchTrack": {}}
        ambiguity = set()
        for interval in part["intervals"]:
            index = interval["start"]
            if interval["reason"] == "competing-candidates":
                ambiguity.add(index)
            if interval["end"] == index+1 and interval["reason"] in (None, "competing-candidates"):
                paths["matchTrack"][index] = [s["key"] for s in interval["segments"]]
        for i in moving:
            a, b = [snapped.get(int(t)) for t in fixes.second.iloc[i:i+2]]
            if not a or not b or a == b:
                continue
            choices = direct.get((a, b), [])
            if len(choices) == 1:
                paths["snap"][i] = choices
            leg = request("waypoints", {"stops": [a, b]})
            if leg["ok"] and leg["lengthM"] <= 190:
                paths["rebuild"][i] = [s["key"] for s in leg["legs"][0]["segments"]]

    metrics, overlays = [], {}
    for method, intervals in paths.items():
        absent = [i for i in moving if not intervals.get(i)]
        keys = [k for i in moving for k in intervals.get(i, [])]
        wrong = [k for k in keys if k not in reference]
        metrics.append(dict(method=method, wrong=len(wrong), traversals=len(keys),
                            wrongRate=len(wrong)/len(keys) if keys else None,
                            covered=len(moving)-len(absent), moving=len(moving),
                            coverage=1-len(absent)/len(moving),
                            unmatchedM=sum(float(distances[i]) for i in absent),
                            movementM=distances[moving].sum(), found=len(set(keys) & set(reference)),
                            reference=len(reference)))
        overlays[method] = dict(wrong=wrong, absent=absent, keys=keys)
    return (pd.DataFrame(metrics).set_index("method"), roads, points, overlays,
            sorted(ambiguity.intersection(moving)), part["gaps"])


if __name__ == "__main__":
    for removed in (False, True):
        scores, roads, points, layers, competing, gaps = evaluate(removed)
        print(scores.round(3).to_string())
        assert scores.moving.eq(10).all()
        assert scores.covered.tolist() == ([5, 7, 8] if removed else [5, 7, 10])
        assert scores.wrong.tolist() == ([3, 5, 1] if removed else [2, 4, 0])
        assert competing
        if removed:
            assert layers["matchTrack"]["absent"] == [4, 5]
            assert [g["index"] for g in gaps if g["reason"] == "no-plausible-transition"] == [5, 6]
            assert 109 < scores.loc["matchTrack", "unmatchedM"] < 110
        else:
            assert not gaps and scores.loc["matchTrack", "found"] == 5
