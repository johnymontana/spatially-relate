"""The store tools: read-only, time-limited, bounded. Run on a small store
made here, served by the real `relate serve --mcp stdio --read-only`."""

import json
import shutil

import pytest

relate = pytest.importorskip("relate")

import tools  # noqa: E402

pytestmark = pytest.mark.skipif(shutil.which("relate") is None, reason="the relate binary is not on PATH")

WRITES = [
    "CREATE (:Thing {key: 'new'})",
    "MERGE (:Thing {key: 'new'})",
    "MATCH (n:Thing) SET n.touched = true",
    "MATCH (n:Thing) SET n:Other",
    "MATCH (n:Thing) REMOVE n.name",
    "MATCH (n:Thing) DELETE n",
    "MATCH (n:Thing) DETACH DELETE n",
    "MATCH (a:Thing {key: '1'}), (b:Thing {key: '2'}) CREATE (a)-[:NEXT]->(b)",
    "MATCH (n:Thing) CALL { WITH n SET n.touched = true } RETURN count(*) AS n",
    "FOREACH (i IN [1, 2] | CREATE (:Thing {key: 'f' + toString(i)}))",
    "MATCH (n:Thing) RETURN n.key AS key; MATCH (m) DETACH DELETE m",
    "CREATE INDEX thing_name FOR (n:Thing) ON (n.name)",
    "DROP INDEX thing_key",
    "LOAD CSV FROM 'file:///etc/hosts' AS row RETURN row",
    "LOAD CSV FROM 'https://example.com/x.csv' AS row CREATE (:Thing {key: row[0]})",
]


@pytest.fixture(scope="module")
def store(tmp_path_factory):
    path = str(tmp_path_factory.mktemp("bench") / "things")
    conn = relate.connect(path)
    conn.execute("CREATE INDEX thing_key FOR (n:Thing) ON (n.key)")
    conn.execute(
        "UNWIND range(1, 300) AS i CREATE (:Thing {key: toString(i), name: 'thing ' + toString(i), geom: $wkt})",
        {"wkt": "POLYGON((" + ", ".join(f"{i} {i}" for i in range(400)) + "))"},
    )
    conn.execute("MATCH (a:Thing {key: '1'}), (b:Thing {key: '2'}) CREATE (a)-[:NEXT {seq: 1}]->(b)")
    conn.close()
    return path


def snapshot(path):
    """Everything a write could change, read by a second, independent open."""
    conn = relate.connect(path, read_only=True)
    try:
        nodes = conn.execute(
            "MATCH (n) RETURN labels(n) AS labels, n.key AS key, properties(n) AS props ORDER BY key"
        ).fetchall()
        rels = conn.execute("MATCH (a)-[r]->(b) RETURN a.key AS a, type(r) AS t, b.key AS b, properties(r) AS p").fetchall()
        indexes = sorted(r["name"] for r in conn.execute("SHOW INDEXES").fetchall())
        return json.dumps([[dict(r) for r in nodes], [dict(r) for r in rels], indexes], sort_keys=True, default=str)
    finally:
        conn.close()


def test_a_read_returns_columns_and_rows(store):
    with tools.StoreTools(store) as t:
        result = json.loads(t.read_cypher("MATCH (n:Thing) RETURN count(n) AS n"))
    assert result == {"columns": ["n"], "rows": [{"n": 300}]}


@pytest.mark.parametrize("statement", WRITES)
def test_every_write_is_refused_and_changes_nothing(store, statement):
    before = snapshot(store)
    with tools.StoreTools(store) as t:
        with pytest.raises(tools.ToolRefusal):
            t.read_cypher(statement)
        # The session is still usable after a refusal.
        assert json.loads(t.read_cypher("MATCH (n:Thing) RETURN count(n) AS n"))["rows"] == [{"n": 300}]
    assert snapshot(store) == before


def test_a_write_keyword_inside_a_string_is_still_a_read(store):
    with tools.StoreTools(store) as t:
        result = json.loads(t.read_cypher("MATCH (n:Thing) WHERE n.name CONTAINS 'CREATE' RETURN count(n) AS n"))
    assert result["rows"] == [{"n": 0}]


def test_the_server_offers_no_write_tool(store):
    with tools.StoreTools(store) as t:
        names = {tool["name"] for tool in t._session().request("tools/list")["tools"]}
        assert names == {"get_schema", "read_cypher"}
        text, is_error = t._session().call("write_cypher", statement="CREATE (:Thing {key: 'w'})")
        assert is_error and "unknown tool" in text


def test_a_cypher_error_is_a_refusal_with_the_engines_message(store):
    with tools.StoreTools(store) as t:
        with pytest.raises(tools.ToolRefusal, match="syntax error"):
            t.read_cypher("MATCH (n:Thing RETURN n")


def test_rows_are_capped_and_the_cap_is_said(store):
    with tools.StoreTools(store, max_rows=50) as t:
        result = json.loads(t.read_cypher("MATCH (n:Thing) RETURN n.key AS key"))
    assert len(result["rows"]) == 50
    assert "300 rows" in result["truncated"]


@pytest.mark.parametrize("limit", ["RELATE_MAX_ROWS", "RELATE_MAX_OUTPUT_BYTES"])
def test_server_limit_reports_the_true_total_and_number_shown(store, monkeypatch, limit):
    # One row still comes through even if it exceeds the server's byte limit.
    monkeypatch.setenv(limit, "1")
    with tools.StoreTools(store) as t:
        result = json.loads(t.read_cypher("MATCH (n:Thing) RETURN n.key AS key"))
    assert len(result["rows"]) == 1
    assert "first 1 of 300 rows" in result["truncated"]
    assert t.calls[-1]["rows"] == 300


def test_long_strings_are_cut_and_the_cut_is_said(store):
    with tools.StoreTools(store, max_string=40) as t:
        result = json.loads(t.read_cypher("MATCH (n:Thing {key: '1'}) RETURN n.geom AS geom, n.key AS key"))
    assert len(result["rows"][0]["geom"]) == 41  # 40 characters and the ellipsis
    assert result["rows"][0]["key"] == "1"
    assert "1 string values" in result["clipped"]


def test_a_statement_past_the_time_limit_is_stopped_and_the_next_one_works(store):
    with tools.StoreTools(store, timeout_s=1) as t:
        with pytest.raises(tools.ToolRefusal, match="longer than 1 s"):
            t.read_cypher("UNWIND range(1, 20000) AS a UNWIND range(1, 20000) AS b RETURN count(*) AS n")
        assert json.loads(t.read_cypher("MATCH (n:Thing) RETURN count(n) AS n"))["rows"] == [{"n": 300}]
        assert [call.get("error") for call in t.calls] == ["timeout", None]


def test_get_schema_names_the_label_its_properties_and_its_relationship(store):
    with tools.StoreTools(store) as t:
        schema = json.loads(t.get_schema())
    assert schema["Thing"]["count"] == 300
    assert {"key", "name", "geom"} <= set(schema["Thing"]["properties"])
    assert "NEXT" in schema["Thing"]["relationships"]
