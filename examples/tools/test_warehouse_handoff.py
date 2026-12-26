"""Small deterministic ground truth. No robot or ROS connection."""
import json
import pytest
import relate

import make_warehouse
from warehouse_handoff import exercise, export, inverse, project, propose, reservation


@pytest.fixture
def scene():
    conn = relate.connect(":memory:")
    try:
        make_warehouse.load(conn)
        graph = export(conn)
        assert export(conn) == graph
        return json.loads(json.dumps(exercise(graph)))
    finally:
        conn.close()


def test_nav2_shape_and_replay(scene):
    graph = scene["graph"]
    assert exercise(graph) == scene
    points = {}
    ids = set()
    for feature in graph["features"]:
        p, g = feature["properties"], feature["geometry"]
        assert p["id"] not in ids
        ids.add(p["id"])
        if g["type"] == "Point":
            points[p["id"]] = g["coordinates"]
            assert p["frame"] == "map"
            assert project(*inverse(*g["coordinates"])) == g["coordinates"]
        else:
            assert g["type"] == "MultiLineString"
            assert g["coordinates"] == [[points[p["startid"]], points[p["endid"]]]]
    assert project(8, -4) == [124, 28]
    base = scene["result"]
    assert base["task"] == "check-reader-7" and base["asset"] == "upper-reader"
    assert base["segments"] == ["dock1>a0b0", "a0b0>a0b1", "a0b1>upper"]
    assert base["actions"][-1] == "reserve-lift" and base["lengthM"] == 11.5
    assert "a0b0>a0b1" not in scene["closure"]["segments"]
    assert scene["closure"]["lengthM"] > base["lengthM"]
    assert scene["liftClosed"]["decision"] == "blocked"
    shelf = propose(graph, dict(scene["mission"], asset="s-a0b1L", task="restock", lift=False))
    assert shelf["segments"] == base["segments"][:-1] and shelf["task"] == "restock"


@pytest.mark.parametrize("change", [
    {"revision": "old"}, {"transform": "old"}, {"closed": ["missing"]},
    {"widthM": 1.1}, {"heightM": 2.1}, {"widthM": float("nan")}, {"asset": "unknown"},
    {"nowS": 110}, {"nowS": 98}, {"task": None},
])
def test_invalid_request(scene, change):
    assert propose(scene["graph"], dict(scene["mission"], **change))["decision"] == "blocked"


def test_pose_and_revision(scene):
    graph, job = scene["graph"], scene["mission"]
    for change in [{"level": 1}, {"xy": [8, -4]}, {"frame": "odom"}, {"level": None}]:
        assert propose(graph, dict(job, pose=dict(job["pose"], **change)))["decision"] == "blocked"
    graph["features"][0]["geometry"]["coordinates"][0] += 0.01
    assert propose(graph, job)["reason"] == "revision"


def test_swept_windows(scene):
    a, b, delayed = scene["reservations"]
    assert not scene["swap"]["endpoints"] and scene["swap"]["conflict"]
    assert scene["swap"]["gapM"] == -1 and not scene["delayed"]["conflict"]
    assert reservation(a, dict(b, startS=16, endS=21))["conflict"]  # uncertainty touches
    assert not reservation(a, dict(b, level=1))["conflict"]
    assert reservation(a, dict(b, start=[8.9, 4], end=[8.9, 0]))["conflict"]
    assert not reservation(a, dict(b, start=[9.1, 4], end=[9.1, 0]))["conflict"]
    with pytest.raises(ValueError):
        reservation(a, dict(delayed, level=None))
    with pytest.raises(ValueError):
        reservation(a, dict(b, widthM=float("nan")))
