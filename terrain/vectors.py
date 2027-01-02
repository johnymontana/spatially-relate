"""Preparation-only vector surveys. Keep original records separate from map geometry."""

import csv
import hashlib
import io
import json
import math
import re
import zipfile
from datetime import datetime
from urllib.parse import urlencode
from urllib.request import build_opener
from xml.etree import ElementTree

from .catalog import NoRedirect

NAMES = "https://prd-tnm.s3.amazonaws.com/StagedProducts/GeographicNames/DomesticNames/"
FPA_FIELDS = ("fod_id", "fire_year", "discovery_date", "nwcg_general_cause", "mtbs_id")
CATALOG = {
    "fpa7": "https://apps.fs.usda.gov/arcx/rest/services/EDW/EDW_FireOccurrenceCurrentEdition_01/MapServer/0",
    "nfs-trails": "https://apps.fs.usda.gov/arcx/rest/services/EDW/EDW_TrailNFSPublish_01/MapServer/0",
    "id-plss-first": "https://gis.blm.gov/idarcgis/rest/services/cadastral/BLM_ID_CADNSDI_PLSS_First_Division/FeatureServer/0",
    "gnis": NAMES + "DomesticNames_{state}_Text.zip",
}


class Unsupported(ValueError):
    """The source schema or shape is outside this adapter's supported subset."""


class Inconsistent(ValueError):
    """The read is incomplete or revisions differ. Discard the whole result."""


def digest(value):
    data = json.dumps(value, sort_keys=True, separators=(",", ":"), allow_nan=False)
    return hashlib.sha256(data.encode()).hexdigest()


def read(url):
    """Bounded GETs to the catalogue only. No redirects, credentials or signed URLs."""
    base = url.split("?")[0]
    if not (any(base in (v, v + "/query") for k, v in CATALOG.items() if k != "gnis")
            or re.fullmatch(re.escape(NAMES) + r"DomesticNames_[A-Z]{2}_Text\.zip", url)):
        raise Unsupported("Unknown vector provider")
    with build_opener(NoRedirect).open(url, timeout=45) as response:
        raw = response.read((16 << 20) + 1)
    if len(raw) > 16 << 20:
        raise Inconsistent("Response byte budget exceeded")
    return raw


def arcgis(layer, bbox, epsg, fields, fetch=read, *, page_size=100, limit=10_000):
    """Freeze the ID set, read native ArcGIS JSON by ID, then verify both ends.

    A successful empty list is positive evidence of an empty query, never a
    substitute for OSError (unavailable), Unsupported or Inconsistent.
    """
    if layer not in CATALOG or layer == "gnis":
        raise Unsupported("Not an ArcGIS feature layer")
    if layer == "fpa7" and tuple(fields) != FPA_FIELDS:
        raise Unsupported("Unexpected occurrence fields")
    if (len(bbox) != 4 or not all(map(math.isfinite, bbox)) or bbox[0] >= bbox[2]
            or bbox[1] >= bbox[3] or type(epsg) is not int or epsg < 1 or page_size < 1):
        raise ValueError("Invalid query window")
    url = CATALOG[layer]
    window = dict(where="1=1", geometry=",".join(map(str, bbox)), geometryType="esriGeometryEnvelope",
                  inSR=epsg, spatialRel="esriSpatialRelIntersects")

    def request(**params):
        path = url + ("/query" if params else "")
        data = json.loads(fetch(path + "?" + urlencode(dict(params, f="json"), safe=",")))
        if "error" in data:
            raise OSError(f"{layer}: ArcGIS query unavailable ({data['error'].get('code')})")
        if data.get("exceededTransferLimit"):
            raise Inconsistent("Truncated response")
        return data

    def ids():
        page = request(**window, returnIdsOnly="true")
        count = request(**window, returnCountOnly="true").get("count")
        result = page.get("objectIds")
        # Some services encode an empty ID list as null. Require an
        # independent zero count and an explicit key before accepting it.
        if "objectIds" in page and result is None and count == 0:
            result = []
        if (not isinstance(result, list) or type(count) is not int or count > limit
                or len(result) != count or any(type(i) is not int for i in result)
                or len(set(result)) != count):
            raise Inconsistent("Missing, duplicate or excessive object IDs")
        return sorted(result)

    # Same OID and revision discovery as parcels/pipeline/fetch.py:Layer.
    # A window cannot use count/offsets alone, or edits can shift page membership.
    about = request()
    schema = {f["name"]: f["type"] for f in about.get("fields", [])}
    oid = about.get("objectIdField") or next((k for k, t in schema.items() if t == "esriFieldTypeOID"), None)
    sr = about.get("extent", {}).get("spatialReference", {})
    native = sr.get("latestWkid", sr.get("wkid"))
    kind = about.get("geometryType")
    if layer == "fpa7":
        if (kind != "esriGeometryPoint" or oid != "objectid" or native != 4269
                or about.get("name") != "Fire_FPA_FOD_7th_Fires"
                or about.get("timeInfo", {}).get("timeExtent") != [694224000000, 1735603200000]):
            raise Unsupported("Unexpected occurrence edition or schema")
    elif kind not in ("esriGeometryPolyline", "esriGeometryPolygon"):
        raise Unsupported("Unsupported geometry")
    if not oid or not native or not set(fields) <= schema.keys():
        raise Unsupported("Unknown fields, geometry, object ID or native CRS")
    attrs = list(dict.fromkeys([oid, *fields]))
    step = min(page_size, about.get("maxRecordCount") or 100, 100)
    if step < 1:
        raise Unsupported("Invalid service record limit")
    manifest = ids()
    revision = about.get("editingInfo") or {}
    edited = revision.get("dataLastEditDate") or revision.get("lastEditDate")

    def scan():
        data = []
        for i in range(0, len(manifest), step):
            batch = manifest[i:i + step]
            page = request(objectIds=",".join(map(str, batch)), returnGeometry="true",
                           returnZ="true", returnM="true", returnTrueCurves="true",
                           outFields=",".join(attrs))
            crs = page.get("spatialReference", {})
            if crs.get("latestWkid", crs.get("wkid")) != native or page.get("geometryType") != kind:
                raise Inconsistent("Unexpected page CRS or geometry type")
            rows = page.get("features")
            if not isinstance(rows, list) or len(rows) != len(batch):
                raise Inconsistent("Truncated page")
            for row in rows:
                attr = row.get("attributes", {})
                if layer == "fpa7" and attr.keys() != set(attrs):
                    raise Inconsistent("Unexpected occurrence attributes")
                if type(attr.get(oid)) is not int or not set(attrs) <= attr.keys():
                    raise Inconsistent("Missing attributes")
            rows.sort(key=lambda f: f["attributes"][oid])
            if [f["attributes"][oid] for f in rows] != batch:
                raise Inconsistent("Duplicate or unexpected object")
            data.extend(rows)
        return data

    data = scan()
    checksum = digest(data)
    if not edited and digest(scan()) != checksum:
        raise Inconsistent("Feature changed between scans")
    if ids() != manifest or digest(request()) != digest(about):
        raise Inconsistent("Layer revision or membership changed")
    # Keep raw unsupported objects in the snapshot. Never treat a missing
    # geometry or true curve as a supported line or a missing object ID.
    def supported(geom):
        if kind == "esriGeometryPoint":
            return geom.keys() == {"x", "y"} and all(map(math.isfinite, geom.values()))
        return geom.get("paths" if kind == "esriGeometryPolyline" else "rings")

    unsupported = [row["attributes"][oid] for row in data if not supported(row.get("geometry") or {})]
    return dict(url=url, envelope=list(bbox), inSR=epsg, nativeEPSG=native,
                unsupported=unsupported,
                fields={k: schema[k] for k in attrs}, oid=oid, ids=manifest,
                schemaSHA256=digest(about), featuresSHA256=checksum, editMillis=edited,
                scans=1 if edited else 2, features=data)


def gnis(state, bounds, fetch=read):
    """Read one state ZIP in memory, keeping GNIS primary points in NAD83 bounds."""
    if not re.fullmatch("[A-Z]{2}", state):
        raise Unsupported("Expected a two letter state abbreviation")
    url = CATALOG["gnis"].format(state=state)
    data = fetch(url)
    with zipfile.ZipFile(io.BytesIO(data)) as archive:
        def member(name, limit):
            files = [f for f in archive.infolist() if f.filename == name]
            if len(files) != 1 or files[0].file_size > limit:
                raise Inconsistent("Missing, duplicate or oversized GNIS member")
            return archive.read(files[0])

        doc = ElementTree.fromstring(member(f"DomesticNames_{state}_Text.xml", 1 << 20))
        if doc.findtext(".//horizdn") != "North American Datum of 1983":
            raise Unsupported("Unknown GNIS datum")
        date = datetime.strptime(doc.findtext(".//pubdate") or "", "%Y%m%d").date().isoformat()
        raw = member(f"Text/DomesticNames_{state}.txt", 64 << 20)
    rows = csv.DictReader(io.StringIO(raw.decode("utf-8-sig")), delimiter="|")
    fields = {"feature_id", "feature_name", "feature_class", "prim_lat_dec", "prim_long_dec"}
    if not fields <= set(rows.fieldnames or []):
        raise Unsupported("Missing GNIS columns")
    selected = []
    for row in rows:
        x, y = float(row["prim_long_dec"]), float(row["prim_lat_dec"])
        if bounds[0] <= x <= bounds[2] and bounds[1] <= y <= bounds[3]:
            selected.append(row)
    return dict(url=url, date=date, nativeEPSG=4269, envelope=list(bounds),
                sha256=hashlib.sha256(data).hexdigest(), features=selected)


def native_geometry(geom):
    """Decode 2D straight ArcGIS parts. Never guess which shell a hole belongs to."""
    from shapely import MultiLineString, MultiPolygon, Polygon

    if geom and geom.get("paths"):
        return MultiLineString([[p[:2] for p in line] for line in geom["paths"]])
    if not geom or not geom.get("rings"):
        raise Unsupported("Missing geometry or unsupported true curve")
    rings = []
    for coords in geom["rings"]:
        xy = [p[:2] for p in coords]
        if len(xy) < 4 or xy[0] != xy[-1]:
            raise Unsupported("Open or degenerate polygon")
        shape = Polygon(xy)
        if not shape.is_valid:
            raise Unsupported("Invalid polygon ring")
        rings.append(shape)
    # Esri exterior rings run clockwise. Reject holes without parents and
    # attach each valid hole to its smallest enclosing shell (nested islands).
    shells = [r for r in rings if not r.exterior.is_ccw]
    holes = [[] for _ in shells]
    for ring in (r for r in rings if r.exterior.is_ccw):
        parents = [(s.area, i) for i, s in enumerate(shells) if s.contains(ring)]
        if not parents:
            raise Unsupported("Orphan interior ring")
        holes[min(parents)[1]].append(ring.exterior.coords)
    result = MultiPolygon([Polygon(s.exterior.coords, h) for s, h in zip(shells, holes)])
    if not result.is_valid:
        raise Unsupported("Invalid polygon topology")
    return result


def projector(source_epsg, target_epsg):
    """Return an XY projection for geometry calculations. Original Z/M stay in the source."""
    from pyproj import Transformer
    from shapely import transform

    operation = Transformer.from_crs(source_epsg, target_epsg, always_xy=True, allow_ballpark=False)

    def project(geom):
        out = transform(geom, operation.transform, interleaved=False)
        if out.is_empty or not out.is_valid:
            raise Unsupported("Invalid projected geometry")
        return out

    return project


def display_geometry(geom, bounds, tolerance=0, precision=0.001):
    """Clip the map copy, preserving separate parts. Ignore lower-dimensional boundary contacts."""
    from shapely import MultiLineString, MultiPolygon, box, set_precision
    from shapely.geometry import mapping

    if tolerance < 0 or precision <= 0:
        raise ValueError("Invalid tolerance or precision")
    region = box(*bounds)
    if geom.geom_type == "Point":
        return mapping(set_precision(geom, precision)) if region.covers(geom) else None
    if geom.geom_type not in ("MultiLineString", "MultiPolygon"):
        raise Unsupported("Expected a point, multipart polygon or multipart line")
    line = geom.geom_type == "MultiLineString"
    cls = MultiLineString if line else MultiPolygon
    single = "LineString" if line else "Polygon"
    parts = []
    for part in geom.geoms:
        # Avoid splitting self-crossing trails at every junction.
        cut = part if region.covers(part) else part.intersection(region)
        # Only the map gets simplified. No erosion of the measured source.
        small = set_precision(cut.simplify(tolerance, preserve_topology=True), precision)
        for item in getattr(small, "geoms", [small]):
            if item.geom_type == single and not item.is_empty:
                parts.append(item)
    if not parts:
        return None
    result = cls(parts)
    if not result.is_valid:
        raise Unsupported("Simplification changed topology")
    return mapping(result)
