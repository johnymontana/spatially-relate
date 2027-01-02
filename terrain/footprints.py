"""Independent metric swath reference for the standalone browser index.

Input and output use the same JSON keys as browser/footprints.js. Require a
projected metre frame, verified by the caller. Query original geometries in
GEOS, never a tessellation of the circular buffer.
"""
from copy import deepcopy
from math import floor, isfinite
from re import fullmatch

from shapely import LineString, MultiLineString, MultiPolygon, Point, Polygon, STRtree

EPS = 1e-6


def _number(n):
    return type(n) in (int, float) and isfinite(n) and abs(n) <= 1e9


def _name(s):
    return isinstance(s, str) and bool(s.strip())


def _point(p):
    return isinstance(p, (list, tuple)) and len(p) == 2 and all(map(_number, p))


def _line(line, ring=False):
    return (isinstance(line, (list, tuple)) and len(line) >= (4 if ring else 2)
            and all(map(_point, line)) and (not ring or line[0] == line[-1])
            and all(a != b for a, b in zip(line, line[1:])))


def _source(row):
    paths, polygons = row.get("paths"), row.get("polygons")
    if (not all(_name(row.get(k)) for k in ("id", "source", "version"))
            or bool(paths) == bool(polygons)):
        raise ValueError
    if paths:
        if not all(_line(p) for p in paths):
            raise ValueError
        return MultiLineString(paths)
    parts = []
    for member in polygons:
        if not member or not all(_line(r, True) for r in member):
            raise ValueError
        parts.append(Polygon(member[0], member[1:]))
    return MultiPolygon(parts)


class FootprintIndex:
    """Full-geometry candidate selection independent of the browser grid."""

    def __init__(self, layer):
        self.frame = layer["frame"]
        self.version = layer["version"]
        self.step = layer.get("tileSizeM", 1000)
        if (not _name(self.frame) or self.frame.upper() in ("EPSG:4326", "WGS84", "WGS 84")
                or not _name(self.version) or not _number(self.step) or self.step <= 0):
            raise ValueError("Expected a versioned metric frame")
        self.generation = 0
        self.changes = {}
        self.problems = []
        outline = layer.get("outline")
        self.survey = Polygon(outline) if _line(outline, True) else None
        if self.survey is None or not self.survey.is_valid:
            self.problems.append("Invalid coverage outline")
            self.survey = None
        self.records = []
        features = layer.get("features")
        if not isinstance(features, list):
            self.problems.append("Missing layer")
            features = []
        seen = set()
        shapes = []
        for row in features:
            try:
                geom = _source(row)
                if not geom.is_valid or row["id"] in seen:
                    raise ValueError
            except (ValueError, TypeError, AttributeError):
                key = row.get("id") if isinstance(row, dict) else None
                self.problems.append(f"Invalid or duplicate feature {key}")
                continue
            seen.add(row["id"])
            shapes.append(geom)
            self.records.append(deepcopy({k: row[k] for k in (
                "id", "source", "version", "polygons", "paths") if row.get(k)}))
        self.index = STRtree(shapes)

    def replace_tile(self, key, replacement):
        if (not fullmatch(r"-?\d+,-?\d+", key)
                or (replacement is not None and not _name(replacement))):
            raise ValueError("Invalid tile")
        if replacement == self.version:
            self.changes.pop(key, None)
        else:
            self.changes[key] = replacement
        self.generation += 1

    def query(self, request):
        a = request["start"]
        b = request.get("end", a)
        widths = [request.get(k, 0) for k in ("radiusM", "driftM", "uncertaintyM", "bufferM")]
        if (request["frame"] != self.frame or not _point(a) or not _point(b)
                or not all(_number(w) and w >= 0 for w in widths)):
            raise ValueError("Invalid metric sweep")
        radius = sum(widths[:3])
        reach = radius + widths[3]
        margin = reach + EPS
        line = Point(a) if a == b else LineString([a, b])
        w, s, e, n = line.bounds
        x0, y0, x1, y1 = [floor(v / self.step) for v in
                          (w - margin, s - margin, e + margin, n + margin)]
        if (max(map(abs, (x0, y0, x1, y1))) >= 2**53
                or (x1 - x0 + 1) * (y1 - y0 + 1) > 100000):
            raise ValueError("Tile budget exceeded")
        keys = [f"{x},{y}" for x in range(x0, x1+1) for y in range(y0, y1+1)]
        diagnostics = self.problems.copy()
        if self.survey is not None and (not self.survey.contains(line)
                                        or self.survey.boundary.distance(line) <= margin):
            diagnostics.append("Survey edge")
        for key in keys:
            if key in self.changes:
                state = "Missing" if self.changes[key] is None else "Stale"
                diagnostics.append(f"{state} tile {key}")

        hits = []
        for i in self.index.query(line, predicate="dwithin", distance=margin):
            geom = self.index.geometries[i]
            d = float(geom.distance(line))
            inside = geom.geom_type == "MultiPolygon" and (
                geom.contains(Point(a)) or geom.contains(Point(b)))
            relation = "overlap" if inside or d < reach - EPS else "touch"
            hits.append(dict(deepcopy(self.records[i]), relation=relation, distanceM=d))
        ring = (list(map(list, line.buffer(radius, quad_segs=16).exterior.coords))
                if radius else [a, b, a])
        return dict(frame=self.frame, version=self.version, generation=self.generation,
                    coverage="unknown" if diagnostics else "complete",
                    tiles=keys, diagnostics=diagnostics, hits=sorted(hits, key=lambda h: h["id"]),
                    ring=ring)
