import json
from types import SimpleNamespace
import pytest
import spatially_relate as sr
from spatially_relate.privacy import support


@pytest.mark.parametrize("status", ["complete", "failed", "cancelled", "window", "CANARY"])
def test_support_records_use_a_positive_field_list(status):
    source = "https://private.example/asset?key=CANARY"
    report = support(
        {
            "status": status,
            "source": source,
            "tool": "geo-route",
            "rowsSent": 20,
            "propertiesSet": "CANARY",
            "details": {"data": [12.123456, 24.765432]},
            "warnings": ["CANARY"],
            "args": {"request": "CANARY"},
            "continuation": source,
        }
    )
    assert report["counts"] == {"rowsSent": 20}
    assert report["sourceDigest"] == support({"source": source})["sourceDigest"]
    assert report["originalEvidence"] is False
    assert not any(word in json.dumps(report) for word in ["CANARY", "example", "12.123456"])


def test_subprocess_failure_does_not_reveal_path(monkeypatch):
    monkeypatch.setattr(sr.shutil, "which", lambda x: x)
    path = "/home/CANARY/patient.csv"
    monkeypatch.setattr(
        sr.subprocess,
        "run",
        lambda *a, **kw: SimpleNamespace(returncode=1, stderr="failed " + path),
    )
    with pytest.raises(RuntimeError) as problem:
        sr.run("geo-import", "graph", path)
    assert "CANARY" not in str(problem.value)
