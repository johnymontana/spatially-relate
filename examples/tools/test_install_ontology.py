"""Exercise example store installation with Node and the released Relate CLI."""

import json
import os
from pathlib import Path
import subprocess

import pytest


INSTALLER = Path(__file__).with_name("install_ontology.mjs")
RELATE = os.environ.get("RELATE_BIN", "relate")


@pytest.fixture(autouse=True)
def clean_preview(monkeypatch):
    # Freshly opened stores must opt in through their own relate.yaml.
    monkeypatch.delenv("RELATE_PREVIEW", raising=False)
    monkeypatch.setenv("RELATE_MAX_OUTPUT_BYTES", "0")


def query(store, statement, *args):
    return subprocess.check_output(
        [RELATE, "query", "-d", store, "--mode", "jsonl", *args, statement], text=True
    )


def document(store, *args):
    row = json.loads(query(store, "CALL db.ontology.get('json')", *args))
    return json.loads(row["ontology"])


def install(store, *args):
    subprocess.run(["node", INSTALLER, store, *args], check=True)


def test_install_reopen_and_specialize_a_clone(tmp_path):
    source = tmp_path / "pdx"
    query(source, "CREATE (:Building {key: 'b1', floors: 42})")
    install(source)
    original = document(source)
    assert original["id"] == "spatially-relate-pdx"
    assert "Isochrone" in original["nodes"]
    assert "IN_WALKSHED" in original["relationships"]

    install(source)
    assert document(source) == original
    assert json.loads(query(source, "MATCH (n) RETURN count(n) AS n")) == {"n": 1}

    # raw_store.py clones the enriched store, then supplies the profile
    # explicitly because the caller chooses the output directory name.
    clone = tmp_path / "benchmark copy"
    subprocess.run([RELATE, "clone", source, clone], check=True)
    install(clone, "pdx-raw")
    raw = document(clone)
    assert raw["id"] == "spatially-relate-pdx-raw"
    assert "SEGMENT" in raw["relationships"] and "WALK" in raw["relationships"]
    assert "Isochrone" not in raw["nodes"]
    assert "IN_WALKSHED" not in raw["relationships"]
    assert json.loads(query(clone, "MATCH (b:Building) RETURN b.floors AS floors")) == {"floors": 42}
    assert document(source) == original


def test_custom_ontology_and_existing_config_survive(tmp_path):
    store = tmp_path / "fixtures"
    query(store, "CREATE (:Custom {key: 'x'})")
    config = store / "relate.yaml"
    settings = "version: 1\n# Local settings, with preview selected per invocation.\n"
    config.write_text(settings, encoding="utf8")
    preview = ["--preview", "ontology"]
    custom = {
        "schema": "https://neo4j.com/docs/ontology-graph-spec/2.0.0/schema.json",
        # Even a colliding id cannot establish ownership without the marker.
        "id": "spatially-relate-fixtures",
        "version": "mine",
        "nodes": {"Custom": {"label": "Custom"}},
    }
    query(store, "CALL db.ontology.set($doc)", *preview, "--param", "doc=" + json.dumps(json.dumps(custom)))
    before = document(store, *preview)
    install(store)
    assert document(store, *preview) == before
    assert config.read_text(encoding="utf8") == settings
