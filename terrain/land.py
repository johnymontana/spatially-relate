"""Public land context. Query with fixed endpoints and shareable fields only."""

import json
from datetime import datetime, timezone
from time import sleep
from urllib.error import HTTPError, URLError

from . import vectors


_USFS = "https://apps.fs.usda.gov/arcx/rest/services/EDW/"
_NHD = "https://hydro.nationalmap.gov/arcgis/rest/services/nhd/MapServer/"
_LAYERS = {
    "fs-ownership": (
        _USFS + "EDW_BasicOwnership_02/MapServer/0",
        "ownerclassification forestname",
    ),
    "fs-wilderness": (
        _USFS + "EDW_Wilderness_02/MapServer/0",
        "wildernessid wildernessname boundarystatus",
    ),
    "fs-aquatic": (
        _USFS + "EDW_AerialFireRetardantAvoidanceAreas_Aquatic_01/MapServer/0",
        "waterway_type date_updated forestname",
    ),
    "fs-terrestrial": (
        _USFS + "EDW_AerialFireRetardantAvoidanceAreas_Terrestrial_01/MapServer/0",
        "unitid",
    ),
    "id-sma": (
        "https://gis.blm.gov/idarcgis/rest/services/lands/"
        "BLM_ID_Surface_Management_Agency/MapServer/0",
        "MGMT_AGNCY AGNCY_NAME",
    ),
    "dispatch": (
        "https://services3.arcgis.com/T4QMspbfLg3qTGWY/arcgis/rest/services/"
        "DMP_National_Dispatch_Boundaries_Public/FeatureServer/0",
        "DispName DispUnitID GlobalID",
    ),
    "nhd-flow": (
        _NHD + "6",
        "permanent_identifier fdate gnis_name ftype fcode",
    ),
    "nhd-water": (
        _NHD + "12",
        "PERMANENT_IDENTIFIER FDATE GNIS_NAME FTYPE FCODE",
    ),
    "3dhp-edh": (
        "https://hydro.nationalmap.gov/arcgis/rest/services/3DHP_all/MapServer/92",
        "workunitid workunit_edh",
    ),
}
vectors.CATALOG.update({key: url for key, (url, _) in _LAYERS.items()})


def _retry(url):
    for seconds in (1, 3, 0):
        try:
            return vectors.read(url)
        except (URLError, TimeoutError) as exc:
            if not seconds or isinstance(exc, HTTPError) and exc.code not in (429, 502, 503, 504):
                raise
            sleep(seconds)


def survey(layer, bbox, epsg, *, fetch=_retry, page_size=64):
    """Bounded, metadata-checked scan of an ArcGIS layer. Never catch missing as empty."""
    if layer not in _LAYERS:
        raise vectors.Unsupported("Unsupported land layer")
    fields = _LAYERS[layer][1].split()
    start = datetime.now(timezone.utc)

    def request(url):
        raw = fetch(url)
        if url.split("?")[0] != _LAYERS[layer][0]:
            return raw
        meta = json.loads(raw)
        # ArcGIS renderer IDs and legend order vary between requests.
        # No renderer is consumed. Compare all remaining service metadata.
        meta.pop("drawingInfo", None)
        return json.dumps(meta, allow_nan=False)

    result = vectors.arcgis(layer, bbox, epsg, fields, fetch=request, page_size=page_size)
    # Reject a server returning out-of-contract or personal fields.
    if any(set(f["attributes"]) != result["fields"].keys() for f in result["features"]):
        raise vectors.Inconsistent("Unexpected attributes")
    if result["unsupported"]:
        raise vectors.Unsupported("Unsupported geometry in land extract")
    result["source"] = layer
    result["started"] = start.isoformat(timespec="seconds")
    result["retrieved"] = datetime.now(timezone.utc).isoformat(timespec="seconds")
    return result


def footprint(capture, epsg):
    """Projected survey window. Densify geographic edges before projection."""
    from shapely import box, segmentize

    shape = box(*capture["envelope"])
    if capture["inSR"] == epsg:
        return shape
    # At most 1/512 of the smaller dimension between projected samples.
    west, south, east, north = shape.bounds
    dense = segmentize(shape, min(east - west, north - south) / 512)
    return vectors.projector(capture["inSR"], epsg)(dense)


def _linework(geometry):
    """Handle self-touching Esri rings only if all signed area is conserved."""
    from math import isclose
    from shapely import MultiPolygon, Polygon, make_valid

    rings = []
    for ring in geometry.get("rings", []):
        if len(ring) < 4 or ring[0][:2] != ring[-1][:2]:
            raise vectors.Unsupported("Not closed polygon linework")
        rings.append(Polygon([p[:2] for p in ring]))
    # GEOS nodes every segment. The linework mode alternates shell and hole
    # parity. No positive or negative buffer, smoothing or simplification.
    area = sum((-1 if p.exterior.is_ccw else 1) * p.area for p in rings)
    result = make_valid(MultiPolygon(rings), method="linework")
    if (not rings or result.geom_type not in ("Polygon", "MultiPolygon")
            or result.is_empty or not result.is_valid
            or not isclose(area, result.area, rel_tol=1e-12)):
        raise vectors.Unsupported("Unresolved source topology")
    return result


def project_records(capture, epsg, *, tolerance, allow_touching=False):
    """Yield full survey intersections, display-only copies and repair flags.

    Use the unrounded first shape for predicates. The second is simplified
    in projected units and should never serve as an analysis geometry.
    """
    from shapely import MultiPolygon, MultiLineString

    if tolerance < 0 or vectors.digest(capture["features"]) != capture["featuresSHA256"]:
        raise vectors.Inconsistent("Bad tolerance or changed input")
    clip = footprint(capture, epsg)
    project = vectors.projector(capture["nativeEPSG"], epsg)
    for feature in capture["features"]:
        repaired = False
        try:
            native = vectors.native_geometry(feature["geometry"])
        except vectors.Unsupported:
            if not allow_touching:
                raise
            native = _linework(feature["geometry"])
            repaired = True
        projected = project(native)
        cut = projected.intersection(clip)
        kind = "LineString" if "Line" in projected.geom_type else "Polygon"
        wanted = MultiPolygon if kind == "Polygon" else MultiLineString
        if cut.is_empty:
            # The envelope can over-select. Preserve membership in the capture.
            continue
        if cut.geom_type == kind:
            cut = wanted([cut])
        if cut.geom_type != "Multi" + kind:
            raise vectors.Unsupported("Review mixed geometry or boundary-only intersection")
        yield feature["attributes"], cut, display_copy(cut, tolerance), repaired


def display_copy(geom, tolerance):
    """Recreate display-only geometry from an unsimplified regional extract."""
    from shapely import MultiLineString, MultiPolygon

    if tolerance < 0 or geom.geom_type not in ("MultiLineString", "MultiPolygon"):
        raise vectors.Unsupported("Expected a projected multipart feature")
    small = geom.simplify(tolerance, preserve_topology=True)
    if small.geom_type == "Polygon":
        small = MultiPolygon([small])
    if small.geom_type == "LineString":
        small = MultiLineString([small])
    if not small.is_valid or small.is_empty:
        raise vectors.Unsupported("Invalid display geometry")
    return small


def intersections(left, right):
    """Join projected unsimplified geometries including edges. Retain stable keys."""
    from shapely import STRtree

    labels = sorted(right)
    index = STRtree([right[key] for key in labels])
    return {k: sorted(labels[i] for i in index.query(shape, predicate="intersects"))
            for k, shape in sorted(left.items())}
