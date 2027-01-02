"""USGS seamless sheets, strict bilinear rays and bounded elevation sweeps."""

import hashlib
from pathlib import Path

import numpy as np

from .catalog import ROOT
from .transfer import _read, signed

RADIUS_M = 6_378_137.0


def usgs_arcsecond(north, west, directory):
    """Cache one 1° USGS CONUS sheet. Verify the single-part S3 MD5 when present."""
    if type(north) is not int or type(west) is not int or not 25 <= north <= 50 or not 67 <= west <= 125:
        raise ValueError("Expected integer north latitude and positive west longitude for CONUS")
    name = f"n{north:02d}w{west:03d}"
    filename = f"USGS_1_{name}.tif"
    url = signed(f"{ROOT}1/TIFF/current/{name}/{filename}")
    h, _ = _read(url, head=True)
    size, etag = int(h.get("Content-Length", 0)), h.get("ETag", "")
    if not 0 < size <= 128 << 20 or not etag.startswith('"') or not etag.endswith('"'):
        raise ValueError("Incomplete or oversized 1° sheet")
    md5 = etag[1:-1]
    if len(md5) != 32 or not all(c in "0123456789abcdef" for c in md5):
        raise ValueError("Expected single-part S3 entity tag")
    path = Path(directory) / filename
    if path.exists():
        if path.stat().st_size != size:
            raise ValueError("Cached size differs from current 1° sheet")
        data = path.read_bytes()
    else:
        _, data = _read(url, window=(0, size, etag), limit=size)
    if len(data) != size or hashlib.md5(data, usedforsecurity=False).hexdigest() != md5:
        raise ValueError("USGS 1° sheet integrity check failed")
    if not path.exists():
        path.write_bytes(data)
    return dict(
        url=url,
        bytes=size,
        revision=md5,
        modified=h["Last-Modified"],
        sha256=hashlib.sha256(data).hexdigest(),
    )


def _sample(grid, x, y):
    """North-first array, west/north pixel edges and square-cell spacing."""
    image, west, north, step = grid
    if (
        image.ndim != 2
        or min(image.shape) < 2
        or not np.isfinite([west, north, step]).all()
        or step <= 0
    ):
        raise ValueError("Expected a north-first square-cell grid")
    rows, cols = image.shape
    u = (x - west) / step - 0.5
    v = (north - y) / step - 0.5
    inside = (u >= 0) & (v >= 0) & (u <= cols - 1) & (v <= rows - 1)
    u, v = u[inside], v[inside]
    i = np.minimum(u.astype(int), cols - 2)
    j = np.minimum(v.astype(int), rows - 2)
    a, b = u - i, v - j
    result = np.zeros(u.shape, dtype=np.float64)
    for weight, samples in [
        ((1 - a) * (1 - b), image[j, i]),
        (a * (1 - b), image[j, i + 1]),
        ((1 - a) * b, image[j + 1, i]),
        (a * b, image[j + 1, i + 1]),
    ]:
        result += np.where(weight > 0, samples, 0) * weight
    return inside, result


def apparent(grids, eye_m, grid_degrees, distances_m):
    """Apparent vertical angles in degrees on ordered metre grids, first footprint wins.

    Grids are (ground_m, west_edge, north_edge, cell_m), from detailed to coarse.
    An invalid contributing pixel inside a detailed grid always stays invalid.
    The caller supplies absolute eye (E,N,Z), azimuths and positive distances.
    """
    east, north, elevation = eye_m
    angles = np.radians(np.atleast_1d(grid_degrees))
    d = np.atleast_1d(np.asarray(distances_m, dtype=np.float64))
    if (
        angles.ndim != 1
        or d.ndim != 1
        or not len(angles)
        or not len(d)
        or not np.isfinite(eye_m).all()
        or not np.isfinite(angles).all()
        or not np.isfinite(d).all()
        or not (d > 0).all()
        or len(d) * len(angles) > 1_048_576
    ):
        raise ValueError("Expected a bounded ray table in metres")
    x = east + np.sin(angles)[:, None] * d
    y = north + np.cos(angles)[:, None] * d
    z = np.full(x.shape, np.nan)
    indices = np.arange(x.size)
    for grid in grids:
        inside, value = _sample(grid, x.ravel()[indices], y.ravel()[indices])
        z.ravel()[indices[inside]] = value
        indices = indices[~inside]
    z[~np.isfinite(z)] = np.nan
    return np.degrees(np.arctan((z - elevation) / d - d / (2 * RADIUS_M)))


def sweep(grids, eye_m, grid_degrees, distances_m, radii_m):
    """Return (height angle, limiting distance) at increasing radius, NaN for incomplete rays."""
    d = np.asarray(distances_m, dtype=np.float64)
    angles = np.asarray(grid_degrees, dtype=np.float64)
    r = np.asarray(radii_m, dtype=np.float64)
    for seq in (d, angles, r):
        if seq.ndim != 1 or not len(seq) or not np.isfinite(seq).all():
            raise ValueError("Expected 1D sweep inputs")
    if (
        not np.all(np.diff(d) > 0)
        or not np.all(np.diff(r) > 0)
        or not np.isin(r, d).all()
        or len(angles) * len(r) > 1_048_576
    ):
        raise ValueError("Include every increasing range limit in the distance samples")
    output = np.empty((len(angles), len(r), 2))
    step = max(1, 524288 // len(d))
    for start in range(0, len(angles), step):
        slopes = apparent(grids, eye_m, angles[start : start + step], d)
        for index, end in enumerate(np.searchsorted(d, r, side="right")):
            crest = slopes[:, :end].argmax(axis=1)
            height = slopes[np.arange(len(crest)), crest]
            output[start : start + step, index, 0] = height
            output[start : start + step, index, 1] = np.where(np.isfinite(height), d[crest], np.nan)
    return output
