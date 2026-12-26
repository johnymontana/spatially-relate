"""Generate, edit and check an isolated GIS project. Refuse to reuse a release path."""

from argparse import ArgumentParser
from contextlib import closing
import os
from pathlib import Path
import shutil
import sqlite3
import subprocess

import geopandas as gpd
import pyarrow.parquet as pq
import pyogrio
from spatially_relate.exchange import digest
from project import BIG, build, receive, seed, validate


def duckdb_control(pack):
    import duckdb

    with closing(duckdb.connect(config={"autoinstall_known_extensions": False})) as db:
        db.execute("LOAD spatial")
        for label in ("Building", "District", "relationships"):
            db.read_parquet(str(pack / (label + ".parquet"))).create_view(label)
        assert "OGC:CRS84" in str(db.execute("DESCRIBE Building").fetchall())
        rows = db.execute("""SELECT key, height, ST_NumGeometries(geometry), ST_NumInteriorRings(geometry)
            FROM Building ORDER BY key""").fetchall()
        assert rows[0] == ("007", 0.0, 2, None) and rows[-1] == (BIG, None, 1, 1)
        assert db.execute("""SELECT r.key,b.key,d.key,r.shift FROM relationships r
            JOIN Building b ON r.sourceLabel='Building' AND b.key=r.sourceKey
            JOIN District d ON r.targetLabel='District' AND d.key=r.targetKey
            WHERE r.direction='forward' AND r.type='ASSIGNED' ORDER BY r.key""").fetchall() == [
            ("001", BIG, "west", "AM"),
            ("002", BIG, "west", "PM"),
        ]
        print(
            "DuckDB Spatial",
            duckdb.__version__,
            "verified CRS, geometry, height, IDs and multiedges",
        )


def edit_copy(source, dest):
    """Exercise the same review with GDAL on CI hosts without the QGIS runtime."""
    shutil.copytree(source, dest)
    file = dest / "review.gpkg"
    frame = pyogrio.read_dataframe(file, layer="Building").set_index("key").drop(["008", "009"])
    frame.at[BIG, "geometry"] = frame.geometry.translate(0.01, 0).loc[BIG]
    frame.at[BIG, "name"] = "École Est"
    pyogrio.write_dataframe(frame.reset_index(), file, layer="Building", driver="GPKG")


def replay(folder, qgis, duckdb):
    folder.mkdir()
    original = folder / "baseline"
    build(original)
    pack = original / "exchange"
    validate(pack)
    if duckdb:
        duckdb_control(pack)
    reference = gpd.read_parquet(pack / "Building.parquet").set_index("key")
    for row in seed()["Building"].itertuples():
        assert reference.loc[row.key].geometry.equals(row.geometry)
    edited = folder / "edited"
    if qgis:
        subprocess.run(
            [
                qgis,
                Path(__file__).with_name("qgis_review.py"),
                original / "review",
                "--exercise",
                edited,
            ],
            check=True,
            env={**os.environ, "QT_QPA_PLATFORM": "offscreen"},
        )
    else:
        edit_copy(original / "review", edited)
    file = edited / "review.gpkg"
    before = digest(pack / "manifest.json")
    context = {"base": "city-1", "edition": "city-2", "deleted": ["009"]}
    try:
        receive(pack, file, folder / "next", **context, interrupt=True)
    except InterruptedError:
        pass
    else:
        raise AssertionError("Interrupt did not fire")
    assert not (folder / "next").exists()
    assert digest(pack / "manifest.json") == before
    validate(pack)
    change = receive(pack, file, folder / "next", **context)
    assert change["omitted"] == ["008"] and change["deleted"] == ["009"]
    assert change["modified"] == [{"key": BIG, "fields": ["name", "geometry"]}]
    nxt = folder / "next/exchange"
    assert validate(nxt)["edition"] == "city-2"
    current = gpd.read_parquet(nxt / "Building.parquet").set_index("key")
    assert set(current.index) == {BIG, "007", "008"} and current.at[BIG, "name"] == "École Est"
    assert current.at[BIG, "geometry"].equals_exact(
        reference.geometry.translate(0.01, 0).loc[BIG], 1e-7, normalize=True
    )
    links = pq.read_table(nxt / "relationships.parquet").to_pylist()
    assert len(links) == 5 and all(v["direction"] == "forward" for v in links)
    assert {(v["type"], v["key"], v["targetKey"]) for v in links if v["sourceKey"] == BIG} == {
        ("ASSIGNED", "001", "west"),
        ("ASSIGNED", "002", "west"),
        ("IN_ZONE", "zone/" + BIG + "/east", "east"),
    }
    scratch = folder / "out-of-policy.gpkg"
    shutil.copyfile(file, scratch)
    with closing(sqlite3.connect(scratch)) as conn:
        conn.execute("UPDATE relationships SET owner='reviewer'")
        conn.commit()
    for candidate, options in [
        (scratch, context),
        (file, {**context, "base": "other"}),
        (file, {**context, "deleted": ["007"]}),
    ]:
        try:
            receive(pack, candidate, folder / "rejected", **options)
        except ValueError:
            assert not (folder / "rejected").exists()
        else:
            raise AssertionError("Accepted an invalid edit")
    print("Verified interruption, ownership, stable IDs, exclusions and refreshed directed links")


if __name__ == "__main__":
    parser = ArgumentParser()
    parser.add_argument("folder", type=Path)
    parser.add_argument("--qgis-python", help="Python interpreter with the QGIS bindings")
    parser.add_argument(
        "--duckdb", action="store_true", help="Require an already installed spatial extension"
    )
    args = parser.parse_args()
    replay(args.folder.resolve(), args.qgis_python, args.duckdb)
