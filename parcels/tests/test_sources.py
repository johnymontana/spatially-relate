"""Every record of the source catalogue keeps the contract of source.md."""

from pathlib import Path

import pytest

from parcels.pipeline import record

SOURCES = Path(__file__).resolve().parents[1] / "sources"
# `lookups` directories hold shared tables, not records.
RECORDS = sorted(
    p for p in SOURCES.glob("**/*.json") if "lookups" not in p.relative_to(SOURCES).parts
)


@pytest.mark.parametrize("path", RECORDS, ids=lambda p: str(p.relative_to(SOURCES)))
def test_a_record_is_valid(path):
    found = record.load(path)  # raises on a fault of the schema or of source.md
    assert path.relative_to(SOURCES).parts[:-1] == (found.country, found.region)
    for mapping in found.conform.values():
        if isinstance(mapping, dict):
            found.lookup(mapping)  # raises when a shared table is missing


def test_ids_are_unique_and_joins_resolve():
    records = [record.load(p) for p in RECORDS]
    ids = [r.id for r in records]
    assert len(ids) == len(set(ids))
    geometry = {r.id for r in records if r.joins is None}
    assert {r.joins for r in records if r.joins} <= geometry
