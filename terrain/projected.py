"""GDAL/PROJ build adapter. Bounds are pixel edges, centres run east and south."""
import hashlib
import json
from pathlib import Path
import subprocess
import tempfile
import xml.etree.ElementTree as ET

import numpy as np
from .catalog import read
from .transfer import headers, signed

VOID = -999999
OPTIONS = ["--config", "GDAL_DISABLE_READDIR_ON_OPEN", "EMPTY_DIR",
           "--config", "GDAL_HTTP_MAX_RETRY", "2"]


def compatible(datums):
    if set(datums) != {"NAVD88 metres"}:
        raise ValueError("Require verified NAVD88 metres for every elevation source")


def product(xml, tile):
    root = ET.fromstring(xml)
    zone = tile["zone"]
    x, y = tile["cell"]
    if (root.findtext(".//title") != f"USGS 1 Meter {zone} x{x}y{y} {tile['survey']}"
            or root.findtext(".//utmzone") != str(zone)
            or root.findtext(".//gridsysn") != f"NAD83 / UTM zone {zone}N"):
        raise ValueError("Product identity or CRS mismatch")
    description = " ".join(root.findtext(".//abstract", "").split())
    if "elevation values are in meters" not in description or "Vertical Datum of 1988 (NAVD88)" not in description:
        raise ValueError("Unknown survey height reference")
    return "NAVD88 metres"


def inspect(tile, xml_sha):
    url = tile["url"]
    if "?" in signed(url) or not url.endswith(".tif"):
        raise ValueError("Require unsigned USGS GeoTIFF")
    size, tag = headers(url)
    if not tag or (size, tag.strip('"')) != (tile["size"], tile["revision"]):
        raise ValueError("Survey object changed")
    xml = read(url.replace("/TIFF/", "/metadata/")[:-4] + ".xml")
    datum = product(xml, tile)
    if hashlib.sha256(xml).hexdigest() != xml_sha:
        raise ValueError("Product XML changed")
    path = "/vsicurl/" + url
    details = json.loads(subprocess.check_output(["gdalinfo", *OPTIONS, "-json", path]))
    x0, dx, u, y0, v, dy = details["geoTransform"]
    epsg = 26900 + tile["zone"]
    x, y = tile["cell"]
    w, h = details["size"]
    if (details["stac"].get("proj:epsg") != epsg or u or v or abs(dx-1) > .001 or abs(dy+1) > .001
            or abs(x0 - 10000*x) > 20 or abs(y0 - 10000*y) > 20
            or max(w, h) > 10040 or details["bands"][0].get("noDataValue") is None):
        raise ValueError("Unexpected DEM grid or unknown no-data code")
    return dict(tile, datum=datum, epsg=epsg, native=[dx, dy], shape=[h, w], path=path)


def overview(source, path):
    # Keep the overlap halo through resampling. Trim during final warp.
    h, w = source["shape"]
    subprocess.run(["gdal_translate", "-q", *OPTIONS, "-ovr", "AUTO", "-outsize",
                    str(round(w / 8)), str(round(h / 8)), "-r", "bilinear", source["path"], path],
                   check=True)
    return dict(source, path=str(path))


def window(sources, bounds, step=1, *, sampling="near", epsg=None):
    """Warp sources in ascending precedence. Return float32 with invalid pixels as NaN."""
    compatible(s["datum"] for s in sources)
    if sampling not in {"near", "bilinear"}:
        raise ValueError("Unsupported sampling method")
    w, s, e, n = bounds
    if step <= 0 or w >= e or s >= n or (n-s) % step or (e-w) % step:
        raise ValueError("Misaligned extent")
    rows, cols = int((n-s)/step), int((e-w)/step)
    if rows * cols > 16_777_216:
        raise ValueError("Split the window into smaller tiles")
    crs = epsg or sources[0]["epsg"]
    with tempfile.TemporaryDirectory() as d:
        path = Path(d) / "grid.tif"
        args = ["gdalwarp", "-q", *OPTIONS, "-wm", "64", "-of", "GTiff", "-ot", "Float32",
                "-t_srs", "EPSG:" + str(crs), "-te", *map(str, bounds), "-tr", str(step), str(step),
                "-r", sampling, "-dstnodata", str(VOID), *[r["path"] for r in sources], path]
        subprocess.run(args, check=True)
        raw = path.with_suffix(".bin")
        subprocess.run(["gdal_translate", "-q", "-of", "ENVI", path, raw], check=True)
        grid = np.fromfile(raw, dtype=np.float32).reshape(rows, cols)
    grid[grid == VOID] = np.nan
    return grid


def derivatives(grid, step):
    """Slope from horizontal and downslope azimuth clockwise from grid north, degrees."""
    south, east = np.gradient(grid, step)
    slope = np.degrees(np.arctan(np.hypot(east, south)))
    aspect = np.degrees(np.arctan2(-east, south)) % 360
    slope[~np.isfinite(grid)] = np.nan
    aspect[(slope == 0) | ~np.isfinite(slope)] = np.nan
    return slope, aspect


def mosaic(grids, datums):
    """Priority order first. Pixel source codes are one based, zero is unknown."""
    compatible(datums)
    if len(grids) != len(datums) or len(grids) > 255:
        raise ValueError("Expected one datum for each source")
    output = np.full_like(grids[0], np.nan, dtype=np.float32)
    mask = np.zeros(output.shape, dtype=np.uint8)
    for i, grid in enumerate(grids, start=1):
        if grid.shape != output.shape:
            raise ValueError("Unaligned grids")
        take = (mask == 0) & np.isfinite(grid)
        output[take], mask[take] = grid[take], i
    return output, mask
