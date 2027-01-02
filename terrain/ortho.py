"""Extract native, grid-aligned RGB windows from public orthophotos with GDAL 3.11+."""

import hashlib
import json
import math
import os
import struct
import subprocess

from .transfer import _metadata, signed


def _gdal(env, *command):
    # Never include a signed URL in argv, data files, GDAL logs or diagnostics.
    try:
        result = subprocess.run(command, env=env, timeout=120, check=True,
                                stdout=subprocess.PIPE, stderr=subprocess.DEVNULL)
    except (OSError, subprocess.SubprocessError):
        raise ValueError(f"{command[0]} failed to read orthophoto") from None
    return result.stdout


def _window(info, epsg, spacing, bounds):
    if info.get("stac", {}).get("proj:epsg") != epsg:
        raise ValueError("Unexpected orthophoto CRS")
    x, dx, rx, y, ry, dy = info["geoTransform"]
    if (rx or ry or spacing <= 0 or not math.isclose(dx, spacing)
            or not math.isclose(dy, -spacing)):
        raise ValueError("Expected north-up, square cells at the requested spacing")
    bands = info["bands"][:3]
    if ([b.get("colorInterpretation") for b in bands] != ["Red", "Green", "Blue"]
            or any(b["type"] != "Byte" or "mask" in b or "noDataValue" in b for b in bands)):
        raise ValueError("Expected three unmasked RGB byte bands")
    west, south, east, north = bounds
    edges = [(west - x) / dx, (north - y) / dy, (east - x) / dx, (south - y) / dy]
    if any(abs(edge - round(edge)) > 1e-6 for edge in edges):
        raise ValueError("Bounds miss native pixel edges")
    left, top, right, bottom = map(round, edges)
    cols, rows = info["size"]
    if not (0 <= left < right <= cols and 0 <= top < bottom <= rows):
        raise ValueError("Window outside orthophoto")
    if (right - left) * (bottom - top) > 4096 ** 2:
        raise ValueError("Orthophoto window too large")
    return left, top, right - left, bottom - top


def crop(url, *, epsg, spacing, bounds):
    """Return an RGB PNG and registration for exact W,S,E,N pixel edges in metres."""
    target = signed(url)
    size, etag = _metadata(target)
    if not size or not etag:
        raise ValueError("Missing orthophoto size or validator")
    env = {
        **os.environ, "VSICURL_QUERY_STRING": target.partition("?")[2],
        "GDAL_HTTP_HEADERS": f"If-Match: {etag}", "GDAL_HTTP_TIMEOUT": "30",
        "GDAL_DISABLE_READDIR_ON_OPEN": "EMPTY_DIR", "GDAL_PAM_ENABLED": "NO",
        "CPL_DEBUG": "OFF", "CPL_CURL_VERBOSE": "NO", "CPL_LOG": os.devnull,
    }
    source = "/vsicurl/" + url
    info = json.loads(_gdal(env, "gdalinfo", "-json", "-if", "GTiff", source))
    window = _window(info, epsg, spacing, bounds)
    png = _gdal(env, "gdal_translate", "-q", "-if", "GTiff", "-of", "PNG",
                "-b", "1", "-b", "2", "-b", "3", "-mask", "none", "-noxmp", "-norat",
                "-epo", "-ovr", "NONE", "-srcwin", *map(str, window), source, "/vsistdout/")
    # Require RGB8 output at precisely the source window size.
    if (not png.startswith(b"\x89PNG\r\n\x1a\n") or len(png) < 33 or
            struct.unpack_from(">IIBB", png, 16) != (*window[2:], 8, 2)):
        raise ValueError("Invalid RGB window")
    west, south, east, north = bounds
    return png, {
        "crs": f"EPSG:{epsg}", "boundsM": bounds, "cellM": spacing,
        "centerM": [(west + east) / 2, (south + north) / 2],
        "firstPixelCenterM": [west + spacing / 2, north - spacing / 2],
        "rows": "north-to-south", "columns": "west-to-east", "sizePx": window[2:],
        "sourceWindowPx": window, "sourceBytes": size, "revision": etag.strip('"'),
        "sha256": hashlib.sha256(png).hexdigest(),
    }
