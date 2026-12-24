"""Generate the offline street layer for the JavaScript guide with Python 3.10+.

From the repository root, run
    python3 web/scripts/portland.py /path/to/stores/pdx/r-Connector-SEGMENT-Connector.jsonl.gz

Use the transportation part from the PDX pack in examples/bench/fixtures/README.md.
https://johnymontana.github.io/spatially-relate/app/stores/pdx/ can change.
The original compressed file's SHA-256 is
7587742ce1d1ed4b9a9c93c83edf01f027cdcd9a187f61e91fc34ccc2136f675.

Data from Overture Maps Foundation, transportation release 2026-11-18.0,
© OpenStreetMap contributors (https://www.openstreetmap.org/copyright).
The derived portland.json is available under ODbL 1.0
(https://opendatacommons.org/licenses/odbl/1-0/).
"""

import argparse
import gzip
import json
import math
from collections import defaultdict
from pathlib import Path

# Pad the downtown fixtures so the same extract works in wide and tall views.
WEST, SOUTH, EAST, NORTH = -122.699, 45.511, -122.657, 45.529
COS_LAT = math.cos(math.radians(45.52))

# Place a few names around the examples, using a target near each street.
# The exact position and angle come from the nearest point on the road.
LABELS = {
    "Southwest Morrison Street": (-122.6807, 45.5197),
    "Southwest 4th Avenue": (-122.6759, 45.5199),
    "Southwest Salmon Street": (-122.6775, 45.5164),
    "Southwest Broadway": (-122.6809, 45.5170),
    "Southwest Oak Street": (-122.6787, 45.5221),
    "Southwest Alder Street": (-122.6845, 45.5214),
    "Southwest Taylor Street": (-122.6842, 45.5190),
    "Southwest 2nd Avenue": (-122.6750, 45.5172),
    "Southwest 11th Avenue": (-122.6847, 45.5170),
    "Southwest Pine Street": (-122.6731, 45.5214),
    "West Burnside Street": (-122.682, 45.523),
    "Northwest Davis Street": (-122.676, 45.5245),
    "Southwest Jefferson Street": (-122.6784, 45.5145),
    "Southwest Naito Parkway": (-122.6722, 45.518),
    "Southwest Park Avenue": (-122.6834, 45.515),
    "Southwest 14th Avenue": (-122.6878, 45.5183),
    "Northwest Everett Street": (-122.6831, 45.525),
    "Northwest Glisan Street": (-122.6784, 45.5266),
    "Morrison Bridge": (-122.668, 45.5174),
    "Burnside Bridge": (-122.6690, 45.5231),
    "Hawthorne Bridge": (-122.6717, 45.5135),
}


def read_streets(source):
    streets = defaultdict(list)
    seen = set()
    with gzip.open(source, "rt", encoding="utf8") as records:
        for row in records:
            road = json.loads(row)["p"]
            w, s, e, n = road["bbox"]
            if w > EAST or s > NORTH or e < WEST or n < SOUTH:
                continue
            if road["class"] in {"footway", "steps", "cycleway", "service", "path"}:
                continue
            # Either direction represents the same piece of road on a map.
            key = road["key"].rsplit("/", 1)[0]
            if key in seen:
                continue
            seen.add(key)
            coords = road["geom"].removeprefix("LINESTRING(").removesuffix(")")
            line = [tuple(map(float, pair.split())) for pair in coords.split(",")]
            streets[road.get("name")].append(line)
    return streets


def chains(lines):
    """Concatenate arcs of one street while preserving forks and loops."""
    adjacent = defaultdict(list)
    for i, line in enumerate(lines):
        for point in (line[0], line[-1]):
            adjacent[point].append(i)
    used = set()
    for i, line in enumerate(lines):
        if i in used:
            continue
        used.add(i)
        path = line.copy()
        for _ in range(2):
            while len(adjacent[path[-1]]) == 2:
                a, b = adjacent[path[-1]]
                j = a if a not in used else b
                if j in used:
                    break
                used.add(j)
                other = lines[j]
                path.extend(other[1:] if path[-1] == other[0] else other[-2::-1])
            path.reverse()
        yield path


def project(point, a, b):
    """Distance in metres, snapped coordinate, and screen angle (north up)."""
    dx, dy = (b[0] - a[0]) * COS_LAT, b[1] - a[1]
    x, y = (point[0] - a[0]) * COS_LAT, point[1] - a[1]
    t = (x * dx + y * dy) / (dx * dx + dy * dy) if dx or dy else 0
    t = max(0, min(1, t))
    distance = 111_200 * math.hypot(x - t * dx, y - t * dy)
    at = (a[0] + t * dx / COS_LAT, a[1] + t * dy)
    angle = (math.degrees(math.atan2(-dy, dx)) + 90) % 180 - 90
    return distance, at, angle


def simplify(line):
    """Douglas–Peucker with one metre tolerance at this display scale."""
    if len(line) <= 2:
        return line
    distance, i = max((project(p, line[0], line[-1])[0], i) for i, p in enumerate(line))
    if distance < 1:
        return [line[0], line[-1]]
    return simplify(line[:i + 1])[:-1] + simplify(line[i:])


def label(name, target, lines):
    distance, at, angle = min(project(target, a, b) for line in lines for a, b in zip(line, line[1:]))
    if distance > 50:
        raise ValueError(f"Check label placement for {name}")
    for full, short in (("Southwest", "SW"), ("Northwest", "NW"), ("West", "W"),
                        ("Street", "St"), ("Avenue", "Ave"), ("Parkway", "Pkwy")):
        name = name.replace(full, short)
    return {"name": name, "at": [round(c, 6) for c in at], "angle": round(angle, 1)}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("source", type=Path)
    args = parser.parse_args()
    roads = read_streets(args.source)
    for name, lines in roads.items():
        roads[name] = [simplify(line) for line in chains(lines)]
    labels = [label(name, target, roads[name]) for name, target in LABELS.items()]
    streets = [[[round(c, 6) for c in point] for point in line]
               for lines in roads.values() for line in lines]
    output = Path(__file__).resolve().parents[1] / "src/guide/portland.json"
    data = {"streets": streets, "labels": labels}
    output.write_text(json.dumps(data, separators=(",", ":")) + "\n", encoding="utf8")
    print(f"{len(streets)} streets, {len(labels)} labels, {output.stat().st_size:,} bytes")


if __name__ == "__main__":
    main()
