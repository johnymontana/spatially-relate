"""Off-line preparation for reported occurrences and independent annual severity grids."""

import hashlib
import json
import math
import re
from datetime import datetime, timezone
from io import BytesIO
from time import sleep
from urllib.error import HTTPError, URLError
from urllib.parse import urlencode
from urllib.request import build_opener

from PIL import Image
import numpy as np
from pyproj import Transformer

from . import vectors
from .catalog import NoRedirect
from .frame import Frame
from .imageserver import dimensions
from .vectors import Inconsistent, Unsupported


FPA = vectors.CATALOG["fpa7"]
MTBS = "https://imagery.geoplatform.gov/iipp/rest/services/Fire_Aviation/USFS_EDW_MTBS_CONUS/ImageServer"
LEGEND = {
    "1": "Unburned/Low", "2": "Low", "3": "Moderate", "4": "High",
    "5": "Increased Greenness", "6": "Non-processing area mask",
}
PRODUCT = dict(name="Fire_Aviation/USFS_EDW_MTBS_CONUS",
               serviceItemId="b84dc1dbb08149aca566adaaa78c1442",
               pixelType="U8", bandCount=1, pixelSizeX=30, pixelSizeY=30,
               allowAnalysis=True, allowCopy=True, minValues=[1], maxValues=[6])


def _read(url):
    """Prepared URLs only. Bound retries, bytes and hosts."""
    for seconds in (1, 3, 0):
        try:
            if url.split("?")[0] in (FPA, FPA + "/query"):
                return vectors.read(url)
            if url.split("?")[0] not in (MTBS, MTBS + "/legend", MTBS + "/query", MTBS + "/exportImage"):
                raise Unsupported("Unknown fire history endpoint")
            with build_opener(NoRedirect).open(url, timeout=90) as response:
                raw = response.read((8 << 20) + 1)
            if len(raw) > 8 << 20:
                raise Inconsistent("History response byte budget exceeded")
            if raw.startswith(b"{") and json.loads(raw).get("error", {}).get("code") in (429, 500, 502, 503, 504):
                raise URLError("Temporary MTBS service error")
            return raw
        except (URLError, TimeoutError) as exc:
            if not seconds or isinstance(exc, HTTPError) and exc.code not in (429, 502, 503, 504):
                raise
            sleep(seconds)


def _timestamp():
    return datetime.now(timezone.utc).isoformat(timespec="seconds")


def _check_time(value):
    if datetime.fromisoformat(value).utcoffset() is None:
        raise Inconsistent("Missing retrieval time zone")


def _catalog(year, fetch):
    def request(endpoint, **params):
        result = json.loads(fetch(MTBS + endpoint + "?" + urlencode(dict(params, f="json"), safe=",")))
        if "error" in result:
            raise OSError("MTBS service unavailable")
        if result.get("exceededTransferLimit"):
            raise Inconsistent("Truncated MTBS response")
        return result

    meta = request("")
    layers = request("/legend").get("layers")
    rows = request("/query", where=f"year={year}", returnGeometry="false",
                   outFields="objectid,name,year,start_time,end_time").get("features")
    if not layers or len(layers) != 1 or not rows or len(rows) != 1:
        raise Inconsistent("Missing or ambiguous MTBS legend or annual mosaic")
    if any(entry.get("values") != [entry.get("label")] for entry in layers[0]["legend"]):
        raise Unsupported("Changed MTBS legend values")
    labels = {str(i): entry["label"] for i, entry in enumerate(layers[0]["legend"], 1)}
    return dict(product={key: meta.get(key) for key in PRODUCT}, legend=labels,
                mosaic=rows[0]["attributes"])


def _request(catalog, bounds, epsg, year, step_m):
    rows, cols = dimensions(bounds, step_m, limit=1_048_576)
    Frame(epsg)
    oid = catalog["mosaic"].get("objectid")
    expected = dict(objectid=oid, name=f"mtbs_CONUS_{year}", year=year,
                    start_time=f"{year}0101", end_time=f"{year}1231")
    if (catalog != dict(product=PRODUCT, legend=LEGEND, mosaic=expected)
            or type(oid) is not int or oid <= 0):
        raise Unsupported("MTBS product, annual edition, permission or legend changed")
    params = dict(bbox=",".join(map(str, bounds)), bboxSR=epsg, imageSR=epsg,
                  size=f"{cols},{rows}", format="tiff", pixelType="U8",
                  mosaicRule=json.dumps(dict(mosaicMethod="esriMosaicLockRaster", lockRasterIds=[oid])),
                  renderingRule=json.dumps(dict(rasterFunction="None")),
                  interpolation="RSP_NearestNeighbor", f="image")
    return MTBS + "/exportImage?" + urlencode(params, safe=",")


def capture_mtbs(bounds, epsg, year, step_m, *, fetch=_read):
    """Opt-in live probe. Return a JSON receipt and the unrendered TIFF window."""
    if type(year) is not int or not 1984 <= year <= 9999 or type(epsg) is not int:
        raise ValueError("Specify integer EPSG and MTBS year")
    catalog = _catalog(year, fetch)
    url = _request(catalog, bounds, epsg, year, step_m)
    raw = fetch(url)
    if _catalog(year, fetch) != catalog:
        raise Inconsistent("MTBS catalog changed during export")
    receipt = dict(catalog=catalog, url=url, sha256=hashlib.sha256(raw).hexdigest(), retrieved=_timestamp())
    severity(receipt, raw, bounds, epsg, year, step_m)
    return receipt, raw


def _decode(raw, bounds, epsg, step_m):
    """Read uncompressed tiled U8 GeoTIFF, preserving empty sparse blocks."""
    rows, cols = dimensions(bounds, step_m, limit=1_048_576)
    with Image.open(BytesIO(raw), formats=["TIFF"]) as image:
        tags = image.tag_v2
        keys = tags.get(34735, ())
        codes = {keys[i]: keys[i+1:i+4] for i in range(4, len(keys)-3, 4)}
        if (image.size != (cols, rows) or tags.get(258) != (8,) or tags.get(339) != (1,)
                or tags.get(259) != 1 or tags.get(277, 1) != 1 or tags.get(274, 1) != 1
                or tags.get(262) != 1 or 34264 in tags or 42113 in tags
                or codes.get(3072) != (0, 1, epsg) or codes.get(1025) != (0, 1, 1)
                or tags.get(33550) != (step_m, step_m, 0)
                or tags.get(33922) != (0, 0, 0, bounds[0], bounds[3], 0)):
            raise Inconsistent("Different grid, CRS or class encoding")
        tw, th = tags.get(322), tags.get(323)
        if not tw or not th or tw * th > 1_048_576:
            raise Unsupported("Expected tiled MTBS image")
        offsets, lengths = tags.get(324, ()), tags.get(325, ())
        nx = math.ceil(cols / tw)
        if len(offsets) != nx * math.ceil(rows / th) or len(lengths) != len(offsets):
            raise Inconsistent("Incomplete TIFF tile index")
        grid = np.zeros((rows, cols), dtype=np.uint8)
        for index, (offset, size) in enumerate(zip(offsets, lengths)):
            # Reading offset zero with an ordinary TIFF decoder can paint
            # header bytes into cells outside the mapped area.
            if offset == size == 0:
                continue
            if offset < 8 or size != tw * th or offset + size > len(raw):
                raise Inconsistent("Missing or truncated TIFF tile")
            y, x = (index // nx) * th, (index % nx) * tw
            tile = np.frombuffer(raw, dtype=np.uint8, count=size, offset=offset).reshape(th, tw)
            grid[y:y+th, x:x+tw] = tile[:rows-y, :cols-x]
        if np.any(grid > 6):
            raise Unsupported("Unknown MTBS class")
        return grid


def severity(receipt, raw, bounds, epsg, year, step_m):
    """Verify evidence offline. Return only mapped class centres plus gap counts."""
    url = _request(receipt["catalog"], bounds, epsg, year, step_m)
    _check_time(receipt["retrieved"])
    if (set(receipt) != {"catalog", "url", "sha256", "retrieved"} or receipt["url"] != url
            or receipt["sha256"] != hashlib.sha256(raw).hexdigest()):
        raise Inconsistent("Changed MTBS receipt, window or bytes")
    grid = _decode(raw, bounds, epsg, step_m)
    rows, cols = np.nonzero((grid > 0) & (grid < 6))
    x = bounds[0] + (cols + 0.5) * step_m
    y = bounds[3] - (rows + 0.5) * step_m
    cells = [[a, b, code] for a, b, code in zip(x.tolist(), y.tolist(), grid[rows, cols].tolist())]
    return dict(year=year, stepM=step_m, legend=dict(LEGEND), cells=cells,
                unmapped=int(np.count_nonzero(grid == 0)), masked=int(np.count_nonzero(grid == 6)))


FIELDS = dict(objectid="esriFieldTypeOID", fod_id="esriFieldTypeInteger",
              fire_year="esriFieldTypeSmallInteger", discovery_date="esriFieldTypeDate",
              nwcg_general_cause="esriFieldTypeString", mtbs_id="esriFieldTypeString")
CAUSES = {
    "Equipment and vehicle use", "Missing data/not specified/undetermined", "Natural",
    "Firearms and explosives use", "Other causes", "Arson/incendiarism",
    "Misuse of fire by a minor", "Recreation and ceremony", "Debris and open burning",
    "Power generation/transmission/distribution", "Fireworks", "Smoking",
    "Railroad operations and maintenance",
}


def capture_fpa(bounds, epsg, *, fetch=_read):
    """Opt-in live probe of FPA FOD 7. Do not acquire names or owner fields."""
    Frame(epsg)

    def request(url):
        raw = fetch(url)
        if url.split("?")[0] != FPA:
            return raw
        meta = json.loads(raw)
        meta.pop("drawingInfo", None)  # unused renderer IDs vary across requests
        return json.dumps(meta, allow_nan=False)

    result = vectors.arcgis("fpa7", bounds, epsg, vectors.FPA_FIELDS, fetch=request)
    result["retrieved"] = _timestamp()
    occurrences(result, bounds, epsg)
    return result


def occurrences(capture, bounds, epsg):
    """Validate replay and apply exact half-open metric bounds to native NAD83 reports."""
    target = Frame(epsg)
    project = Transformer.from_crs(4269, target.map.crs, always_xy=True)
    w, s, e, n = bounds
    _check_time(capture["retrieved"])
    required = dict(url=FPA, envelope=list(bounds), inSR=epsg, nativeEPSG=4269,
                    unsupported=[], fields=FIELDS, oid="objectid")
    if (set(capture) != required.keys() | {"ids", "schemaSHA256", "featuresSHA256",
                                         "editMillis", "scans", "features", "retrieved"}
            or any(capture[k] != value for k, value in required.items())
            or capture["scans"] != (1 if capture["editMillis"] else 2)
            or not re.fullmatch("[a-f0-9]{64}", capture["schemaSHA256"])):
        raise Unsupported("Changed or unsupported FPA envelope, schema or permissions")
    rows, ids = capture["features"], capture["ids"]
    if (len(ids) > 10_000 or ids != sorted(set(ids)) or len(rows) != len(ids)
            or capture["featuresSHA256"] != vectors.digest(rows)):
        raise Inconsistent("Changed or incomplete FPA records")
    seen = set()
    result = []
    for oid, row in zip(ids, rows):
        a, geom = row["attributes"], row["geometry"]
        if (row.keys() != {"attributes", "geometry"} or a.keys() != FIELDS.keys()
                or geom.keys() != {"x", "y"}):
            raise Unsupported("Unexpected FPA attributes")
        fid, date_ms, cause = a["fod_id"], a["discovery_date"], a["nwcg_general_cause"]
        mtbs = a["mtbs_id"]
        if (type(oid) is not int or a["objectid"] != oid or type(fid) is not int
                or fid <= 0 or fid in seen):
            raise Inconsistent("Missing or duplicate FPA identity")
        if (type(date_ms) is not int or not 694224000000 <= date_ms < 1735689600000
                or cause not in CAUSES
                or (mtbs is not None and not re.fullmatch("[A-Z]{2}[0-9]{19}", mtbs))):
            raise Unsupported("Unknown FPA date, cause or MTBS link")
        date = datetime.fromtimestamp(date_ms // 1000, timezone.utc).date()
        if date.year != a["fire_year"]:
            raise Inconsistent("Discovery and fire year disagree")
        seen.add(fid)
        x, y = project.transform(geom["x"], geom["y"], errcheck=True)
        if not math.isfinite(x+y):
            raise Inconsistent("Invalid occurrence location")
        if w <= x < e and s <= y < n:
            result.append(dict(id=str(fid), date=date.isoformat(), cause=cause,
                               point=[round(x, 3), round(y, 3)], mtbs=mtbs))
    return sorted(result, key=lambda point: (point["date"], point["id"]))
