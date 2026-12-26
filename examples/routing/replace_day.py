"""Publish one complete, checked service day. Uses the installed Relate CLI."""
from hashlib import sha256
import json
import os
from pathlib import Path
import subprocess
from tempfile import TemporaryDirectory, mkdtemp
from zipfile import ZipFile, ZipInfo


def fixture(path, exception):
    """Synthetic UTC service. Two trips run both days. The fast bus is withdrawn on Tuesday."""
    tables = {
        "agency": "agency_id,agency_name,agency_url,agency_timezone\nX,Example,https://example.org,UTC",
        "routes": "route_id,agency_id,route_short_name,route_long_name,route_type\nR,X,1,Shuttle,3",
        "trips": "route_id,service_id,trip_id,direction_id\nR,Daily,In,0\nR,Daily,Local,0\nR,Fast,Express,0",
        "stops": "stop_id,stop_name,stop_lat,stop_lon\nA,Start,45,-122.02\nB,Exit,45,-122\n"
                 "C,Change,45,-121.997\nD,End,45,-121.98\nE,Nearby,45,-122.001",
        "calendar": "service_id,monday,tuesday,wednesday,thursday,friday,saturday,sunday,start_date,end_date\n"
                    "Daily,1,1,1,1,1,1,1,20270101,20270131\nFast,1,1,1,1,1,1,1,20270101,20270131",
        "transfers": "from_stop_id,to_stop_id,transfer_type,min_transfer_time\nB,C,2,180",
        "stop_times": "trip_id,arrival_time,departure_time,stop_id,stop_sequence\n"
                      "In,08:00:00,08:00:00,A,1\nIn,08:08:00,08:08:00,B,2\n"
                      "Express,08:12:00,08:12:00,C,1\nExpress,08:20:00,08:20:00,D,2\n"
                      "Local,08:16:00,08:16:00,C,1\nLocal,08:25:00,08:25:00,D,2",
    }
    if exception:
        tables["calendar_dates"] = "service_id,date,exception_type\nFast,20270112,2"
    with ZipFile(path, "w") as archive:
        for table, body in tables.items():
            archive.writestr(ZipInfo(table + ".txt"), body + "\n")


def query(db, statement):
    text = subprocess.check_output(["relate", "query", "--mode", "jsonl", statement, "-d", db], text=True)
    return [json.loads(row)["fact"] for row in text.splitlines()]


def run(db, tool, *args):
    result = json.loads(subprocess.check_output(
        ["relate", "run", tool, *args, "-d", db, "--json"], text=True))
    # The probe is stop-to-stop and makes no external coverage assertion.
    expected = [
        "Only stored calls and transfers were searched. Street access and egress are excluded.",
        "Network coverage is unknown. A missing path cannot establish absence outside this extract.",
    ] if tool == "geo-route" else []
    if result["status"] not in ("complete", "window") or result["skipped"] or result["warnings"] != expected:
        raise RuntimeError(result["message"] + str(result["warnings"]))
    return result


def facts(db):
    return {
        "calls": query(db, "MATCH (t:StopTime) RETURN [t.key,t.stopKey,t.departsS] AS fact ORDER BY t.key"),
        "trips": query(db, "MATCH (t:Trip) RETURN t.key AS fact ORDER BY t.key"),
        "transfers": query(db, "MATCH (a)-[r:TRANSFER]->(b) "
                           "RETURN [a.key,b.key,r.source,r.minTransferS] AS fact ORDER BY a.key,b.key"),
        "rides": query(db, "MATCH (a)-[:RIDE]->(b) RETURN [a.key,b.key] AS fact ORDER BY a.key"),
        "waits": query(db, "MATCH (a)-[:WAIT]->(b) RETURN [a.key,b.key] AS fact ORDER BY a.key"),
        "journey": query(db, "MATCH (p:RoutePath) RETURN [p.key,p.arriveS,p.legs] AS fact"),
    }


def stage(root, source, date, radius, *, windowed=True, interrupt=False):
    # Always allocate a new location, even when retrying the same delivery.
    folder = Path(mkdtemp(prefix=date + "-", dir=root))
    db = folder / "db"
    feed = folder / "feed.zip"
    feed.write_bytes(source.read_bytes())
    manifest = {"date": date, "timezone": "UTC", "feedSHA256": sha256(feed.read_bytes()).hexdigest(),
                "proximityM": radius, "declaredTransfers": True, "streetRevision": None,
                "windows": [], "directory": folder.name}
    offset = 0
    while True:
        flags = ["--max-trips", "1", "--offset", str(offset)] if windowed else []
        r = run(db, "gtfs-to-graph", feed, "--date", date, "--time-expanded", "--transfer-m", str(radius), *flags)
        manifest["windows"].append([offset, r["run"], r["status"]])
        if r["status"] == "complete":
            break
        if interrupt:
            raise InterruptedError("Partial timetable remains unpublished")
        if r["nextOffset"] is None or r["nextOffset"] <= offset:
            raise ValueError("Missing or stalled trip offset")
        offset = r["nextOffset"]
    journey = run(db, "geo-route", "--mode", "transit", "--from-stop", "A", "--to-stop", "D", "--depart", "07:55")
    if journey["status"] != "complete" or not journey["details"]["found"]:
        raise ValueError("Representative journey missing")
    manifest["facts"] = facts(db)
    (folder / "manifest.json").write_text(json.dumps(manifest, indent=2))
    return manifest


def validate_service(manifest):
    """Independent service expectations for this two-date fixture."""
    day = manifest["date"]
    monday = day == "20270111"
    if day not in ("20270111", "20270112") or manifest["proximityM"] != (100 if monday else 25):
        raise ValueError("Unrecognized service policy")
    expected = ["In", "Local"]
    transfers = [["B", "C", "transfers.txt", 180]]
    if monday:
        expected.insert(0, "Express")
        transfers += [["B", "E", "proximity", 57], ["E", "B", "proximity", 57]]
    actual = manifest["facts"]
    keys = [f"{trip}/{seq}" for trip in expected for seq in (1, 2)]
    if (actual["trips"] != expected or [r[0] for r in actual["calls"]] != keys
            or actual["transfers"] != transfers or len(actual["journey"]) != 1):
        raise ValueError("Unexpected trip, call, transfer or journey keys")
    key, arrival, legs = actual["journey"][0]
    buses = [leg["tripKey"] for leg in json.loads(legs)]
    if (key != "route/A/D/transit/28500" or arrival != (30000 if monday else 30300)
            or buses != ["In", "walk", "Express" if monday else "Local"]):
        raise ValueError("Unexpected journey")
    print(day, len(keys), "calls", transfers, buses, "arrival", arrival, "service seconds")


def publish(root, manifest, reference):
    # Validation uses an independent, unwindowed load and the fixture's service contract.
    folder = root / manifest["directory"]
    if any(manifest[k] != reference[k] for k in (
            "date", "timezone", "feedSHA256", "proximityM", "declaredTransfers", "streetRevision")):
        raise ValueError("Different service day or source policy")
    if sha256((folder / "feed.zip").read_bytes()).hexdigest() != manifest["feedSHA256"]:
        raise ValueError("Changed feed bytes")
    actual = facts(folder / "db")
    validate_service(manifest)
    if actual != reference["facts"] or actual != manifest["facts"] or manifest["windows"][-1][-1] != "complete":
        raise ValueError("Reopened candidate does not match expected service")
    pending = root / "pending.json"
    pending.write_text(json.dumps(manifest))
    os.replace(pending, root / "active.json")


def active(root):
    current = json.loads((root / "active.json").read_text())
    if facts(root / current["directory"] / "db") != current["facts"]:
        raise ValueError("Changed active snapshot")
    return current


def exercise(root):
    observations = root / "observations.json"
    observations.write_text('["visit-B"]')
    monday = (root / "v1.zip", "20270111", 100)
    tuesday = (root / "v2.zip", "20270112", 25)
    fixture(monday[0], False)
    fixture(tuesday[0], True)
    first = stage(root, *monday)
    baseline = stage(root, *monday, windowed=False)
    publish(root, first, baseline)
    try:
        stage(root, *tuesday, interrupt=True)
    except InterruptedError:
        assert active(root) == first
    else:
        raise AssertionError("Expected partial delivery")
    second = stage(root, *tuesday)
    try:
        publish(root, second, baseline)
    except ValueError:
        assert active(root) == first
    else:
        raise AssertionError("Cross-day verification should fail")
    clean = stage(root, *tuesday, windowed=False)
    publish(root, second, clean)
    assert active(root) == second
    publish(root, first, baseline)
    assert active(root) == first
    publish(root, second, clean)
    assert active(root) == second
    assert json.loads(observations.read_text()) == ["visit-B"]


if __name__ == "__main__":
    with TemporaryDirectory() as temp:
        exercise(Path(temp))
