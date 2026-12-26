"""Independent checks for the Portland tour, computed on the pack being built."""

import json


def buildings(zone, buildings, links):
    """Compare exact key sets. Keep the coordinates of each disagreement
    for a map toggle and an explicitly hypothetical entrance exercise."""
    import shapely

    hull = shapely.from_wkt(zone["geom"])
    stored = {row["a"] for row in links if row["b"] == zone["key"]}
    footprints = set()
    points = set()
    differences = []
    for b in buildings:
        key = b["key"]
        footprint = shapely.from_wkt(b["geom"])
        full = footprint.within(hull)
        point = shapely.Point(b["loc"]).within(hull)
        if full:
            footprints.add(key)
        if point:
            points.add(key)
        if full != point:
            # A point on a wall beyond the hull, never a surveyed entrance.
            walls = (p.exterior for p in shapely.get_parts(footprint) if p.geom_type == "Polygon")
            outside = (wall.difference(hull) for wall in walls)
            lines = (part for shape in outside for part in shapely.get_parts(shape) if part.length)
            wall = max(lines, key=lambda line: line.length, default=None)
            example = wall.interpolate(0.5, normalized=True) if wall is not None else None
            differences.append({
                "key": key, "loc": b["loc"], "footprint": full, "point": point,
                "hypotheticalDoor": [example.x, example.y] if example is not None else None,
            })
    if stored != footprints:
        examples = sorted(stored ^ footprints)[:5]
        raise ValueError(f"Footprint check failed for {len(stored ^ footprints)} buildings, including {examples}")
    return {
        "band": zone["band"], "originKey": zone["originKey"], "key": zone["key"],
        "stored": len(stored), "footprints": len(footprints), "points": len(points),
        "differences": sorted(differences, key=lambda row: row["key"]),
    }


def report(nodes, relationships):
    """The example has one Pioneer Square run on one network revision.
    Refuse a mixture rather than combining unrelated walks or releases."""
    runs = [(r, json.loads(r["args"])) for r in nodes("GeoImportRun")
            if r["tool"] in ("geo-route", "overture-to-graph") and r["status"] == "complete"]
    networks = [(r, a) for r, a in runs if r["tool"] == "overture-to-graph" and a.get("theme") == "transportation"]
    routes = [(r, a) for r, a in runs if r["tool"] == "geo-route" and a.get("mode") == "isochrone"
              and a.get("profile") == "walk" and a.get("weight") == "time"]
    zones = [i for i in nodes("Isochrone") if i["unit"] == "s" and i["weight"] == "time"
             and i["profile"] == "walk" and i["band"] == 600]
    if len(zones) != 1 or len(networks) != 1 or len(routes) != 1:
        raise ValueError("Build the Portland example with a single street release and one 600 s walk from Pioneer Square")
    run, args = routes[0]
    summary = buildings(zones[0], nodes("Building"), relationships("Building", "IN_WALKSHED", "Isochrone"))
    return {
        **summary, "origin": [float(n) for n in args["origin"].split(",")],
        "network": networks[0][1]["release"], "run": run["key"], "reachable": bool(args.get("reachable")),
    }
