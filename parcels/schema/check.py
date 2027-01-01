"""Checks a normalised parcel file against the contract, row by row.

This is the reference check, written to be read. It suits fixtures and samples; a pipeline
stage that checks millions of rows restates the same rules in SQL. It returns one line per
problem and never raises on bad data.
"""

from __future__ import annotations

import datetime
import json
import math
import re
from collections import defaultdict
from pathlib import Path

import pyarrow as pa
import pyarrow.parquet as pq
import shapely

from . import (
    LICENSE_CLASSES,
    MAX_ROW_GROUP_ROWS,
    PROFILES,
    areas,
    arrow_schema,
    canonical_geometry,
    columns,
    inspire,
    make_key,
    may_publish_owner,
    public_faults,
    stack_id,
    version,
)

MONEY = (
    "land_value",
    "improvement_value",
    "total_value",
    "market_value",
    "tax_amount",
    "last_sale_price",
)
VALUES = MONEY[:3]
SOURCE_FIELDS = ("id", "license_class", "license_url", "attribution", "retrieved", "roll_year")
PARTITION = re.compile(
    r"country=(?P<country>[^/]+)/region=(?P<region>[^/]+)"
    r"/jurisdiction=(?P<jurisdiction>[^/]+)/part-(0|[1-9]\d*)\.parquet$"
)


def check_file(path: str | Path) -> list[str]:
    """Every way the file at `path` breaks the contract."""
    path = Path(path)
    file = pq.ParquetFile(path)
    # Read the file alone: read_table would add columns inferred from the directories.
    table = file.read()
    raw = file.metadata.metadata or {}
    metadata = {k.decode(): v.decode() for k, v in raw.items() if k != inspire.KEY}
    problems = check_layout(file)
    profile = metadata.get("parcels:profile")
    if profile not in PROFILES:
        return problems + [f"parcels:profile is {profile!r}"]
    if metadata.get("parcels:schema") != version():
        problems.append(f"parcels:schema is {metadata.get('parcels:schema')!r}")
    shape = check_columns(table, profile)
    if shape:
        return problems + shape
    rows = table.to_pylist()
    problems += check_rows(rows, profile)
    problems += inspire.check(raw.get(inspire.KEY), rows)
    problems += check_sources(metadata.get("parcels:sources"), rows, profile)
    problems += check_geo(metadata.get("geo"), rows)
    where = PARTITION.search(path.as_posix())
    if not where:
        problems.append("the path is not a partition path")
    else:
        for name, value in where.groupdict().items():
            if any(r[name] != value for r in rows):
                problems.append(f"{name}: a row differs from the partition {value}")
    return problems


def check_layout(file: pq.ParquetFile) -> list[str]:
    problems = []
    for g in range(file.metadata.num_row_groups):
        group = file.metadata.row_group(g)
        if group.num_rows > MAX_ROW_GROUP_ROWS:
            problems.append(f"row group {g} has {group.num_rows} rows")
        for i in range(group.num_columns):
            chunk = group.column(i)
            if chunk.compression != "ZSTD":
                problems.append(f"{chunk.path_in_schema}: compressed with {chunk.compression}")
            if chunk.path_in_schema.startswith("bbox.") and not chunk.is_stats_set:
                problems.append(f"{chunk.path_in_schema}: no statistics in row group {g}")
    return problems


def check_columns(table: pa.Table, profile: str) -> list[str]:
    problems = []
    allowed = [c["name"] for c in columns(profile)]
    names = table.schema.names
    problems += [f"{n}: not a column of the {profile} profile" for n in names if n not in allowed]
    problems += [f"{n}: missing" for n in allowed if n not in names]
    expected = arrow_schema(profile)
    for n in names:
        if n in allowed and not _same_type(table.schema.field(n).type, expected.field(n).type):
            problems.append(f"{n}: is {table.schema.field(n).type}, not {expected.field(n).type}")
    if not problems and names != allowed:
        problems.append("the columns are not in the order of columns.json")
    return problems


def _same_type(got: pa.DataType, want: pa.DataType) -> bool:
    loose = {pa.large_string(): pa.string(), pa.large_binary(): pa.binary()}
    return loose.get(got, got) == want


def check_rows(rows: list[dict], profile: str) -> list[str]:
    problems: list[str] = []
    kinds = {a["column"]: a for a in areas()}
    seen: set[str] = set()
    stacks: dict[tuple, list[dict]] = defaultdict(list)

    for index, row in enumerate(rows, 1):
        key = row["key"]

        def bad(message: str, index=index) -> None:
            problems.append(f"row {index}: {message}")

        for c in columns(profile):
            value = row[c["name"]]
            if value is None:
                if c["required"]:
                    bad(f"{c['name']} is null")
                continue
            if value == "":
                bad(f"{c['name']} is an empty string")
            if isinstance(value, float) and not math.isfinite(value):
                bad(f"{c['name']} is not finite")
            if "enum" in c and value not in c["enum"]:
                bad(f"{c['name']} is {value!r}")
            pattern = c.get("pattern") or c.get("patterns", {}).get(row["country"])
            if pattern and not re.fullmatch(pattern, value):
                bad(f"{c['name']} {value!r} does not match {pattern}")
            if c["name"] in kinds:
                area = kinds[c["name"]]
                if area["country"] != row["country"]:
                    bad(f"{c['name']} is set on a parcel of {row['country']}")
                elif not re.fullmatch(area["pattern"], value):
                    bad(f"{c['name']} {value!r} does not match {area['pattern']}")
        if any(row[c["name"]] is None for c in columns(profile) if c["required"]):
            continue

        if row["id"] != key:
            bad("id is different from key")
        if key in seen:
            bad("key is not unique")
        seen.add(key)
        base = make_key(row["country"], row["jurisdiction"], row["parcel_id"])
        # Suppression leaves gaps in the repeats, so a missing number is no fault.
        if not re.fullmatch(re.escape(base) + r"(?:#([2-9]|[1-9]\d+))?", key, re.DOTALL):
            bad("key is not made of its parts with or without a repeat suffix")

        if any(row[m] is not None for m in MONEY) and row["currency"] is None:
            bad("money without a currency")
        if any(row[m] is not None for m in VALUES) != (row["value_kind"] is not None):
            bad("value_kind must be set exactly when a value is")
        date, year, month = (row[f"last_sale_{p}"] for p in ("date", "year", "month"))
        if date and (year, month) != (date.year, date.month):
            bad("last_sale_year and last_sale_month differ from last_sale_date")
        if month is not None and (year is None or not 1 <= month <= 12):
            bad("last_sale_month is not a month of a year")
        name, kind = row["owner_name"], row["owner_kind"]
        if name is not None and kind is None:
            bad("an owner name without an owner_kind")
        elif name is not None and profile == "public" and not may_publish_owner(name, kind):
            bad(f"an owner name that must be withheld, with owner_kind {kind}")
        if profile == "public":
            # Without the full profile the only names to compare are the published ones.
            for column, reason in public_faults(row, [name] if name else []).items():
                bad(f"{column} must be withheld: {reason}")
        if row.get("raw") is not None:
            try:
                is_object = isinstance(json.loads(row["raw"]), dict)
            except ValueError:
                is_object = False
            if not is_object:
                bad("raw is not a JSON object")

        geom = _geometry(row, bad)
        if geom is not None:
            stacks[row["country"], row["jurisdiction"], _identity(geom)].append(row)

    for (country, jurisdiction, _), members in stacks.items():
        problems += _check_stack(country, jurisdiction, members)
    return problems


def _geometry(row: dict, bad):
    try:
        geom = shapely.from_wkb(row["geometry"])
    except shapely.errors.GEOSException as e:
        bad(f"geometry is not WKB: {e}")
        return None
    if geom.geom_type not in ("Polygon", "MultiPolygon", "Point"):
        bad(f"geometry is a {geom.geom_type}")
        return None
    if geom.is_empty or geom.has_z or not geom.is_valid:
        bad("geometry is empty, three-dimensional or invalid")
        return None
    if not shapely.equals_exact(geom, canonical_geometry(geom), tolerance=0):
        bad("geometry is not in its stored form (7 decimals, orientation, one-part multipolygon)")
    x0, y0, x1, y1 = geom.bounds
    if x0 < -180 or x1 > 180 or y0 < -90 or y1 > 90:
        bad("geometry is not in degrees")
    b = row["bbox"]
    if None in b.values() or not (
        b["xmin"] <= x0 and b["ymin"] <= y0 and b["xmax"] >= x1 and b["ymax"] >= y1
    ):
        bad("bbox does not cover the geometry")
    return geom


def _identity(geom) -> bytes:
    return shapely.to_wkb(shapely.normalize(geom), byte_order=1, output_dimension=2)


def _check_stack(country: str, jurisdiction: str, members: list[dict]) -> list[str]:
    size = len(members)
    want = None
    if size > 1:
        want = stack_id(country, jurisdiction, shapely.from_wkb(members[0]["geometry"]))
    lead = min((m["key"] for m in members), key=lambda k: k.encode("utf-8"))
    problems = []
    for m in members:
        for name, expected in (
            ("stack_id", want),
            ("stack_size", size),
            ("stack_lead", m["key"] == lead),
        ):
            if m[name] != expected:
                problems.append(f"incorrect {name} for stack")
    return problems


def check_sources(text: str | None, rows: list[dict], profile: str) -> list[str]:
    try:
        sources = json.loads(text or "")
        ids = [s["id"] for s in sources]
    except (ValueError, TypeError, KeyError):
        return ["parcels:sources is not a JSON array of sources"]
    problems = []
    for s in sources:
        if set(s) != set(SOURCE_FIELDS):
            problems.append(f"source {s['id']}: its fields are {sorted(s)}")
            continue
        if s["license_class"] not in LICENSE_CLASSES:
            problems.append(f"source {s['id']}: licence class {s['license_class']!r}")
        if profile == "public" and s["license_class"] == "restricted":
            problems.append(f"source {s['id']}: a restricted source in a public file")
        try:
            datetime.date.fromisoformat(s["retrieved"])
        except (TypeError, ValueError):
            problems.append(f"source {s['id']}: retrieved is {s['retrieved']!r}")
        if s["roll_year"] is not None and not isinstance(s["roll_year"], int):
            problems.append(f"source {s['id']}: roll_year is {s['roll_year']!r}")
    if len(set(ids)) != len(ids):
        problems.append("parcels:sources repeats an id")
    classes = {s.get("license_class") for s in sources}
    if profile == "public" and "share-alike" in classes and len(classes) > 1:
        problems.append("a public file mixes share-alike sources with others")
    if profile == "public" and classes == {"share-alike"}:
        if len({s.get("license_url") for s in sources}) > 1:
            problems.append("a public file mixes share-alike sources with different licences")
        if len({r["source_id"] for r in rows if r["source_id"]}) > 1:
            problems.append("a public share-alike file has more than one geometry source")
    for missing in sorted({r["source_id"] for r in rows if r["source_id"]} - set(ids)):
        problems.append(f"source {missing} is not in parcels:sources")
    return problems


def check_geo(text: str | None, rows: list[dict]) -> list[str]:
    try:
        geo = json.loads(text or "")
        col = geo["columns"]["geometry"]
        covering = col["covering"]["bbox"]
    except (ValueError, TypeError, KeyError):
        return ["geo is not GeoParquet metadata with a bbox covering"]
    problems = []
    if geo.get("version") != "1.1.0" or geo.get("primary_column") != "geometry":
        problems.append("geo is not version 1.1.0 with the primary column geometry")
    if col.get("encoding") != "WKB" or "crs" in col:
        problems.append("geo: the geometry must be WKB with no crs member (OGC:CRS84)")
    if covering != {f: ["bbox", f] for f in ("xmin", "ymin", "xmax", "ymax")}:
        problems.append("geo: the covering is not the bbox column")
    present = {shapely.from_wkb(r["geometry"]).geom_type for r in rows if r["geometry"]}
    if col.get("geometry_types") != sorted(present):
        problems.append(f"geo: geometry_types is not {sorted(present)}")
    return problems
