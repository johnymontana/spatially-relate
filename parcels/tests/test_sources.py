"""Every record of the source catalogue keeps the rules of source.md."""

from __future__ import annotations

import json
import re
from pathlib import Path
from urllib.parse import parse_qsl, urlsplit

import jsonschema
import pytest

from parcels import operations, schema
from parcels.pipeline import record
from parcels.pipeline.work import PipelineError

SOURCES = Path(__file__).resolve().parents[1] / "sources"
#: `lookups` directories hold shared tables, which are not records.
RECORDS = sorted(
    p for p in SOURCES.glob("**/*.json") if "lookups" not in p.relative_to(SOURCES).parts
)
VALIDATOR = jsonschema.Draft202012Validator(schema.source_schema())
#: The parameter names that source.md refuses, in any case.
CREDENTIAL = re.compile(
    r"token|secret|password|signature|credential|key$|^(sig|auth|pwd)$", re.IGNORECASE
)
URL = re.compile(r"https?://[^\s\"'<>)]+", re.IGNORECASE)

each_record = pytest.mark.parametrize(
    "path", RECORDS, ids=lambda p: p.relative_to(SOURCES).as_posix()
)


def read(path: Path) -> dict:
    return json.loads(path.read_text(encoding="utf-8"))


def texts(value):
    """Every string in a JSON value."""
    if isinstance(value, str):
        yield value
    elif isinstance(value, dict):
        for item in value.values():
            yield from texts(item)
    elif isinstance(value, list):
        for item in value:
            yield from texts(item)


def has_credential(url: str) -> bool:
    parts = urlsplit(url)
    names = [
        name
        for query in (parts.query, parts.fragment)
        for name, _ in parse_qsl(query, keep_blank_values=True)
    ]
    return "@" in parts.netloc or any(CREDENTIAL.search(name) for name in names)


def test_the_catalogue_is_not_empty():
    assert RECORDS


@each_record
def test_a_record_is_valid(path):
    faults = [f"{e.json_path}: {e.message}" for e in VALIDATOR.iter_errors(read(path))]
    assert faults == []
    found = record.load(path)  # the rules that JSON Schema does not express
    assert path.relative_to(SOURCES).parts[:-1] == (found.country, found.region)
    for column, mapping in found.conform.items():
        if not isinstance(mapping, dict) or "lookup" not in mapping:
            continue
        values = {str(v) for v in found.lookup(mapping).values()}
        allowed = schema.column(column).get("enum")
        if column == "jurisdiction":
            assert all(record.matches(column, found.country, v) for v in values)
        elif allowed:
            assert values <= set(allowed), column


@each_record
def test_a_record_is_a_candidate_until_its_license_is_reviewed(path):
    data = read(path)
    if "reviewed" not in data["license"]:
        assert data["status"] == "candidate"


def test_only_reviewed_grants_can_be_harvested():
    """A review records who read the terms. It does not lift a class or a missing probe.
    The sources of ADR 0116 have a legal review of their own."""
    ready = set()
    for name, r in operations.catalogue().items():
        try:
            operations.reviewed(name)
        except PipelineError:
            continue
        ready.add(r.region)
        cleared = r.id in operations.PRESUMED_CLEARED
        assert r.data["license"]["class"] in ({"presumed"} if cleared else {"open", "attribution"})
    assert ready == {"ct", "ms", "mt", "nj", "oh", "ut", "va", "wa", "wi"}


def test_a_legal_review_opens_one_presumed_source_and_not_the_class():
    records = operations.catalogue()
    assert operations.PRESUMED_CLEARED == {"us-mt-cadastral", "us-oh-statewide"}
    hawaii = records["us-hi-parcels"]
    assert hawaii.data["license"]["class"] == "presumed" and "reviewed" in hawaii.data["license"]
    with pytest.raises(PipelineError):
        operations.reviewed(hawaii.id)
    assert operations.gate_for([records["us-oh-statewide"]]).lifted() == ["--allow-presumed"]
    assert operations.gate_for([hawaii, records["us-nj-parcels-modiv"]]).lifted() == []


@each_record
def test_a_record_has_no_credential_in_a_url(path):
    # The notes and the licence text may quote URLs, and they are published too.
    urls = [url for text in texts(read(path)) for url in URL.findall(text)]
    assert [url for url in urls if has_credential(url)] == []


@pytest.mark.parametrize(
    "url, refused",
    [
        ("https://example.org/a.zip?f=json&layer=1", False),
        ("https://user:pw@example.org/a.zip", True),
        ("https://example.org/a.zip?X-Amz-Signature=1", True),
        ("https://example.org/a.zip?apiKey=1", True),
        ("https://example.org/a.zip#access_token=1", True),
        ("https://example.org/a.zip?sig=", True),
    ],
)
def test_the_credential_rule(url, refused):
    assert has_credential(url) is refused


def test_ids_are_unique_and_joins_exist():
    records = [record.load(p) for p in RECORDS]
    ids = [r.id for r in records]
    assert len(ids) == len(set(ids))
    geometry = {r.id for r in records if r.joins is None}
    assert {r.joins for r in records if r.joins} <= geometry
