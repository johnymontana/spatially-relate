"""The contract's geometry rules over arrays: the same results as the reference functions
of `parcels.schema`, without a Python call for each ordinary polygon."""

from __future__ import annotations

from hashlib import sha256

import numpy as np
import shapely

from .. import schema

POINT, POLYGON = 0, 3
CORNERS = ("xmin", "ymin", "xmax", "ymax")


def read_wkb(values) -> np.ndarray:
    """Geometries from WKB; null and unreadable values are None."""
    return shapely.from_wkb(np.asarray(values, dtype=object), on_invalid="ignore")


def stored(geoms: np.ndarray) -> tuple[np.ndarray, int]:
    """`schema.canonical_geometry` of each geometry, and how many of them were invalid.

    A geometry that is missing, or that GEOS cannot repair, comes back as None.
    """
    out = np.full(len(geoms), None, dtype=object)
    present = np.flatnonzero(~shapely.is_missing(geoms) & ~shapely.is_empty(geoms))
    rounded = shapely.transform(shapely.force_2d(geoms[present]), lambda xy: np.round(xy, 7))
    valid = shapely.is_valid(rounded)
    plain = valid & np.isin(shapely.get_type_id(rounded), (POINT, POLYGON))
    out[present[plain]] = shapely.orient_polygons(rounded[plain])
    for i in present[~plain]:
        try:
            out[i] = schema.canonical_geometry(geoms[i])
        except shapely.errors.GEOSException:
            continue
    return out, int((~valid).sum())


def identity(places: list[str], geoms: np.ndarray) -> list[str]:
    """A digest that two geometries of one place share when they are identical. A place is
    `<country>/<jurisdiction>`. The first 16 digits are `schema.stack_id`."""
    wkb = shapely.to_wkb(shapely.normalize(geoms), byte_order=1, output_dimension=2)
    return [
        sha256(f"{place}/".encode() + w).hexdigest() for place, w in zip(places, wkb, strict=True)
    ]


def to_wkb(geoms: np.ndarray) -> np.ndarray:
    return shapely.to_wkb(geoms, byte_order=1, output_dimension=2)


def hilbert(x: np.ndarray, y: np.ndarray, extent, order: int = 16) -> np.ndarray:
    """Positions along a Hilbert curve over `extent` (xmin, ymin, xmax, ymax)."""
    side = 1 << order
    x0, y0, x1, y1 = extent

    def cell(v, low, high):
        share = (np.asarray(v) - low) / (high - low) if high > low else np.zeros(len(v))
        return np.clip((share * side).astype(np.int64), 0, side - 1)

    x, y = cell(x, x0, x1), cell(y, y0, y1)
    d = np.zeros(len(x), dtype=np.int64)
    s = side >> 1
    while s:
        rx, ry = (x & s) > 0, (y & s) > 0
        d += s * s * ((3 * rx) ^ ry)
        flip = rx & ~ry
        x, y = np.where(flip, side - 1 - x, x), np.where(flip, side - 1 - y, y)
        x, y = np.where(ry, x, y), np.where(ry, y, x)
        s >>= 1
    return d
