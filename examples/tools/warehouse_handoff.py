"""Simulate a Nav2 Route Server handoff. No ROS, transport or motion commands."""
import argparse
import json
import math
from hashlib import sha256
from pathlib import Path

import networkx as nx
import relate
from shapely.geometry import LineString

SCHEMA = "warehouse-route/1"
FRAME = "warehouse"
TRANSFORM = "warehouse-map/1"
LIFT = "a0b1>upper"
TASK = "check-reader-7"


def project(x, y):
    """warehouse → map, +90 degrees and translation (120, 20) metres."""
    return [120 - y, 20 + x]


def inverse(x, y):
    return [y - 20, 120 - x]


def digest(value):
    wire = json.dumps(value, allow_nan=False, sort_keys=True, separators=(",", ":"))
    return sha256(wire.encode()).hexdigest()


def export(conn):
    """Stable local keys, snapshot-scoped integer IDs and synthetic constraints."""
    points = {}
    for r in conn.execute("""
        MATCH (w:Waypoint)
        RETURN w.key AS id, w.frame AS frame, w.floor AS floor, w.loc AS pos ORDER BY id
    """):
        if r["frame"] != FRAME or r["floor"] != 0 or r["id"] in points:
            raise ValueError("Expected unique ground-floor warehouse waypoints")
        points[r["id"]] = (project(r["pos"].x, r["pos"].y), 0)
    # This controlled addition is never written to the source graph.
    points["upper"] = (points["a0b1"][0], 1)
    lanes = [(r["key"], r["a"], r["b"], float(r["metres"])) for r in conn.execute("""
        MATCH (a:Waypoint)-[l:LANE]->(b:Waypoint)
        RETURN a.key AS a, b.key AS b, l.key AS key, l.lengthM AS metres ORDER BY key
    """)]
    lanes.extend([(LIFT, "a0b1", "upper", 3.5), ("upper>a0b1", "upper", "a0b1", 3.5)])
    if len({e[0] for e in lanes}) != len(lanes) or len({e[1:3] for e in lanes}) != len(lanes):
        raise ValueError("Duplicate or parallel warehouse lanes need an explicit selection policy")
    shelf = conn.execute("""
        MATCH (s:Shelf {key:$id})-[:NEAREST_NODE]->(w:Waypoint)
        RETURN w.key AS node
    """, {"id": "s-a0b1L"}).single()
    assets = {"s-a0b1L": shelf["node"], "upper-reader": "upper"}
    ids = {key: i for i, key in enumerate(sorted(points), 1)}
    features = []
    for key, i in ids.items():
        xy, floor = points[key]
        features.append({"type": "Feature", "geometry": {"type": "Point", "coordinates": xy},
                         "properties": {"id": i, "frame": "map",
                                        "metadata": {"source": key, "level": floor}}})
    for i, (key, a, b, length) in enumerate(sorted(lanes), len(points) + 1):
        (start, lower), (end, upper) = points[a], points[b]
        if not math.isfinite(length) or length <= 0:
            raise ValueError("Invalid length")
        lift = lower != upper
        metadata = dict(source=key, level=lower, endLevel=upper, lengthM=length,
                        widthM=1.2 if lift else 1.4, clearanceM=2.0, maxSpeedMps=0.8,
                        action="reserve-lift" if lift else "traverse")
        features.append({"type": "Feature",
                         "geometry": {"type": "MultiLineString", "coordinates": [[start, end]]},
                         "properties": {"id": i, "startid": ids[a], "endid": ids[b],
                                        "metadata": metadata}})
    graph = dict(type="FeatureCollection", name="warehouse", features=features, schema=SCHEMA,
                 transform=TRANSFORM, assets=assets, sourceFrame=FRAME, simulatorOnly=True)
    return dict(graph, revision=digest(graph))


def mission(graph):
    return dict(task=TASK, asset="upper-reader", revision=graph["revision"], transform=TRANSFORM,
                nowS=101, pose=dict(frame="map", level=0, node="dock1", xy=project(8, -4), atS=100),
                widthM=0.8, marginM=0.1, heightM=1.6, maxAgeS=2, closed=[], lift=True)


def propose(graph, request):
    """Pure decision over recorded input. Any invalid evidence blocks the proposal."""
    def reject(reason):
        return dict(task=request.get("task"), decision="blocked", reason=reason)

    try:
        revision = graph["revision"]
        if (graph["schema"] != SCHEMA or graph["simulatorOnly"] is not True
                or graph["sourceFrame"] != FRAME or request["revision"] != revision
                or digest({k: v for k, v in graph.items() if k != "revision"}) != revision):
            return reject("revision")
        if not isinstance(request["task"], str) or not request["task"]:
            return reject("task")
        if graph["transform"] != TRANSFORM or request["transform"] != TRANSFORM:
            return reject("transform")
        pose = request["pose"]
        if not 0 <= request["nowS"] - pose["atS"] <= request["maxAgeS"] <= 2:
            return reject("pose age")
        if min(request["widthM"], request["heightM"]) <= 0 or request["marginM"] < 0:
            return reject("dimensions")
        if not all(math.isfinite(request[k]) for k in ("widthM", "heightM", "marginM")):
            return reject("dimensions")
        ids, coords, levels = {}, {}, {}
        edges = []
        for feature in graph["features"]:
            prop = feature["properties"]
            key = prop["metadata"]["source"]
            if feature["geometry"]["type"] == "Point":
                ids[prop["id"]] = key
                coords[key] = feature["geometry"]["coordinates"]
                levels[key] = prop["metadata"]["level"]
            else:
                edges.append(prop)
        start = pose["node"]
        if (pose["frame"] != "map" or levels[start] != pose["level"]
                or not math.dist(pose["xy"], coords[start]) <= 0.05):
            return reject("pose frame, level or position")
        if not set(request["closed"]) <= {p["metadata"]["source"] for p in edges}:
            return reject("unknown closure")
        net = nx.DiGraph()
        net.add_nodes_from(coords)
        for edge in edges:
            a, b = ids[edge["startid"]], ids[edge["endid"]]
            spec = edge["metadata"]
            if spec["source"] in request["closed"]:
                continue
            if levels[a] != levels[b] and (spec["action"] != "reserve-lift" or request["lift"] is not True):
                continue
            if (request["widthM"] + 2 * request["marginM"] > spec["widthM"]
                    or request["heightM"] + request["marginM"] > spec["clearanceM"]):
                continue
            net.add_edge(a, b, **spec)
        end = graph["assets"][request["asset"]]
        path = nx.shortest_path(net, start, end, weight="lengthM")
        legs = [net[a][b] for a, b in zip(path, path[1:])]
        return dict(task=request["task"], revision=revision, asset=request["asset"],
                    decision="simulation only", destination=end,
                    segments=[leg["source"] for leg in legs], actions=[leg["action"] for leg in legs],
                    lengthM=sum(leg["lengthM"] for leg in legs))
    except nx.NetworkXNoPath:
        return reject("no admissible route")
    except (KeyError, TypeError, ValueError, nx.NodeNotFound):
        return reject("missing or invalid evidence")


def reservation(a, b):
    """Conservative whole-leg occupancy of a straight, single-level capsule."""
    for item in (a, b):
        scalars = [item["startS"], item["endS"], item["widthM"], item["marginM"],
                   item["uncertaintyS"], *item["start"], *item["end"]]
        if len(scalars) != 9 or not all(math.isfinite(x) for x in scalars):
            raise ValueError("Invalid coordinates or timing")
        if (item["frame"] != FRAME or item["level"] not in (0, 1)
                or not item["startS"] < item["endS"] or not item["widthM"] > 0
                or not item["uncertaintyS"] >= 0 or not item["marginM"] >= 0):
            raise ValueError("Unknown or invalid reservation")
    def window(r):
        return r["startS"] - r["uncertaintyS"], r["endS"] + r["uncertaintyS"]

    def endpoints(r):
        return {(tuple(r["start"]), r["startS"]), (tuple(r["end"]), r["endS"])}

    same = a["level"] == b["level"]
    t0, t1 = window(a)
    u0, u1 = window(b)
    overlap = max(t0, u0) <= min(t1, u1)
    lines = [LineString([r["start"], r["end"]]) for r in (a, b)]
    clearance = lines[0].distance(lines[1]) - sum(r["widthM"]/2 + r["marginM"] for r in (a, b))
    return dict(endpoints=bool(same and endpoints(a) & endpoints(b)), overlap=overlap,
                gapM=round(clearance, 6), conflict=same and overlap and clearance <= 0)


def exercise(graph):
    job = mission(graph)
    base = propose(graph, job)
    reroute = propose(graph, dict(job, closed=["a0b0>a0b1"]))
    blocked = propose(graph, dict(job, lift=False))
    outgoing = dict(frame=FRAME, level=0, robot="A", start=[8, 0], end=[8, 4],
                    startS=10, endS=15, widthM=0.8, marginM=0.1, uncertaintyS=0.5)
    incoming = dict(outgoing, robot="B", start=outgoing["end"], end=outgoing["start"])
    later = dict(incoming, startS=17, endS=22)
    return dict(graph=graph, mission=job, result=base, closure=reroute, liftClosed=blocked,
                reservations=[outgoing, incoming, later], swap=reservation(outgoing, incoming),
                delayed=reservation(outgoing, later))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("store")
    parser.add_argument("output", type=Path)
    args = parser.parse_args()
    source = relate.connect(args.store, read_only=True)
    try:
        replay = exercise(export(source))
    finally:
        source.close()
    args.output.mkdir()
    for name, value in [("graph.geojson", replay["graph"]), ("replay.json", replay)]:
        (args.output / name).write_text(json.dumps(value, indent=2, allow_nan=False) + "\n")
    print(replay["result"])
