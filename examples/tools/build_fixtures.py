#!/usr/bin/env python3
"""Build the tiny fixtures store from the committed fixtures/ data.

Creates a small convention-shaped store (`docs/conventions.md`) from
``fixtures/downtown-buildings.geojson``, ``fixtures/downtown-zoning.geojson``
and ``fixtures/downtown-pois.csv`` — the offline stand-in behind the real
fixture datasets, sized for app smoke tests. Nodes carry ``key``/``loc``/
``geom``/``geomType``/``bbox``/``srid``; buildings get ``:WITHIN`` edges to
the zones that contain their centroid. Deliberately minimal: the real
fixture datasets are built by the CLI extensions, which also write the
geodesic measures and run records this builder does not.

Usage::

    python examples/tools/build_fixtures.py <store-dir>

then dump the replay script::

    python examples/tools/dump_replay.py <store-dir> examples/app/public/stores/fixtures.cypher
"""

import csv
import json
import os
import re
import shutil
import sys

import relate

SRID = 4326


class Raw(str):
    """A Cypher expression passed through unquoted in a property map."""


def build(store_dir, fixtures_dir):
    buildings = _load_geojson(os.path.join(fixtures_dir, "downtown-buildings.geojson"))
    zones = _load_geojson(os.path.join(fixtures_dir, "downtown-zoning.geojson"))
    pois = _load_csv(os.path.join(fixtures_dir, "downtown-pois.csv"))

    _fresh_dir(store_dir)
    conn = relate.connect(store_dir)
    try:
        for feature in buildings:
            conn.execute("CREATE (n:Building {})".format(_node_map(_building(feature))))
        for feature in zones:
            conn.execute("CREATE (n:Zone {})".format(_node_map(_zone(feature))))
        for row in pois:
            conn.execute("CREATE (n:Poi {})".format(_node_map(_poi(row))))

        within = 0
        for feature in buildings:
            point = _centroid(feature["geometry"]["coordinates"][0])
            for zone in zones:
                if _point_in_ring(point, zone["geometry"]["coordinates"][0]):
                    conn.execute(
                        "MATCH (a:Building {{key: {}}}), (b:Zone {{key: {}}}) "
                        "CREATE (a)-[:WITHIN]->(b)".format(_s(feature["id"]), _s(zone["id"]))
                    )
                    within += 1
    finally:
        conn.close()
    return len(buildings) + len(zones) + len(pois), within


def _building(feature):
    props = feature["properties"]
    ring = feature["geometry"]["coordinates"][0]
    point = _centroid(ring)
    return {
        "key": feature["id"],
        "name": props.get("name"),
        "floors": props.get("floors"),
        "loc": _point_literal(point),
        "geom": _polygon_wkt(ring),
        "geomType": "Polygon",
        "bbox": _bbox(ring),
        "srid": SRID,
    }


def _zone(feature):
    props = feature["properties"]
    ring = feature["geometry"]["coordinates"][0]
    point = _centroid(ring)
    return {
        "key": feature["id"],
        "zone": props.get("zone"),
        "desc": props.get("desc"),
        "loc": _point_literal(point),
        "geom": _polygon_wkt(ring),
        "geomType": "Polygon",
        "bbox": _bbox(ring),
        "srid": SRID,
    }


def _poi(row):
    lon, lat = float(row["lon"]), float(row["lat"])
    return {
        "key": "poi-" + re.sub(r"[^a-z0-9]+", "-", row["name"].lower()).strip("-"),
        "name": row["name"],
        "kind": row["kind"],
        "loc": _point_literal([lon, lat]),
        "geom": "POINT({:.7f} {:.7f})".format(lon, lat),
        "geomType": "Point",
        "bbox": [round(lon, 7), round(lat, 7), round(lon, 7), round(lat, 7)],
        "srid": SRID,
    }


def _node_map(props):
    parts = ["{}: {}".format(k, _cypher(v)) for k, v in props.items()]
    return "{" + ", ".join(parts) + "}"


def _cypher(value):
    if isinstance(value, Raw):
        return str(value)
    if value is None:
        return "null"
    if isinstance(value, bool):
        return "true" if value else "false"
    if isinstance(value, int):
        return str(value)
    if isinstance(value, float):
        return repr(value)
    if isinstance(value, str):
        return _s(value)
    if isinstance(value, list):
        return "[" + ", ".join(_cypher(v) for v in value) + "]"
    raise ValueError("unsupported property type: {}".format(type(value).__name__))


def _s(text):
    return "'{}'".format(text.replace("\\", "\\\\").replace("'", "\\'"))


def _point_literal(point):
    return Raw("point({{longitude: {}, latitude: {}}})".format(_cypher(point[0]), _cypher(point[1])))


def _polygon_wkt(ring):
    """The exterior ring as WKT, oriented counter-clockwise (RFC 7946)."""
    if _signed_area(ring) < 0:
        ring = list(reversed(ring))
    coords = ", ".join("{:.7f} {:.7f}".format(lon, lat) for lon, lat in ring)
    return "POLYGON (({}))".format(coords)


def _bbox(ring):
    lons = [p[0] for p in ring]
    lats = [p[1] for p in ring]
    return [round(min(lons), 7), round(min(lats), 7), round(max(lons), 7), round(max(lats), 7)]


def _centroid(ring):
    """Mean of the ring's distinct vertices — interior for the fixture squares."""
    unique = list(dict.fromkeys((p[0], p[1]) for p in ring))
    return [
        round(sum(p[0] for p in unique) / len(unique), 7),
        round(sum(p[1] for p in unique) / len(unique), 7),
    ]


def _signed_area(ring):
    total = 0.0
    for (x0, y0), (x1, y1) in zip(ring, ring[1:] + [ring[0]]):
        total += x0 * y1 - x1 * y0
    return total / 2


def _point_in_ring(point, ring):
    """Even-odd ray cast against the ring (winding-agnostic)."""
    x, y = point
    inside = False
    for (x0, y0), (x1, y1) in zip(ring, ring[1:] + [ring[0]]):
        if (y0 > y) != (y1 > y) and x < (x1 - x0) * (y - y0) / (y1 - y0) + x0:
            inside = not inside
    return inside


def _load_geojson(path):
    with open(path, encoding="utf-8") as f:
        return json.load(f)["features"]


def _load_csv(path):
    with open(path, encoding="utf-8", newline="") as f:
        return list(csv.DictReader(f))


def _fresh_dir(path):
    if os.path.exists(path):
        shutil.rmtree(path)
    os.makedirs(path)


def main(argv=None):
    argv = sys.argv[1:] if argv is None else argv
    if len(argv) != 1:
        print("usage: build_fixtures.py <store-dir>", file=sys.stderr)
        return 2
    store_dir = argv[0]
    fixtures_dir = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "..", "fixtures")
    nodes, within = build(store_dir, fixtures_dir)
    print("{}: {} nodes, {} WITHIN relationships".format(store_dir, nodes, within))
    return 0


if __name__ == "__main__":
    sys.exit(main())
