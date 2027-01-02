"""The workflow files are JSON, a YAML subset. Parse all of them without a new dependency."""

import json
import re
import subprocess

import pytest

from parcels.operations import (
    AREA,
    check_archives,
    check_selection,
    identifiers,
    payload,
    private_list,
    provenance,
    seal,
    unseal,
)
from parcels.pipeline.conform import conform
from parcels.pipeline.work import PipelineError, Work
from parcels.pipeline.write import write
from parcels.tests.pipeline import RECORD, ROOT

BUCKET = {"release", "withdraw", "stores"}


def test_dispatch_and_authority():
    paths = list((ROOT / ".github/workflows").glob("parcels-*.yml"))
    assert {p.stem[8:] for p in paths} == BUCKET | {"check", "probe", "harvest"}
    for p in paths:
        text = p.read_text()
        name = p.stem[8:]
        workflow = json.loads(text)
        assert list(workflow["on"]) == ["workflow_dispatch"]
        assert workflow["permissions"] == (
            {"contents": "read", "actions": "read"}
            if name == "release"
            else {"contents": "read"}
        )
        assert workflow["concurrency"] == {
            "group": "parcels-" + ("bucket" if name in BUCKET else name),
            "cancel-in-progress": False,
        }
        assert "allow-" not in text and "organisation-names" not in text
        if name not in BUCKET:
            assert "secrets." not in text
        for key, job in workflow["jobs"].items():
            assert "github.ref == 'refs/heads/main'" in job["if"]
            assert 0 < job["timeout-minutes"] <= 360
            if name in BUCKET and key != "select":
                assert job["environment"] == "parcels"
            for step in job["steps"]:
                assert "\x24{{" not in step.get("run", "")
                if "uses" not in step:
                    continue
                a = step["uses"]
                assert a == "./.github/actions/install-relate" or re.fullmatch(
                    r"actions/[\w-]+@[0-9a-f]{40}", a
                )
                assert "cache" not in a
                if "checkout@" in a:
                    assert not step["with"]["persist-credentials"]
                if "upload-artifact@" in a:
                    assert step["with"]["retention-days"] == 1
                    assert step["with"]["if-no-files-found"] == "error"
                    assert step["with"]["path"].endswith(
                        "/harvest.cms" if name == "harvest" else "/archives"
                    )


def test_untrusted_artifact_rejected():
    repo = {"full_name": "johnymontana/spatially-relate"}
    valid = {
        "repository": repo,
        "head_repository": repo,
        "path": ".github/workflows/parcels-harvest.yml",
        "event": "workflow_dispatch",
        "head_branch": "main",
        "head_sha": "abc",
        "conclusion": "success",
    }
    provenance(valid, "abc")
    for key in valid:
        with pytest.raises(PipelineError):
            provenance(
                valid | {key: {} if key.endswith("repository") else "untrusted"}, "abc"
            )
    for text in ("a,a", ",", "a,b,c"):
        with pytest.raises(PipelineError):
            identifiers(text, 2)
    assert not AREA.fullmatch("us/county/12345/../../")
    assert AREA.fullmatch("us/place/1234567")


def test_list_and_hash_fail_closed(tmp_path, monkeypatch):
    for v in ("", "key,owner_hash\n,0123456789abcdef\n", "malformed"):
        monkeypatch.setenv("SUPPRESSION_CSV", v)
        with pytest.raises(PipelineError):
            private_list(tmp_path)
    monkeypatch.setenv("SUPPRESSION_CSV", "EMPTY")
    assert private_list(tmp_path) is None


def test_sealed_artifact_never_contains_private_files(work, tmp_path):
    cert, key, out = tmp_path / "certificate", tmp_path / "key", tmp_path / "bundle.cms"
    subprocess.run(
        [
            "openssl",
            "req",
            "-x509",
            "-newkey",
            "rsa:2048",
            "-nodes",
            "-days",
            "1",
            "-subj",
            "/CN=synthetic",
            "-keyout",
            key,
            "-out",
            cert,
        ],
        capture_output=True,
        check=True,
    )
    conform(RECORD, work, retrieved="2027-01-01")
    write(RECORD, work)
    names = tmp_path / "areas.csv"
    names.write_text("area,name\n")
    seal(
        work,
        names,
        cert.read_text(),
        out,
        {"id": "us-zz-test", "sources": ["us-zz-test"]},
    )
    other = Work(tmp_path / "reader")
    unseal(other, out, key.read_text())
    members = list(payload(other.root))
    assert len(members) > 1
    assert all("full" not in p.parts and "privacy" not in p.parts for p in members)
    (other.root / "full").mkdir()
    with pytest.raises(PipelineError, match="Private"):
        list(payload(other.root))
    data = bytearray(out.read_bytes())
    data[len(data) // 2] ^= 1
    out.write_bytes(data)
    with pytest.raises(subprocess.CalledProcessError):
        unseal(Work(tmp_path / "corrupt"), out, key.read_text())


def test_missing_artifact_stops_the_release(tmp_path):
    selection = {"id": "us-aa-test", "sources": ["us-aa-test", "us-bb-test"]}
    with pytest.raises(PipelineError, match="incomplete"):
        check_selection("us-aa-test", selection, {"harvest-us-aa-test"})
    check_selection(
        "us-aa-test", selection, {"harvest-us-aa-test", "harvest-us-bb-test"}
    )
    for ext in (".tar.gz", ".json"):
        (tmp_path / ("us-county-99001" + ext)).touch()
    check_archives(tmp_path, "us/county/99001")
    with pytest.raises(PipelineError, match="incomplete"):
        check_archives(tmp_path, "us/county/99001,us/county/99003")


def test_store_summary_only_displays_validated_counts(tmp_path, monkeypatch):
    from parcels.operations import store_summary

    path = tmp_path / "report"
    summary = tmp_path / "summary"
    area = "us/county/99001"
    monkeypatch.setenv("GITHUB_STEP_SUMMARY", str(summary))
    monkeypatch.setenv("AREA", area)
    counts = dict.fromkeys(
        [
            "parcels",
            "parcelsLeftOut",
            "relationships",
            "storeBytes",
            "archiveBytes",
            "memoryEstimateBytes",
            "openMemoryBytes",
            "milliseconds",
        ],
        12,
    )
    report = {"store": {"area": area}, "counts": counts, "warnings": ["PRIVATE"]}
    counts["extra"] = "PRIVATE"
    path.write_text(json.dumps(report))
    store_summary(path)
    text = summary.read_text()
    assert area in text and "PRIVATE" not in text and "openMemoryBytes 12" in text
    for field in ("parcels", "storeBytes", "openMemoryBytes"):
        path.write_text(json.dumps(report | {"counts": counts | {field: "PRIVATE"}}))
        with pytest.raises(PipelineError):
            store_summary(path)
    assert summary.read_text() == text


def test_main_moved_during_approval(monkeypatch):
    from parcels.operations import authorize

    def changed(argv):
        assert argv == ["gh", "api", "repos/johnymontana/spatially-relate/git/ref/heads/main"]
        return b'{"object":{"sha":"new"}}'

    monkeypatch.setenv("HARVEST_RUN", "123")
    monkeypatch.setenv("GITHUB_SHA", "old")
    monkeypatch.setattr(subprocess, "check_output", changed)
    with pytest.raises(PipelineError, match="Main changed"):
        authorize()


def test_a_store_needs_a_release_with_no_other_gate_lifted():
    from parcels.operations import check_gate

    for lifted in ([], ["--allow-presumed"]):
        check_gate({"gate": {"lifted": lifted}})
    for other in (
        ["--publish-organisation-names"],
        ["--allow-countries ca"],
        ["--allow-presumed", "--allow-uk-sale-prices"],
    ):
        with pytest.raises(PipelineError, match="release gate"):
            check_gate({"gate": {"lifted": other}})
    with pytest.raises(PipelineError, match="release gate"):
        check_gate({})
