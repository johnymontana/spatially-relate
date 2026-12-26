"""Regional updates stay local, deterministic and recoverable."""

import json
from pathlib import Path
import sys

import pytest
from spatially_relate.updates import (
    apply_osm,
    compare,
    digest,
    publish,
    RebuildRequired,
    recover_osm,
)

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "interop/updates"))
from scenarios import osm, overture, SUCCESSORS


def test_delta_reaches_independent_osm_checkpoint():
    base, batch, clean = osm()
    baseline = digest(base)
    updated, affected = apply_osm(base, batch)
    assert digest(base) == baseline and updated["objects"] == clean
    assert {"n6", "w10", "w11", "w12", "w13", "w14", "r90"} <= set(affected)
    assert apply_osm(updated, batch) == (updated, [])
    batch["events"].pop()
    with pytest.raises(RebuildRequired, match="conflicting"):
        apply_osm(updated, batch)


@pytest.mark.parametrize(
    "failure",
    ["old", "gap", "wrong", "base", "result", "repeat", "missing", "turn", "version", "capacity"],
)
def test_failed_osm_replay_never_advances_base(failure):
    base, batch, _ = osm()
    before = digest(base)
    if failure == "old":
        batch["sequence"] -= 1
    if failure == "gap":
        batch["sequence"] += 1
    if failure == "wrong":
        batch["region"] = "neighbour"
    if failure == "base":
        batch["sourceDigest"] = "old"
    if failure == "result":
        batch["resultDigest"] = "unverified"
    if failure == "repeat":
        batch["events"].append(batch["events"][0])
    if failure == "missing":
        batch["events"][-1]["row"]["nodes"][0] = "n88"
    if failure == "turn":
        batch["events"][2]["row"]["via"] = "n6"
    if failure == "version":
        batch["events"][0]["row"]["version"] = 3
    if failure == "capacity":
        batch["events"] *= 201
    with pytest.raises(RebuildRequired):
        apply_osm(base, batch)
    assert digest(base) == before


def test_publish(tmp_path):
    old = {"key": "before"}
    first = publish(tmp_path, old, lambda p: (p / "test").write_text("v1"))

    def fail(_):
        raise InterruptedError()

    assert publish(tmp_path, old, fail) == first
    with pytest.raises(InterruptedError):
        publish(tmp_path, {"key": "next"}, fail)
    assert (
        tmp_path / json.loads((tmp_path / "current.json").read_text()) / "test"
    ).read_text() == "v1"


def test_scoped_delta_preserves_review_mapping():
    base, latest = map(overture, ["fixture-01", "fixture-02"])
    plan = compare(base, latest, successors=SUCCESSORS)
    assert plan["newScopes"] == ["north/places"]
    assert plan["split"] == SUCCESSORS and plan["attribution"] == latest["attribution"]
    assert plan["staleRegions"] == ["north", "west"]
    assert "west/places/p" in plan["removed"]
    assert plan["changed"] == {
        "west/buildings/a": ["geometry"],
        "west/transportation/b": ["properties"],
    }
    ambiguous = {"west/places/p": ["north/places/o"]}
    assert compare(base, latest, successors=ambiguous)["ambiguous"] == ambiguous
    assert compare(latest, latest)["scopes"] == []
    latest["features"].reverse()
    latest["inventory"] = digest(latest["features"])
    assert compare(base, latest, successors=SUCCESSORS) == plan


@pytest.mark.parametrize(
    "failure",
    [
        "schema",
        "projection",
        "coverage",
        "fields",
        "expired",
        "window",
        "truncated",
        "dupe",
        "drift",
        "crosswalk",
    ],
)
def test_no_partial_deletes(failure):
    a, b = map(overture, ["fixture-01", "fixture-02"])
    policy = b["selection"]
    crosswalk = {}
    if failure == "schema":
        policy["schema"] = "other"
    if failure == "projection":
        policy["crs"] = "EPSG:3857"
    if failure == "coverage":
        policy["coverage"].append("south")
    if failure == "fields":
        policy["fields"]["places"].append("url")
    if failure == "expired":
        b["available"] = False
    if failure == "window":
        b["complete"] = False
    if failure == "truncated":
        b["features"].pop()
    if failure == "dupe":
        b["features"].append(b["features"][0])
        b["inventory"] = digest(b["features"])
    if failure == "drift":
        b["release"] = a["release"]
    if failure == "crosswalk":
        crosswalk = {"west/places/p": ["unseen"]}
    with pytest.raises(RebuildRequired):
        compare(a, b, successors=crosswalk)


def test_recover_from_missing_sequence_only_with_independent_snapshot():
    base, batch, clean = osm()
    batch["sequence"] = 42
    checkpoint = {"region": "harbour", "sequence": 42, "objects": clean}
    with pytest.raises(RebuildRequired, match="gap"):
        apply_osm(base, batch)
    with pytest.raises(RebuildRequired, match="unverified"):
        recover_osm(base, checkpoint, batch["resultDigest"])
    recovered, affected = recover_osm(base, checkpoint, digest(checkpoint))
    assert recovered == checkpoint and set(affected) == set(base["objects"]) | set(clean)
