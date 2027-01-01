"""Stamp: the codes of the areas each parcel lies in (areas.json).

One point-in-polygon test finds the block of a parcel's interior point. The other kinds are
a prefix of the block's code, a column of an assignment table, or, for the two kinds that
blocks do not nest in, a test of their own.
"""

from __future__ import annotations

import json
import re
from dataclasses import dataclass
from pathlib import Path

import duckdb
import numpy as np
import pyarrow as pa
import pyarrow.compute as pc
import pyarrow.parquet as pq
import pyogrio
import shapely

from .. import schema
from . import boundary
from . import geometry as geo
from .gdal import GEOMETRY, LAYER, convert_layer
from .record import Record, load
from .work import PipelineError, Report, Work, sql_name, sql_text, unreadable_as_error

#: Per country: the field of the block layer that holds the code, and how many characters
#: of it each kind takes.
BLOCKS = {
    "us": (
        "GEOID20",
        {"state": 2, "county": 5, "tract": 11, "block_group": 12, "block": 15},
    ),
    "ca": ("DBUID", {"province": 2, "cd": 4, "da": 8, "db": 11}),
    "gb": ("OA21CD", {"oa": 9}),
}
#: Kinds read from a table keyed on the block code.
ASSIGNED = {
    "us": ("place", "zcta"),
    "ca": ("csd", "ct"),
    "gb": ("country", "region", "lad", "msoa", "lsoa"),
}
#: Kinds with a layer of their own.
LAYERS = {"us": (), "ca": ("fsa",), "gb": ("ward",)}


@dataclass(frozen=True)
class Table:
    """A file and the names of two of its columns (or of one field of a layer)."""

    path: Path
    block: str | None
    code: str

    @classmethod
    def parse(cls, text: str) -> tuple[str, Table]:
        """`kind=file,BLOCK_COLUMN,CODE_COLUMN` for a table, `kind=file,FIELD` for a layer."""
        kind, _, rest = text.partition("=")
        parts = rest.split(",")
        if not rest or len(parts) not in (2, 3):
            raise PipelineError(f"{text!r} is not kind=file,column[,column]")
        return kind, cls(Path(parts[0]), parts[1] if len(parts) == 3 else None, parts[-1])


def stamp(
    record: str | Path | Record,
    work: Work,
    blocks: str | Path | None,
    *,
    block_field: str | None = None,
    block_layer: str | None = None,
    assign: dict[str, Table] | None = None,
    layers: dict[str, Table] | None = None,
) -> Report:
    """Write stamped/ from conformed/. A kind with no table or layer given stays null, and
    the report says so."""
    record = record if isinstance(record, Record) else load(record)
    country = record.country
    assign, layers = assign or {}, layers or {}
    for given, known, what in ((assign, ASSIGNED, "table"), (layers, LAYERS, "layer")):
        unknown = set(given) - set(known[country])
        if unknown:
            raise PipelineError(f"no {what} gives {', '.join(sorted(unknown))} in {country}")
    source = work.path("conformed")
    files = sorted(source.glob("*.parquet"))
    if not files:
        raise PipelineError(f"{source} is empty: run conform")
    work.clear("stamped", "normalised", "full")
    report = Report("stamp", record.id)
    report.counts = {"parcels": 0, "outsideEveryBlock": 0}
    field, prefixes = BLOCKS[country]
    field = block_field or field
    kinds = {a["kind"]: a for a in schema.areas(country)}
    missing = [k for k in kinds if k not in prefixes and k not in assign and k not in layers]
    if blocks is None:
        raise PipelineError("stamp needs a block layer")
    if missing:
        report.warn(f"no source given for {', '.join(missing)}: null for every parcel")

    with (
        unreadable_as_error(f"{record.id}: an area layer or conformed/"),
        work.scratch("stamp") as scratch,
        work.duckdb(scratch) as con,
    ):
        finder = Finder(Path(blocks), block_layer, field, scratch / "blocks.gpkg")
        prepared = [Path(blocks), *(t.path for t in layers.values())]
        credits = boundary.read((p for p in prepared if p.suffix == ".parquet"), country)
        others = {
            kind: Finder(t.path, None, t.code, scratch / f"{kind}.gpkg")
            for kind, t in layers.items()
        }
        for kind, table in assign.items():
            load_assignment(con, kind, table)
        for path in files:
            stamp_file(
                path,
                work.dir("stamped") / path.name,
                kinds,
                prefixes,
                finder,
                others,
                assign,
                con,
                report,
                credits,
            )
    (work.path("stamped") / "sources.json").write_bytes((source / "sources.json").read_bytes())
    if report.counts["outsideEveryBlock"]:
        report.warn(f"{report.counts['outsideEveryBlock']} parcels lie in no block")
    return report.save(work)


class Finder:
    """Finds the polygon of a layer that holds a point."""

    def __init__(self, source: Path, layer: str | None, field: str, copy: Path):
        self.field, self.rows = field, None
        if source.suffix == ".parquet":
            self.rows = AreaFile(source, field)
            return
        self.path = convert_layer(source, copy, layer)
        if field not in pyogrio.read_info(self.path, layer=LAYER)["fields"]:
            raise PipelineError(f"{source} has no field {field}")

    def near(self, box: tuple[float, ...]) -> tuple[shapely.STRtree, np.ndarray]:
        """The polygons around a jurisdiction, in the byte order of their codes."""
        pad = 1e-6
        box = (box[0] - pad, box[1] - pad, box[2] + pad, box[3] + pad)
        if self.rows is None:
            _, table = pyogrio.read_arrow(self.path, layer=LAYER, columns=[self.field], bbox=box)
        else:
            table = self.rows.near(box)
        codes = np.array(
            [schema.source_text(v) or "" for v in table[self.field].to_pylist()],
            dtype=object,
        )
        order = np.argsort([c.encode() for c in codes], kind="stable")
        shapes = shapely.from_wkb(table[GEOMETRY].to_numpy(zero_copy_only=False))
        return shapely.STRtree(shapes[order]), codes[order]


class AreaFile:
    """A GeoParquet layer that `areas` wrote: read by row group, without a copy through GDAL."""

    def __init__(self, source: Path, field: str):
        try:
            self.file, self.field = pq.ParquetFile(source), field
        except (pa.ArrowException, OSError) as e:
            raise PipelineError(f"{source} cannot be read: {type(e).__name__}") from None
        names = self.file.schema_arrow.names
        if field not in names:
            raise PipelineError(f"{source} has no field {field}")
        try:
            about = json.loads((self.file.metadata.metadata or {}).get(b"geo", b"{}"))
            column = about["columns"]["geometry"]
            valid = (
                about["primary_column"] == "geometry"
                and column["encoding"] == "WKB"
                and "crs" not in column
                and column["covering"]["bbox"] == {c: ["bbox", c] for c in geo.CORNERS}
                and self.file.schema_arrow.field("geometry").type == pa.binary()
                and self.file.schema_arrow.field("bbox").type
                == pa.struct([(c, pa.float64()) for c in geo.CORNERS])
            )
        except (KeyError, ValueError, TypeError):
            valid = False
        if not valid:
            raise PipelineError(f"{source} is not a layer that the areas stage wrote")
        parts = self.file.metadata.row_group(0) if self.file.num_row_groups else None
        columns = range(parts.num_columns) if parts else ()
        self.corners = {parts.column(i).path_in_schema: i for i in columns}

    def near(self, box: tuple[float, ...]) -> pa.Table:
        """The rows whose box meets `box`."""

        def meets(group: int) -> bool:
            about = self.file.metadata.row_group(group)
            of = {c: about.column(self.corners[f"bbox.{c}"]).statistics for c in geo.CORNERS}
            if any(s is None or not s.has_min_max for s in of.values()):
                return True
            low = of["xmin"].min <= box[2] and of["ymin"].min <= box[3]
            return low and of["xmax"].max >= box[0] and of["ymax"].max >= box[1]

        groups = [i for i in range(self.file.num_row_groups) if meets(i)]
        table = self.file.read_row_groups(groups, columns=[self.field, "bbox", "geometry"])
        at = {c: pc.struct_field(table["bbox"], c) for c in geo.CORNERS}
        low = pc.and_(pc.less_equal(at["xmin"], box[2]), pc.less_equal(at["ymin"], box[3]))
        high = pc.and_(pc.greater_equal(at["xmax"], box[0]), pc.greater_equal(at["ymax"], box[1]))
        table = table.filter(pc.and_(low, high))
        return pa.table({self.field: table[self.field], GEOMETRY: table["geometry"]})


def locate(tree: shapely.STRtree, codes: np.ndarray, points: np.ndarray) -> list[str | None]:
    """The smallest code among the polygons that hold or touch each point."""
    found = np.full(len(points), len(codes))
    if len(codes):
        point, polygon = tree.query(points, predicate="intersects")
        np.minimum.at(found, point, polygon)
    return [codes[i] if i < len(codes) else None for i in found]


def load_assignment(con, kind: str, table: Table) -> None:
    """`assign_<kind>`: block code and area code, as text."""
    if table.block is None:
        raise PipelineError(f"{kind}: name the block column and the code column")
    if not table.path.is_file():
        raise PipelineError(f"{table.path} does not exist")
    sql = f"""CREATE TEMP TABLE {sql_name("assign_" + kind)} AS
        SELECT block, min(code) AS code, count(DISTINCT code) AS codes FROM (
            SELECT trim({sql_name(table.block)}) AS block,
                nullif(trim({sql_name(table.code)}), '') AS code
            FROM read_csv({sql_text(table.path)}, all_varchar = true, header = true)
        ) WHERE block <> '' GROUP BY block"""
    try:
        con.execute(sql)
    except duckdb.Error as e:
        raise PipelineError(
            f"{kind}: {table.path.name} is not a UTF-8 table with the columns "
            f"{table.block} and {table.code}: {type(e).__name__}"
        ) from None
    several = con.execute(
        f"SELECT count(*) FROM {sql_name('assign_' + kind)} WHERE codes > 1"
    ).fetchall()[0][0]
    if several:
        # A block lies in one place. Two codes mean that the wrong columns were named.
        raise PipelineError(f"{kind}: {several} blocks have more than one code")


def stamp_file(path, out, kinds, prefixes, finder, others, assign, con, report, credits) -> None:
    extent = con.execute(
        f"""SELECT min(bbox.xmin), min(bbox.ymin), max(bbox.xmax), max(bbox.ymax)
        FROM read_parquet({sql_text(path)})"""
    ).fetchall()[0]
    index = finder.near(extent)
    other = {kind: f.near(extent) for kind, f in others.items()}
    tables = {}
    for kind in assign:
        # The blocks of this jurisdiction only.
        con.register("here", pa.table({"block": pa.array(sorted(set(index[1])), pa.string())}))
        rows = con.execute(
            f"SELECT block, code FROM {sql_name('assign_' + kind)} SEMI JOIN here USING (block)"
        ).fetchall()
        tables[kind] = dict(rows)
        con.unregister("here")

    file = pq.ParquetFile(path)
    with pq.ParquetWriter(out, file.schema_arrow, compression="zstd", compression_level=1) as to:
        if credits:
            to.add_key_value_metadata(boundary.metadata(credits))
        for batch in file.iter_batches(65_536):
            shapes = geo.read_wkb(batch["geometry"].to_pylist())
            points = shapely.point_on_surface(shapes)
            blocks = locate(*index, points)
            report.add("parcels", batch.num_rows)
            report.add("outsideEveryBlock", sum(b is None for b in blocks))
            codes = {k: [b and b[:n] for b in blocks] for k, n in prefixes.items()}
            for kind, table in tables.items():
                codes[kind] = [_assigned(kind, b, table) for b in blocks]
            for kind, near in other.items():
                codes[kind] = locate(*near, points)
            columns = {n: batch[n] for n in batch.schema.names}
            for kind, values in codes.items():
                area = kinds[kind]
                columns[area["column"]] = _checked(kind, area["pattern"], values, report)
                if kind in tables or kind in other:
                    report.add(f"without_{kind}", columns[area["column"]].null_count)
            to.write_table(pa.table(columns, schema=file.schema_arrow))


def _assigned(kind: str, block: str | None, table: dict[str, str | None]) -> str | None:
    code = table.get(block) if block else None
    if code and kind == "place" and len(code) == 5:
        return block[:2] + code  # PLACEFP: unique within a state only
    return code


def _checked(kind: str, pattern: str, values: list[str | None], report: Report) -> pa.Array:
    """Codes as a column. One that the contract does not know is an error in the layer."""
    for value in set(values) - {None}:
        if not re.fullmatch(pattern, value):
            raise PipelineError(f"{value!r} is not a code of the kind {kind}")
    return pa.array(values, pa.string())
