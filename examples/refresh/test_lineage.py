"""Reproduce the read-only CLI plan on a real disposable store."""
from hashlib import sha256
import json
from pathlib import Path
from subprocess import check_output
from tempfile import TemporaryDirectory

from replay import HERE, INPUTS, JOIN, query, run, scope, upload


def inspect(store, kind, value):
    return json.loads(check_output(["node", HERE / "lineage-cli.mjs", store, kind, value], text=True))


with TemporaryDirectory() as directory:
    root = Path(directory)
    db = root / "dispatch"
    upload(db, "old", INPUTS["old"])
    run(db, "geo-enrich", **JOIN)
    first = scope("old", 0, 8)
    digest = sha256((root / "old.csv").read_bytes()).hexdigest()
    first["datasets"]["sha256"] = digest
    result = run(db, "geo-enrich", **JOIN, scope=json.dumps(first), bbox="-1,-1,4,1")
    before = query(db, "MATCH (r:GeoImportRun) RETURN count(r) AS n")
    explanation = inspect(db, "source", "A")
    item, = explanation["matches"]
    assert item["publication"]["run"] == result["run"], item
    assert item["datasets"]["sha256"] == digest and item["extent"], item
    assert item["fact"]["to"] == "Z" and explanation["unmanaged"][0]["predicate"] == "NEAR"
    assert inspect(db, "assertion", item["assertion"])["matches"] == [item]
    reduced = {**JOIN, "distance_m": 40}
    next_scope = dict(first, expectedRevision=1, parameters="40m")
    dry = run(db, "geo-enrich", **reduced, scope=json.dumps(next_scope), dry_run=True)
    preview = root / "preview.json"
    preview.write_text(json.dumps(dry))
    plan = inspect(db, "diff", preview)
    assert len(plan["order"]) == 1 and "A" in plan["affectedKeys"]
    assert query(db, "MATCH (r:GeoImportRun) RETURN count(r) AS n") == before
    print("Read-only plan", plan["order"], "source SHA-256", digest)
