"""Offline source history, failure and historical selection checks."""
from copy import deepcopy
import sqlite3

import pytest

from spatially_relate.history import SourceHistory


def point(x):
    return {"type": "Point", "coordinates": [x, 45]}


def insert(key, x):
    return {"id": key, "op": "insert", "geometry": point(x), "properties": {"owner": "city", "height": 12}}


def batch(source, revision, *changes):
    return {"source": source, "partition": "west", "revision": revision, "base": revision - 1,
            "validFrom": f"2027-01-0{revision}T00:00:00Z", "complete": True,
            "dependencies": {}, "count": len(changes), "changes": list(changes)}


def test_edits_and_as_of(tmp_path):
    path = tmp_path / "editions.db"
    store = SourceHistory(path)
    baseline = batch("buildings", 1, insert("A", -122), insert("B", -123), insert("kept", -121))
    store.apply(baseline)
    store.apply(batch("other", 1, insert("A", -120)))
    store.apply(batch("observations", 1, insert("A", -122)))
    delta = batch("buildings", 2, {"op": "update", "id": "A", "geometry": point(-124),
                                  "properties": {"height": None}},
                  {"op": "delete", "id": "B"}, insert("C", -125))
    delta["dependencies"] = {"other": 1}
    plan = store.apply(delta, preview=True)
    assert plan["affectedKeys"] == ["A", "B", "C"]
    assert store.snapshot("buildings")["revision"] == 1
    assert store.apply(delta) == plan
    store = SourceHistory(path)
    assert store.apply(delta)["replay"] and not store.apply(baseline)["affectedKeys"]
    old = store.snapshot("buildings", at="2027-01-01T23:59:59Z", intersects=point(-122))
    assert old["revision"] == 1 and old["validUntil"] == delta["validFrom"]
    assert [f["id"] for f in old["features"]] == ["A"]
    assert store.snapshot("buildings", at=delta["validFrom"], intersects=point(-122))["features"] == []
    assert store.snapshot("buildings", revision=2)["dependencies"] == {"other": 1}
    fresh = SourceHistory(tmp_path / "fresh.db")
    moved = insert("A", -124)
    del moved["properties"]["height"]
    fresh.apply(batch("buildings", 1, moved, insert("C", -125), insert("kept", -121)))
    assert store.snapshot("buildings")["features"] == fresh.snapshot("buildings")["features"]
    assert store.snapshot("observations")["features"][0]["geometry"] == point(-122)
    assert store.snapshot("other")["features"][0]["geometry"] == point(-120)
    assert store.apply(batch("buildings", 3, {"op": "update", "id": "A", "properties": {"owner": "city"}}))[
        "affectedKeys"] == []
    assert store.snapshot("buildings")["features"] == fresh.snapshot("buildings")["features"]


def test_rollback_and_retry(tmp_path):
    path = tmp_path / "source.db"
    db = SourceHistory(path)
    db.apply(batch("assets", 1, insert("A", 1)))
    second = batch("assets", 2, insert("C", 3), {"op": "delete", "id": "A"})
    with sqlite3.connect(path) as con:
        con.execute("""CREATE TRIGGER interrupt BEFORE INSERT ON batches
                       BEGIN SELECT RAISE(ABORT, 'lost power'); END""")
    with pytest.raises(sqlite3.IntegrityError, match="lost power"):
        db.apply(second)
    with sqlite3.connect(path) as con:
        assert con.execute("SELECT count(*) FROM edits").fetchone()[0] == 1
        con.execute("DROP TRIGGER interrupt")
    assert SourceHistory(path).snapshot("assets")["revision"] == 1
    assert not db.apply(second)["replay"]
    assert db.apply(second)["replay"]


@pytest.mark.parametrize("fields,reason", [
    ({"complete": False}, "complete"), ({"count": 2}, "complete"),
    ({"revision": 3, "base": 2}, "gap"), ({"revision": 1, "base": 0}, "Conflicting"),
    ({"validFrom": "2026-12-31T00:00:00Z"}, "validity"),
    ({"dependencies": {"missing": 1}}, "dependency"),
    ({"partition": "east"}, "ownership"),
    ({"changes": [{"op": "delete", "id": "missing"}]}, "live ID"),
    ({"changes": [insert("X", 181)]}, "WGS 84"),
    ({"changes": [insert("X", 2), insert("X", 3)], "count": 2}, "Duplicate"),
])
def test_bad_deliveries_leave_head_unchanged(tmp_path, fields, reason):
    db = SourceHistory(tmp_path / "source.db")
    db.apply(batch("assets", 1, insert("A", 1)))
    next_batch = batch("assets", 2, {"op": "delete", "id": "A"})
    with pytest.raises(ValueError, match=reason):
        db.apply({**deepcopy(next_batch), **fields})
    assert db.snapshot("assets")["revision"] == 1
    db.apply(next_batch)
    assert db.snapshot("assets")["features"] == []
