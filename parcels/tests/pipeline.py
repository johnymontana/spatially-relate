"""Helpers of the pipeline tests: small sources made on the spot."""

import json
from pathlib import Path

import numpy as np
import pyarrow.parquet as pq
import pyogrio
import shapely

ROOT = Path(__file__).resolve().parents[2]
FIXTURES = ROOT / "fixtures/parcels"
RECORD = FIXTURES / "sources/us/zz/parcels.json"
TABLE = FIXTURES / "sources/us/zz/tax-roll.json"
BLOCKS = FIXTURES / "raw/blocks.gpkg"
EXPECTED = json.loads((FIXTURES / "expected.json").read_text(encoding="utf-8"))["conform"]

LICENSE = json.loads(RECORD.read_text(encoding="utf-8"))["license"]


def lot(i: int, j: int = 0, size: float = 0.001):
    """A lot of a lattice on open water, in degrees."""
    x, y = -87.5 + 0.001 * i, 43.2 + 0.001 * j
    return shapely.box(x, y, x + size, y + size)


def source(directory: Path, rows, conform=None, **more) -> Path:
    """A GeoPackage source of (fields, geometry) rows, and the path of its record."""
    directory.mkdir(parents=True, exist_ok=True)
    fields = list(dict.fromkeys(k for r, _ in rows for k in r))
    data = []
    for f in fields:
        values = [r.get(f) for r, _ in rows]
        numeric = any(isinstance(v, float) for v in values)
        filled = [np.nan if v is None else v for v in values] if numeric else values
        data.append(np.array(filled, dtype="float64" if numeric else object))
    pyogrio.raw.write(
        directory / "features.gpkg",
        geometry=np.array([None if g is None else shapely.to_wkb(g) for _, g in rows], object),
        field_data=data,
        fields=np.array(fields, object),
        layer="features",
        driver="GPKG",
        geometry_type="Unknown",
        crs="EPSG:4326",
    )
    return record(
        directory,
        "us-zz-test",
        "features.gpkg",
        "gpkg",
        {"srs": "EPSG:4326", "parcel_id": "ID"} | (conform or {}),
        **more,
    )


def table(directory: Path, name: str, text: str, conform: dict, **more) -> Path:
    """A csv table source that joins `us-zz-test`."""
    (directory / f"{name}.csv").write_text(text, encoding="utf-8")
    join = {"joins": "us-zz-test", "join_key": {"table": "ID", "geometry": "ID"}}
    return record(directory, f"us-zz-{name}", f"{name}.csv", "csv", conform, **(join | more))


def record(directory: Path, id: str, url: str, format: str, conform: dict, **more) -> Path:
    coverage = {"country": "us", "region": "zz"}
    if "joins" not in more and "parts" not in more.get("access", {}):
        coverage["jurisdiction"] = "99001"
    if "jurisdiction" in conform:
        del coverage["jurisdiction"]
    access = {"protocol": "file", "url": url, "format": format} | more.pop("access", {})
    owners = more.pop("owners", {"present": True, "upstream_redaction": "WITHHELD"})
    value = {
        "id": id,
        "coverage": coverage | more.pop("coverage", {}),
        "status": "verified",
        "access": access,
        "cadence": "annual",
        "license": LICENSE,
        "owners": owners,
        "conform": conform,
    } | more
    path = directory / f"{id}.json"
    path.write_text(json.dumps(value), encoding="utf-8")
    return path


def conformed(work) -> dict[str, dict]:
    """The rows of conformed/ by key."""
    rows = {}
    for path in sorted(work.path("conformed").glob("*.parquet")):
        rows |= {r["key"]: r for r in pq.ParquetFile(path).read().to_pylist()}
    return rows


def tree(work, name: str) -> dict[str, dict]:
    rows = {}
    for path in sorted(work.path(name).rglob("*.parquet")):
        rows |= {r["key"]: r for r in pq.ParquetFile(path).read().to_pylist()}
    return rows
