"""Out-of-core minimum visible target heights on a square-cell, bare-earth DEM.

Use one writer per output directory. Input is row-major little-endian Float32
metres. Supply absolute observer eye elevations and zero-based containing
row/column indices. Positions snap to cell centres. Outputs are Float64 metres
above each target's ground. Missing input or an unknown supporting horizon
propagates NaN. A clear terrain path says nothing about other obstacles.

Each radial tile is a strip of successive reference planes in one octant. Only
the previous plane is needed to restart. Checkpoints follow flushed tile writes,
so interruption before checkpoint replacement replays that tile idempotently.
"""

from dataclasses import asdict, dataclass
from hashlib import file_digest
import json
import math
from pathlib import Path

import numpy as np


@dataclass(frozen=True)
class Observer:
    key: str
    row: int
    col: int
    eye_m: float


@dataclass(frozen=True)
class Run:
    complete: bool
    completed_observers: int
    batches_written: int
    paths: dict[str, Path]  # Expose thresholds only after the entire job completes.


def _face(grid, observer, index):
    """View one octant as rows of increasing major offset, starting at eye."""
    rows = slice(observer.row, None, -1 if index & 1 else 1)
    cols = slice(observer.col, None, -1 if index & 2 else 1)
    view = grid[rows, cols]
    return view.T if index & 4 else view


def _sweep(source, target, start, end, prev, eye, drop, nodata):
    # For target (r,k) a ray intersects row r-1 at k-k/r. Interpolate
    # adjacent supporting elevations and project back to r about the eye.
    # Axis and diagonal depend on one sample only, even beside a gap.
    width = min(end, source.shape[1])
    k = np.arange(width, dtype=np.float64)
    for r in range(start, end):
        n = min(width, r + 1)
        ground = source[r, :n].astype(np.float64)
        ground[~np.isfinite(ground)] = np.nan
        if nodata is not None:
            ground[ground == nodata] = np.nan
        ground -= eye + drop * (r*r + k[:n]**2)
        plane = ground.copy()
        if r > 1:
            plane[0] = prev[0] * r / (r - 1)
            interior = min(r, n)
            j = k[1:interior]
            plane[1:interior] = (
                (r-j) * prev[1:interior] + j * prev[:interior-1]
            ) / (r-1)
            if n > r:
                plane[r] = prev[r-1] * r / (r-1)
        prev = np.maximum(plane, ground)
        target[r, :n] = prev - ground
    return prev


def _save(path, observer, face, row, previous):
    temp = path.with_suffix(".partial")
    with temp.open("wb") as handle:
        np.savez(handle, cursor=[observer, face, row], horizon=previous)
    temp.replace(path)


def bake(source, output, shape, step_m, observers, *, curvature=0.0,
         radius_m=6378137.0, nodata=None, rows_per_batch=128, max_batches=None,
         expected_sha256=None):
    """Bake or resume one directory. Limit newly written tiles with max_batches.

    Curvature subtracts coefficient times distance squared divided by the
    planet diameter from apparent ground. Set it to 1 for unrefracted rays.
    Finite missing sentinels must be specified. Non-finite samples are gaps.
    """
    source, output = Path(source), Path(output)
    observers, shape = list(observers), tuple(shape)
    if len(shape) != 2 or any(type(n) is not int or n <= 0 for n in shape):
        raise ValueError("Expected positive row and column counts")
    if type(rows_per_batch) is not int or rows_per_batch < 1 or (
        max_batches is not None and (type(max_batches) is not int or max_batches < 0)
    ):
        raise ValueError("Invalid batch budget")
    if step_m <= 0 or radius_m <= 0 or curvature < 0 or not all(
        math.isfinite(v) for v in (step_m, radius_m, curvature)
    ):
        raise ValueError("Invalid grid spacing or curvature")
    if source.stat().st_size != math.prod(shape)*4:
        raise ValueError("Wrong Float32 DEM length")
    with source.open("rb") as f:
        digest = file_digest(f, "sha256").hexdigest()
    if expected_sha256 is not None and digest != expected_sha256:
        raise ValueError("DEM digest mismatch")
    if nodata is not None:
        nodata = float(np.float32(nodata))
        if not math.isfinite(nodata):
            raise ValueError("Specify only finite missing sentinels")
    dem = np.memmap(source, mode="r", shape=shape, dtype="<f4")
    if not observers or len({o.key for o in observers}) != len(observers):
        raise ValueError("Provide distinct observer keys")
    for o in observers:
        if (not isinstance(o.key, str) or not o.key or type(o.row) is not int
                or type(o.col) is not int or not (0 <= o.row < shape[0] and 0 <= o.col < shape[1])):
            raise ValueError("Invalid observer")
        z = float(dem[o.row, o.col])
        if z == nodata or not math.isfinite(z):
            raise ValueError(f"Missing observer ground for {o.key}")
        if not math.isfinite(o.eye_m) or o.eye_m <= z:
            raise ValueError(f"Eye must be above ground for {o.key}")

    manifest = dict(model="reference-plane-edge-v1", sourceSha256=digest,
                    shape=list(shape), stepM=step_m, curvature=curvature, radiusM=radius_m,
                    nodata=nodata, observers=[asdict(o) for o in observers])
    output.mkdir(parents=True, exist_ok=True)
    config = output / "manifest.json"
    state = output / "checkpoint.npz"
    if config.exists():
        if json.loads(config.read_text()) != manifest:
            raise ValueError("Changed viewshed inputs require a new output directory")
    else:
        if any(output.iterdir()):
            raise ValueError("Expected an empty viewshed directory")
        config.write_text(json.dumps(manifest, indent=2, allow_nan=False) + "\n")
    if state.exists():
        with np.load(state, allow_pickle=False) as data:
            index, face, row = map(int, data["cursor"])
            previous = data["horizon"]
        if not (0 <= index <= len(observers) and 0 <= face < 8 and row >= 1):
            raise ValueError("Invalid viewshed checkpoint")
        if index < len(observers):
            height, width = _face(dem, observers[index], face).shape
            if row > height or previous.shape != (0 if row == 1 else min(row, width),):
                raise ValueError("Incompatible horizon in checkpoint")
    else:
        index, face, row, previous = 0, 0, 1, np.empty(0)
    paths = {o.key: output / f"threshold-{i}.npy" for i, o in enumerate(observers)}
    for o in observers[:index]:
        _read(paths[o.key], shape)
    drop = curvature * step_m**2 / (2 * radius_m)
    batches = 0
    while index < len(observers):
        o = observers[index]
        path = paths[o.key]
        if face == 0 and row == 1:
            grid = np.lib.format.open_memmap(path, mode="w+", shape=shape, dtype="<f8")
            grid[o.row, o.col] = 0
        else:
            grid = _read(path, shape, "r+")
        while face < 8:
            src, dst = _face(dem, o, face), _face(grid, o, face)
            while row < src.shape[0]:
                if max_batches is not None and batches >= max_batches:
                    return Run(False, index, batches, {})
                end = min(row + rows_per_batch, src.shape[0])
                previous = _sweep(src, dst, row, end, previous, o.eye_m, drop, nodata)
                grid.flush()
                row = end
                _save(state, index, face, row, previous)
                batches += 1
            face, row, previous = face+1, 1, np.empty(0)
        grid.flush()
        index, face = index+1, 0
        _save(state, index, face, row, previous)
    return Run(True, index, batches, paths)


def _read(path, shape, mode="r"):
    # First map read-only. A writable mmap can silently extend a truncated
    # file with zeros, which would turn lost data into apparently clear cells.
    grid = np.load(path, mmap_mode="r", allow_pickle=False)
    if (grid.dtype != "<f8" or grid.shape != shape
            or grid.offset + grid.nbytes != path.stat().st_size):
        raise ValueError("Incompatible threshold file")
    return grid if mode == "r" else np.load(path, mmap_mode=mode, allow_pickle=False)


def overlaps(run, levels, groups, *, tile_size=256):
    """Count visible and unknown cells by observer group in bounded square tiles.

    A group includes a cell only when every member clears the target. Any
    missing support marks that cell unknown, independent of the requested level.
    """
    if not run.complete or tile_size < 1:
        raise ValueError("Need a complete run and positive tile size")
    levels = tuple(levels)
    if not levels or any(not math.isfinite(h) or h < 0 for h in levels):
        raise ValueError("Invalid target heights")
    grids = {key: np.load(path, mmap_mode="r") for key, path in run.paths.items()}
    rows, cols = next(iter(grids.values())).shape
    selected = {key: [grids[name] for name in names] for key, names in groups.items()}
    if any(not cells for cells in selected.values()):
        raise ValueError("An overlap group needs at least one observer")
    counts = {h: dict.fromkeys(selected, 0) for h in levels}
    unknown = dict.fromkeys(selected, 0)
    for y in range(0, rows, tile_size):
        for x in range(0, cols, tile_size):
            tile = np.s_[y:y+tile_size, x:x+tile_size]
            for key, cells in selected.items():
                threshold = cells[0][tile].copy()
                for other in cells[1:]:
                    np.maximum(threshold, other[tile], out=threshold)
                unknown[key] += int(np.isnan(threshold).sum())
                for h in counts:
                    counts[h][key] += int(np.count_nonzero(threshold <= h))
    return counts, unknown
