"""Replay the offline building inspection decision with the Relate 1.7 CLI.

From the checkout, after installing the extensions, run
python3 examples/routing/inspect_shift.py. Requires only the standard library.
"""
import json
from pathlib import Path
import subprocess
import tempfile

HERE = Path(__file__).resolve().parent
DATA = HERE.parent / "roadside" / "public"


def rehearse(db):
    def cli(*args):
        return subprocess.check_output(["relate", *args, "-d", db], text=True)

    def run(tool, *args):
        report = json.loads(cli("run", tool, *args, "--json"))
        if report["status"] != "complete" or report["skipped"]:
            raise RuntimeError(report["message"])
        return report

    def query(statement):
        return [json.loads(row) for row in cli("query", "--mode", "jsonl", statement).splitlines()]

    run("geo-import", DATA / "sections.geojson", "--label", "Section", "--key", "section")
    source = run("overture-to-graph", DATA / "buildings.parquet", "--theme", "buildings")
    join = run("geo-enrich", "--from", "Section", "--to", "Building", "--predicate", "dwithin",
               "--distance-m", "100", "--geometry", "--type", "NEAR", "--props", "distanceM")
    for name in ("network", "staging"):
        query((HERE / f"{name}.cypher").read_text())
    work = query((HERE / "inspections.cypher").read_text())
    assert work == [{"building": key, "stage": "b"} for key in ("long", "shared")], work
    stage = work[0]["stage"]
    keys = [item["building"] for item in work]
    print("Building import", source["run"], "· footprint join", join["run"])
    print("Within 100 m and assigned to", stage, keys)

    def drive(stops, closed=()):
        payload = json.dumps({"stops": stops, "closed": closed})
        report = run("geo-route", "--mode", "waypoints", "--request", payload,
                     "--profile", "drive", "--snap-mode", "edge")
        return report["details"]["result"]

    shift = json.loads((HERE / "shift.json").read_text())
    closure = [shift["at"]]
    trip = ["a", stage, "a"]
    baseline = drive(trip)
    assert baseline["ok"] and baseline["lengthM"] == 2000
    print(shift["pack"], "open · outbound", baseline["legs"][0]["lengthM"], "m · round trip", keys)
    out = drive(trip[:2], closure)
    back = drive(trip, closure)
    assert out["ok"] and out["lengthM"] == 1600
    assert not back["ok"] and back["leg"] == 1 and back["reason"] == "unreachable"
    print(shift["closure"], "· outbound", out["lengthM"], "m", keys,
          "· round trip [] · leg", back["leg"], back["reason"])
    assert drive(trip) == baseline
    print("Reset · round trip", baseline["lengthM"], "m", keys)


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as tmp:
        rehearse(Path(tmp) / "inspection")
