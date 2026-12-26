"""No model or network needed."""
import json
import pytest

import evidence
import harness
import report


def test_reference_audit():
    assert evidence.audit() == dict(wc01=7669, wc02=104, wa01="legal_service", nd01=3064,
                                    nd02=5714, ct01="Downtown", ea01=30420, wr01=29212)


def test_changed_artifact_stops_before_grading(monkeypatch, tmp_path):
    original = evidence.hashes()
    monkeypatch.setattr(evidence, "hashes", lambda: {**original, "questions.json": "changed"})
    with pytest.raises(ValueError, match="mismatch"):
        harness.run(["oracle"], out=str(tmp_path))
    assert not (tmp_path / "results.jsonl").exists()


def test_paired_and_missing():
    unrun = evidence.paired([])
    assert {r["eligible"] for r in unrun if r["group"] in ("enrichment", "controls")} == {50, 16}
    assert all(r["accuracy"] is None and r["ci95"] is None for r in unrun)
    result = {(r["group"], r["arm"]): r for r in evidence.simulated()}
    assert result["controls", "raw"]["failures"] == 1
    assert result["controls", "raw"]["accuracy"] == 0.5
    assert result["controls", "raw"]["usd_upper_known"] == 1
    assert result["enrichment", "raw"]["abstentions"] == 1
    assert result["enrichment", "enriched"]["accuracy"] == 1
    assert result["enrichment", "enriched"]["ci95"][0] < 1
    only_raw = [{"id":"wc01", "arm":"raw", "rep":0, "correct":True}]
    assert all(not r["paired"] for r in evidence.paired(only_raw))


def test_offline_decision_and_resumption(tmp_path):
    target = str(tmp_path)
    harness.run(["oracle", "null"], out=target)
    out = tmp_path / "checks.md"
    assert report.main(["--run", target, "--out", str(out)]) == 0
    assert "0 / 50" in out.read_text() and "0 / 16" in out.read_text()
    path = tmp_path / "run.json"
    path.write_text(json.dumps({**json.loads(path.read_text()), "snapshot": "different"}))
    with pytest.raises(ValueError, match="snapshot"):
        harness.run(["oracle"], out=target)
    with pytest.raises(ValueError, match="snapshot"):
        report.main(["--run", target, "--out", str(out)])


def test_paid_guard(monkeypatch):
    monkeypatch.setenv("ANTHROPIC_API_KEY", "synthetic")
    with pytest.raises(SystemExit):
        harness.main(["--arms", "raw", "enriched"])
    caps = dict(context=1000, tokens=200, turns=2, input=5, output=10, budget=1)
    assert evidence.reserve(["raw","enriched"], 1, 1, caps) == pytest.approx(0.028)
    for changes in [{"budget":0.001}, {"input":float("inf")}, {"output":0}]:
        with pytest.raises(ValueError):
            evidence.reserve(["raw","enriched"], 1, 1, dict(caps, **changes))
    with pytest.raises(ValueError, match="pair"):
        evidence.reserve(["raw"], 1, 1, caps)


def test_failed_only_report_and_no_enrichment_pairs(tmp_path):
    (tmp_path / "run.json").write_text(json.dumps({"snapshot": evidence.verify()}))
    errors = [dict(id="ct01", arm=a, rep=0, failure="timeout") for a in ["raw", "enriched"]]
    (tmp_path / "errors.jsonl").write_text("".join(json.dumps(r)+"\n" for r in errors))
    out = tmp_path / "failed.md"
    assert report.main(["--run", str(tmp_path), "--out", str(out)]) == 0
    assert "No graded model replies." in out.read_text()
    assert "1 / 16 | 0.0" in out.read_text()
    assert "gap is unmeasured" in out.read_text()
