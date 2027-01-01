"""Every record of the source catalogue keeps the rules of source.md."""

from __future__ import annotations

from pathlib import Path

import pytest

from parcels import schema
from parcels.pipeline import record

SOURCES = Path(__file__).resolve().parents[1] / "sources"
#: `lookups` holds the shared tables, which are not records.
RECORDS = sorted(p for p in SOURCES.glob("**/*.json") if p.parent.name != "lookups")


@pytest.mark.parametrize(
    "path", RECORDS, ids=lambda p: p.relative_to(SOURCES).as_posix()
)
def test_a_record_is_valid(path):
    found = record.load(path)
    country, region = path.relative_to(SOURCES).parts[:2]
    assert (found.country, found.region) == (country, region)
    for column, mapping in found.conform.items():
        if not isinstance(mapping, dict) or "lookup" not in mapping:
            continue
        values = {str(v) for v in found.lookup(mapping).values()}
        allowed = schema.column(column).get("enum")
        if column == "jurisdiction":
            assert all(record.matches(column, country, v) for v in values)
        elif allowed:
            assert values <= set(allowed), column


def test_ids_are_unique_and_joins_exist():
    records = [record.load(p) for p in RECORDS]
    ids = [r.id for r in records]
    assert len(ids) == len(set(ids))
    geometry = {r.id for r in records if r.joins is None}
    assert {r.joins for r in records if r.joins} <= geometry
