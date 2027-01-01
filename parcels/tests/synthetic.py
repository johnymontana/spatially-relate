"""A synthetic raw source of any size, in the field names of the fixture, and its timing.

    python3 parcels/tests/synthetic.py DIRECTORY --rows 300000

writes a GeoPackage of invented parcels on open water, a tax roll, a block layer and the
two source records, runs conform, stamp and write on them, and prints the time of each stage
and the peak memory of the process. GDAL runs in processes of its own, which stream.
"""

from __future__ import annotations

import argparse
import json
import resource
import sys
import time
from pathlib import Path

import numpy as np
import pyarrow as pa
import pyarrow.csv as pacsv
import pyogrio
import shapely

ROOT = Path(__file__).resolve().parents[2]
if __name__ == "__main__":
    sys.path.insert(0, str(ROOT))

FIXTURES = ROOT / "fixtures/parcels"
COUNTIES = 6
WEST, SOUTH, LOT = 700_000, 250_000, 30.0


def shapes(rng, n: int, columns: int) -> np.ndarray:
    """Lots on a lattice. Each side has extra vertices, so that a parcel has 21 points and
    the file the weight of a real one."""
    i, j = np.arange(n) % columns, np.arange(n) // columns
    t = np.linspace(0, 1, 6)[:-1]
    ring = np.concatenate(
        [
            np.stack([t, 0 * t], 1),
            np.stack([1 + 0 * t, t], 1),
            np.stack([1 - t, 1 + 0 * t], 1),
            np.stack([0 * t, 1 - t], 1),
            [[0.0, 0.0]],
        ]
    )
    size = rng.uniform(0.6, 1.0, n)
    xy = ring[None] * size[:, None, None] + np.stack([i, j], 1)[:, None]
    xy = xy * LOT + (WEST, SOUTH)
    return shapely.polygons(xy)


def write_source(out: Path, rows: int, seed: int = 7) -> Path:
    """Write the source and return the path of the geometry record."""
    rng = np.random.default_rng(seed)
    out.mkdir(parents=True, exist_ok=True)
    columns = int(np.sqrt(rows)) + 1
    geoms = shapes(rng, rows, columns)
    county = np.minimum(np.arange(rows) * COUNTIES // rows, COUNTIES - 1) + 1
    ids = np.array([f"{c:02}-{k:07}" for c, k in zip(county, range(rows), strict=True)], object)

    # One parcel in fifty shares the footprint of the one before it, one in two hundred its
    # number, one in a hundred is a road, and one in three hundred is published twice.
    follow = np.flatnonzero(rng.random(rows) < 0.02)
    follow = follow[follow > 0]
    geoms[follow] = geoms[follow - 1]
    again = np.flatnonzero(rng.random(rows) < 0.005)
    again = again[again > 0]
    ids[again] = ids[again - 1]
    ids[rng.random(rows) < 0.01] = "ROW"

    first = np.array(["JORDAN", "CASEY", "MORGAN", "RILEY", "ROBIN", "ALEX"], object)
    number = rng.integers(0, 60_000, rows)
    person = np.array(
        [f"{f} SAMPLE {n}" for f, n in zip(rng.choice(first, rows), number, strict=True)], object
    )
    company = np.array([f"PLACEHOLDER {n} LLC" for n in number], object)
    owner = np.where(rng.random(rows) < 0.2, company, person)
    owner[rng.random(rows) < 0.03] = "NOT AVAILABLE"
    house = rng.integers(1, 9999, rows).astype(str).astype(object)
    fields = {
        "PARCELID": ids,
        "COFIPS": county.astype("float64"),
        "SITEADRESS": np.array([f"{h} ALDER ROW" for h in house], object),
        "HOUSENO": house,
        "STREETNAME": np.full(rows, "ALDER ROW", object),
        "UNITID": np.full(rows, None, object),
        "PLACENAME": np.full(rows, "EXAMPLETON", object),
        "ZIPCODE": np.full(rows, "99990", object),
        "PROPCLASS": rng.choice(np.array(["1", "2", "X", "9"], object), rows),
        "OWNERNME1": owner,
        "OWNERNME2": np.full(rows, None, object),
        "PSTLADRESS": np.array([f"PO BOX {n}, EXAMPLETON" for n in number], object),
        "DEEDACRES": rng.uniform(0.05, 2, rows).round(3),
        "ZONING": rng.choice(np.array(["R-1", "R-2", "B-1"], object), rows),
    }
    twice = np.concatenate([np.arange(rows), np.flatnonzero(rng.random(rows) < 1 / 300)])
    twice.sort(kind="stable")
    pyogrio.raw.write(
        out / "parcels.gpkg",
        geometry=shapely.to_wkb(geoms)[twice],
        field_data=[v[twice] for v in fields.values()],
        fields=np.array(list(fields), object),
        layer="PARCELS",
        driver="GPKG",
        geometry_type="Polygon",
        crs="EPSG:3071",
    )

    land = rng.integers(5, 90, rows) * 1000
    improvement = rng.integers(0, 500, rows) * 1000
    roll = {
        "PARCEL_NO": ids,
        "ROLL_YEAR": np.full(rows, 2026),
        "OWNER": np.where(owner == "NOT AVAILABLE", "CONFIDENTIAL", owner),
        "LAND_VAL": land,
        "IMPR_VAL": improvement,
        "TOT_VAL": land + improvement,
        "MKT_VAL": (land + improvement) * 1.25,
        "NET_TAX": ((land + improvement) * 0.017).round(2),
        "YEAR_BLT": rng.integers(1880, 2025, rows),
        "LIV_SQFT": rng.integers(500, 4000, rows),
        "BEDRMS": rng.integers(1, 6, rows),
        "SALE_DATE": np.array(
            [
                f"{m:02}/{d:02}/{y}"
                for m, d, y in zip(
                    rng.integers(1, 13, rows),
                    rng.integers(1, 29, rows),
                    rng.integers(1990, 2026, rows),
                    strict=True,
                )
            ],
            object,
        ),
        "SALE_PRICE": (land + improvement) * 9 // 10,
    }
    keep = ids != "ROW"
    pacsv.write_csv(pa.table({k: v[keep] for k, v in roll.items()}), out / "tax-roll.csv")

    # Blocks of 20 by 20 lots.
    side = columns // 20 + 1
    i, j = np.meshgrid(np.arange(side), np.arange(side))
    x, y = WEST + i.ravel() * 20 * LOT, SOUTH + j.ravel() * 20 * LOT
    codes = [f"99{1 + k % COUNTIES:03}{k // 1000:06}{k % 1000:04}"[:15] for k in range(side * side)]
    pyogrio.raw.write(
        out / "blocks.gpkg",
        geometry=shapely.to_wkb(shapely.box(x, y, x + 20 * LOT, y + 20 * LOT)),
        field_data=[np.array(codes, object)],
        fields=np.array(["GEOID20"], object),
        layer="blocks",
        driver="GPKG",
        geometry_type="Polygon",
        crs="EPSG:3071",
    )

    for name, file in (("parcels", "parcels.gpkg"), ("tax-roll", "tax-roll.csv")):
        record = json.loads((FIXTURES / f"sources/us/zz/{name}.json").read_text("utf-8"))
        record["access"]["url"] = file
        if name == "parcels":
            lookup = {str(c): f"99{c:03}" for c in range(1, COUNTIES + 1)}
            record["conform"]["jurisdiction"]["lookup"] = lookup
        (out / f"{name}.json").write_text(json.dumps(record), encoding="utf-8")
    return out / "parcels.json"


def peak_mb() -> int:
    """The peak memory of this program. Linux keeps `ru_maxrss` across exec, so it would show
    the generator that started this process."""
    try:
        status = Path("/proc/self/status").read_text()
        return int(status.split("VmHWM:")[1].split()[0]) // 1024
    except OSError:  # macOS, which counts bytes
        return resource.getrusage(resource.RUSAGE_SELF).ru_maxrss // 2**20


def measure(record: Path, work) -> dict:
    """Run conform, stamp and write; seconds of each and the peak memory in MB."""
    from parcels.pipeline.conform import conform
    from parcels.pipeline.stamp import stamp
    from parcels.pipeline.write import write

    seconds = {}
    for name, stage in (
        ("conform", lambda: conform(record, work)),
        ("stamp", lambda: stamp(record, work, record.parent / "blocks.gpkg")),
        ("write", lambda: write(record, work)),
    ):
        begun = time.perf_counter()
        report = stage()
        seconds[name] = round(time.perf_counter() - begun, 1)
    return {
        "parcels": report.counts["parcels"],
        "seconds": seconds | {"total": round(sum(seconds.values()), 1)},
        "peak_mb": peak_mb(),
    }


def main() -> None:
    from parcels.pipeline.work import Work

    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("directory", type=Path)
    parser.add_argument("--rows", type=int, default=300_000)
    parser.add_argument("--memory", default="4GB")
    parser.add_argument("--keep", action="store_true", help="use the source already there")
    args = parser.parse_args()
    record = args.directory / "source/parcels.json"
    if not (args.keep and record.exists()):
        write_source(record.parent, args.rows)
        # A fresh process, so that the memory of the generator is not in the figure.
        import subprocess

        raise SystemExit(subprocess.call([sys.executable, __file__, *sys.argv[1:], "--keep"]))
    print(json.dumps(measure(record, Work(args.directory / "work", memory=args.memory))))


if __name__ == "__main__":
    main()
