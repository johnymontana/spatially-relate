"""A small offline edit exercise. Only Building.name and Building.geometry are editable."""

from contextlib import closing
from time import perf_counter
import json
import sqlite3
import subprocess

import geopandas as gpd
import pandas as pd
import pyarrow.parquet as pq
import pyogrio
import relate
from shapely.geometry import box, Polygon, MultiPolygon
from spatially_relate.exchange import digest, export_snapshot, staged

BIG = "9007199254740993"
LAYERS = {"Building": {"name": "text", "height": "number"}, "District": {"name": "text"}}
MANUAL = [
    {"key": "001", "source": BIG, "target": "west", "shift": "AM"},
    {"key": "002", "source": BIG, "target": "west", "shift": "PM"},
]


def seed():
    outer = box(0.001, 0.001, 0.004, 0.004)
    hole = box(0.002, 0.002, 0.003, 0.003)
    return {
        "Building": gpd.GeoDataFrame(
            {
                "key": [BIG, "007", "008", "009"],
                "name": ["École", "Depot", "Omitted", "Retired"],
                "height": [None, 0.0, 7.0, 8.0],
            },
            crs="EPSG:4326",
            geometry=[
                Polygon(outer.exterior, [hole.exterior]),
                MultiPolygon([box(0.011, 0.001, 0.012, 0.002), box(0.013, 0.003, 0.014, 0.004)]),
                box(0.005, 0.005, 0.006, 0.006),
                box(0.007, 0.007, 0.008, 0.008),
            ],
        ),
        "District": gpd.GeoDataFrame(
            {"key": ["west", "east"], "name": ["West", "East"]},
            geometry=[box(0, 0, 0.01, 0.01), box(0.01, 0, 0.02, 0.01)],
            crs="EPSG:4326",
        ),
    }


def write_graph(folder, frames, edition, manual):
    # Work only in a fresh directory. No operation changes the published edition.
    db = folder / "graph"
    for label, frame in frames.items():
        path = folder / (label + ".geojson")
        path.write_text(frame.to_json(drop_id=True), encoding="utf8")
        args = [
            "relate",
            "run",
            "geo-import",
            str(path),
            "--label",
            label,
            "--key",
            "key",
            "--json",
            "-d",
            str(db),
        ]
        report = json.loads(subprocess.check_output(args))
        if report["skipped"] or report["status"] != "complete" or report["rowsSent"] != len(frame):
            raise ValueError("Incomplete import")
    result = json.loads(
        subprocess.check_output(
            [
                "relate",
                "run",
                "geo-enrich",
                "--from",
                "Building",
                "--to",
                "District",
                "--predicate",
                "coveredBy",
                "--type",
                "IN_ZONE",
                "--json",
                "-d",
                str(db),
            ]
        )
    )
    if result["status"] != "complete" or result["skipped"]:
        raise ValueError("Incomplete refresh")
    with closing(relate.connect(str(db))) as conn:
        # User-approved assignments remain independent of the derived region join.
        row = conn.execute(
            """UNWIND $manual AS item
            MATCH (b:Building {key:item.source}) MATCH (d:District {key:item.target})
            MERGE (b)-[r:ASSIGNED {key:item.key}]->(d) SET r.shift=item.shift, r.owner='desk'
            RETURN count(r) AS n""",
            {"manual": manual},
        ).fetchone()
        if row["n"] != len(manual):
            raise ValueError("Resolve assignments on deleted endpoints before accepting")
        conn.execute("""MATCH (b:Building)-[r:IN_ZONE]->(d:District)
                     SET r.key='zone/'+b.key+'/'+d.key, r.owner='derived'""")
    with closing(relate.connect(str(db), read_only=True)) as conn:
        return export_snapshot(
            conn,
            folder / "exchange",
            edition=edition,
            layers=LAYERS,
            relationships=["ASSIGNED", "IN_ZONE"],
            edge_fields={"shift": "text", "owner": "text"},
        )


def validate(pack):
    meta = json.loads((pack / "manifest.json").read_text())
    if meta["schema"] != 1 or meta["layers"] != LAYERS:
        raise ValueError("Unknown exchange schema")
    for layer in [*LAYERS, "relationships"]:
        name = layer + ".parquet"
        if digest(pack / name) != meta["files"][name]["sha256"]:
            raise ValueError("Changed baseline")
    return meta


def package(pack, target):
    """Small review copy. This conversion materializes complete layers."""
    validate(pack)
    with staged(target) as tmp:
        gpkg = tmp / "review.gpkg"
        for layer in LAYERS:
            frame = gpd.read_parquet(pack / (layer + ".parquet")).to_crs(4326)
            pyogrio.write_dataframe(frame, gpkg, layer=layer, driver="GPKG", promote_to_multi=True)
        edges = pq.read_table(pack / "relationships.parquet").to_pandas()
        pyogrio.write_dataframe(edges, gpkg, layer="relationships", driver="GPKG")
        with closing(sqlite3.connect(gpkg)) as sql:
            sql.execute("PRAGMA wal_checkpoint(TRUNCATE)")
            sql.execute("PRAGMA journal_mode=DELETE")
            if sql.execute("PRAGMA integrity_check").fetchone() != ("ok",):
                raise ValueError("Corrupt GeoPackage")
        if any(tmp.glob("review.gpkg-*")):
            raise ValueError("Open sidecars")


def same(a, b):
    return (pd.isna(a) and pd.isna(b)) or a == b


def receive(pack, gpkg, target, *, base, edition, deleted=(), interrupt=False):
    """Edition-aware, omission-preserving import. Reject unknown keys and changed evidence."""
    info = validate(pack)
    if info["edition"] != base or not edition or edition == base:
        raise ValueError("Wrong base or repeated edition")
    if any(gpkg.parent.glob(gpkg.name + "-*")):
        raise ValueError("Checkpoint and close the source first")
    source = {
        label: gpd.read_parquet(pack / (label + ".parquet")).to_crs(4326).set_index("key")
        for label in LAYERS
    }
    original = pq.read_table(pack / "relationships.parquet").to_pandas()
    returned = pyogrio.read_dataframe(gpkg, layer="relationships")
    if set(returned.columns) != set(original.columns):
        raise ValueError("Unexpected evidence columns")

    def records(df):
        return sorted(
            tuple(None if pd.isna(v) else v for v in row)
            for row in df[list(original)].itertuples(index=False, name=None)
        )

    if records(returned) != records(original):
        raise ValueError("Reviewers cannot edit source or derived links")
    changes = {
        "base": base,
        "edition": edition,
        "modified": [],
        "deleted": sorted(deleted),
        "omitted": [],
    }
    for label, fields in LAYERS.items():
        frame = pyogrio.read_dataframe(gpkg, layer=label).set_index("key")
        old = source[label]
        if (
            frame.crs is None
            or frame.crs.to_epsg() != 4326
            or set(frame.columns) != {*fields, "geometry"}
        ):
            raise ValueError("Layer CRS or schema changed")
        if not frame.index.is_unique or set(frame.index) - set(old.index):
            raise ValueError("Unrecognized or duplicate keys")
        missing = set(old.index) - set(frame.index)
        if label == "Building":
            if not set(deleted) <= missing:
                raise ValueError("Only missing original building keys can be explicitly deleted")
            changes["omitted"] = sorted(missing - set(deleted))
            old.drop(index=list(deleted), inplace=True)
        elif missing:
            raise ValueError("Missing district")
        for identity, row in frame.iterrows():
            shape = row.geometry
            if (
                shape is None
                or shape.is_empty
                or not shape.is_valid
                or shape.geom_type not in {"Polygon", "MultiPolygon"}
            ):
                raise ValueError("Invalid review geometry")
            # The GeoPackage layer promotes simple polygons so it can also hold
            # multipart rows. Undo that promotion only for original singletons.
            if (
                old.at[identity, "geometry"].geom_type == "Polygon"
                and shape.geom_type == "MultiPolygon"
                and len(shape.geoms) == 1
            ):
                shape = shape.geoms[0]
            diff = [f for f in fields if not same(old.at[identity, f], row[f])]
            if not old.at[identity, "geometry"].equals(shape):
                diff.append("geometry")
            if diff:
                if label != "Building" or set(diff) - {"name", "geometry"}:
                    raise ValueError("Edit outside review ownership")
                changes["modified"].append({"key": identity, "fields": diff})
                for field in diff:
                    old.at[identity, field] = shape if field == "geometry" else row[field]
    manual = [
        {"key": r.key, "source": r.sourceKey, "target": r.targetKey, "shift": r.shift}
        for r in original.itertuples()
        if r.type == "ASSIGNED" and r.owner == "desk"
    ]
    with staged(target) as tmp:
        write_graph(tmp, {k: v.reset_index() for k, v in source.items()}, edition, manual)
        if interrupt:
            raise InterruptedError("Interrupted before publication")
        (tmp / "change.json").write_text(json.dumps(changes, indent=2) + "\n")
    return changes


def measure(root):
    def reopen_graph():
        with closing(relate.connect(str(root / "graph"), read_only=True)) as conn:
            return conn.execute("MATCH (b:Building) RETURN count(b) AS n").fetchone()["n"]

    def reopen_text():
        return len(json.loads((root / "Building.geojson").read_text())["features"])

    def reopen_gis():
        return pyogrio.read_info(root / "review/review.gpkg", layer="Building")["features"]

    from statistics import median

    for name, path, reopen in [
        ("graph", root / "graph", reopen_graph),
        ("GeoJSON", root, reopen_text),
        ("GPKG", root / "review", reopen_gis),
    ]:
        files = (
            list(path.glob("*.geojson"))
            if name == "GeoJSON"
            else [f for f in path.rglob("*") if f.is_file()]
        )
        if name == "GeoJSON":
            files.append(root / "relationships.json")
        samples = []
        for _ in range(7):
            start = perf_counter()
            assert reopen() == 4
            samples.append((perf_counter() - start) * 1000)
        print(
            name,
            sum(f.stat().st_size for f in files),
            "bytes,",
            round(median(samples), 3),
            "ms to reopen and count buildings",
        )


def build(root):
    with staged(root) as tmp:
        write_graph(tmp, seed(), "city-1", MANUAL)
        package(tmp / "exchange", tmp / "review")
        pq.read_table(tmp / "exchange/relationships.parquet").to_pandas().to_json(
            tmp / "relationships.json", orient="records"
        )
    measure(root)
