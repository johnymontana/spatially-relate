"""Count junctions that lose a path to the margin after one physical closure.

Run against a real one-way-out store. This is an independent, slower check
of the bridge algorithm, including a directed version. No routing snaps.
"""

import argparse
import hashlib
import json
from pathlib import Path

INNER = (-121.668, 39.710, -121.542, 39.820)
WIDER = (-121.674, 39.705, -121.536, 39.825)
OUT = object()


def inside(at, bounds):
    west, south, east, north = bounds
    return {key for key, (x, y) in at.items() if west <= x <= east and south <= y <= north}


def exposed(at, arcs, bounds, directed, barriers=()):
    """Flood backwards from all exits. Close both arcs of one piece.

    Only pieces used in a baseline escape tree can be critical. Every
    vertex retains its tree path when any other piece is removed.
    """
    study = inside(at, bounds)
    reverse = {key: [] for key in study}
    reverse[OUT] = []
    for start, end, piece in arcs:
        if piece in barriers:
            continue
        a = start if start in study else OUT
        b = end if end in study else OUT
        if a == b:
            continue
        reverse[b].append((a, piece))
        if not directed:
            reverse[a].append((b, piece))

    def can_exit(closure=None):
        seen, stack = {OUT}, [OUT]
        while stack:
            for upstream, piece in reverse[stack.pop()]:
                if piece != closure and upstream not in seen:
                    if closure is None:
                        candidates.add(piece)
                    seen.add(upstream)
                    stack.append(upstream)
        return seen - {OUT}

    candidates = set()
    baseline = can_exit()
    affected = set()
    for piece in candidates:
        affected.update(baseline - can_exit(piece))
    return affected, study - baseline


def compare(at, arcs):
    rows = []
    original = inside(at, INNER)
    for name, box in (("original", INNER), ("wider", WIDER)):
        for directed in (False, True):
            ids, unreachable = exposed(at, arcs, box, directed)
            if not rows:
                reference = ids
            rows.append({
                "area": name, "directed": directed, "bounds": list(box),
                "junctions": len(inside(at, box)), "noExitBefore": len(unreachable),
                "affected": len(ids), "inOriginalArea": len(ids & original),
                "addedInside": sorted((ids & original) - reference),
                "removedInside": sorted(reference - ids),
                "idsSha256": digest(sorted(ids)),
            })
    return rows


def digest(value):
    return hashlib.sha256(json.dumps(value, separators=(",", ":")).encode()).hexdigest()


def measure(store):
    import relate

    conn = relate.connect(store)
    try:
        at = {r["k"]: (round(r["x"], 7), round(r["y"], 7)) for r in conn.execute(
            "MATCH (j:Junction) RETURN j.key AS k, j.loc.x AS x, j.loc.y AS y"
        )}
        arcs = sorted((r["a"], r["b"], r["k"].rsplit("/", 1)[0]) for r in conn.execute(
            "MATCH (a:Junction)-[s:SEGMENT]->(b:Junction) WHERE s.car = true "
            "RETURN a.key AS a, b.key AS b, s.key AS k"
        ))
        stored = {r["k"] for r in conn.execute(
            "MATCH (j:Junction)-[:IN_POCKET]->(:Pocket) RETURN DISTINCT j.key AS k"
        )}
    finally:
        conn.close()
    rows = compare(at, arcs)
    if digest(sorted(stored)) != rows[0]["idsSha256"]:
        raise ValueError("Stored IN_POCKET keys differ from the independent baseline")
    return {"networkSha256": digest([sorted(at.items()), arcs]), "carArcs": len(arcs), "scenarios": rows}


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("store")
    parser.add_argument("--check", type=Path, help="stop publication on a changed network or result")
    args = parser.parse_args()
    result = measure(args.store)
    print(json.dumps(result, indent=2))
    if args.check and json.loads(args.check.read_text(encoding="utf-8")) != result:
        parser.error("Paradise assumptions or results changed. Review the tour and recipe before updating the fixture.")
