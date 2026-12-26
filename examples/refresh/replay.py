"""Exercise the Relate CLI with disposable stores. Run after build_data.sh fixtures."""
import json
from pathlib import Path
from tempfile import TemporaryDirectory

import relate
import spatially_relate as sr

HERE = Path(__file__).resolve().parent
CONFIG = HERE.parent / "data/xdg"
INPUTS = json.loads((HERE / "snapshots.json").read_text())
JOIN = {"from": "Site", "predicate": "dwithin", "distance_m": 100, "props": ["distanceM"]}


def run(store, command, *args, **options):
    result = sr.run(command, store, *args, config_home=CONFIG, **options)
    if result["status"] not in ("complete", "dry-run") or result["skipped"]:
        raise RuntimeError(result["message"])
    return result


def query(store, statement, params=None):
    db = relate.connect(str(store), read_only=True)
    try:
        return db.execute(statement, params or {}).fetchall()
    finally:
        db.close()


def upload(store, edition, rows):
    path = store.parent / f"{edition}.csv"
    path.write_text("name,lon,lat,edition\n" + "".join(
        f"{key},{lon},0,{edition}\n" for key, lon in rows))
    return run(store, "geo-import", path, label="Site", key="name")


def scope(edition, revision, count, owner="dispatch"):
    return dict(owner=owner, operation="near", partition="west", version="1",
                datasets={"map": edition}, parameters="100m", complete=True,
                expectedRevision=revision, fromCount=count, toCount=count)


def publish(store, plan, preview=False):
    # Fixed lesson editions. Both sides must exclude rows omitted in the new snapshot.
    where = {"old": "n.edition = 'old'", "new": "n.edition = 'new'"}[plan["datasets"]["map"]]
    return run(store, "geo-enrich", **JOIN, scope=json.dumps(plan), dry_run=preview,
               from_where=where, to_where=where)


def current(store, owner="dispatch"):
    key = json.dumps([owner, "near", "west"], separators=(",", ":"))
    rows = query(store, """
        MATCH (a:Site)-[r:GEO_ASSERTION]->(b:Site), (d:GeoDerivation)
        WHERE d.key = $scope AND r.scope = d.key AND d.stale = false AND r.predicate = 'NEAR'
        RETURN a.key AS src, b.key AS dst, r.evidence AS evidence, d.descriptor AS manifest
        ORDER BY src, dst
    """, {"scope": key})
    return [(r["src"], r["dst"], json.loads(r["evidence"])["distanceM"],
             json.loads(r["manifest"])["scope"]["datasets"]["map"]) for r in rows]


def refused(call, reason):
    try:
        call()
    except RuntimeError as error:
        if reason not in str(error):
            raise
    else:
        raise AssertionError(f"Expected rejection for {reason}")


def replay(root, budgets=False):
    pair = root / "pair"
    upload(pair, "old", INPUTS["old"][:2])
    run(pair, "geo-enrich", **JOIN)
    upload(pair, "new", INPUTS["new"][:2])
    assert run(pair, "geo-enrich", **JOIN)["rowsSent"] == 0
    legacy = query(pair, "MATCH (:Site)-[r:NEAR]->(:Site) RETURN r.distanceM AS m")
    assert len(legacy) == 1 and round(legacy[0]["m"], 2) == 55.66
    print("0 new pairs · legacy A → Z still reads 55.66 m")

    work, clean = root / "working", root / "rebuilt"
    upload(work, "old", INPUTS["old"])
    run(work, "geo-enrich", **JOIN)
    publish(work, scope("old", 0, 8))
    publish(work, scope("old", 0, 8, "survey"))
    old = current(work)
    assert len(old) == 4 and current(work, "survey") == old

    # Simulate a truncated download. The published descriptor stays at revision 1.
    plan = scope("new", 1, 7)
    upload(work, "new", INPUTS["new"][:3])
    refused(lambda: publish(work, plan), "incomplete partition")
    refused(lambda: publish(work, dict(plan, complete=False)), "complete=true")
    assert current(work) == old
    upload(work, "new", INPUTS["new"])
    preview = publish(work, plan, preview=True)["details"]["diff"]
    assert current(work) == old and preview["removed"] == 2 and preview["updated"] == 1
    result = publish(work, plan)["details"]["diff"]
    assert result == preview and result["revision"] == 2
    refused(lambda: publish(work, plan), "stale writer")
    assert publish(work, dict(plan, expectedRevision=2))["rowsSent"] == 0
    assert query(work, "MATCH ()-[r:NEAR]->() RETURN count(r) AS n") == [{"n": 4}]

    upload(clean, "new", INPUTS["new"])
    publish(clean, scope("new", 0, 7))
    now = current(work)
    assert now == current(clean) and current(work, "survey") == old
    assert [r[:2] for r in now] == [("B", "C"), ("D", "E")]
    assert all(r[3] == "new" for r in now)
    print("Source versions, keys and distances match a fresh store after retry")
    print("Old", old)
    print("New", now)

    # A deliberate retirement uses an explicit empty fact set and all three zero counts.
    empty = dict(scope("new", 2, 0), factCount=0)
    run(work, "geo-enrich", **{"from": "Site", "to": "Site"}, predicate="facts",
        scope=json.dumps(empty), facts="[]")
    assert not current(work) and current(work, "survey") == old
    if budgets:
        for n, message in [(129, "too many assertions"), (90, "512 KiB")]:
            dense = root / f"dense-{n}"
            upload(dense, "new", [(f"point-{i:03}", 0) for i in range(n)])
            refused(lambda: publish(dense, scope("new", 0, n)), message)
            assert not current(dense)
            print(n * (n - 1) // 2, "candidate assertions rejected ·", message)
    return old, now


if __name__ == "__main__":
    with TemporaryDirectory() as tmp:
        replay(Path(tmp), budgets=True)
