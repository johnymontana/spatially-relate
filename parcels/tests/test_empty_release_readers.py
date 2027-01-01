"""A valid withdrawal pointer is distinct from an absent or broken service."""

import io
import json

import pytest

from parcels import operations
from parcels.catalogue import render
from parcels.pipeline.fetch import Client, Response
from parcels.pipeline.release import LATEST, parse, read_latest
from parcels.pipeline.store import index_of
from parcels.pipeline.stores import stores
from parcels.pipeline.work import PipelineError, Report, Work, write_json
from parcels.tests.releases import ENVIRONMENT, RELEASE, FakeS3

BASE = "https://data.example.org/parcels"
CURRENT = read_latest(RELEASE)
EMPTY = {
    "version": CURRENT["version"],
    "release": None,
    "withdrawn": [*CURRENT["withdrawn"], CURRENT["release"]],
}


@pytest.mark.parametrize(
    "pointer",
    [
        EMPTY | {"withdrawn": []},
        EMPTY | {"withdrawn": ["invalid"]},
        EMPTY | {"withdrawn": [CURRENT["release"]] * 2},
        EMPTY | {"release": ""},
        EMPTY | {"other": "unexpected"},
        *[EMPTY | {k: CURRENT[k]} for k in CURRENT if k not in EMPTY],
        *[{k: v for k, v in CURRENT.items() if k != missing} for missing in CURRENT],
    ],
)
def test_malformed_pointer_is_not_an_empty_service(pointer):
    with pytest.raises(PipelineError):
        parse(LATEST, json.dumps(pointer).encode())


def test_no_downloads_after_a_total_withdrawal(tmp_path):
    seen = []

    def latest(method, url, headers):
        seen.append((method, url))
        assert url == f"{BASE}/{LATEST}"
        return Response(200, {}, io.BytesIO(json.dumps(EMPTY).encode()))

    with pytest.raises(PipelineError, match="No current release"):
        index_of(BASE, tmp_path, Client(transport=latest, delay=0))
    assert seen == [("GET", f"{BASE}/{LATEST}")]
    assert not list(tmp_path.iterdir())


def test_mirror_reports_a_withdrawal_without_links(tmp_path):
    with pytest.raises(PipelineError, match="missing latest"):
        render(tmp_path, BASE)
    write_json(tmp_path / LATEST, EMPTY)
    assert read_latest(tmp_path) == EMPTY
    page = render(tmp_path, BASE)
    assert "withdrawn" in page and BASE not in page and CURRENT["release"] not in page
    assert page != render()
    with pytest.raises(PipelineError, match="No current release"):
        stores(Work(tmp_path / "work"), tmp_path, tmp_path / "archives")


def test_operator_catalogue_stops_at_the_pointer(tmp_path):
    class PointerOnly:
        def read(self, key, limit):
            assert key == LATEST
            return json.dumps(EMPTY).encode()

    with pytest.raises(PipelineError, match="No current release"):
        operations.catalogue_stores(tmp_path, tmp_path / "base", PointerOnly())
    assert not list(tmp_path.iterdir())


@pytest.mark.parametrize("deleted", [0, 1])
def test_operator_withdrawal_retry_requires_an_actual_removal(tmp_path, monkeypatch, deleted):
    for key, value in ENVIRONMENT.items():
        monkeypatch.setenv(key, value)
    monkeypatch.setenv("RUNNER_TEMP", str(tmp_path))
    monkeypatch.setenv("GITHUB_REF", "refs/heads/main")
    monkeypatch.setenv("GITHUB_REPOSITORY", operations.REPOSITORY)
    monkeypatch.setenv("GITHUB_EVENT_NAME", "workflow_dispatch")
    monkeypatch.setenv("SUPPRESSION_CSV", "key\nus/99001/1\n")
    monkeypatch.setattr(operations.os, "umask", lambda mask: None)
    monkeypatch.setattr(operations, "connect", lambda settings: FakeS3())
    report = Report(
        "withdraw",
        counts={
            "parcelsRemoved": 0,
            "releasesDeleted": len(EMPTY["withdrawn"]),
            "objectsDeleted": deleted,
            "unmatchedKeys": 0,
        },
    )
    monkeypatch.setattr(operations, "withdraw", lambda *args, **kwargs: report)
    if deleted:
        operations.main("withdraw")
    else:
        with pytest.raises(PipelineError, match="Withdrawal removed nothing"):
            operations.main("withdraw")
