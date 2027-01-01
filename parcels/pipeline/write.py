"""Write: the two profiles as partitioned GeoParquet, in the layout and order of parcel.md."""

from __future__ import annotations

import json
import os
from pathlib import Path

import numpy as np
import pyarrow as pa
import pyarrow.parquet as pq
import shapely

from .. import schema
from ..schema import release as contract
from . import boundary, inspire
from . import geometry as geo
from .conform import PUBLIC_DROP, PUBLIC_NAME, PUBLIC_WITHHELD
from .record import Record, load
from .work import PipelineError, Report, Work, read_json, sql_name, sql_text

#: The directory of each profile under the work directory.
TREES = {"public": "normalised", "full": "full"}


def write(record: str | Path | Record, work: Work, profiles=schema.PROFILES) -> Report:
    """Write normalised/ and full/ from stamped/, or from conformed/ when nothing was
    stamped."""
    record = record if isinstance(record, Record) else load(record)
    source = work.path("stamped")
    report = Report("write", record.id)
    if not source.is_dir():
        source = work.path("conformed")
        report.warn("not stamped: every area column is null")
    files = sorted(source.glob("*.parquet"))
    if not files:
        raise PipelineError(f"{source} is empty: run conform")
    credits = read_json(source / "sources.json")
    for path in files:
        primary = credits[path.stem][0]["id"]
        if (primary in inspire.PREFIX or record.id in inspire.PREFIX) and (
            primary != record.id or primary != f"{record.country}-{record.region}-inspire"
        ):
            raise PipelineError("the supplied record differs from the INSPIRE harvest")
    work.clear(*TREES.values(), "privacy")
    # What an earlier suppression reported is not true of the new files.
    work.path("reports/suppress.json").unlink(missing_ok=True)
    report.counts = {"parcels": 0, "publicParcels": 0, "files": 0, "bytes": 0}
    refused = {} if "public" in profiles else {"public": "not asked for"}
    with work.scratch("write") as scratch, work.duckdb(scratch) as con:
        for path in files:
            code = path.stem
            boundaries = boundary.read([path], record.country)
            primary = credits[code][0]["id"]
            overlaps = inspire.read(con, [path]) if primary in inspire.PREFIX else {}
            reason = not_public(credits[code])
            if reason and "public" in profiles:
                refused[code] = reason
            for profile in profiles:
                if profile == "public" and reason:
                    continue
                relation = input_rows(path)
                if profile == "full":
                    # Preserve the decisions that cannot be inferred from the winning source.
                    # Keep this beside the private tree, even after suppress clears conformed/.
                    audit = work.dir("privacy") / path.name
                    con.execute(f"""COPY (
                        SELECT sha256(key) AS fingerprint, public_drop, public_withheld,
                               public_owner_name IS NULL AS anonymous
                        FROM {relation}
                        WHERE public_drop OR len(public_withheld) > 0
                           OR (owner_name IS NOT NULL AND public_owner_name IS NULL)
                    ) TO {sql_text(audit)} (FORMAT parquet, COMPRESSION zstd)""")
                if profile == "public":
                    relation = public_relation(con, relation)
                target = partition(work.path(TREES[profile]), record.country, record.region, code)
                rows = write_partition(
                    con,
                    relation,
                    target,
                    profile,
                    credits[code],
                    public_name=PUBLIC_NAME,
                    boundaries=boundaries,
                    overlaps=overlaps,
                )
                report.add("parcels" if profile == "full" else "publicParcels", rows)
                if not rows:
                    continue
                report.add("files")
                report.add("bytes", target.stat().st_size)
    if "full" not in profiles:
        report.counts["parcels"] = report.counts["publicParcels"]
    if set(refused) - {"public"}:
        reasons = ", ".join(sorted(set(refused.values())))
        report.warn(f"no public file for {len(refused)} jurisdictions: {reasons}")
    report.detail["withheldFromPublic"] = refused
    return report.save(work)


def input_rows(path: Path) -> str:
    """Use the same whole-line decision for output and for the private audit.

    Older conformed and stamped files can mark just one part of the line
    after matching an owner across fields. Never reconstruct its other parts.
    """
    line = "[" + ", ".join(map(sql_text, schema.ADDRESS_LINE)) + "]"
    return f"""(SELECT * REPLACE (
        CASE WHEN list_has_any({PUBLIC_WITHHELD}, {line})
             THEN list_distinct(list_concat({PUBLIC_WITHHELD}, {line}))
             ELSE {PUBLIC_WITHHELD} END AS {PUBLIC_WITHHELD}
        ) FROM read_parquet({sql_text(path)}))"""


def public_relation(con, relation: str) -> str:
    """The view `public_rows`: the rows of conformed/ or stamped/ that the public profile
    may hold, without the values it may not, and with the stacks of those rows."""
    text = ", ".join(
        f"CASE WHEN NOT list_contains({PUBLIC_WITHHELD}, {sql_text(c)}) THEN {sql_name(c)} END "
        f"AS {sql_name(c)}"
        for c in schema.PUBLIC_TEXT
    )
    rows = f"SELECT * REPLACE ({text}) FROM {relation} WHERE NOT {PUBLIC_DROP}"
    con.execute(f"CREATE OR REPLACE TEMP VIEW public_rows AS {restacked(rows)}")
    return "public_rows"


def restacked(rows: str) -> str:
    """A query of `rows`, some of a jurisdiction's, with the stack columns computed anew: a
    stack is what lies in the file, not what once did."""
    return f"""WITH s AS ({rows}),
        n AS (SELECT stack_id, count(*)::INTEGER AS size, min(key) AS lead FROM s
              WHERE stack_id IS NOT NULL GROUP BY stack_id HAVING count(*) > 1)
        SELECT s.* REPLACE (n.stack_id AS stack_id, coalesce(n.size, 1) AS stack_size,
            coalesce(s.key = n.lead, TRUE) AS stack_lead)
        FROM s LEFT JOIN n ON s.stack_id = n.stack_id"""


def not_public(sources: list[dict]) -> str | None:
    """Why the sources of a file may not appear in a public one."""
    try:
        contract.object_class(sources)
    except ValueError as e:
        return str(e)
    return None


def partition(root: Path, country: str, region: str, jurisdiction: str, part: int = 0) -> Path:
    return (
        root
        / f"country={country}"
        / f"region={region}"
        / f"jurisdiction={jurisdiction}"
        / f"part-{part}.parquet"
    )


def write_partition(
    con, relation: str, target: Path, profile: str, sources: list[dict], public_name=None,
    boundaries=None, overlaps=None,
) -> int:
    """Sort `relation`, the rows of one jurisdiction, and write them as one file.

    `public_name` is the column that holds the owner name of the public profile. Without it
    the rows are in the profile already.
    """
    *extent, rows = con.execute(
        f"""SELECT min(bbox.xmin), min(bbox.ymin), max(bbox.xmax), max(bbox.ymax), count(*)
        FROM {relation}"""
    ).fetchall()[0]
    if not rows:
        return 0

    def curve(x, y):
        return pa.array(geo.hilbert(x.to_numpy(), y.to_numpy(), extent))

    fields = schema.arrow_schema(profile)
    names = ", ".join(
        f"{sql_name(public_name)} AS owner_name"
        if public_name and profile == "public" and n == "owner_name"
        else sql_name(n)
        for n in fields.names
    )
    con.create_function("curve", curve, ["DOUBLE", "DOUBLE"], "BIGINT", type="arrow")
    try:
        reader = con.sql(
            f"""SELECT {names} FROM {relation}
            ORDER BY curve((bbox.xmin + bbox.xmax) / 2, (bbox.ymin + bbox.ymax) / 2),
                key"""
        ).to_arrow_reader(schema.MAX_ROW_GROUP_ROWS)
        target.parent.mkdir(parents=True, exist_ok=True)
        temporary = target.with_suffix(".tmp")
        kinds: set[int] = set()
        box = [np.inf, np.inf, -np.inf, -np.inf]
        written = 0
        has_inspire = any(s["id"] in inspire.PREFIX for s in sources)
        retained = {}
        with pq.ParquetWriter(temporary, fields, compression="zstd") as out:
            for table in groups(reader, fields):
                if profile == "public":
                    guard(table)
                if overlaps:
                    retained.update({k: overlaps[k] for k in table["key"].to_pylist() if k in overlaps})
                shapes = geo.read_wkb(table["geometry"].to_pylist())
                kinds.update(shapely.get_type_id(shapes).tolist())
                here = shapely.total_bounds(shapes)
                box = [*np.minimum(box[:2], here[:2]), *np.maximum(box[2:], here[2:])]
                out.write_table(table, row_group_size=schema.MAX_ROW_GROUP_ROWS)
                written += table.num_rows
            out.add_key_value_metadata(
                {
                    **boundary.metadata(boundaries or []),
                    **(inspire.metadata(retained) if has_inspire else {}),
                    "geo": json.dumps(geoparquet(kinds, box)),
                    "parcels:schema": schema.version(),
                    "parcels:profile": profile,
                    "parcels:sources": json.dumps(sources, ensure_ascii=False),
                }
            )
        if written != rows:
            raise PipelineError(f"{target}: wrote {written} of {rows} rows")
        os.replace(temporary, target)
    finally:
        con.remove_function("curve")
    return rows


def groups(reader, fields: pa.Schema, size: int = schema.MAX_ROW_GROUP_ROWS):
    """Tables of exactly the row-group size: DuckDB's batches come in other sizes."""
    waiting: list[pa.RecordBatch] = []
    held = 0
    for batch in reader:
        waiting.append(batch.cast(fields))
        held += batch.num_rows
        if held >= size:
            table = pa.Table.from_batches(waiting)
            for start in range(0, held - size + 1, size):
                yield table.slice(start, size)
            rest = table.slice(held - held % size)
            waiting, held = rest.to_batches(), rest.num_rows
    if held:
        yield pa.Table.from_batches(waiting, fields)


def guard(table: pa.Table) -> None:
    """The last look before a name is published: the contract's own test, on every name."""
    pairs = pa.table([table["owner_name"], table["owner_kind"]], names=["name", "kind"])
    for row in pairs.group_by(["name", "kind"]).aggregate([]).to_pylist():
        if row["name"] is not None and not schema.may_publish_owner(row["name"], row["kind"]):
            raise PipelineError("a name that must be withheld reached the public profile")


def geoparquet(kinds: set[int], box: list[float]) -> dict:
    names = {0: "Point", 3: "Polygon", 6: "MultiPolygon"}
    return {
        "version": "1.1.0",
        "primary_column": "geometry",
        "columns": {
            "geometry": {
                "encoding": "WKB",
                "geometry_types": sorted(names[k] for k in kinds),
                "orientation": "counterclockwise",
                "bbox": [float(v) for v in box],
                "covering": {"bbox": {c: ["bbox", c] for c in geo.CORNERS}},
            }
        },
    }
