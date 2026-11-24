#!/usr/bin/env python3
"""A synthetic warehouse as a scene graph, in a local frame of metres.

Everything here is invented (no survey, no real building), so it carries no
licence. It is the test bed for local coordinate frames (ADR 0019): rooms,
shelves, docks and chargers are features whose ``loc`` is a Cartesian point
and whose ``geom`` is WKT in metres, all tied to one ``(:Frame)``; the
navigation graph is ``(:Waypoint)-[:LANE]->(:Waypoint)``, one relationship
per direction, in the shape the street network uses.

    conn = relate.connect(":memory:")
    make_warehouse.load(conn)

The layout: a storage hall of ``aisles`` aisles with shelves either side, a
cross-aisle at each end, a cold room off the far end reached through one
door, three docks along the near wall and two chargers.
"""

FRAME = "warehouse"

#: Spacing of the navigation graph, in metres.
STEP = 4.0


def _rect(x0, y0, x1, y1):
    return "POLYGON(({0} {1},{2} {1},{2} {3},{0} {3},{0} {1}))".format(x0, y0, x1, y1)


def build(aisles=6, bays=8):
    """Return ``(nodes, relationships)``: lists of ``(labels, properties)``
    and ``(type, start_key, end_key, properties)``. Points are ``(x, y)``
    tuples under ``loc``, turned into Cartesian points by :func:`load`."""
    nodes, rels = [], []
    width = (aisles + 1) * STEP * 2
    depth = (bays + 1) * STEP

    def feature(label, key, x, y, **props):
        nodes.append(([label], dict(key=key, loc=(x, y), frame=FRAME, floor=0, **props)))

    nodes.append((["Frame"], dict(key=FRAME, name="Synthetic warehouse", unit="m", widthM=width, depthM=depth + 12)))
    rooms = {
        "hall": ("Storage hall", "storage", (0, 0, width, depth)),
        "cold": ("Cold room", "cold", (width * 0.6, depth, width, depth + 12)),
        "bay": ("Loading bay", "dock", (0, -8, width, 0)),
    }
    for key, (name, kind, (x0, y0, x1, y1)) in rooms.items():
        feature("Room", key, (x0 + x1) / 2, (y0 + y1) / 2, name=name, kind=kind,
                geom=_rect(x0, y0, x1, y1), geomType="Polygon", areaM2=(x1 - x0) * (y1 - y0))

    def waypoint(key, x, y, kind, room):
        feature("Waypoint", key, x, y, kind=kind, room=room)
        rels.append(("WITHIN", key, room, {}))

    def lane(a, b, length):
        for s, t in ((a, b), (b, a)):  # one relationship per direction
            rels.append(("LANE", s, t, dict(key="{}>{}".format(s, t), lengthM=length)))

    # The aisles: a column of waypoints each, joined along the aisle, and
    # joined across at the first and the last bay (the two cross-aisles).
    for a in range(aisles):
        x = (a + 1) * STEP * 2
        for b in range(bays + 1):
            y = b * STEP
            waypoint("a{}b{}".format(a, b), x, y, "aisle", "hall")
            if b > 0:
                lane("a{}b{}".format(a, b - 1), "a{}b{}".format(a, b), STEP)
            if a > 0 and b in (0, bays):
                lane("a{}b{}".format(a - 1, b), "a{}b{}".format(a, b), STEP * 2)
            # A shelf either side of every bay but the cross-aisles.
            if 0 < b < bays:
                for side, dx in (("L", -STEP / 2), ("R", STEP / 2)):
                    shelf = "s-a{}b{}{}".format(a, b, side)
                    feature("Shelf", shelf, x + dx, y, sku="SKU-{:03d}".format((a * 31 + b * 7 + (side == "R")) % 240),
                            units=(a * 13 + b * 5) % 40 + 1)
                    rels.append(("NEAREST_NODE", shelf, "a{}b{}".format(a, b), dict(distanceM=STEP / 2)))
                    rels.append(("WITHIN", shelf, "hall", {}))

    # The docks, along the near wall: each a waypoint below the hall.
    for d, a in enumerate((0, aisles // 2, aisles - 1)):
        x = (a + 1) * STEP * 2
        key = "dock{}".format(d + 1)
        waypoint(key, x, -4.0, "dock", "bay")
        lane(key, "a{}b0".format(a), 4.0)
        feature("Dock", "d{}".format(d + 1), x, -7.0, name="Dock {}".format(d + 1))
        rels.append(("NEAREST_NODE", "d{}".format(d + 1), key, dict(distanceM=3.0)))

    # The cold room: one door from the last aisle's far end, one waypoint inside.
    last = aisles - 1
    door_x = (last + 1) * STEP * 2
    waypoint("cold-door", door_x, depth + 2.0, "door", "cold")
    waypoint("cold-in", door_x, depth + 8.0, "aisle", "cold")
    lane("a{}b{}".format(last, bays), "cold-door", STEP + 2.0)
    lane("cold-door", "cold-in", 6.0)
    rels.append(("TOUCHES", "hall", "cold", dict(via="cold-door")))
    rels.append(("TOUCHES", "bay", "hall", dict(via="dock1")))

    # Two chargers: one in the hall's far corner, one inside the cold room.
    for key, at in (("charger1", "a0b{}".format(bays)), ("charger2", "cold-in")):
        w = next(p for labels, p in nodes if p["key"] == at)
        feature("Charger", key, w["loc"][0] - 1.5, w["loc"][1] + 1.0, name=key)
        rels.append(("NEAREST_NODE", key, at, dict(distanceM=1.8)))
    return nodes, rels


def load(conn, **kwargs):
    """Build the warehouse and write it to ``conn``. Returns the counts."""
    nodes, rels = build(**kwargs)
    by_label = {}
    for labels, props in nodes:
        by_label.setdefault(labels[0], []).append(props)
    for label, rows in by_label.items():
        point = ", n.loc = point({x: row.loc[0], y: row.loc[1]})" if "loc" in rows[0] else ""
        conn.execute(
            "UNWIND $rows AS row CREATE (n:" + label + ") SET n = row" + point,
            {"rows": [dict(r, loc=list(r["loc"])) if "loc" in r else r for r in rows]},
        )
    by_type = {}
    for rel_type, a, b, props in rels:
        by_type.setdefault(rel_type, []).append({"a": a, "b": b, "p": props})
    for rel_type, rows in by_type.items():
        conn.execute(
            "UNWIND $rows AS row MATCH (a {key: row.a}), (b {key: row.b}) "
            "CREATE (a)-[r:" + rel_type + "]->(b) SET r = row.p",
            {"rows": rows},
        )
    return {"nodes": len(nodes), "relationships": len(rels)}


def write_fixtures(out_dir, **kwargs):
    """Write the warehouse as files a `geo-import --frame warehouse` reads
    (`fixtures/warehouse/`): rooms and waypoints as GeoJSON whose
    coordinates are the frame's metres, shelves as CSV with a WKT column,
    and the lanes as a CSV of `from,to,lengthM` (a network is written with
    Cypher or by an importer, not by `geo-import`)."""
    import csv
    import json
    import os

    nodes, rels = build(**kwargs)
    os.makedirs(out_dir, exist_ok=True)

    def geojson(name, label, geometry):
        features = []
        for labels, p in nodes:
            if labels[0] != label:
                continue
            props = {k: v for k, v in p.items() if k not in ("key", "loc", "geom", "geomType", "frame", "floor", "areaM2")}
            features.append({"type": "Feature", "id": p["key"], "properties": props, "geometry": geometry(p)})
        with open(os.path.join(out_dir, name), "w", encoding="utf-8") as f:
            f.write('{"type":"FeatureCollection","features":[\n')
            f.write(",\n".join(" " + json.dumps(x, separators=(",", ":")) for x in features))
            f.write("\n]}\n")

    def ring(p):
        body = p["geom"][len("POLYGON(("):-2]
        return {"type": "Polygon", "coordinates": [[[float(v) for v in pair.split()] for pair in body.split(",")]]}

    geojson("rooms.geojson", "Room", ring)
    geojson("waypoints.geojson", "Waypoint", lambda p: {"type": "Point", "coordinates": list(p["loc"])})
    with open(os.path.join(out_dir, "shelves.csv"), "w", newline="", encoding="utf-8") as f:
        w = csv.writer(f, lineterminator="\n")
        w.writerow(["key", "sku", "units", "wkt"])
        for labels, p in nodes:
            if labels[0] == "Shelf":
                w.writerow([p["key"], p["sku"], p["units"], "POINT({} {})".format(*p["loc"])])
    for name, label in (("docks.csv", "Dock"), ("chargers.csv", "Charger")):
        with open(os.path.join(out_dir, name), "w", newline="", encoding="utf-8") as f:
            w = csv.writer(f, lineterminator="\n")
            w.writerow(["key", "name", "wkt"])
            for labels, p in nodes:
                if labels[0] == label:
                    w.writerow([p["key"], p["name"], "POINT({} {})".format(*p["loc"])])
    with open(os.path.join(out_dir, "lanes.csv"), "w", newline="", encoding="utf-8") as f:
        w = csv.writer(f, lineterminator="\n")
        w.writerow(["from", "to", "lengthM"])
        for rel_type, a, b, props in rels:
            if rel_type == "LANE":
                w.writerow([a, b, props["lengthM"]])


def link(store_dir, fixtures_dir):
    """Finish a store whose features `geo-import --frame` wrote: the lanes
    between waypoints (a network is written with Cypher or by an importer,
    one relationship per direction with its `lengthM`), and each
    waypoint's room, from the `room` property it was imported with."""
    import csv
    import os

    import relate

    with open(os.path.join(fixtures_dir, "lanes.csv"), encoding="utf-8") as f:
        lanes = [{"a": r["from"], "b": r["to"], "m": float(r["lengthM"])} for r in csv.DictReader(f)]
    conn = relate.connect(store_dir)
    try:
        conn.execute(
            "UNWIND $rows AS l MATCH (a:Waypoint {key: l.a}), (b:Waypoint {key: l.b}) "
            "MERGE (a)-[r:LANE {key: l.a + '>' + l.b}]->(b) SET r.lengthM = l.m",
            {"rows": lanes},
        )
        conn.execute(
            "MATCH (w:Waypoint), (r:Room) WHERE r.key = w.room MERGE (w)-[:WITHIN]->(r)"
        )
    finally:
        conn.close()
    return len(lanes)


#: The fleet's jobs: robot -> (start waypoint, goal waypoint).
JOBS = {"r1": ("dock1", "a5b8"), "r2": ("dock3", "a0b8"), "r3": ("a3b8", "dock2")}

#: Seconds per planning step, and the robots' speed in metres per second.
TICK = 2
SPEED = 1.0


def plan_fleet(lanes, jobs=None, horizon=400):
    """Collision-free paths through space and time for a fleet, planned one
    robot after another around the reservations of those before it.

    ``lanes`` is an iterable of ``(from, to, lengthM)``; the result maps each
    robot to its path as ``[(waypoint, tick), …]``. A robot may wait, and no
    two hold the same waypoint or the same lane at once.
    """
    import heapq
    import math

    out = {}
    for a, b, length in lanes:
        out.setdefault(a, []).append((b, max(1, math.ceil(length / SPEED / TICK))))

    def one(start, goal, nodes_taken, lanes_taken):
        queue, seen = [(0, start, [(start, 0)])], set()
        while queue:
            t, node, path = heapq.heappop(queue)
            if node == goal:
                return path
            if (node, t) in seen or t > horizon:
                continue
            seen.add((node, t))
            if (node, t + 1) not in nodes_taken:  # wait
                heapq.heappush(queue, (t + 1, node, path + [(node, t + 1)]))
            for nxt, d in out.get(node, ()):  # ride a lane
                lane = frozenset((node, nxt))
                span = range(t, t + d + 1)
                if any((nxt, k) in nodes_taken for k in span[1:]) or any(
                    (lane, k) in lanes_taken for k in span
                ):
                    continue
                heapq.heappush(queue, (t + d, nxt, path + [(nxt, t + d)]))
        return None

    nodes_taken, lanes_taken, plans = set(), set(), {}
    for robot, (start, goal) in (jobs or JOBS).items():
        path = one(start, goal, nodes_taken, lanes_taken)
        if path is None:
            raise ValueError(f"no plan for {robot} from {start} to {goal}")
        plans[robot] = path
        for (a, ta), (b, tb) in zip(path, path[1:]):
            for k in range(ta, tb + 1):
                nodes_taken.add((b, k))
                nodes_taken.add((a, ta))
                if a != b:
                    lanes_taken.add((frozenset((a, b)), k))
        for k in range(path[-1][1], path[-1][1] + 200):  # it stays where it stops
            nodes_taken.add((path[-1][0], k))
    return plans


def timetable(plans):
    """A fleet's plans in the transit shape: each waypoint a robot holds is
    a call (``StopTime`` rows) and consecutive calls are joined (``RIDE``
    rows). Consecutive ticks at one waypoint merge into one call."""
    calls, rides = [], []
    for robot, path in plans.items():
        merged = []
        for node, t in path:
            if merged and merged[-1][0] == node:
                merged[-1][2] = t
            else:
                merged.append([node, t, t])
        for seq, (node, arrive, depart) in enumerate(merged, 1):
            calls.append(
                {
                    "key": f"{robot}/{seq}",
                    "tripKey": robot,
                    "routeKey": robot,
                    "stopKey": node,
                    "seq": seq,
                    "arrivesS": arrive * TICK,
                    "departsS": depart * TICK,
                }
            )
            if seq > 1:
                rides.append(
                    {
                        "a": f"{robot}/{seq - 1}",
                        "b": f"{robot}/{seq}",
                        "seconds": (arrive - merged[seq - 2][2]) * TICK,
                    }
                )
    return calls, rides


def store_plan(conn, plans):
    """Write a fleet's plans as a timetable over the waypoints:
    ``(:StopTime)-[:AT]->(:Waypoint)`` and ``(:StopTime)-[:RIDE]->(:StopTime)``,
    the time-expanded transit shape of ``docs/conventions.md``. Merges on
    each call's key, so planning again replaces nothing it did not write."""
    calls, rides = timetable(plans)
    conn.execute(
        "UNWIND $rows AS row MATCH (w:Waypoint {key: row.stopKey}) "
        "MERGE (st:StopTime {key: row.key}) SET st += row MERGE (st)-[:AT]->(w)",
        {"rows": calls},
    )
    conn.execute(
        "UNWIND $rows AS row MATCH (a:StopTime {key: row.a}), (b:StopTime {key: row.b}) "
        "MERGE (a)-[r:RIDE]->(b) SET r.seconds = row.seconds",
        {"rows": rides},
    )
    return len(calls), len(rides)


def plan(store_dir):
    """Plan the fleet's jobs over a built store's lanes and store the plan."""
    import relate

    conn = relate.connect(store_dir)
    try:
        lanes = [
            (r["a"], r["b"], r["m"])
            for r in conn.execute(
                "MATCH (a:Waypoint)-[l:LANE]->(b:Waypoint) "
                "RETURN a.key AS a, b.key AS b, l.lengthM AS m ORDER BY a, b"
            )
        ]
        return store_plan(conn, plan_fleet(lanes))
    finally:
        conn.close()


if __name__ == "__main__":
    import sys

    if len(sys.argv) == 4 and sys.argv[1] == "link":
        print("linked", link(sys.argv[2], sys.argv[3]), "lanes")
    elif len(sys.argv) == 3 and sys.argv[1] == "plan":
        calls, rides = plan(sys.argv[2])
        print("planned", calls, "calls and", rides, "rides")
    elif len(sys.argv) == 2:
        write_fixtures(sys.argv[1])
        print("wrote", sys.argv[1])
    else:
        import relate

        connection = relate.connect(":memory:")
        print(load(connection))
