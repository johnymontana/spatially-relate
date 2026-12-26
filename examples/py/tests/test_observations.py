import json
import sys
from pathlib import Path
import pytest

from spatially_relate.observations import gpx, replay, summary

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "field-inputs"))
from fix_replay import NOW, warehouse, street, fix


def test_deduplication_stable_order_and_private_summary():
    data = warehouse()
    first = replay(data, now=NOW, speed_mps=4)
    assert first == replay(list(reversed(data)) + data, now=NOW, speed_mps=4)
    assert len(first["sources"]) == 5
    assert data[0]["xy"] == data[3]["xy"] and data[0]["frame"] != data[3]["frame"]
    flags = [row["flags"] for row in first["decisions"]]
    assert "speed" in flags[1] and "unknown-level" in flags[2]
    assert "frame-change" in flags[3]
    assert {"gap", "transform-change"} <= set(flags[4])
    assert all(d["status"] == "review" for d in first["decisions"][1:])
    report = json.dumps(summary(first))
    assert all(k not in report for k in ["yard-A", "forklift", "obs-", "00:", "xy", "ground"])
    data[0]["xy"][0] = 10
    assert first["sources"][0]["xy"] == [2, 0]


def test_late_clock_quality_and_retention():
    old = {**fix(0), "sensor": "2026-01-01T00:01:00Z"}
    future = {**fix(1), "sensor": "2026-01-01T00:03:01Z"}
    earlier = {**fix(2), "received": "2026-01-01T00:02:10Z", "accuracy": 25}
    rows = [old, future, earlier, fix(2) | {"accuracy": 25}]
    result = replay(rows, now=NOW)
    flags = [r["flags"] for r in result["decisions"]]
    assert "stale" in flags[0] and "clock" in flags[2]
    assert {"uncertain-position", "gap", "reordered-receipt"} <= set(flags[1])
    assert replay(rows, now=NOW, retain_s=30)["expired"] == 1
    assert result == replay(rows[::-1], now=NOW)


def test_street_metadata_gaps_and_segments():
    rows = street()
    assert [r["event"] for r in rows] == [r["event"] for r in street()]
    result = replay(rows + rows, now=NOW)
    assert len(result["sources"]) == 3
    assert all(row["status"] == "review" for row in result["decisions"])
    assert {"segment-break", "missing-time", "uncertain-position"} <= set(
        result["decisions"][2]["flags"]
    )


@pytest.mark.parametrize("raw", [b"<gpx/>", b"<!DOCTYPE x><x/>", b"x" * 1048577, b"<"])
def test_invalid_gpx(raw):
    with pytest.raises(ValueError):
        gpx(raw, device="a", received=NOW, revision="v1")


@pytest.mark.parametrize(
    "bad",
    [
        {"accuracy": -1},
        {"bearing": 361},
        {"xy": [float("nan"), 1]},
        {"sensor": "2026-01-01"},
        {"device": "http://invalid"},
        {"xy": [181, 0], "frame": "WGS84"},
    ],
)
def test_reject_invalid_metadata(bad):
    with pytest.raises(ValueError):
        replay([fix(1) | bad], now=NOW)


def test_conflicts_and_input_cap():
    with pytest.raises(ValueError, match="conflicting"):
        replay([fix(1), fix(1, 4)], now=NOW)
    with pytest.raises(ValueError, match="2048"):
        replay([fix(1)] * 2049, now=NOW)
