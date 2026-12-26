"""Tests for dump_pack.py: build a store, dump it, load the pack, compare.

``load_pack`` below is the Python twin of the app's loader
(``web/src/store/pack.ts``): the manifest alone says how each part loads.
"""

import datetime
import gzip
import json
import os
import subprocess
import sys

import pytest

import relate

import dump_pack

REPO_ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
FIXTURE_PACK = os.path.join(REPO_ROOT, "web", "public", "stores", "fixtures")
HERE = os.path.dirname(os.path.abspath(__file__))


def _rebuilds(part, target, source):
    items = []
    for name, crs in part["points"].items():
        v = "{}.`{}`".format(source, name)
        xy = (
            "longitude: {0}[0], latitude: {0}[1]".format(v)
            if crs.startswith("wgs-84")
            else "x: {0}[0], y: {0}[1]".format(v)
        )
        if crs.endswith("-3d"):
            xy += ", {}: {}[2]".format("height" if crs.startswith("wgs-84") else "z", v)
        items.append(
            "{}.`{}` = CASE WHEN {} IS NULL THEN null ELSE point({{{}}}) END".format(target, name, v, xy)
        )
    for name, kind in part["temporals"].items():
        v = "{}.`{}`".format(source, name)
        items.append(
            "{}.`{}` = CASE WHEN {} IS NULL THEN null ELSE {}({}) END".format(target, name, v, kind, v)
        )
    return "".join(", " + i for i in items)


def _rows(pack_dir, part):
    path = os.path.join(pack_dir, part["file"])
    opener = gzip.open if path.endswith(".gz") else open
    with opener(path, "rt", encoding="utf-8") as f:
        return [json.loads(line) for line in f if line.strip()]


def load_pack(pack_dir):
    """Load a pack into a fresh in-memory store, part by part."""
    with open(os.path.join(pack_dir, "manifest.json"), encoding="utf-8") as f:
        manifest = json.load(f)
    assert manifest["format"] == dump_pack.FORMAT
    conn = relate.connect(":memory:")
    try:
        for part in manifest["parts"]:
            rows = _rows(pack_dir, part)
            assert len(rows) == part["count"], part["id"]
            if part["kind"] == "node":
                labels = "".join(":`{}`".format(l) for l in part["labels"])
                stmt = "UNWIND $rows AS row CREATE (n{}) SET n = row{}".format(
                    labels, _rebuilds(part, "n", "row")
                )
            else:
                stmt = (
                    "UNWIND $rows AS row MATCH (a:`{}` {{key: row.a}}) MATCH (b:`{}` {{key: row.b}}) "
                    "CREATE (a)-[r:`{}`]->(b) SET r = row.p{}"
                ).format(part["from"], part["to"], part["type"], _rebuilds(part, "r", "row.p"))
            conn.execute(stmt, {"rows": rows})
    except Exception:
        conn.close()
        raise
    return conn, manifest


def build_sample_store(store_dir):
    """A small convention-shaped store: point, list and datetime properties,
    a node with two labels, and a relationship with properties."""
    conn = relate.connect(store_dir)
    try:
        conn.execute(
            "CREATE (:Building {key: 'b1', name: 'Pioneer Tower', floors: 42,"
            " loc: point({longitude: -122.678, latitude: 45.518}),"
            " tags: ['office', 'historic'],"
            " opened: datetime('1914-05-01T12:00:00Z'), srid: 4326})"
        )
        conn.execute(
            "CREATE (:Poi {key: 'poi-powells-city-of-books', name: \"Powell's City of Books\","
            " kind: 'shop', loc: point({longitude: -122.6815, latitude: 45.5231}),"
            " visited: datetime('2024-05-01T10:30:00+00:00'), srid: 4326})"
        )
        conn.execute("CREATE (:Poi {key: 'poi-nowhere', name: 'No location'})")
        conn.execute(
            "CREATE (:Junction:Connector {key: 'j1', loc: point({longitude: -122.68, latitude: 45.52})})"
        )
        conn.execute(
            "MATCH (a:Building {key: 'b1'}), (b:Poi {key: 'poi-powells-city-of-books'})"
            " CREATE (a)-[:NEAR {distanceM: 120.5}]->(b)"
        )
        conn.execute(
            "MATCH (a:Building {key: 'b1'}), (b:Junction {key: 'j1'})"
            " CREATE (a)-[:NEAREST_NODE {distanceM: 12.0}]->(b)"
        )
    finally:
        conn.close()


def test_cli_dump_and_load_round_trip(tmp_path):
    store_dir = str(tmp_path / "store")
    build_sample_store(store_dir)

    out = str(tmp_path / "pack")
    result = subprocess.run(
        [sys.executable, "dump_pack.py", store_dir, out],
        cwd=HERE,
        capture_output=True,
        text=True,
    )
    assert result.returncode == 0, result.stderr

    conn, manifest = load_pack(out)
    try:
        assert manifest["nodes"] == 4
        assert manifest["relationships"] == 2
        assert conn.execute("MATCH (n) RETURN count(n) AS c").single()["c"] == 4
        assert conn.execute("MATCH ()-[r]->() RETURN count(r) AS c").single()["c"] == 2

        b1 = conn.execute("MATCH (n:Building {key: 'b1'}) RETURN n AS n").single()["n"]
        assert b1["name"] == "Pioneer Tower"
        assert b1["floors"] == 42
        assert b1["loc"].srid == 4326
        assert b1["loc"].longitude == pytest.approx(-122.678)
        assert b1["loc"].latitude == pytest.approx(45.518)
        assert b1["tags"] == ["office", "historic"]
        assert b1["opened"] == datetime.datetime(1914, 5, 1, 12, 0, tzinfo=datetime.timezone.utc)

        poi = conn.execute(
            "MATCH (n:Poi {key: 'poi-powells-city-of-books'}) RETURN n AS n"
        ).single()["n"]
        assert poi["name"] == "Powell's City of Books"
        # A point (or a temporal) missing from one row stays missing.
        nowhere = conn.execute("MATCH (n:Poi {key: 'poi-nowhere'}) RETURN n AS n").single()["n"]
        assert dict(nowhere.properties).get("loc") is None

        near = conn.execute(
            "MATCH (:Building {key: 'b1'})-[r:NEAR]->(:Poi) RETURN r AS r"
        ).single()["r"]
        assert near["distanceM"] == pytest.approx(120.5)
        # Both labels of a two-label node survive.
        assert (
            conn.execute("MATCH (n:Junction:Connector {key: 'j1'}) RETURN count(n) AS c").single()["c"]
            == 1
        )
    finally:
        conn.close()


def test_the_manifest_describes_each_part(tmp_path):
    store_dir = str(tmp_path / "store")
    build_sample_store(store_dir)
    manifest = dump_pack.dump(store_dir, str(tmp_path / "pack"))
    parts = {p["id"]: p for p in manifest["parts"]}
    assert set(parts) == {
        "n:Building",
        "n:Connector:Junction",
        "n:Poi",
        "r:Building-NEAR-Poi",
        "r:Building-NEAREST_NODE-Connector",
    }
    building = parts["n:Building"]
    assert building["points"] == {"loc": "wgs-84"}
    assert building["temporals"] == {"opened": "datetime"}
    assert building["located"] == 1
    assert building["properties"] == ["floors", "key", "loc", "name", "opened", "srid", "tags"]
    assert parts["r:Building-NEAR-Poi"]["properties"] == ["distanceM"]
    assert parts["n:Poi"]["count"] == 2
    assert parts["n:Poi"]["located"] == 1
    # A two-label node is matched on its first label, sorted.
    nearest = parts["r:Building-NEAREST_NODE-Connector"]
    assert nearest["needs"] == ["n:Building", "n:Connector:Junction"]
    assert nearest["drawable"] is True
    assert nearest["withGeom"] == 0
    # Nodes come before the relationships that need them.
    kinds = [p["kind"] for p in manifest["parts"]]
    assert kinds == sorted(kinds)
    assert manifest["bytes"] == sum(p["bytes"] for p in manifest["parts"])


def test_a_rebuild_gives_the_same_bytes(tmp_path):
    store_dir = str(tmp_path / "store")
    build_sample_store(store_dir)
    dump_pack.dump(store_dir, str(tmp_path / "one"))
    dump_pack.dump(store_dir, str(tmp_path / "two"))
    names = sorted(os.listdir(tmp_path / "one"))
    assert names == sorted(os.listdir(tmp_path / "two"))
    for name in names:
        with open(tmp_path / "one" / name, "rb") as a, open(tmp_path / "two" / name, "rb") as b:
            assert a.read() == b.read(), name


def test_plain_parts_are_readable_json_lines(tmp_path):
    store_dir = str(tmp_path / "store")
    build_sample_store(store_dir)
    manifest = dump_pack.dump(store_dir, str(tmp_path / "pack"), plain=True)
    building = next(p for p in manifest["parts"] if p["id"] == "n:Building")
    assert building["file"] == "n-Building.jsonl"
    with open(tmp_path / "pack" / building["file"], encoding="utf-8") as f:
        row = json.loads(f.readline())
    assert row["key"] == "b1"
    assert row["loc"] == [-122.678, 45.518]
    conn, _ = load_pack(str(tmp_path / "pack"))
    conn.close()


# One node with every kind of temporal, three of them beyond the stdlib types.
_TEMPORALS = (
    "nanos: datetime('2026-11-24T04:20:01.123456789Z'),"
    " zoned: datetime('2026-11-24T04:20:01.5+01:00[Europe/Paris]'),"
    " micros: datetime('2026-11-24T04:20:01.123456Z'),"
    " local: localdatetime('2026-11-24T04:20:01.123456789'),"
    " localCoarse: localdatetime('2026-11-24T04:20:01.5'),"
    " day: date('2026-11-24'),"
    " clock: time('04:20:01.123456789+02:00'),"
    " wallClock: localtime('04:20:01.5')"
)
_CREATE_TEMPORALS = "CREATE (:Run {key: 'r1', " + _TEMPORALS + "})"
# Each stored value against the same expression, evaluated by the engine.
_COMPARE_TEMPORALS = (
    "MATCH (r:Run {key: 'r1'}) WITH r, {" + _TEMPORALS + "} AS want "
    "RETURN [k IN keys(want) WHERE r[k] IS NULL OR r[k] <> want[k]] AS different, size(keys(want)) AS checked"
)


def test_temporals_the_stdlib_cannot_hold_round_trip(tmp_path):
    """A run record written on Linux has a nanosecond timestamp, which
    relate-db returns as its own ``Temporal`` and not as a ``datetime``. The
    pack keeps every digit, a named zone, and which values have no zone."""
    store_dir = str(tmp_path / "store")
    conn = relate.connect(store_dir)
    try:
        conn.execute(_CREATE_TEMPORALS)
        # A property that is a Temporal in one row and a datetime in the next.
        conn.execute("CREATE (:Run {key: 'r2', nanos: datetime('2026-11-24T04:20:02Z')})")
        assert isinstance(conn.execute("MATCH (r:Run {key: 'r1'}) RETURN r.nanos AS t").single()["t"], relate.Temporal)
    finally:
        conn.close()

    manifest = dump_pack.dump(store_dir, str(tmp_path / "pack"), plain=True)
    part = {p["id"]: p for p in manifest["parts"]}["n:Run"]
    assert part["temporals"] == {
        "clock": "time",
        "day": "date",
        "local": "localdatetime",
        "localCoarse": "localdatetime",
        "micros": "datetime",
        "nanos": "datetime",
        "wallClock": "localtime",
        "zoned": "datetime",
    }
    assert set(part["temporals"].values()) <= set(dump_pack.TEMPORAL_KINDS)

    loaded, _ = load_pack(str(tmp_path / "pack"))
    try:
        row = loaded.execute(_COMPARE_TEMPORALS).single()
        assert row["checked"] == 8
        assert row["different"] == []
        assert loaded.execute(
            "MATCH (r:Run {key: 'r2'}) RETURN r.nanos = datetime('2026-11-24T04:20:02Z') AS same"
        ).single()["same"] is True
    finally:
        loaded.close()


def test_dump_refuses_node_without_key(tmp_path):
    store_dir = str(tmp_path / "store")
    conn = relate.connect(store_dir)
    try:
        conn.execute("CREATE (:Anonymous {name: 'no key here'})")
    finally:
        conn.close()

    with pytest.raises(dump_pack.DumpError, match="no string `key`"):
        dump_pack.dump(store_dir, str(tmp_path / "pack"))


def test_rewrite_path_rewrites_run_record_strings(tmp_path):
    """--rewrite-path replaces path prefixes in the dumped GeoImportRun
    records' string properties (args, source, message) — and nowhere else."""
    store_dir = str(tmp_path / "store")
    conn = relate.connect(store_dir)
    try:
        conn.execute(
            "CREATE (:GeoImportRun {key: 'run-1',"
            " args: '{\"FILE\": \"/Users/me/repo/fixtures/d.csv\"}',"
            " source: '/Users/me/repo/fixtures/d.csv',"
            " message: 'merged 4 features from /Users/me/repo/fixtures/d.csv',"
            " status: 'complete'})"
        )
        conn.execute("CREATE (:Building {key: 'b1', name: '/Users/me/repo/fixtures/d.csv'})")
    finally:
        conn.close()

    out = str(tmp_path / "pack")
    result = subprocess.run(
        [
            sys.executable, "dump_pack.py", store_dir, out, "--plain",
            "--rewrite-path", "/Users/me/repo=.",
            "--rewrite-path", "/Users/me/other=.",
        ],
        cwd=HERE,
        capture_output=True,
        text=True,
    )
    assert result.returncode == 0, result.stderr

    with open(os.path.join(out, "n-GeoImportRun.jsonl"), encoding="utf-8") as f:
        assert "/Users/me" not in f.read()

    conn, _ = load_pack(out)
    try:
        run = conn.execute("MATCH (n:GeoImportRun {key: 'run-1'}) RETURN n AS n").single()["n"]
        assert run["source"] == "./fixtures/d.csv"
        assert run["args"] == '{"FILE": "./fixtures/d.csv"}'
        assert run["message"] == "merged 4 features from ./fixtures/d.csv"
        assert run["status"] == "complete"
        # Non-run nodes keep their strings verbatim.
        b1 = conn.execute("MATCH (n:Building {key: 'b1'}) RETURN n AS n").single()["n"]
        assert b1["name"] == "/Users/me/repo/fixtures/d.csv"
    finally:
        conn.close()


def test_committed_fixture_pack_loads():
    """The committed app fixture pack loads into an empty store.

    The pack is dumped from the store `build_data.sh fixtures` builds (the
    synthetic Overture fixtures plus the downtown GeoJSON/CSV imports, with
    their run records), so the counts below cover the whole canonical store.
    """
    conn, manifest = load_pack(FIXTURE_PACK)
    try:
        assert conn.execute("MATCH (n) RETURN count(n) AS c").single()["c"] == manifest["nodes"]
        assert conn.execute("MATCH (n:Building) RETURN count(n) AS c").single()["c"] == 10
        assert conn.execute("MATCH (n:Zone) RETURN count(n) AS c").single()["c"] == 2
        assert conn.execute("MATCH (n:Poi) RETURN count(n) AS c").single()["c"] == 4
        assert conn.execute("MATCH (n:Place) RETURN count(n) AS c").single()["c"] == 10
        assert conn.execute("MATCH ()-[r:WITHIN]->() RETURN count(r) AS c").single()["c"] == 6

        # Spot-check one relationship and one point property against the
        # committed fixtures/ data.
        assert (
            conn.execute(
                "MATCH (:Building {key: 'b1'})-[:WITHIN]->(:Zone {key: 'z-cx'}) RETURN count(*) AS c"
            ).single()["c"]
            == 1
        )
        b1 = conn.execute("MATCH (n:Building {key: 'b1'}) RETURN n AS n").single()["n"]
        assert b1["loc"].longitude == pytest.approx(-122.6775)
        assert b1["loc"].latitude == pytest.approx(45.5185)
        assert b1["geom"].startswith("POLYGON((")
        assert b1["bbox"] == [-122.678, 45.518, -122.677, 45.519]
    finally:
        conn.close()


def test_timetable_distinguishes_source_windows_and_failed_builds(tmp_path):
    from spatially_relate.timetable import coverage, describe, read_coverage

    args = json.dumps({"date": "20270113", "max-trips": 1})
    run = dict(tool="gtfs-to-graph", status="complete", key="run", args=args)
    trips = [dict(key="a", routeKey="1"), dict(key="b", routeKey="2")]
    calls = [dict(key=f"a/{i}", tripKey="a", routeKey="1") for i in range(10)]
    assert coverage([], [], []) is None
    assert coverage([], [], [run])["state"] == "empty"
    assert coverage(trips[:1], calls, [run])["state"] == "complete"
    assert coverage(trips[:1], calls, [dict(run, status="capacity")])["state"] == "interrupted"
    assert coverage(trips, calls, [run])["state"] == "partial"
    assert coverage(trips, calls, [dict(run, status="failed")])["state"] == "interrupted"
    assert coverage(trips[:1], calls, [dict(run, skipped=1)])["state"] == "interrupted"
    bad = dict(run, status="failed", args='{"date":"bad"}')
    assert coverage([], [], [bad])["state"] == "interrupted"
    run["status"] = "window"
    db = str(tmp_path / "pdx")
    conn = relate.connect(db)
    for label, rows in [("Trip", trips), ("StopTime", calls), ("GeoImportRun", [run])]:
        conn.execute(f"UNWIND $rows AS row CREATE (n:{label}) SET n = row", {"rows": rows})
    measured = read_coverage(conn)
    conn.close()
    archive = tmp_path / "feed.zip"
    archive.write_bytes(b"test feed")
    built = dump_pack.dump(db, str(tmp_path / "pack"), gtfs_feed=archive)["timetable"]
    assert len(built.pop("feedSha256")) == 64
    assert built == measured
    assert built["state"] == "partial"
    assert built["date"] == "2027-01-13" and built["cap"] == 1 and built["calls"] == 10
    assert built["byRoute"]["2"] == {"trips": 1, "timedTrips": 0}
    assert "1/2 trips and 1/2 route keys" in describe(built)


def test_equal_size_edit_changes_snapshot(tmp_path):
    path = str(tmp_path / "store")
    build_sample_store(path)
    before = dump_pack.dump(path, str(tmp_path / "before"), plain=True)
    conn = relate.connect(path)
    try:
        conn.execute("MATCH (b:Building) SET b.floors = 43")
    finally:
        conn.close()
    after = dump_pack.dump(path, str(tmp_path / "after"), plain=True)
    assert before["bytes"] == after["bytes"]
    assert before["revision"] != after["revision"]
    assert all(p["decodedBytes"] == p["bytes"] for p in after["parts"])
    assert all(len(p["sha256"]) == 64 for p in after["parts"])


def test_conflation_includes_the_osm_road_network(tmp_path):
    # osm-to-graph imports streets even though the story only matches POIs.
    db = str(tmp_path / "conflation")
    target = tmp_path / "pack"
    conn = relate.connect(db)
    try:
        conn.execute("CREATE (:Junction {key:'a'})-[:SEGMENT]->(:Junction {key:'b'})")
        conn.execute("CREATE (:OsmPoi {key:'osm'})-[:CANDIDATE]->(:Place {key:'place'})")
    finally:
        conn.close()

    dump_pack.dump(db, str(target), curated=True)
    original = (target / "manifest.json").read_bytes()
    info = json.loads(original)["credits"]
    assert set(info["sources"]) == {"oregon", "places"}
    assert info["layers"] == {
        "Junction": ["oregon"],
        "SEGMENT": ["oregon"],
        "OsmPoi": ["oregon"],
        "Place": ["places"],
        "CANDIDATE": ["oregon", "places"],
    }

    conn = relate.connect(db)
    try:
        conn.execute("CREATE (:Unattributed {key:'new'})")
    finally:
        conn.close()
    with pytest.raises(KeyError, match="conflation.*Unattributed"):
        dump_pack.dump(db, str(target), curated=True)
    assert (target / "manifest.json").read_bytes() == original
