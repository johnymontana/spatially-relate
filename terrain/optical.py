"""Exact Sentinel‑2 L2A band windows and scene-class-masked display composites."""

import hashlib
import json
import os
from io import BytesIO

import numpy as np

from .ortho import _gdal
from .transfer import IMAGERY, _metadata, signed

SPACING = {"B04": 10, "B03": 10, "B02": 10, "B08": 10, "SCL": 20}


def band_window(asset, key, epsg, bounds):
    """Read one L2A band window on native pixel edges. Never persist the signature."""
    from PIL import Image

    spacing = SPACING[key]
    url = asset["url"]
    if (
        not url.startswith(IMAGERY[1])
        or not url.endswith(f"_{key}_{spacing}m.tif")
        or spacing != asset["gsd"]
    ):
        raise ValueError("Band identity mismatch")
    target = signed(url)
    size, etag = _metadata(target)
    if not size or not etag:
        raise ValueError("Missing band revision")
    env = {
        **os.environ,
        "VSICURL_QUERY_STRING": target.partition("?")[2],
        "GDAL_HTTP_HEADERS": f"If-Match: {etag}",
        "GDAL_HTTP_TIMEOUT": "40",
        "GDAL_DISABLE_READDIR_ON_OPEN": "EMPTY_DIR",
        "GDAL_PAM_ENABLED": "NO",
        "CPL_DEBUG": "OFF",
        "CPL_CURL_VERBOSE": "NO",
        "CPL_LOG": os.devnull,
    }
    source = "/vsicurl/" + url
    info = json.loads(_gdal(env, "gdalinfo", "-json", "-if", "GTiff", source))
    x, dx, rx, y, ry, dy = info["geoTransform"]
    bands = info["bands"]
    if (
        info["stac"].get("proj:epsg") != epsg
        or rx
        or ry
        or dx != spacing
        or dy != -spacing
        or len(bands) != 1
        or bands[0]["type"] != ("Byte" if key == "SCL" else "UInt16")
        or bands[0].get("noDataValue") != 0
    ):
        raise ValueError("Unexpected Sentinel grid or no-data convention")
    west, south, east, north = bounds
    offsets = (west - x, y - north, east - x, y - south)
    if any(v % spacing for v in offsets):
        raise ValueError("Expected native pixel edges")
    left, top, right, bottom = (int(v / spacing) for v in offsets)
    cols, rows = info["size"]
    width, height = right - left, bottom - top
    if not (0 <= left < right <= cols and 0 <= top < bottom <= rows and width * height <= 4096**2):
        raise ValueError("Band request exceeds available grid or window budget")
    data = _gdal(
        env,
        "gdal_translate",
        "-q",
        "-if",
        "GTiff",
        "-of",
        "PNG",
        "-epo",
        "-colorinterp",
        "gray",
        "-mask",
        "none",
        "-noxmp",
        "-norat",
        "-ovr",
        "NONE",
        "-srcwin",
        *map(str, (left, top, width, height)),
        source,
        "/vsistdout/",
    )
    with Image.open(BytesIO(data)) as window:
        array = np.array(window)
    if array.shape != (height, width) or array.dtype != (np.uint8 if key == "SCL" else np.uint16):
        raise ValueError("Unexpected native sample array")
    return array, dict(
        revision=etag.strip('"'),
        sourceBytes=size,
        nativeM=spacing,
        sha256=hashlib.sha256(array.astype(array.dtype.newbyteorder("<"))).hexdigest(),
    )


def clear_surface(bands, *, offset, quantification):
    """Aggregate 10 m digital numbers to 20 m reflectance. Reject incomplete blocks."""
    scl = bands["SCL"]
    if (
        scl.ndim != 2
        or scl.dtype != np.uint8
        or scl.size > 2048**2
        or not np.isfinite([offset, quantification]).all()
        or quantification <= 0
    ):
        raise ValueError("Expected 20 m scene classes, a finite offset and positive quantification")
    h, w = scl.shape
    valid = np.isin(scl, [4, 5, 6])
    # Buffer cloud, cirrus and shadow by one native SCL pixel in every direction.
    cloud = np.pad(np.isin(scl, [3, 8, 9, 10]), 1)
    for y in range(3):
        for x in range(3):
            valid &= ~cloud[y : y + h, x : x + w]
    values = np.empty((h, w, 4), dtype=np.float32)
    for k, key in enumerate(["B04", "B03", "B02", "B08"]):
        band = bands[key]
        if band.shape != (2 * h, 2 * w) or band.dtype != np.uint16:
            raise ValueError("Expected co-registered 10 m digital numbers")
        sub = band.reshape(h, 2, w, 2)
        valid &= (sub > 0).all(axis=(1, 3))
        values[:, :, k] = (sub.mean(axis=(1, 3)) + offset) / quantification
    values[~valid] = np.nan
    return values, valid & (scl == 6), valid & (scl == 4)


def composite(surfaces):
    """Median RGB/NIR reflectance, valid count, water union and vegetation cue."""
    if not 1 <= len(surfaces) <= 12:
        raise ValueError("Expected 1–12 acquisitions")
    h, w = surfaces[0][1].shape
    if h * w * len(surfaces) > 12 * 1024**2:
        raise ValueError("Tile large composites")
    wet = np.zeros((h, w), bool)
    green = np.zeros((h, w), bool)
    count = np.zeros((h, w), np.uint8)
    for values, water, vegetation in surfaces:
        if values.shape != (h, w, 4) or water.shape != (h, w) or vegetation.shape != (h, w):
            raise ValueError("Scene sizes differ")
        valid = np.isfinite(values).all(axis=2)
        wet |= valid & water
        green |= valid & vegetation
        count += valid
    median = np.zeros((h, w, 4), np.float32)
    covered = count > 0
    # Keep the sorted stack bounded to one spectral band at a time.
    for band in range(4):
        stack = np.stack(
            [np.where(np.isfinite(s).all(axis=2), s[:, :, band], np.nan) for s, _, _ in surfaces],
            axis=-1,
        )
        stack.sort(axis=2)
        middle = count.astype(int) // 2
        high = np.take_along_axis(stack, middle[..., None], axis=2)[..., 0]
        low = np.take_along_axis(stack, ((count.astype(int) - 1) // 2)[..., None], axis=2)[..., 0]
        median[:, :, band] = (high + low) * 0.5
    red, nir = median[:, :, 0], median[:, :, 3]
    ndvi = np.divide(nir - red, nir + red, out=np.zeros_like(red), where=covered & (nir + red > 0))
    return median, count, wet, np.where(green & ~wet, np.clip(ndvi, 0, 1), 0)
