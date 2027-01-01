"""Every record of the source catalogue keeps the rules of source.md."""

import json
from collections import Counter
from pathlib import Path

import jsonschema
import pytest

from parcels import schema
from parcels.pipeline.record import load

SOURCES = Path(__file__).resolve().parents[1] / "sources"
# parcels/sources/lookups/ holds shared lookup tables, which are not records.
RECORDS = [
    p for p in sorted(SOURCES.glob("**/*.json")) if p.relative_to(SOURCES).parts[0] != "lookups"
]
VALIDATOR = jsonschema.Draft202012Validator(schema.source_schema())


def name(path: Path) -> str:
    return path.relative_to(SOURCES).as_posix()


@pytest.mark.parametrize("path", RECORDS, ids=name)
def test_record_is_valid(path):
    data = json.loads(path.read_text(encoding="utf-8"))
    assert [f"{e.json_path}: {e.message}" for e in VALIDATOR.iter_errors(data)] == []
    record = load(path)  # the rules that JSON Schema does not express
    for mapping in record.conform.values():
        if isinstance(mapping, dict):
            record.lookup(mapping)  # a shared table it names exists


@pytest.mark.parametrize("path", RECORDS, ids=name)
def test_record_lies_in_its_region(path):
    coverage = json.loads(path.read_text(encoding="utf-8"))["coverage"]
    assert path.relative_to(SOURCES).parts[:2] == (coverage["country"], coverage["region"])


def test_ids_are_unique():
    ids = Counter(json.loads(p.read_text(encoding="utf-8"))["id"] for p in RECORDS)
    assert [i for i, n in ids.items() if n > 1] == []
