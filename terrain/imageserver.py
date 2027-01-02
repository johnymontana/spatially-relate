"""Native, single-band signed 16-bit ArcGIS ImageServer windows for preparation."""

from io import BytesIO
import json
from urllib.parse import urlencode

from PIL import Image
import numpy as np

from .vectors import Inconsistent, Unsupported


def dimensions(bounds, cell, limit=4_194_304):
    if len(bounds) != 4 or not all(type(i) is int for i in (*bounds, cell)) or cell <= 0:
        raise ValueError("Expected integer grid bounds and positive spacing")
    w, s, e, n = bounds
    width, height = e-w, n-s
    if min(width, height) <= 0 or width % cell or height % cell:
        raise ValueError("Not a whole number of cells")
    rows, cols = height//cell, width//cell
    if rows * cols > limit:
        raise ValueError("Split the image into smaller windows")
    return rows, cols


def export_url(url, info, bounds):
    """Use an explicit provider policy in the caller's fetch callback."""
    if (info.get("bandCount") != 1 or info.get("pixelType") != "S16"
            or type(info.get("noDataValue")) is not int
            or not -32768 <= info["noDataValue"] <= 32767
            or info.get("pixelSizeX") != info.get("pixelSizeY")
            or not info.get("allowAnalysis") or not info.get("allowCopy")):
        raise Unsupported("Unsupported raster type, no-data or service access")
    cell = info["pixelSizeX"]
    rows, cols = dimensions(bounds, cell)
    extent = info["extent"]
    ref = extent["spatialReference"]
    epsg = ref.get("latestWkid", ref["wkid"])
    w, s, e, n = bounds
    if (w < extent["xmin"] or s < extent["ymin"] or e > extent["xmax"] or n > extent["ymax"]
            or (w-extent["xmin"]) % cell or (extent["ymax"]-n) % cell
            or rows > info["maxImageHeight"] or cols > info["maxImageWidth"]):
        raise ValueError("Exceeded image extent, size or native lattice")
    params = dict(bbox=",".join(map(str, bounds)), bboxSR=epsg, imageSR=epsg,
                  format="tiff", size=f"{cols},{rows}", pixelType="S16",
                  interpolation="RSP_NearestNeighbor", f="image")
    return url + "/exportImage?" + urlencode(params, safe=",")


def decode(raw, bounds, cell, epsg):
    """Check the grid as delivered, including pixel type and pixel-is-area."""
    rows, cols = dimensions(bounds, cell)
    with Image.open(BytesIO(raw), formats=["TIFF"]) as image:
        tags = image.tag_v2
        keys = tags.get(34735, ())
        codes = {keys[i]: keys[i+1:i+4] for i in range(4, len(keys)-3, 4)}
        if (image.size != (cols, rows) or tags.get(258) != (16,) or tags.get(339) != (2,)
                or tags.get(277, 1) != 1 or 34264 in tags
                or codes.get(3072) != (0, 1, epsg) or codes.get(1025) != (0, 1, 1)
                or tags.get(33550) != (cell, cell, 0)
                or tags.get(33922) != (0, 0, 0, bounds[0], bounds[3], 0)):
            raise Inconsistent("ImageServer returned a different grid, CRS or pixel type")
        return np.asarray(image, dtype="<i2")


def image_window(url, bounds, fetch):
    """Resolve a TIFF request from service metadata. Return native pixels and audit inputs."""
    description = fetch(url + "?f=pjson")
    info = json.loads(description)
    if "error" in info:
        raise OSError("Image service unavailable")
    request = export_url(url, info, bounds)
    raw = fetch(request)
    crs = info["extent"]["spatialReference"]
    grid = decode(raw, bounds, info["pixelSizeX"], crs.get("latestWkid", crs["wkid"]))
    return grid, request, description, raw
