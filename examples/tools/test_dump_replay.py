"""Tests for dump_replay.py: build a store, dump it, replay it, compare."""

import datetime
import os
import subprocess
import sys

import pytest

import relate

import dump_replay

REPO_ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
FIXTURE_SCRIPT = os.path.join(REPO_ROOT, "examples", "app", "public", "stores", "fixtures.cypher")


def statements(path):
    """The dumped script's statements: one per line, terminated with ``;``."""
    stmts = []
    with open(path, encoding="utf-8") as f:
        for line in f:
            line = line.rstrip()
            if not line or line.startswith("//"):
                continue
            assert line.endswith(";"), line
            stmts.append(line[:-1])
    return stmts


def replay(path):
    """Replay a dumped script into a fresh in-memory store."""
    conn = relate.connect(":memory:")
    try:
        for stmt in statements(path):
            conn.execute(stmt)
    except Exception:
        conn.close()
        raise
    return conn


def build_sample_store(store_dir):
    """A small convention-shaped store: point, list and datetime properties."""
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
        conn.execute(
            "MATCH (a:Building {key: 'b1'}), (b:Poi {key: 'poi-powells-city-of-books'})"
            " CREATE (a)-[:NEAR {distanceM: 120.5}]->(b)"
        )
    finally:
        conn.close()


def test_cli_dump_and_replay_round_trip(tmp_path):
    store_dir = str(tmp_path / "store")
    build_sample_store(store_dir)

    out = str(tmp_path / "replay.cypher")
    result = subprocess.run(
        [sys.executable, "dump_replay.py", store_dir, out],
        cwd=os.path.dirname(os.path.abspath(__file__)),
        capture_output=True,
        text=True,
    )
    assert result.returncode == 0, result.stderr

    conn = replay(out)
    try:
        assert conn.execute("MATCH (n) RETURN count(n) AS c").single()["c"] == 2
        assert conn.execute("MATCH ()-[r]->() RETURN count(r) AS c").single()["c"] == 1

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

        near = conn.execute(
            "MATCH (:Building {key: 'b1'})-[r:NEAR]->(:Poi) RETURN r AS r"
        ).single()["r"]
        assert near["distanceM"] == pytest.approx(120.5)
    finally:
        conn.close()


def test_dump_refuses_node_without_key(tmp_path):
    store_dir = str(tmp_path / "store")
    conn = relate.connect(store_dir)
    try:
        conn.execute("CREATE (:Anonymous {name: 'no key here'})")
    finally:
        conn.close()

    with pytest.raises(dump_replay.DumpError, match="no string `key`"):
        dump_replay.dump(store_dir, str(tmp_path / "replay.cypher"))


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
        conn.execute(
            "CREATE (:Building {key: 'b1',"
            " name: '/Users/me/repo/fixtures/d.csv'})"
        )
    finally:
        conn.close()

    out = str(tmp_path / "replay.cypher")
    result = subprocess.run(
        [
            sys.executable, "dump_replay.py", store_dir, out,
            "--rewrite-path", "/Users/me/repo=.",
            "--rewrite-path", "/Users/me/other=.",
        ],
        cwd=os.path.dirname(os.path.abspath(__file__)),
        capture_output=True,
        text=True,
    )
    assert result.returncode == 0, result.stderr

    with open(out, encoding="utf-8") as f:
        text = f.read()
    run_stmt = next(l for l in text.splitlines() if ":GeoImportRun" in l)
    assert "/Users/me" not in run_stmt
    assert "source: './fixtures/d.csv'" in text
    assert "'./fixtures/d.csv'" in text

    conn = replay(out)
    try:
        run = conn.execute(
            "MATCH (n:GeoImportRun {key: 'run-1'}) RETURN n AS n"
        ).single()["n"]
        assert run["source"] == "./fixtures/d.csv"
        assert run["args"] == '{"FILE": "./fixtures/d.csv"}'
        assert run["message"] == "merged 4 features from ./fixtures/d.csv"
        assert run["status"] == "complete"
        # Non-run nodes keep their strings verbatim.
        b1 = conn.execute("MATCH (n:Building {key: 'b1'}) RETURN n AS n").single()["n"]
        assert b1["name"] == "/Users/me/repo/fixtures/d.csv"
    finally:
        conn.close()


def test_committed_fixture_script_replays():
    """The committed app fixture script round-trips into an empty store.

    The script is dumped from the store `build_data.sh fixtures` builds (the
    synthetic Overture fixtures plus the downtown GeoJSON/CSV imports, with
    their run records), so the counts below cover the whole canonical store.
    """
    conn = replay(FIXTURE_SCRIPT)
    try:
        assert conn.execute("MATCH (n:Building) RETURN count(n) AS c").single()["c"] == 10
        assert conn.execute("MATCH (n:Zone) RETURN count(n) AS c").single()["c"] == 2
        assert conn.execute("MATCH (n:Poi) RETURN count(n) AS c").single()["c"] == 4
        assert conn.execute("MATCH (n:Place) RETURN count(n) AS c").single()["c"] == 10
        assert conn.execute("MATCH ()-[r:WITHIN]->() RETURN count(r) AS c").single()["c"] == 6

        # Spot-check one relationship and one point property against the
        # committed fixtures/ data.
        assert (
            conn.execute(
                "MATCH (:Building {key: 'b1'})-[:WITHIN]->(:Zone {key: 'z-cx'})"
                " RETURN count(*) AS c"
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
