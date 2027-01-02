"""Sparse centre-sampled membership of line corridors on north-first metric grids."""
from math import floor, isfinite
import numpy as np
from shapely import points, dwithin


def corridors(features, *, nw, shape, cell_m, radius_m):
    """Yield stable feature keys and sorted flat cell offsets, retaining overlap.

    Coordinates and distances are metres in one caller-verified projected frame.
    The northwest corner is the outer cell edge. Each row is bounded to the
    geometry envelope. Empty lists signify no centres within the supplied radius.
    """
    west, north = nw
    rows, cols = shape
    if (not all(map(isfinite, (west, north, cell_m, radius_m))) or cell_m <= 0
            or radius_m < 0 or any(type(n) is not int or not 0 < n <= 65536 for n in shape)):
        raise ValueError('Invalid corridor lattice')
    for key, geom in sorted(features.items()):
        if (not key or geom.geom_type not in ('LineString', 'MultiLineString')
                or geom.is_empty or not geom.is_valid):
            raise ValueError('Expected valid linework')
        a, b, c, d = geom.bounds
        left = max(0, floor((a-radius_m-west)/cell_m))
        top = max(0, floor((north-d-radius_m)/cell_m))
        right = min(cols, floor((c+radius_m-west)/cell_m)+1)
        bottom = min(rows, floor((north-b+radius_m)/cell_m)+1)
        offsets = []
        if right > left:
            x = west + (np.arange(left, right)+0.5)*cell_m
            for row in range(top, bottom):
                p = points(x, np.full_like(x, north-(row+0.5)*cell_m))
                hits = np.flatnonzero(dwithin(p, geom, radius_m))
                offsets.extend((row*cols + left + hits).tolist())
        yield key, offsets
