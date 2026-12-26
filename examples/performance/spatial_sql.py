"""DuckDB Spatial control. Preinstall the extension once outside the measurement."""
from contextlib import contextmanager
import json
import math
from pathlib import Path
import sys
from time import perf_counter_ns

import duckdb

folder = Path(sys.argv[1])
meta = json.loads((folder / "plan.json").read_text())
ms, sizes = {}, {}
db_path = folder / "control.duckdb"


@contextmanager
def measure(name):
    start = perf_counter_ns()
    yield
    ms[name] = (perf_counter_ns() - start) / 1e6


def open_db():
    db = duckdb.connect(str(db_path), config={"threads": 1, "autoinstall_known_extensions": False})
    db.execute("LOAD spatial")
    return db


def create_sources(name, prefix):
    with measure(prefix + "sites"):
        db.execute("""CREATE TABLE sites AS SELECT id, ST_Point(x,y) AS geom
                      FROM read_csv(?,types={'id':'VARCHAR'})""", [str(folder / name)])
        db.execute("CREATE UNIQUE INDEX ids ON sites(id)")
        db.execute("CREATE INDEX locations ON sites USING RTREE (geom)")
    with measure(prefix + "yards"):
        db.execute("""CREATE TABLE yards AS SELECT id, ST_GeomFromText(wkt) AS geom
                      FROM read_csv(?)""", [str(folder / "yards.csv")])
        db.execute("CREATE INDEX yard_shapes ON yards USING RTREE (geom)")


# OFFSET 0 keeps the inequality out of the distance join. In DuckDB
# 2.0.1 pushing it into ON changes the spatial join to a nested loop.
join_sql = """WITH candidates AS MATERIALIZED (
        SELECT a.id AS origin, b.id AS k, ST_Distance(a.geom,b.geom) AS d
        FROM sites a JOIN sites b ON ST_DWithin(a.geom,b.geom,11) OFFSET 0)
    SELECT * FROM candidates WHERE origin <> k"""


def materialize(prefix):
    plan = db.execute("EXPLAIN " + join_sql).fetchone()[1]
    if "Spatial Join" not in plan and "SPATIAL_JOIN" not in plan:
        raise RuntimeError(f"Distance query did not use a spatial join. Plan was {plan}")
    with measure(prefix+"near"):
        db.execute("CREATE TABLE near AS " + join_sql)
        db.execute("CREATE INDEX origins ON near(origin)")
    with measure(prefix+"within"):
        db.execute("""CREATE TABLE membership AS SELECT s.id AS k,y.id AS z
               FROM sites s JOIN yards y ON ST_Within(s.geom,y.geom)""")
        db.execute("CREATE UNIQUE INDEX members ON membership(k)")


direct = """SELECT p.id AS k, ST_Distance(s.geom,p.geom) AS d
            FROM sites s JOIN sites p ON ST_DWithin(s.geom,p.geom,11)
            WHERE s.id=? AND s.id <> p.id ORDER BY k"""
queries = {
    "point": direct,
    "linked": "SELECT k,d FROM near WHERE origin=? ORDER BY k",
    "inspection": "SELECT k,d,z FROM near JOIN membership USING(k) WHERE origin=? ORDER BY k",
    "directInspection": """SELECT p.id AS k, ST_Distance(s.geom,p.geom) AS d, y.id AS z
              FROM sites s JOIN sites p ON ST_DWithin(s.geom,p.geom,11)
              JOIN yards y ON ST_Within(p.geom,y.geom)
              WHERE s.id=? AND s.id <> p.id ORDER BY k""",
}


def verify(edition):
    expected = meta["checks"][edition]
    assert db.execute("SELECT count(*) FROM near").fetchone()[0] == 2 * expected["pairs"]
    assert db.execute("SELECT count(*) FROM membership").fetchone()[0] == meta["size"]
    for origin, correct in expected["answers"].items():
        for name, sql in queries.items():
            rows = db.execute(sql, [origin]).fetchall()
            assert [r[0] for r in rows] == [r["k"] for r in correct], (origin, name)
            for row, item in zip(rows, correct):
                assert math.isclose(row[1], item["d"], rel_tol=0, abs_tol=1e-7)
                if len(row) == 3:
                    assert row[2] == item["z"]


with measure("open"):
    db = open_db()
create_sources("sites.csv", "")
with measure("checkpointSources"):
    db.execute("CHECKPOINT")
    sizes["sources"] = db_path.stat().st_size
materialize("")
with measure("checkpointLinks"):
    db.execute("CHECKPOINT")
    sizes["withLinks"] = db_path.stat().st_size
verify("base")
samples = {name: [] for name in queries}
for i, origin in enumerate(meta["probes"]):
    for name in (list(queries) if i % 2 else reversed(queries)):
        start = perf_counter_ns()
        rows = db.execute(queries[name], [origin]).fetchall()
        if i >= 5:
            samples[name].append((perf_counter_ns() - start) / 1e6)
        assert [row[0] for row in rows] == [row["k"] for row in meta["checks"]["base"]["answers"][origin]]
with measure("export"):
    path = folder / "sql.csv"
    db.execute("COPY (SELECT id, ST_AsText(geom) AS geom FROM sites) TO ? (FORMAT CSV)", [str(path)])
    sizes["export"] = path.stat().st_size
with measure("editSites"):
    db.execute("""UPDATE sites SET geom=ST_Point(e.x,e.y)
        FROM read_csv(?,types={'id':'VARCHAR'}) e WHERE sites.id=e.id""",
        [str(folder / "edits.csv")])
with measure("refresh"):
    db.execute("DROP TABLE near")
    db.execute("DROP TABLE membership")
    materialize("edit_")
verify("edited")
with measure("replace_open"):
    db.close()
    db = duckdb.connect(str(folder / "replacement.duckdb"), config={"threads":1, "autoinstall_known_extensions":False})
    db.execute("LOAD spatial")
create_sources("replacement.csv", "replace_")
materialize("replace_")
verify("edited")
db.close()
with measure("reopen"):
    db = open_db()
    assert db.execute("SELECT count(*) FROM sites").fetchone()[0] == meta["size"]
db.close()
(folder / "sql.json").write_text(json.dumps(dict(ms=ms, bytes=sizes, samples=samples, version=duckdb.__version__, join="spatial")))
