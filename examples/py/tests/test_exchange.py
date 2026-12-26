"""Protect the on-disk contract, without requiring QGIS or a hosted reader."""

import json
import sqlite3
import geopandas as gpd
import pyarrow.parquet as pq
import pytest
import relate

from spatially_relate.exchange import digest, export_snapshot

FIELDS = {"Building": {"height": "number", "tags": "text", "zero": "integer", "large": "text"}}
BIG = "9007199254740993"


def sample():
    conn = relate.connect(":memory:")
    conn.execute(
        """CREATE (a:Building {key:$id, srid:4326, large:9007199254740993,
        zero:0, tags:['outside','schema'], privateName:'excluded',
        geom:'POLYGON((0 0,2 0,2 2,0 2,0 0),(0.5 0.5,0.5 1,1 1,1 0.5,0.5 0.5))'}),
        (b:Building {key:'007', srid:4326, height:0.0,
        geom:'MULTIPOLYGON(((3 0,4 0,4 1,3 1,3 0)),((5 0,6 0,6 1,5 1,5 0)))'}),
        (a)-[:VISIT {key:'one',shift:'AM'}]->(b),
        (a)-[:VISIT {key:'two',shift:'PM'}]->(b),
        (b)-[:VISIT {key:'one',shift:'PM'}]->(a)""",
        {"id": BIG},
    )
    return conn


def dump(conn, path, **kw):
    return export_snapshot(
        conn,
        path,
        edition="field-1",
        layers=FIELDS,
        relationships=["VISIT"],
        edge_fields={"shift": "text"},
        page=1,
        **kw,
    )


def test_readers_and_endpoint_identity(tmp_path):
    path = tmp_path / "pack"
    result = dump(sample(), path)
    assert result == json.loads((path / "manifest.json").read_text())
    for name, item in result["files"].items():
        assert item["sha256"] == digest(path / name)
        assert item["maxArrowBytes"] <= result["bufferBytes"]
        assert pq.ParquetFile(path / name).num_row_groups == item["rows"]
    table = pq.read_table(path / "Building.parquet")
    assert "privateName" not in table.schema.names
    assert result["files"]["Building.parquet"]["losses"] == {
        "omitted.privateName": 1,
        "integer-to-text.large": 1,
        "unsupported-to-null.tags": 1,
    }
    geo = gpd.read_parquet(path / "Building.parquet").set_index("key")
    assert geo.crs.to_epsg() == 4326 or geo.crs.to_string() == "OGC:CRS84"
    assert len(geo.loc[BIG].geometry.interiors) == 1
    assert len(geo.loc["007"].geometry.geoms) == 2
    assert geo.loc[BIG, "large"] == BIG
    assert geo.loc[BIG, "zero"] == 0 and geo.loc["007", "height"] == 0
    assert geo.height.isna()[BIG]
    edges = pq.read_table(path / "relationships.parquet").to_pylist()
    assert {(e["sourceKey"], e["targetKey"], e["key"], e["shift"]) for e in edges} == {
        (BIG, "007", "one", "AM"),
        (BIG, "007", "two", "PM"),
        ("007", BIG, "one", "PM"),
    }
    assert all(
        e["sourceLabel"] == e["targetLabel"] == "Building" and e["direction"] == "forward"
        for e in edges
    )
    with pytest.raises(FileExistsError):
        dump(sample(), path)


def test_cancel_and_invalid_snapshot_leave_no_partial_output(tmp_path):
    ticks = iter(range(10))
    with pytest.raises(InterruptedError):
        dump(sample(), tmp_path / "stopped", cancelled=lambda: next(ticks) >= 4)
    for ix, statement, error in [
        (1, "CREATE (:Building {key:'007', srid:4326,geom:'POINT(1 2)'})", sqlite3.IntegrityError),
        (2, "MATCH (a:Building) SET a.frame='Indoor'", ValueError),
        (
            3,
            "CREATE (:Other {key:'third'})-[:VISIT {key:'three'}]->(:Building {key:'q',srid:4326,geom:'POINT(1 2)'})",
            ValueError,
        ),
        (4, "MATCH (a:Building) SET a.tags=$big", ValueError),
    ]:
        db = sample()
        db.execute(statement, {"big": "x" * 3000} if ix == 4 else {})
        with pytest.raises(error):
            dump(db, tmp_path / str(ix), buffer_bytes=1024)
    assert not list(tmp_path.iterdir())
    with pytest.raises(ValueError):
        export_snapshot(sample(), tmp_path / "bad", edition="bad", layers={"Bad name": {}})
