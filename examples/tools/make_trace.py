#!/usr/bin/env python3
"""The parts of the `trace` store's build that no package does
(`examples/tools/stores/trace.sh`, `docs/recipes/gps-trace.md`).

    make_trace.py prepare <in.gpx> <out dir> [--trim-m 300]
    make_trace.py pairs   <store> <pairs.csv>
    make_trace.py legs    <store> <pairs.csv>

`prepare` rewrites a recorded GPX track as the two files `geo-import` reads:

- `track.gpx`: the track itself, one `<trk>` (its segments kept apart);
- `fixes.gpx`: every kept fix as a `<wpt>`, because `geo-import` reads a
  track as one line and only waypoints as points, and a fix has to be a
  point to be snapped.

It keeps one fix per second of the recording (a logger that writes several
positions under one timestamp gives the first of each) and drops the first
and last `--trim-m` metres, so the stored trace starts and ends in the
street, not where the recorder was switched on and off. A waypoint's name
is the fix's ordinal, zero-padded so that it sorts: the node's key.

`pairs` reads the snapped fixes back in order (`geo-route --mode snap` gave
each a `NEAREST_NODE` to a junction) and writes the junction-to-junction
legs between them as the `fromKey,toKey` file `geo-route --mode pairs`
routes. Consecutive fixes on one junction make one anchor; a leg that
repeats is written once, because a `RoutePath` is keyed by its two ends.

`legs` ties the routed legs to the track in the order they were driven:
`(:Track)-[:LEG {seq}]->(:RoutePath)`, a plain relationship written with
Cypher, so the rebuilt path can be summed and walked in order.

Nothing here reads the network or decides anything about it: snapping and
routing are `geo-route`'s. Standard library only, plus `relate-db` for the
two subcommands that open the store.
"""

import math
import sys
# The trace is a download: parse it with a parser that refuses entity tricks.
from defusedxml import ElementTree as ET


def _metres(a, b):
    """Haversine distance between two (lon, lat) pairs."""
    radius = 6371008.8
    p1, p2 = math.radians(a[1]), math.radians(b[1])
    dl = math.radians(b[0] - a[0])
    h = math.sin((p2 - p1) / 2) ** 2 + math.cos(p1) * math.cos(p2) * math.sin(dl / 2) ** 2
    return 2 * radius * math.asin(math.sqrt(h))


def read_segments(path):
    """A GPX file's track segments: lists of `(lon, lat, time)`."""
    root = ET.parse(path).getroot()
    ns = root.tag[: root.tag.index("}") + 1] if root.tag.startswith("{") else ""
    segments = []
    for seg in root.iter(ns + "trkseg"):
        points = []
        for pt in seg.iter(ns + "trkpt"):
            time = pt.findtext(ns + "time") or ""
            points.append((float(pt.attrib["lon"]), float(pt.attrib["lat"]), time.strip()))
        if points:
            segments.append(points)
    return segments


def thin(points):
    """One fix per second: the first of each run that shares a timestamp
    to the second. A fix with no time is kept."""
    out, last = [], None
    for p in points:
        second = p[2][:19]
        if second and second == last:
            continue
        out.append(p)
        last = second
    return out


def trim(segments, trim_m):
    """Drop the first and last `trim_m` metres of the whole recording."""
    flat = [(i, p) for i, seg in enumerate(segments) for p in seg]
    along, total = [0.0], 0.0
    for (_, a), (_, b) in zip(flat, flat[1:]):
        total += _metres(a, b)
        along.append(total)
    kept = [[] for _ in segments]
    for (i, p), d in zip(flat, along):
        if trim_m <= d <= total - trim_m:
            kept[i].append(p)
    return [seg for seg in kept if len(seg) >= 2], total


def _stamp(time):
    """A GPX time with its zone: a recorder that leaves it off wrote UTC."""
    if not time:
        return ""
    return time if time.endswith("Z") or "+" in time[10:] else time + "Z"


def prepare(src, out_dir, trim_m=300.0):
    import os

    raw = read_segments(src)
    recorded = sum(len(s) for s in raw)
    recorded_m = sum(_metres(a, b) for seg in raw for a, b in zip(seg, seg[1:]))
    thinned = [thin(s) for s in raw]
    segments, _ = trim(thinned, trim_m)
    os.makedirs(out_dir, exist_ok=True)
    head = '<?xml version="1.0" encoding="UTF-8"?>\n<gpx version="1.1" creator="make_trace.py" xmlns="http://www.topografix.com/GPX/1/1">\n'
    name = os.path.splitext(os.path.basename(src))[0]
    with open(os.path.join(out_dir, "track.gpx"), "w", encoding="utf-8") as f:
        f.write(head + "  <trk><name>{}</name>\n".format(name))
        for seg in segments:
            f.write("    <trkseg>\n")
            for lon, lat, time in seg:
                stamp = "<time>{}</time>".format(_stamp(time)) if time else ""
                f.write('      <trkpt lat="{:.7f}" lon="{:.7f}">{}</trkpt>\n'.format(lat, lon, stamp))
            f.write("    </trkseg>\n")
        f.write("  </trk>\n</gpx>\n")
    fixes = [p for seg in segments for p in seg]
    with open(os.path.join(out_dir, "fixes.gpx"), "w", encoding="utf-8") as f:
        f.write(head)
        for seq, (lon, lat, time) in enumerate(fixes, start=1):
            stamp = "<time>{}</time>".format(_stamp(time)) if time else ""
            f.write('  <wpt lat="{:.7f}" lon="{:.7f}">{}<name>{:05d}</name></wpt>\n'.format(lat, lon, stamp, seq))
        f.write("</gpx>\n")
    kept_m = sum(_metres(a, b) for seg in segments for a, b in zip(seg, seg[1:]))
    return {
        "recorded": recorded,
        "recordedM": round(recorded_m),
        "onePerSecond": sum(len(s) for s in thinned),
        "segments": len(segments),
        "fixes": len(fixes),
        "keptM": round(kept_m),
    }


def anchors(conn):
    """The junctions the fixes snapped to, in the order they were recorded,
    with consecutive repeats folded into one."""
    rows = conn.execute(
        "MATCH (f:Fix)-[:NEAREST_NODE]->(j:Junction) RETURN f.key AS fix, j.key AS junction ORDER BY fix"
    )
    out = []
    for r in rows:
        if not out or out[-1] != r["junction"]:
            out.append(r["junction"])
    return out


def pairs(store_dir, csv_path):
    import relate

    conn = relate.connect(store_dir)
    try:
        seq = anchors(conn)
    finally:
        conn.close()
    legs = list(zip(seq, seq[1:]))
    seen, unique = set(), []
    for leg in legs:
        if leg not in seen:
            seen.add(leg)
            unique.append(leg)
    with open(csv_path, "w", encoding="utf-8") as f:
        f.write("fromKey,toKey\n")
        for a, b in unique:
            f.write("{},{}\n".format(a, b))
    return {"anchors": len(seq), "legs": len(legs), "distinctLegs": len(unique)}


def legs(store_dir, csv_path):
    """`(:Track)-[:LEG {seq}]->(:RoutePath)` for every leg in driving order.
    `csv_path` is the file `pairs` wrote: only legs it names are looked for,
    and a leg `geo-route` found no path for is counted, not linked."""
    import csv

    import relate

    with open(csv_path, encoding="utf-8") as f:
        routed = {(r["fromKey"], r["toKey"]) for r in csv.DictReader(f)}
    conn = relate.connect(store_dir)
    try:
        seq = anchors(conn)
        rows = [
            {"seq": i, "a": a, "b": b}
            for i, (a, b) in enumerate(zip(seq, seq[1:]), start=1)
            if (a, b) in routed
        ]
        conn.execute("MATCH (:Track)-[l:LEG]->() DELETE l")
        linked = 0
        for start in range(0, len(rows), 500):
            result = conn.execute(
                "UNWIND $rows AS row MATCH (t:Track), (p:RoutePath) "
                "WHERE p.originKey = row.a AND p.destKey = row.b "
                "MERGE (t)-[l:LEG {seq: row.seq}]->(p) RETURN count(l) AS n",
                {"rows": rows[start : start + 500]},
            )
            linked += sum(r["n"] for r in result)
    finally:
        conn.close()
    return {"legs": len(rows), "linked": linked, "unrouted": len(rows) - linked}


if __name__ == "__main__":
    args = sys.argv[1:]
    if len(args) >= 3 and args[0] == "prepare":
        trim_m = float(args[args.index("--trim-m") + 1]) if "--trim-m" in args else 300.0
        print("trace:", prepare(args[1], args[2], trim_m))
    elif len(args) == 3 and args[0] == "pairs":
        print("trace:", pairs(args[1], args[2]))
    elif len(args) == 3 and args[0] == "legs":
        print("trace:", legs(args[1], args[2]))
    else:
        sys.exit(__doc__)
