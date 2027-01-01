"""Collect aggregate evidence from a local TxGIO county archive. No downloads or releases."""

from __future__ import annotations

import argparse
import codecs
import json
import sys
import tempfile
import zipfile
from pathlib import Path

import duckdb
import pyarrow as pa
import pyarrow.parquet as pq

from parcels import schema
from parcels.pipeline import gdal
from parcels.pipeline.check import check
from parcels.pipeline.conform import conform
from parcels.pipeline.fetch import _digest
from parcels.pipeline.record import Record, load
from parcels.pipeline.values import Encoded, text_of
from parcels.pipeline.work import PipelineError, Report, Work
from parcels.pipeline.write import write

ROOT = Path(__file__).resolve().parents[2]
RECORD = ROOT / "parcels/sources/us/tx/stratmap.json"
FILL = (
    "parcel_id",
    "number",
    "street",
    "locality",
    "postcode",
    "owner_name",
    "owner_mailing",
    "roll_year",
    "use_code",
    "land_value",
    "improvement_value",
    "total_value",
    "year_built",
    "lot_area_m2",
)


def _inspect(path: Path, layer: str, record: Record, directory: Path) -> dict:
    """Check the layer, projection and required fields. Count sentinels before filtering."""
    command = [
        "ogrinfo",
        "-json",
        "-so",
        "-mdd",
        "SHAPEFILE",
        *gdal._only(gdal.DRIVERS["shapefile"]),
    ]
    (info,) = json.loads(gdal._run([*command, str(path)]).stdout)["layers"]
    if info["name"] != layer or layer.startswith("-"):
        raise PipelineError("layer mismatch")
    crs = (info["geometryFields"][0].get("coordinateSystem") or {}).get("wkt")
    if not crs or not any(
        p.suffix.lower() == ".prj" and p.stem == path.stem for p in path.parent.iterdir()
    ):
        raise PipelineError("missing projection")
    gdal._compare_srs(record, "county", crs, record.srs())
    encoding = gdal._named_encoding(record, path)
    if not encoding:
        raise PipelineError("undeclared encoding")

    # Scan the original columns, including features excluded by access.where.
    raw = Record(
        record.path,
        record.data | {"access": {k: v for k, v in record.access.items() if k != "where"}},
    )
    report = Report("sample")
    source = gdal.to_geopackage(raw, path, directory, "sample", report)
    if report.counts["unreadable"] or report.counts["features"] != info["featureCount"]:
        raise PipelineError("incomplete sample")
    names = {f["name"].upper(): f["name"] for f in info["fields"] if f["name"].isascii()}
    if len(names) != len(info["fields"]):
        raise PipelineError("ambiguous fields")
    # Only spellings of expected fields may appear in the result.
    expected = {"LEGAL_DESC"}
    for key, mapping in record.conform.items():
        if key != "srs":
            fields = mapping["field"] if isinstance(mapping, dict) else mapping
            expected.update([fields] if isinstance(fields, str) else fields)
    spelling = {key: names[key] for key in sorted(expected)}
    owner = names["OWNER_NAME"]
    year = names["YEAR_BUILT"]
    redact = dict.fromkeys(record.data["owners"]["upstream_redaction"], 0)
    blanks = dict.fromkeys(record.data["nulls"], 0)
    placeholders = dict.fromkeys(record.conform["year_built"]["nulls"], 0)
    owner_nulls = dict.fromkeys(record.conform["owner_name"]["nulls"], 0)

    def count(column, markers):
        for marker in markers:
            markers[marker] += int(
                column.where(lambda v, marker=marker: text_of(v) == marker).sum()
            )

    for batch in gdal.Batches(source):
        for field in names.values():
            column = Encoded.of(batch[field])
            count(column, blanks)
            if field == owner:
                count(column, redact)
                count(column, owner_nulls)
            if field == year:
                count(column, placeholders)
    source.unlink()
    return {
        "features": info["featureCount"],
        "layerMatched": True,
        "fieldSpellings": spelling,
        "projection": record.srs(),
        "encoding": codecs.lookup(encoding).name,
        "redactions": redact,
        "ownerNulls": owner_nulls,
        "nullCells": blanks,
        "yearPlaceholders": placeholders,
    }


def _fill(directory: Path, profile: str) -> dict:
    count = 0
    fields = schema.arrow_schema(profile).names
    present = {k: 0 for k in FILL if k in fields}
    for file in directory.rglob("*.parquet"):
        for batch in pq.ParquetFile(file).iter_batches(columns=list(present)):
            count += batch.num_rows
            for key in present:
                present[key] += batch.num_rows - batch[key].null_count
    if not count:
        raise PipelineError("empty profile")
    return {
        "rows": count,
        "fillPercent": {k: round(100 * n / count, 2) for k, n in present.items()},
    }


def verify(county: str, archive: Path, layer: str, scratch: Path) -> dict:
    """Keep raw, intermediate and both profile trees in a private temporary directory."""
    if any(p.resolve().is_relative_to(ROOT) for p in (scratch, archive)):
        raise PipelineError("use a scratch directory outside the repository")
    original = load(RECORD)
    if county not in original.access["parts"] or not zipfile.is_zipfile(archive):
        raise PipelineError("expected a listed county and a zip")
    with tempfile.TemporaryDirectory(dir=scratch) as tmp:
        directory = Path(tmp)
        work = Work(directory / "work", threads=1)
        path = gdal._dataset(
            archive, original.access | {"layer": layer}, directory / "unpacked"
        )
        access = original.access | {"protocol": "file", "url": str(path.resolve())}
        del access["parts"]
        record = Record(
            original.path,
            original.data
            | {
                "coverage": original.data["coverage"] | {"jurisdiction": county},
                "access": access,
            },
        )
        evidence = _inspect(path, layer, record, directory)
        report = conform(record, work, tables=[])
        write(record, work)
        if check(work).counts["problems"]:
            raise PipelineError("profile checks failed")
        return {
            "county": county,
            "sha256": _digest(archive),
            **evidence,
            "afterFilter": report.counts["features"],
            "redactedAddresses": report.counts.get("redactedAddresses", 0),
            "unreadableValues": report.counts.get("unreadableValues", 0),
            "full": _fill(work.path("full"), "full"),
            "public": _fill(work.path("normalised"), "public"),
        }


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("county", help="five-digit county code")
    parser.add_argument(
        "archive", type=Path, help="official county zip already on this machine"
    )
    parser.add_argument("--layer", required=True, help="expected shapefile name without .shp")
    parser.add_argument(
        "--scratch", required=True, type=Path, help="existing private directory"
    )
    args = parser.parse_args(argv)
    try:
        result = verify(args.county, args.archive, args.layer, args.scratch)
    except (
        PipelineError,
        OSError,
        ValueError,
        LookupError,
        TypeError,
        RuntimeError,
        OverflowError,
        zipfile.BadZipFile,
        pa.ArrowException,
        duckdb.Error,
    ) as e:
        # An upstream diagnostic may quote a value, file name or local path.
        print(
            f"County check failed ({type(e).__name__}). Review the layout privately.",
            file=sys.stderr,
        )
        return 1
    print(json.dumps(result, indent=2))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
