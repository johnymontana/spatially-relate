"""Static metric terrain pyramids and content-addressed region partitions."""
import hashlib
import json
import math
from pathlib import Path
import re

import numpy as np


def canonical(value):
    return json.dumps(value, ensure_ascii=False, sort_keys=True, separators=(",", ":"),
                      allow_nan=False).encode("utf-8")


def digest(data):
    return hashlib.sha256(data).hexdigest()


class Region:
    """Write to an empty staging area. Publish the returned manifest hash separately."""

    def __init__(self, root, *, frame, datum, engines, credits, omissions):
        if not all((frame, datum, engines, credits, omissions)):
            raise ValueError("Missing attribution, engine contract or coverage")
        self.root = Path(root)
        self.root.mkdir(parents=True, exist_ok=True)
        if any(self.root.iterdir()):
            raise ValueError("Use an empty staging directory")
        self.files = {}
        self.manifest = dict(format="terrain-region/1", crs=frame, datum=datum,
                             engines=engines, credits=credits, omissions=omissions,
                             files=self.files)

    def add(self, key, data, *, kind, depends=(), first=False, **info):
        if not re.fullmatch("[a-z0-9][a-z0-9._-]*", key) or key in self.files or key == "manifest.json":
            raise ValueError("Duplicate or invalid partition")
        if not data or not kind or not set(depends) <= self.files.keys():
            raise ValueError("Missing data or dependency")
        for name in depends:
            if first and not self.files[name]["first"]:
                raise ValueError("First view cannot depend on deferred partitions")
        data = data if isinstance(data, bytes) else canonical(data)
        (self.root / key).write_bytes(data)
        self.files[key] = dict(kind=kind, bytes=len(data), sha256=digest(data),
                               depends={k: self.files[k]["sha256"] for k in depends},
                               first=first, **info)

    def finish(self):
        for name, entry in self.files.items():
            if digest((self.root / name).read_bytes()) != entry["sha256"]:
                raise ValueError(f"Changed partition {name}")
            if any(self.files[k]["sha256"] != v for k, v in entry["depends"].items()):
                raise ValueError("Stale derived partition")
        blob = canonical(self.manifest)
        (self.root / "manifest.json").write_bytes(blob)
        return digest(blob)


def pack_heights(z, scale, offset):
    if not scale > 0 or not math.isfinite(scale + offset) or np.isinf(z).any():
        raise ValueError("Invalid quantization or infinite height")
    valid = np.isfinite(z)
    q = np.rint((np.where(valid, z, offset).astype(float) - offset) / scale)
    if q.min() < 0 or q.max() > 65535:
        raise OverflowError("Terrain exceeds unsigned 16-bit range")
    return q.astype("<u2").tobytes() + np.packbits(valid, bitorder="little").tobytes()


def grid_sample(grid, west, north, step, east, northing):
    """Bilinear lookup. West and north describe the outer pixel edges."""
    u, v = (east - west) / step - .5, (north - northing) / step - .5
    col = np.clip(np.floor(u).astype(int), 0, grid.shape[1] - 2)
    row = np.clip(np.floor(v).astype(int), 0, grid.shape[0] - 2)
    a, b = u - col, v - row
    def line(r):
        return grid[r, col] * (1 - a) + grid[r, col + 1] * a
    return np.where((a >= 0) & (b >= 0) & (a <= 1) & (b <= 1),
                    line(row) * (1 - b) + line(row + 1) * b, np.nan)


def _subdivide(z):
    """The same NE-SW triangle diagonal as the mesh. Interpolate half samples."""
    out = np.empty(tuple(2 * d - 1 for d in z.shape))
    out[::2, ::2] = z
    out[1::2, ::2] = (z[1:] + z[:-1]) / 2
    out[::2, 1::2] = (z[:, 1:] + z[:, :-1]) / 2
    out[1::2, 1::2] = (z[1:, :-1] + z[:-1, 1:]) / 2
    return out


def focus_grid(east, north, step, focus):
    """Refine an interior control without moving a shared boundary or halo.

    Inside the inner radius the lattice is centred on the control at the
    requested spacing. The outer annulus blends back to the original lattice.
    All distances except coordinate pairs and spacing are in grid intervals.
    """
    ax, ay = focus["anchor"]
    dx, dy = east - ax, north - ay
    d = np.hypot(dx, dy) / step
    r = focus["radius"]
    t = np.clip((r - d) / (.65 * r), 0, 1)
    weight = t*t*(3 - 2*t)
    ex, ny = focus["target"]
    k = focus["spacing"] / step
    return east + (ex + k*dx - east)*weight, north + (ny + k*dy - north)*weight


def pyramid(region, sample, centre, *, cells, levels, finest, scale, offset,
            sources, dependencies=(), controls=()):
    """Concentric levels. Every central quartet has sixteen children.

    Vertices are sampled on the same absolute lattice, including a one-sample
    halo on all sides. Report worst deviation at half steps plus quantization.
    No interpolation outside available data. A renderer can snap odd seam
    vertices to the matching coarser edge without changing stored readings.
    """
    if cells < 2 or cells % 2 or levels < 1 or finest <= 0:
        raise ValueError("Invalid pyramid shape")
    region.manifest["terrain"] = dict(cells=cells, levels=levels, centre=centre,
        halo=1, anchor="NW vertex", rows="south", columns="east", scale=scale,
        offset=offset, units="m", mask="packed-valid-lsb", dtype="<u2",
        error="maximum vertical error at half steps plus half a quantization unit",
        sources=sources)
    focused = set()
    for level in range(levels):
        step = finest * 2 ** (levels - level - 1)
        for y in range(4):
            for x in range(4):
                west = centre[0] + (x - 2) * cells * step
                north = centre[1] - (y - 2) * cells * step
                i = np.arange(-2, 2 * cells + 3) * (step / 2)
                e, n = np.meshgrid(west + i, north - i)
                extra = {}
                for idx, (target, at, radius, spacing) in enumerate(controls):
                    if level != at:
                        continue
                    col, row = round((target[0]-west)/step), round((north-target[1])/step)
                    if not (0 < col < cells and 0 < row < cells):
                        continue
                    if (extra or not 0 < spacing <= step or radius < 8 or
                            min(col,row,cells-col,cells-row) <= radius+1 or
                            (x in (1,2) and y in (1,2) and level+1 < levels)):
                        raise ValueError("Control must fit within a retained tile")
                    extra["focus"] = dict(anchor=[west+col*step, north-row*step],
                                         target=target, radius=radius, spacing=spacing)
                    e, n = focus_grid(e, n, step, extra["focus"])
                    focused.add(idx)
                z = sample(e, n)
                coarse = z[::2, ::2]
                residual = np.abs(z - _subdivide(coarse))
                error = float(np.nanmax(residual)) if np.isfinite(residual).any() else 0
                parent = f"z{level-1}-{1+x//2}-{1+y//2}.bin" if level else None
                region.add(f"z{level}-{x}-{y}.bin", pack_heights(coarse, scale, offset),
                           kind="terrain", depends=[parent] if parent else dependencies,
                           level=level, x=x, y=y, west=west, north=north, step=step,
                           maxErrorM=math.ceil((error + scale/2)*1000)/1000,
                           gaps=int(np.isnan(coarse).sum()), **extra)

    if len(focused) != len(controls):
        raise ValueError("Unplaced control")
