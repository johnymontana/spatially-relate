"""Contour, chainage and true-north map helpers for projected metre grids."""
from dataclasses import dataclass
import math

import numpy as np

from .atlas import grid_sample
from .frame import Frame


@dataclass(frozen=True)
class Sheet:
    """Affine geographic registration from EPSG grid metres to paper mm, top-left origin."""

    epsg: int
    origin: tuple[float, float]
    scale: int
    diameter_mm: float

    def affine(self):
        if self.scale <= 0 or self.diameter_mm <= 0:
            raise ValueError("Expected a positive scale denominator and diameter")
        frame = Frame(self.epsg)
        angle = frame.convergence(frame.geographic(self.origin))
        factor = 1000 / self.scale
        c = math.cos(math.radians(angle)) * factor
        s = math.sin(math.radians(angle)) * factor
        x, y = self.origin
        r = self.diameter_mm / 2
        # Canvas order [a,b,c,d,e,f]. Grid north is clockwise from true north.
        return dict(matrix=[c, s, s, -c, r - c*x - s*y, r - s*x + c*y], convergence=angle,
                    centre=list(self.origin), diameterMM=self.diameter_mm, scale=self.scale,
                    crs=f"EPSG:{self.epsg}")


def contours(grid, west, north, step, interval, simplify=0):
    """Yield elevation and XY paths. Bounds describe NW pixel edges. Omit cells touching voids."""
    import contourpy
    from shapely import LineString

    if step <= 0 or interval <= 0 or simplify < 0 or grid.ndim != 2 or min(grid.shape) < 2:
        raise ValueError("Invalid contour parameters")
    if not np.isfinite(grid).any():
        return
    z = np.where(np.isfinite(grid), grid, np.nan)
    y = north - (np.arange(z.shape[0]) + .5) * step
    x = west + (np.arange(z.shape[1]) + .5) * step
    generator = contourpy.contour_generator(x=x, y=y, z=z, name="serial", corner_mask=False)
    start, stop = math.floor(np.nanmin(z)/interval) + 1, math.ceil(np.nanmax(z)/interval)
    if stop - start > 10000:
        raise ValueError("Too many elevations")
    for i in range(start, stop):
        for path in generator.lines(i * interval):
            if len(path) < 2:
                continue
            line = LineString(path)
            if line.length > 0:
                yield i * interval, np.asarray(line.simplify(simplify, preserve_topology=True).coords)


def profile(grid, west, north, step, line, spacing):
    """Equally spaced bilinear readings along one unbroken path, including both endpoints."""
    from shapely import LineString, get_coordinates, line_interpolate_point

    if spacing <= 0 or step <= 0 or grid.ndim != 2 or min(grid.shape) < 2:
        raise ValueError("Invalid grid or spacing")
    path = LineString(line)
    if not path.length > 0 or not math.isfinite(path.length) or path.length / spacing > 100000:
        raise ValueError("Invalid length or excessive sample count")
    distances = np.linspace(0, path.length, math.ceil(path.length / spacing) + 1)
    x, y = get_coordinates(line_interpolate_point(path, distances)).T
    heights = grid_sample(grid, west, north, step, x, y)
    return distances, heights
