"""0.4 migration replay. The original database stays separate and read-only after staging."""
from pathlib import Path
from tempfile import TemporaryDirectory

from replay import INPUTS, JOIN, current, publish, query, run, scope, upload


def legacy(store):
    return [tuple(r[k] for k in ("a", "b", "distance")) for r in query(store, """
        MATCH (x:Site)-[r:NEAR]->(y:Site)
        RETURN x.key AS a, y.key AS b, r.distanceM AS distance ORDER BY a, b
    """)]


def check(root):
    original, stage = root / "legacy", root / "managed"
    for store in [original, stage]:
        upload(store, "old", INPUTS["old"])
        run(store, "geo-enrich", **JOIN)
    baseline = legacy(original)
    assert len(baseline) == 4 and legacy(stage) == baseline
    publish(stage, scope("old", 0, 8))
    assert [row[:3] for row in current(stage)] == baseline
    assert legacy(stage) == baseline
    print("Before cutover, all four endpoint keys and distances agree")

    upload(stage, "new", INPUTS["new"])
    publish(stage, scope("new", 1, 7))
    active = stage
    jobs = current(active)
    assert [(a,b) for a,b,_,_ in jobs] == [("B","C"), ("D","E")]
    assert all(edition == "new" for *_,edition in jobs)
    assert legacy(active) == baseline
    assert round(jobs[1][2], 2) == 77.92
    print("After cutover, the legacy query still reads four links, the new reader sees two")

    # Roll back source features together with the reader. Restoring just the
    # old query on new positions would leave a semantically inconsistent view.
    active = original
    assert legacy(active) == baseline and not current(active)
    assert query(active, "MATCH (s:Site) RETURN DISTINCT s.edition AS edition") == [{"edition":"old"}]
    assert query(active, "MATCH (s:Site) RETURN count(s) AS n") == [{"n":8}]
    print("Restored the original eight features and all four distances")


if __name__ == "__main__":
    with TemporaryDirectory() as tmp:
        check(Path(tmp))
