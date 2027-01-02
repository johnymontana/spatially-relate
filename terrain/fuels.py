"""LF2025 CONUS sources. Normalize categorical and scaled layers for projected grids."""

import csv
import hashlib
import io
import json
from urllib.request import build_opener
from xml.etree import ElementTree

import numpy as np
from pyproj import Transformer

from .catalog import NoRedirect
from .imageserver import dimensions, image_window
from .projected import derivatives
from .vectors import Inconsistent, Unsupported

PRODUCTS = {
    "FBFM40": ("FBFM40", 1, "class"), "EVT": ("EVT_NAME", 1, "class"),
    "EVH": ("CLASSNAMES", 1, "class"), "EVC": ("CLASSNAMES", 1, "class"),
    "CC": ("CC_PERCENT", 1, "%"), "CH": ("METERS", .1, "m"),
    "CBH": ("METERS", .1, "m"), "CBD": ("KGM3", .01, "kg/m³")
}
SERVICE = "https://lfps.usgs.gov/arcgis/rest/services/Landfire_LF2025/LF2025_{}_CONUS/ImageServer"
META = "https://landfire.gov/sites/default/files/metadata/LF2025/CONUS/LF2025_{}_CONUS.xml"
TABLE = "https://landfire.gov/sites/default/files/CSV/LF2025/LF2025_{}.csv"
NODATA = -9999


def _get(url):
    # Only called with internally constructed LANDFIRE URLs. No user URLs or
    # redirect targets. A failed read does not authorize an empty raster.
    with build_opener(NoRedirect).open(url, timeout=45) as response:
        raw = response.read((16 << 20) + 1)
    if len(raw) > 16 << 20:
        raise Inconsistent("ImageServer response exceeds byte budget")
    return raw


def _sha(data):
    return hashlib.sha256(data).hexdigest()


def landfire(product, bounds, fetch=_get):
    """A native window in NAD83 / Conus Albers. Return codes and provenance."""
    if product not in PRODUCTS:
        raise Unsupported("Unknown LF2025 CONUS product")
    label, scale, unit = PRODUCTS[product]
    url, metadata, table = (pattern.format(product) for pattern in (SERVICE, META, TABLE))
    xml = fetch(metadata)
    root = ElementTree.fromstring(xml)
    title = root.findtext(".//title", "").strip()
    if (f"({product}) CONUS" not in title or "2025" not in title
            or "CC0 1.0" not in root.findtext(".//useconst", "")):
        raise Unsupported("Review edition and use constraints")
    source = fetch(table)
    legend = {}
    for record in csv.DictReader(io.StringIO(source.decode("utf-8-sig"))):
        code = int(record["VALUE"])
        if code in legend or not record.get(label):
            raise Inconsistent("Missing or duplicate LANDFIRE legend entry")
        legend[code] = record[label].strip()
    grid, request, description, raw = image_window(url, bounds, fetch)
    info = json.loads(description)
    extent = info["extent"]
    if (info["name"] != f"Landfire_LF2025/LF2025_{product}_CONUS"
            or info["noDataValue"] != NODATA or info["pixelSizeX"] != 30
            or extent["spatialReference"]["wkid"] != 5070
            or NODATA not in legend or not set(np.unique(grid)) <= set(legend)):
        raise Inconsistent("Unexpected LF2025 layer, grid or code")
    return grid, dict(release=root.findtext(".//pubdate"), title=title, license="CC0-1.0",
                      service=url, serviceSha256=_sha(description), table=table,
                      legendSha256=_sha(source), metadata=metadata, metadataSha256=_sha(xml),
                      origin=[extent["xmin"], extent["ymax"]], epsg=5070, cellM=30,
                      request=request, bounds=list(bounds), tiffSha256=_sha(raw),
                      valuesSha256=_sha(grid.tobytes()), scale=scale, unit=unit, legend=legend)


def nearest_index(source, target, target_epsg, cell=30):
    """Reproject target centres into the LF lattice. Reject partial coverage."""
    h, w = dimensions(source, 30)
    rows, cols = dimensions(target, cell)
    xx, yy = np.meshgrid(target[0] + (np.arange(cols) + .5) * cell,
                         target[3] - (np.arange(rows) + .5) * cell)
    proj = Transformer.from_crs(target_epsg, 5070, always_xy=True)
    east, north = proj.transform(xx, yy, errcheck=True)
    x = np.floor((east - source[0])/30).astype(int)
    y = np.floor((source[3] - north)/30).astype(int)
    if x.min() < 0 or y.min() < 0 or x.max() >= w or y.max() >= h:
        raise ValueError("Expand source for target coverage")
    return y, x


def aggregate_terrain(dem, source, spacing, target, cell=30):
    """Median fine centres per target cell in one metre frame, with slope halo.

    Omit a cell on incomplete support rather than inferring the missing values.
    Caller supplies the verified height datum and marks missing samples NaN.
    """
    if dimensions(source, spacing, limit=16_777_216) != dem.shape or cell < spacing or cell > spacing * 64:
        raise ValueError("Unexpected source or aggregation factor")
    rows, cols = dimensions(target, cell)
    # Include fine centres on the west and north edge, exclude east and south.
    def groups(count, delta):
        corners = (delta + np.arange(-1, count+2)*cell)/spacing - .5
        start = np.ceil(corners).astype(int)
        return start[:-1], np.diff(start)
    sx, nx = groups(cols, target[0]-source[0])
    sy, ny = groups(rows, source[3]-target[3])
    out = np.full((rows+2, cols+2), np.nan)
    for nrow in np.unique(ny):
        y = np.flatnonzero((ny == nrow) & (sy >= 0) & (sy+nrow <= dem.shape[0]))
        for ncol in np.unique(nx):
            x = np.flatnonzero((nx == ncol) & (sx >= 0) & (sx+ncol <= dem.shape[1]))
            for i in range(0, len(y), 32):
                selected = y[i:i+32]
                iy = sy[selected, None]+np.arange(nrow)
                ix = sx[x, None]+np.arange(ncol)
                patch = dem[iy[:, None, :, None], ix[None, :, None, :]]
                out[np.ix_(selected, x)] = np.median(patch, axis=(2, 3))
    slope, aspect = derivatives(out, cell)
    return tuple(layer[1:-1, 1:-1] for layer in (out, slope, aspect))


def water_centres(water, coverage, bounds, cell=30):
    """Rasterize (projected polygon, verified perennial) pairs by centre."""
    import shapely
    rows, cols = dimensions(bounds, cell)
    result = np.full((rows, cols), NODATA, dtype="<i2")
    if coverage is None:
        return result
    x = bounds[0] + (np.arange(cols)+.5)*cell
    y = bounds[3] - (np.arange(rows)+.5)*cell
    w, s, e, n = coverage
    result[np.ix_((y > s) & (y <= n), (x >= w) & (x < e))] = 0
    for geometry, perennial in water:
        if not geometry.is_valid or geometry.geom_type not in ("Polygon", "MultiPolygon"):
            raise ValueError("Invalid water polygon")
        w, s, e, n = geometry.bounds
        ix = np.flatnonzero((x >= w) & (x <= e))
        iy = np.flatnonzero((y >= s) & (y <= n))
        if len(ix) and len(iy):
            area = np.ix_(iy, ix)
            covered = shapely.intersects_xy(geometry, x[ix], y[iy, None])
            previous = result[area]
            value = 2 if perennial is True else 1
            result[area] = np.where(covered & (previous != NODATA),
                                    np.maximum(previous, value), previous)
    return result
