"""Offline gateway and host simulator control for the fictional Lab survey."""

import csv
import hashlib
import json
from pathlib import Path
import sqlite3
import struct
import subprocess
import tempfile
from contextlib import closing

from shapely import from_wkt

HERE = Path(__file__).resolve().parent
PACKS = HERE.parent / "packs"
WIRE = struct.Struct("<4sHHIIIHH8h")


def digest(data):
    return hashlib.sha256(data).hexdigest()


def prepare(revision):
    path = PACKS / f"warehouse{revision}.json"
    data = path.read_bytes()
    if digest(data) != json.loads((PACKS / "sha256.json").read_bytes())[path.name]:
        raise ValueError("untrusted source")
    p = json.loads(data)
    (zone,) = [w for k, _, w in p["layers"]["Building"] if k == "long"]
    geom = from_wkt(zone)
    roads = {key: (a, b, m) for key, a, b, m in p["roads"]}
    if (
        p["crs"] != "local:Lab"
        or revision != p["revision"]
        or not geom.equals(geom.envelope)
        or roads["up"] != ("a", "c", 800)
        or roads["down"] != ("c", "b", 800)
        or roads["road/0/f"] != ("a", "b", 1000)
    ):
        raise ValueError("unsupported source")
    box = [round(x * 10) for x in (*p["extentM"], *geom.bounds)]
    return WIRE.pack(b"SRF1", 1, 10, revision, 1800000000, 1800003600, 1, 1, *box), zone


def verify(data, pin):
    if len(data) != WIRE.size or digest(data) != pin:
        raise ValueError("damage in transit")
    return data


def graph(root, zone, samples):
    def run(*args):
        return subprocess.check_output(
            ["relate", *args, "-d", str(root / "graph")], cwd=root, text=True
        )

    for label, rows in (
        ("Building", [("long", zone)]),
        ("Probe", [(str(i), f"POINT ({x / 10} {y / 10})") for i, (x, y, _) in enumerate(samples)]),
    ):
        path = root / f"{label}.csv"
        with path.open("w", newline="") as f:
            csv.writer(f).writerows([("id", "wkt"), *rows])
        run("run", "geo-import", str(path), "--label", label, "--key", "id", "--frame", "Lab")
    run(
        "run",
        "geo-enrich",
        "--from",
        "Probe",
        "--to",
        "Building",
        "--predicate",
        "intersects",
        "--type",
        "INSIDE",
    )
    query = "MATCH (p:Probe)-[:INSIDE]->(:Building {key:'long'}) RETURN p.key AS id"
    return {
        int(json.loads(line)["id"]) for line in run("query", "--mode", "jsonl", query).splitlines()
    }


def receive(db, event):
    old = db.execute("select * from events where device=? and id=?", event[:2]).fetchone()
    if old and old != event:
        raise ValueError("conflicting event")
    if not old:
        db.execute("insert into events values(?,?,?,?,?,?)", event)


def replay(root):
    exe = root / "test"
    subprocess.run(
        ["cc", "-std=c11", "-Wall", "-Wextra", "-Werror", "-O2", HERE / "sim.c", "-o", exe],
        check=True,
    )
    packets = b""
    for rev in (1, 2):
        record, zone = prepare(rev)
        # The receiver has an independent copy of this pin from trusted preparation.
        pin = digest(record)
        for damaged in (record[:-1], record[:35] + bytes([record[35] ^ 1]) + record[36:]):
            try:
                verify(damaged, pin)
            except ValueError:
                continue
            raise AssertionError("accepted corruption")
        packets += verify(record, pin)
    samples = [
        (x, y, 1)
        for x in (4496, 4499, 4500, 4504, 5000, 5496, 5500, 5504)
        for y in (296, 300, 304, 350, 396, 400, 404)
    ] + [(5000, 350, 60), (11500, 0, 0)]
    script = "".join(f"{x} {y} {a}\n" for x, y, a in samples).encode()
    lines = subprocess.check_output([exe], input=packets + script).decode().splitlines()
    decisions = [int(s.split()[1]) for s in lines if s.startswith("decision ")]
    truth = graph(root, zone, samples)
    assert decisions[-2:] == [2, 3] and decisions[10] == 2
    assert len(decisions) == len(samples) and len(truth) == 26, truth
    resolved = []
    for index, action in enumerate(decisions):
        if action in (0, 1):
            assert action == (index in truth)
        elif action == 2:
            # Nominal point only. Preserve the uncertainty for human review.
            resolved.append((index, index in truth))
        else:
            assert action == 3 and index == len(samples) - 1
    print(
        "graph checks",
        len(samples),
        "direct",
        decisions.count(0),
        "bypass",
        decisions.count(1),
        "review (nominal intersections)",
        len(resolved),
        sum(inside for _, inside in resolved),
        "outside",
        decisions.count(3),
    )
    events = [("sim", *map(int, s.split()[1:])) for s in lines if s.startswith("event ")]
    with closing(sqlite3.connect(root / "gateway.db")) as db:
        db.execute(
            "create table events(device,id,time,revision,zone,action,primary key(device,id))"
        )
        for _ in range(2):
            with db:
                for event in events:
                    receive(db, event)
        assert db.execute(
            "select revision,action,count(*) from events group by revision,action order by revision"
        ).fetchall() == [(1, 1, 1), (2, 0, 7)]
        try:
            receive(db, (*events[0][:-1], 0))
        except ValueError:
            pass
        else:
            raise AssertionError("conflicting replay")
    print(*lines[-3:], sep="\n")
    print("events", len(events), "rule bytes", WIRE.size)


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as folder:
        replay(Path(folder))
