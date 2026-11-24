#!/usr/bin/env python3
"""The parts of the `one-way-out` store's build that no package does
(`examples/tools/stores/one-way-out.sh`, `docs/recipes/single-egress.md`).

    make_egress.py pockets <store> <out dir> <minLon,minLat,maxLon,maxLat>
    make_egress.py link    <store> <out dir>
    make_egress.py check   <store> <minLon,minLat,maxLon,maxLat>

`pockets` reads the street network back from the store and finds its
bridges: the streets whose closure cuts junctions off. A *pocket* is
everything behind one such street, seen from the rest of the map: the
junctions that lose every way out when that one street is closed. It
writes them as features for `geo-import` (`pockets.geojson`: each pocket's
streets as lines, with how many junctions it holds, how much street, how
far its farthest junction is from the gate, and where the gate is) and
their members (`members.csv`).

What "out" means: the store is an extract, so its edge is not the end of
the road. Every junction outside the box given here (pass the import's box
shrunk by a margin) counts as *outside*, and outside is one place: a street
that leaves the box is a way out, and a pocket is only what cannot reach
the edge once its gate is closed. Nothing that touches the margin is
called a pocket.

What it does not know: only streets a car may use are read (`car` on the
relationship, in either direction), and a closure is of one piece of street
between two junctions. Gates and bollards are not in the network
(`osm-to-graph` does not read barriers), a one-way street counts as a way
out in both directions, and a track no car may use is not a way out here
though it may be one on the day.

`link` writes the membership with Cypher: `(:Junction)-[:IN_POCKET]->
(:Pocket)` and `(:Pocket)-[:GATE]->(:Junction)`, the junction on the open
side of the one street out.

The bridge search is Tarjan's, in about forty lines; no package has it.
`check` verifies it the slow way, by closing every street in turn (the
build does not run it; `docs/recipes/single-egress.md` records its answer).
"""

import csv
import json
import os
import sys


# --- the network, read back from the store --------------------------------------


def _line(wkt):
    """The coordinates of a `LINESTRING(...)`."""
    body = wkt[wkt.index("(") + 1 : wkt.rindex(")")]
    return [[float(v) for v in pair.split()[:2]] for pair in body.split(",")]


def read_network(conn):
    """Junction positions, and the streets a car may use as undirected
    pieces: the two directions of one piece of a way are one street."""
    at = {}
    for r in conn.execute("MATCH (j:Junction) RETURN j.key AS key, j.loc.x AS x, j.loc.y AS y"):
        at[r["key"]] = (r["x"], r["y"])
    pieces = {}
    rows = conn.execute(
        "MATCH (a:Junction)-[s:SEGMENT]->(b:Junction) WHERE s.car = true "
        "RETURN a.key AS a, b.key AS b, s.key AS key, s.name AS name, s.class AS class, "
        "s.lengthM AS m, s.geom AS geom"
    )
    for r in rows:
        piece = r["key"].rsplit("/", 1)[0]
        if piece in pieces:
            continue
        pieces[piece] = {
            "a": r["a"],
            "b": r["b"],
            "name": r["name"],
            "class": r["class"],
            "m": r["m"],
            "line": _line(r["geom"]) if r["geom"] else [list(at[r["a"]]), list(at[r["b"]])],
        }
    return at, pieces


# --- bridges ---------------------------------------------------------------------

OUTSIDE = "<outside>"


def bridges(adjacency, root):
    """Tarjan's bridge search from `root`, without recursion. `adjacency`
    maps a node to `(neighbour, edge id)` pairs; two edges between the same
    pair are two ids, so neither is a bridge. Returns the bridges as
    `(parent, child, edge id)` in the search tree, and each node's parent."""
    order, low, parent = {root: 0}, {root: 0}, {root: (None, None)}
    found = []
    stack = [(root, iter(adjacency[root]))]
    while stack:
        node, edges = stack[-1]
        for neighbour, edge in edges:
            if edge == parent[node][1]:
                continue
            if neighbour in order:
                low[node] = min(low[node], order[neighbour])
                continue
            order[neighbour] = low[neighbour] = len(order)
            parent[neighbour] = (node, edge)
            stack.append((neighbour, iter(adjacency[neighbour])))
            break
        else:
            stack.pop()
            up, edge = parent[node]
            if up is not None:
                low[up] = min(low[up], low[node])
                if low[node] > order[up]:
                    found.append((up, node, edge))
    return found, parent


def find_pockets(at, pieces, bbox):
    """Every pocket of the network inside `bbox`: `(gate junction, gate
    piece, member junctions)`, largest first."""
    min_lon, min_lat, max_lon, max_lat = bbox

    def place(key):
        x, y = at[key]
        return key if min_lon <= x <= max_lon and min_lat <= y <= max_lat else OUTSIDE

    adjacency = {OUTSIDE: []}
    for piece, p in pieces.items():
        a, b = place(p["a"]), place(p["b"])
        if a == b:
            continue  # a loop, or a street wholly outside
        adjacency.setdefault(a, []).append((b, piece))
        adjacency.setdefault(b, []).append((a, piece))
    found, parent = bridges(adjacency, OUTSIDE)
    cut = {edge for _, _, edge in found}
    # The part of the map that stays whole when any one street is closed:
    # what OUTSIDE still reaches without crossing a bridge.
    core, todo = {OUTSIDE}, [OUTSIDE]
    while todo:
        node = todo.pop()
        for neighbour, edge in adjacency[node]:
            if edge not in cut and neighbour not in core:
                core.add(neighbour)
                todo.append(neighbour)
    pockets = []
    for up, child, edge in found:
        if up not in core:
            continue  # a pocket inside a pocket: counted with the outer one
        members, todo = {child}, [child]
        while todo:
            node = todo.pop()
            for neighbour, e in adjacency[node]:
                if e != edge and neighbour not in members:
                    members.add(neighbour)
                    todo.append(neighbour)
        pockets.append((up, edge, members))
    pockets.sort(key=lambda p: (-len(p[2]), p[1]))
    unreached = [n for n in adjacency if n not in parent]
    return pockets, len(core) - 1, unreached


def _farthest(gate_end, members, pieces_in):
    """Network distance from the pocket end of the gate to its farthest
    junction (Dijkstra inside the pocket)."""
    import heapq

    near = {}
    for p in pieces_in:
        near.setdefault(p["a"], []).append((p["b"], p["m"]))
        near.setdefault(p["b"], []).append((p["a"], p["m"]))
    best = {gate_end: 0.0}
    heap = [(0.0, gate_end)]
    while heap:
        d, node = heapq.heappop(heap)
        if d > best.get(node, float("inf")):
            continue
        for neighbour, m in near.get(node, []):
            if neighbour in members and d + m < best.get(neighbour, float("inf")):
                best[neighbour] = d + m
                heapq.heappush(heap, (d + m, neighbour))
    return max(best.values())


def pockets(store_dir, out_dir, bbox):
    import relate

    conn = relate.connect(store_dir)
    try:
        at, pieces = read_network(conn)
    finally:
        conn.close()
    found, core, _ = find_pockets(at, pieces, bbox)
    os.makedirs(out_dir, exist_ok=True)
    degree = {}
    for p in pieces.values():
        if p["a"] != p["b"]:
            degree[p["a"]] = degree.get(p["a"], 0) + 1
            degree[p["b"]] = degree.get(p["b"], 0) + 1
    features, members_rows = [], []
    for _, edge, members in found:
        inside = [p for p in pieces.values() if p["a"] in members and p["b"] in members]
        gate_piece = pieces[edge]
        # The gate's two ends: the one inside the pocket, and the junction on
        # the open side (a real junction even when it lies in the margin).
        gate_end = gate_piece["b"] if gate_piece["a"] not in members else gate_piece["a"]
        gate = gate_piece["a"] if gate_end == gate_piece["b"] else gate_piece["b"]
        lines = [gate_piece["line"]] + [p["line"] for p in inside]
        length = gate_piece["m"] + sum(p["m"] for p in inside)
        mid = gate_piece["line"][len(gate_piece["line"]) // 2]
        if len(gate_piece["line"]) == 2:
            (x0, y0), (x1, y1) = gate_piece["line"]
            mid = [(x0 + x1) / 2, (y0 + y1) / 2]
        names = sorted({p["name"] for p in inside if p["name"]})
        key = "pocket/" + edge
        features.append(
            {
                "type": "Feature",
                "id": key,
                "geometry": {"type": "MultiLineString", "coordinates": lines}
                if len(lines) > 1
                else {"type": "LineString", "coordinates": lines[0]},
                "properties": {
                    "key": key,
                    "name": gate_piece["name"] or (names[0] if names else None),
                    "junctions": len(members),
                    "streets": len(names),
                    "deadEnds": sum(1 for m in members if degree.get(m, 0) == 1),
                    "streetM": round(length, 1),
                    "farthestM": round(gate_piece["m"] + _farthest(gate_end, members, inside), 1),
                    "gate": gate,
                    "gatePiece": edge,
                    "gateClass": gate_piece["class"],
                    "gateLon": round(mid[0], 7),
                    "gateLat": round(mid[1], 7),
                },
            }
        )
        members_rows.extend((key, m) for m in sorted(members))
    with open(os.path.join(out_dir, "pockets.geojson"), "w", encoding="utf-8") as f:
        json.dump({"type": "FeatureCollection", "features": features}, f)
    with open(os.path.join(out_dir, "members.csv"), "w", encoding="utf-8", newline="") as f:
        writer = csv.writer(f)
        writer.writerow(["pocket", "junction"])
        writer.writerows(members_rows)
    with open(os.path.join(out_dir, "gates.csv"), "w", encoding="utf-8", newline="") as f:
        writer = csv.writer(f)
        writer.writerow(["pocket", "gate"])
        writer.writerows((feat["properties"]["key"], feat["properties"]["gate"]) for feat in features)
    in_the_box = sum(1 for k in at if bbox[0] <= at[k][0] <= bbox[2] and bbox[1] <= at[k][1] <= bbox[3])
    return {
        "junctions": len(at),
        "streets": len(pieces),
        "inTheBox": in_the_box,
        "core": core,
        "pockets": len(features),
        "inPockets": len(members_rows),
        "largest": features[0]["properties"]["junctions"] if features else 0,
        # Junctions in the box that no street joins to the edge of the map:
        # an island, or a junction only a loop touches. Not judged.
        "notConnectedToTheEdge": in_the_box - core - len(members_rows),
    }


def check(store_dir, bbox):
    """The bridge search, checked the slow way: close every street in turn,
    flood the network from outside, and see what is no longer reached. Every
    gate must cut off exactly its pocket's members, and every other street
    that cuts something off must lie inside a pocket."""
    import relate

    conn = relate.connect(store_dir)
    try:
        at, pieces = read_network(conn)
    finally:
        conn.close()
    found, _, _ = find_pockets(at, pieces, bbox)

    def place(key):
        x, y = at[key]
        return key if bbox[0] <= x <= bbox[2] and bbox[1] <= y <= bbox[3] else OUTSIDE

    adjacency = {OUTSIDE: []}
    for piece, p in pieces.items():
        a, b = place(p["a"]), place(p["b"])
        if a != b:
            adjacency.setdefault(a, []).append((b, piece))
            adjacency.setdefault(b, []).append((a, piece))

    def reached(closed):
        seen, todo = {OUTSIDE}, [OUTSIDE]
        while todo:
            node = todo.pop()
            for neighbour, edge in adjacency[node]:
                if edge != closed and neighbour not in seen:
                    seen.add(neighbour)
                    todo.append(neighbour)
        return seen

    whole = reached(None)
    cuts = {}
    for piece in pieces:
        lost = whole - reached(piece)
        if lost:
            cuts[piece] = lost
    gates = {edge: members for _, edge, members in found}
    inner = [piece for piece in cuts if piece not in gates]
    return {
        "streetsClosed": len(pieces),
        "cutSomethingOff": len(cuts),
        "gates": len(gates),
        "gatesThatCutExactlyTheirPocket": sum(1 for e, m in gates.items() if cuts.get(e) == m),
        "otherCuts": len(inner),
        "otherCutsInsideAPocket": sum(1 for e in inner if any(cuts[e] < m for m in gates.values())),
        "junctionsCutBySomeClosure": len(set().union(*cuts.values())) if cuts else 0,
        "inPockets": len(set().union(*gates.values())) if gates else 0,
    }


def link(store_dir, out_dir):
    import relate

    with open(os.path.join(out_dir, "members.csv"), encoding="utf-8") as f:
        members = [{"p": r["pocket"], "j": r["junction"]} for r in csv.DictReader(f)]
    with open(os.path.join(out_dir, "gates.csv"), encoding="utf-8") as f:
        gates = [{"p": r["pocket"], "j": r["gate"]} for r in csv.DictReader(f)]
    conn = relate.connect(store_dir)
    try:
        conn.execute("MATCH (:Junction)-[r:IN_POCKET]->() DELETE r")
        conn.execute("MATCH (:Pocket)-[r:GATE]->() DELETE r")
        linked = 0
        for start in range(0, len(members), 1000):
            rows = conn.execute(
                "UNWIND $rows AS row MATCH (j:Junction {key: row.j}), (p:Pocket {key: row.p}) "
                "MERGE (j)-[r:IN_POCKET]->(p) RETURN count(r) AS n",
                {"rows": members[start : start + 1000]},
            )
            linked += sum(r["n"] for r in rows)
        gated = 0
        for start in range(0, len(gates), 1000):
            rows = conn.execute(
                "UNWIND $rows AS row MATCH (p:Pocket {key: row.p}), (j:Junction {key: row.j}) "
                "MERGE (p)-[r:GATE]->(j) RETURN count(r) AS n",
                {"rows": gates[start : start + 1000]},
            )
            gated += sum(r["n"] for r in rows)
    finally:
        conn.close()
    return {"inPocket": linked, "gates": gated}


def _bbox(text):
    values = [float(v) for v in text.split(",")]
    if len(values) != 4:
        sys.exit("a box is minLon,minLat,maxLon,maxLat")
    return values


if __name__ == "__main__":
    args = sys.argv[1:]
    if len(args) == 4 and args[0] == "pockets":
        print("egress:", pockets(args[1], args[2], _bbox(args[3])))
    elif len(args) == 3 and args[0] == "link":
        print("egress:", link(args[1], args[2]))
    elif len(args) == 3 and args[0] == "check":
        print("egress:", check(args[1], _bbox(args[2])))
    else:
        sys.exit(__doc__)
