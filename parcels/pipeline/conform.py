"""Conform: one geometry source and its tables into the columns of the schema.

The numbered steps are those of parcel.md, "Keys". Rows stream through Arrow batches into
one file per jurisdiction. DuckDB then joins, numbers repeats and finds stacks one
jurisdiction at a time, so the memory a run needs follows the largest jurisdiction.

The output under conformed/ holds the full profile and, in the columns of `PUBLIC`, what the
public profile may not hold of it. `write` turns it into the two profiles.
"""

from __future__ import annotations

from pathlib import Path

import numpy as np
import pyarrow as pa
import pyarrow.dataset as ds
import pyarrow.parquet as pq
import shapely

from .. import schema
from . import geometry as geo
from . import inspire
from .gdal import FID, GEOMETRY, Batches, to_geopackage
from .record import Record, load, tables_of
from .state import Input, inputs_of
from .values import ADDRESS, MERGED, NAME_LIST, Mapper
from .work import (
    PipelineError,
    Report,
    Work,
    sql_name,
    sql_text,
    unreadable_as_error,
    write_json,
)

#: The owner name of the public profile, the columns that it holds as null, and whether the
#: row stays out of it.
PUBLIC_NAME, PUBLIC_WITHHELD, PUBLIC_DROP = "public_owner_name", "public_withheld", "public_drop"
PUBLIC = [
    pa.field(PUBLIC_NAME, pa.string()),
    pa.field(PUBLIC_WITHHELD, NAME_LIST),
    pa.field(PUBLIC_DROP, pa.bool_()),
]
#: What a row says about privacy beside its values: the type of each column.
MARKS = {
    "name_kind": pa.string(),
    "withheld": pa.bool_(),
    "address_withheld": pa.bool_(),
    "use_withheld": pa.bool_(),
    "names": NAME_LIST,
}
USE = ("use_code", "use_desc")
#: The counter of each reason that `schema.public_faults` gives for a column.
REASONS = {"owner name": "OwnerName", "protected status": "Protected"}
CURRENCY = {"us": "USD", "ca": "CAD", "gb": "GBP"}
MONEY = (
    "land_value",
    "improvement_value",
    "total_value",
    "market_value",
    "tax_amount",
    "last_sale_price",
)
MERGED_NAMES = [c["name"] for c in MERGED]
TYPES = {f.name: f.type for f in schema.arrow_schema()}
ORDER = ", ".join(f"{sql_name(n)} NULLS FIRST" for n in MERGED_NAMES)
#: A group comes whole from one source. roll_year is a group by itself.
GROUPS: dict[str, list[str]] = {}
for _c in MERGED:
    _group = _c["name"] if _c["name"] == "roll_year" else _c["group"]
    GROUPS.setdefault(_group, []).append(_c["name"])


def conform(
    record: str | Path | Record,
    work: Work,
    *,
    tables: list[str | Path] | None = None,
    retrieved: str | None = None,
) -> Report:
    """Write conformed/ for a geometry source. `tables` replaces the table records found
    beside it; `retrieved` the fetch date, for a file that no fetch stage saw."""
    record = record if isinstance(record, Record) else load(record)
    all_tables = tables_of(record, tables)
    bridges = {t.id: t for t in all_tables if not t.conform}
    joined = [t for t in all_tables if t.conform]
    inspire.validate(record, all_tables)
    inputs = {r.id: inputs_of(r, work, retrieved) for r in (record, *all_tables)}
    work.clear("records", "conformed", "stamped", "normalised", "full", "privacy")
    for r in (record, *all_tables):  # a release states the terms the data came under
        write_json(work.path("records", f"{r.id}.json"), r.data)
    report = Report("conform", record.id)
    report.counts = dict.fromkeys(
        (
            "features",
            "unreadable",
            "nonParcels",
            "missingId",
            "missingJurisdiction",
            "emptyGeometry",
            "exactDuplicates",
            "suffixedKeys",
            "parcels",
            "stacks",
        ),
        0,
    )
    for table in joined:
        if table.data["status"] == "broken":
            report.warn(f"{table.id} is marked broken")
    with work.scratch("conform") as scratch, work.duckdb(scratch) as con:
        with unreadable_as_error(record.id):
            mappers = [read_features(record, joined, inputs[record.id], scratch, report)]
        for n, table in enumerate(joined):
            with unreadable_as_error(table.id):
                via = table.data.get("via")
                if via:
                    link = bridges[via["source"]]
                    write_links(n, link, inputs[link.id], via["field"], scratch, report)
                mappers.append(read_table(n, table, inputs[table.id], scratch, con, report))
        sources = [
            r.source_entry(inputs[r.id].retrieved, m.roll_year)
            for r, m in zip((record, *joined), mappers, strict=True)
        ]
        links = {
            t.id: bridges[t.id].source_entry(inputs[t.id].retrieved, None)
            for t in bridges.values()
        }
        with unreadable_as_error(record.id):
            merge(record, mappers, inputs[record.id].retrieved, sources, work, scratch, con, report, links)
    counts = report.counts
    if not counts["parcels"]:
        report.save(work)
        raise PipelineError(f"{record.id}: no parcel is left: see {work.path('reports')}")
    dropped = counts.get("inspireDuplicates", 0) + sum(
        counts[k]
        for k in (
            "unreadable",
            "nonParcels",
            "missingId",
            "missingJurisdiction",
            "emptyGeometry",
            "exactDuplicates",
        )
    )
    if counts["features"] - dropped != counts["parcels"]:
        raise PipelineError(f"{record.id}: the counts do not add up: {counts}")
    for name in (
        "unreadableValues",
        "unreliableNumbers",
        "valuesWithoutKind",
        "lookupMisses",
        "unconverted",
        "twoDigitYears",
    ):
        if counts.get(name):
            report.warn(f"{counts[name]} values could not be used: {name}")
    return report.save(work)


# --- reading -------------------------------------------------------------------------------


def read_features(
    record: Record, tables: list[Record], source: Input, scratch: Path, report: Report
) -> Mapper:
    """Steps 1 to 3, and the mapping. Writes features/jurisdiction=*/ with the rows that
    stay and keys.parquet with the join keys of every row, dropped ones included."""
    joins = [f"join_{n}" for n in range(len(tables))]
    extra = [
        ("ordinal", pa.int64()),
        ("jurisdiction", pa.string()),
        ("parcel_id", pa.string()),
        ("geometry", pa.binary()),
        ("bbox", TYPES["bbox"]),
        ("identity", pa.string()),
        ("area", pa.float64()),
        ("raw", pa.string()),
        *MARKS.items(),
        *((j, pa.string()) for j in joins),
    ]
    if record.id in inspire.PREFIX:
        extra.append(("footprint", pa.string()))
    fields = pa.schema(extra + [(n, TYPES[n]) for n in MERGED_NAMES])
    key_fields = pa.schema([("jurisdiction", pa.string()), *((j, pa.string()) for j in joins)])
    mapper: Mapper | None = None

    def rows(keys: pq.ParquetWriter):
        nonlocal mapper
        for part, (scope, path) in enumerate(source.files):
            gpkg = to_geopackage(record, path, scratch, f"features-{part}", report, scope)
            batches = Batches(gpkg)
            # Mapped against each file: one part may lack a field that another has.
            previous, mapper = mapper, Mapper(record, batches.fields(), report)
            if previous is not None:
                mapper.roll_year = previous.roll_year
            for table in tables:
                for side in geometry_fields(table, scope).values():
                    mapper.require(side)
            for batch in batches:
                made = feature_batch(mapper, tables, batch, part, scope, keys, key_fields, report)
                if made.num_rows:
                    yield made.select(fields.names).cast(fields).to_batches()[0]
            gpkg.unlink()

    with pq.ParquetWriter(scratch / "keys.parquet", key_fields) as keys:
        ds.write_dataset(
            rows(keys),
            scratch / "features",
            schema=fields,
            format="parquet",
            partitioning=ds.partitioning(pa.schema([("jurisdiction", pa.string())]), flavor="hive"),
            file_options=ds.ParquetFileFormat().make_write_options(compression="zstd"),
            max_open_files=200,
            max_rows_per_group=65_536,
            use_threads=False,
        )
    assert mapper is not None
    return mapper


def geometry_fields(table: Record, scope: str | None) -> dict[str | None, list[str]]:
    """The join fields of the geometry source for a table: under None those that hold
    everywhere, and under a jurisdiction those of a part with its own. With a `scope`, only
    the ones of that jurisdiction."""
    if scope is not None:
        return {None: table.join_fields("geometry", scope)}
    own = table.own_keys()
    shared = (
        {}
        if own and own.keys() == table.access["parts"].keys()
        else {None: table.join_fields("geometry")}
    )
    return shared | own


def join_column(mapper: Mapper, table: Record, batch, scope, jurisdictions: pa.Array) -> pa.Array:
    """The key under which each row looks for its row of `table`."""
    fields = geometry_fields(table, scope)
    shared = mapper.key(batch, fields[None]) if None in fields else [None] * batch.num_rows
    own = {code: mapper.key(batch, names) for code, names in fields.items() if code is not None}
    if own:
        codes = jurisdictions.to_pylist()
        shared = [
            own[c][i] if c in own else key
            for i, (c, key) in enumerate(zip(codes, shared, strict=True))
        ]
    return pa.array(shared, pa.string())


def feature_batch(mapper, tables, batch, part, scope, keys, key_fields, report) -> pa.Table:
    country = mapper.record.country
    other = mapper.non_parcels(batch)
    report.add("nonParcels", other.sum())
    # Keys are compared before any row is dropped, so those of dropped rows are written too.
    columns = mapper.columns(batch, scope)
    joins = [join_column(mapper, t, batch, scope, columns["jurisdiction"]) for t in tables]
    keys.write_table(pa.table([columns["jurisdiction"], *joins], schema=key_fields))

    def missing(name):
        return columns[name].is_null().to_numpy(zero_copy_only=False)

    no_id = ~other & missing("parcel_id")
    no_jurisdiction = ~other & ~no_id & missing("jurisdiction")
    report.add("missingId", no_id.sum())
    report.add("missingJurisdiction", no_jurisdiction.sum())
    stay = np.flatnonzero(~other & ~no_id & ~no_jurisdiction)

    source = geo.read_wkb(batch[GEOMETRY].take(pa.array(stay)).to_pylist())
    geoms, repaired = geo.stored(source)
    report.add("repairedGeometry", repaired)
    full = ~is_empty(geoms)
    report.add("emptyGeometry", (~full).sum())
    report.add("lostInRepair", (~full & ~is_empty(source)).sum())
    stay, geoms = stay[full], geoms[full]

    take = pa.array(stay)
    table = {n: a.take(take) for n, a in columns.items()}
    bounds = shapely.bounds(geoms).T
    table |= {
        "ordinal": pa.array(batch[FID].take(take).to_numpy() + (part << 40)),
        "geometry": pa.array(geo.to_wkb(geoms), pa.binary()),
        "bbox": pa.StructArray.from_arrays([pa.array(b) for b in bounds], names=geo.CORNERS),
        "identity": pa.array(
            geo.identity([f"{country}/{j}" for j in table["jurisdiction"].to_pylist()], geoms),
            pa.string(),
        ),
        "area": pa.array(shapely.area(geoms)),
        "raw": mapper.raw(batch.take(take)),
    }
    if mapper.record.id in inspire.PREFIX:
        table["footprint"] = pa.array(geo.identity(["gb"] * len(geoms), geoms), pa.string())
    table |= {f"join_{n}": a.take(take) for n, a in enumerate(joins)}
    return pa.table(table)


def is_empty(geoms) -> np.ndarray:
    return shapely.is_missing(geoms) | shapely.is_empty(geoms)


def write_links(n, record, source, field, scratch, report):
    """A source of pairs. Each transaction can refer to more than one geometry."""
    fields = pa.schema([("origin", pa.string()), ("target", pa.string())])
    with pq.ParquetWriter(scratch / f"links-{n}.parquet", fields) as out:
        [(scope, path)] = source.files
        gpkg = to_geopackage(record, path, scratch, f"links-{n}", report, scope)
        batches = Batches(gpkg)
        mapper = Mapper(record, batches.fields(), report)
        origin = [field] if isinstance(field, str) else field
        target = record.join_fields("table")
        mapper.require([*origin, *target])
        for batch in batches:
            pairs = [pa.array(mapper.key(batch, key), pa.string()) for key in (origin, target)]
            out.write_table(pa.table(pairs, schema=fields))
        gpkg.unlink()


def read_table(n: int, record: Record, source: Input, scratch: Path, con, report) -> Mapper:
    """One table source: which of its rows attach, and which keys withhold an owner.
    Writes attach-<n>/jurisdiction=*/."""
    path = scratch / f"table-{n}.parquet"
    fields = pa.schema(
        [
            ("ordinal", pa.int64()),
            ("scope", pa.string()),
            ("key", pa.string()),
            *MARKS.items(),
            *((c, TYPES[c]) for c in MERGED_NAMES),
        ]
    )
    mapper = None
    with pq.ParquetWriter(path, fields, compression="zstd") as out:
        for part, (code, file) in enumerate(source.files):
            gpkg = to_geopackage(record, file, scratch, f"table-{n}-{part}", report, code)
            batches = Batches(gpkg)
            previous, mapper = mapper, Mapper(record, batches.fields(), report)
            key = record.join_fields("table", code)
            mapper.require(key)
            if previous is not None:
                mapper.roll_year = previous.roll_year
            scope = code or record.jurisdiction
            for batch in batches:
                columns = mapper.columns(batch, None) | {
                    "ordinal": pa.array(batch[FID].to_numpy() + (part << 40)),
                    "scope": pa.nulls(batch.num_rows, pa.string())
                    if scope is None
                    else pa.repeat(pa.scalar(scope), batch.num_rows),
                    "key": pa.array(mapper.key(batch, key), pa.string()),
                }
                out.write_table(pa.table(columns).select(fields.names).cast(fields))
            gpkg.unlink()
    assert mapper is not None

    every = ", ".join(sql_name(c) for c in MERGED_NAMES)
    latest = record.data.get("latest")
    order = f"{sql_name(latest)} DESC NULLS LAST, " if latest else ""
    rows = f"read_parquet({sql_text(path)})"
    if "via" in record.data:
        links = sql_text(scratch / f"links-{n}.parquet")
        # Distinct pairs first, so a repeated pair is still a unique link.
        unique = "QUALIFY count(*) OVER (PARTITION BY origin) = 1" if record.data["via"].get("unique") else ""
        con.execute(f"""CREATE OR REPLACE TEMP VIEW t AS
            SELECT r.* REPLACE (b.target AS key) FROM {rows} r LEFT JOIN
            (SELECT * FROM (SELECT DISTINCT origin, target FROM read_parquet({links})
             WHERE target IS NOT NULL) {unique}) b
            ON r.key = b.origin""")
    else:
        con.execute(f"CREATE OR REPLACE TEMP VIEW t AS SELECT * FROM {rows}")
    con.execute(
        f"""CREATE OR REPLACE TEMP TABLE wanted AS
        SELECT DISTINCT jurisdiction, join_{n} AS key
        FROM read_parquet({sql_text(scratch / "keys.parquet")}) WHERE join_{n} IS NOT NULL"""
    )
    con.execute(
        """CREATE OR REPLACE TEMP TABLE matched AS
        SELECT DISTINCT t.scope, t.key FROM t JOIN wanted w ON w.key = t.key
        WHERE t.scope IS NULL OR t.scope = w.jurisdiction"""
    )
    con.execute(
        """CREATE OR REPLACE TEMP VIEW m AS SELECT t.* FROM t SEMI JOIN matched
        ON t.key = matched.key AND t.scope IS NOT DISTINCT FROM matched.scope"""
    )
    # Most keys have one row. Only the others need the comparison of every column.
    con.execute(
        """CREATE OR REPLACE TEMP TABLE shared AS SELECT scope, key, bool_or(withheld) AS withheld,
            bool_or(address_withheld) AS address_withheld, bool_or(use_withheld) AS use_withheld,
            list_distinct(flatten(list(names))) AS names
        FROM m GROUP BY scope, key HAVING count(*) > 1"""
    )
    con.execute(
        f"""CREATE OR REPLACE TEMP TABLE picked AS
        WITH d AS (
            SELECT m.* FROM m SEMI JOIN shared s
            ON m.key = s.key AND m.scope IS NOT DISTINCT FROM s.scope
            QUALIFY row_number() OVER (PARTITION BY scope, key, {every} ORDER BY ordinal) = 1
        )
        SELECT *, count(*) OVER (PARTITION BY scope, key) AS versions,
            row_number() OVER (PARTITION BY scope, key ORDER BY {order}ordinal) AS place
        FROM d"""
    )
    one = con.execute(f"SELECT count(*), count(key) FROM {rows}").fetchall()[0]
    # A lookup can multiply a transaction. Count matched input rows only once.
    matches = "DISTINCT ordinal" if "via" in record.data else "*"
    in_play = con.execute(f"SELECT count({matches}) FROM m").fetchall()[0][0]
    repeated, distinct, varied_rows, varied = con.execute(
        """SELECT (SELECT count(*) FROM m SEMI JOIN shared s
                   ON m.key = s.key AND m.scope IS NOT DISTINCT FROM s.scope),
            count(*),
            coalesce(sum(versions) FILTER (place = 1 AND versions > 1), 0),
            count(*) FILTER (place = 1 AND versions > 1) FROM picked"""
    ).fetchall()[0]
    detail = {
        "rows": one[0],
        "withoutKey": one[0] - one[1],
        "unmatched": one[1] - in_play,
        "duplicates": repeated - distinct,
        "superseded": varied_rows - varied if latest else 0,
        "ambiguousKeys": 0 if latest else varied,
        "ambiguousRows": 0 if latest else varied_rows,
    }
    report.detail.setdefault("tables", {})[record.id] = detail
    for total, name in (
        ("tableRowsWithoutKey", "withoutKey"),
        ("tableRowsUnmatched", "unmatched"),
        ("tableRowsDuplicate", "duplicates"),
        ("tableRowsSuperseded", "superseded"),
        ("tableKeysAmbiguous", "ambiguousKeys"),
        ("tableRowsAmbiguous", "ambiguousRows"),
    ):
        report.add(total, detail[name])

    # An ambiguous key keeps a row without values: it may still withhold the owner, and a
    # name in any row of a key may stand in the address of another source.
    alone = "TRUE" if latest else "p.versions = 1"
    values = ", ".join(sql_name(c) for c in MERGED_NAMES)
    chosen = ", ".join(
        f"CASE WHEN {alone} THEN p.{sql_name(c)} END AS {sql_name(c)}"
        for c in [*MERGED_NAMES, "name_kind"]
    )
    marks = [m for m in MARKS if m != "name_kind"]
    own, shared_marks = ", ".join(marks), ", ".join(f"s.{m}" for m in marks)
    fields = pa.schema(
        [
            ("jurisdiction", pa.string()),
            ("key", pa.string()),
            *MARKS.items(),
            *((c, TYPES[c]) for c in MERGED_NAMES),
        ]
    )
    reader = con.sql(
        f"""WITH a AS (
            SELECT scope, key, name_kind, {own}, {values} FROM m ANTI JOIN shared s
            ON m.key = s.key AND m.scope IS NOT DISTINCT FROM s.scope
            UNION ALL BY NAME
            SELECT p.scope, p.key, {shared_marks}, {chosen} FROM picked p JOIN shared s
            ON p.key = s.key AND p.scope IS NOT DISTINCT FROM s.scope WHERE p.place = 1
        )
        SELECT w.jurisdiction, a.key, a.name_kind, {own}, {values}
        FROM a JOIN wanted w ON a.key = w.key
        WHERE w.jurisdiction IS NOT NULL AND (a.scope IS NULL OR a.scope = w.jurisdiction)"""
    ).to_arrow_reader(65_536)
    ds.write_dataset(
        (b.cast(fields) for b in reader),
        scratch / f"attach-{n}",
        schema=fields,
        format="parquet",
        partitioning=ds.partitioning(pa.schema([("jurisdiction", pa.string())]), flavor="hive"),
        max_open_files=200,
        use_threads=False,
    )
    for view in ("m", "t"):
        con.execute(f"DROP VIEW {view}")
    for table in ("wanted", "matched", "shared", "picked"):
        con.execute(f"DROP TABLE {table}")
    path.unlink()
    return mapper


# --- merging -------------------------------------------------------------------------------


def merge(record, mappers, retrieved, sources, work, scratch, con, report, links) -> None:
    """Joins, steps 4 and 5, owner kinds and stacks, one jurisdiction at a time."""
    out = work.dir("conformed")
    select = merge_sql(mappers)
    credits = {}
    any_row = " OR ".join(f"present_{n}" for n in range(len(mappers) - 1)) or "FALSE"
    without, alone = [0] * (len(mappers) - 1), 0
    directories = sorted((scratch / "features").glob("jurisdiction=*"))
    overlaps = record.id in inspire.PREFIX
    if directories and overlaps:
        inspire.prepare(con, scratch, report)
    for directory in directories:
        code = directory.name.partition("=")[2]
        rows = f"read_parquet({sql_text(directory / '*.parquet')}, hive_partitioning = false)"
        selected = inspire.survivors(rows, len(without)) if overlaps else f"SELECT * FROM {rows}"
        con.execute(f"CREATE OR REPLACE TEMP VIEW g AS {selected}")
        if overlaps and not con.execute("SELECT 1 FROM g LIMIT 1").fetchone():
            continue
        for n in range(len(mappers) - 1):
            attach = scratch / f"attach-{n}" / directory.name
            # A jurisdiction with no table row still needs the columns: read no row of g.
            source = (
                f"SELECT * FROM read_parquet({sql_text(attach / '*.parquet')}, "
                "hive_partitioning = false)"
                if attach.is_dir()
                else f"SELECT join_{n} AS key, * FROM g WHERE FALSE"
            )
            con.execute(f"CREATE OR REPLACE TEMP VIEW t{n} AS {source}")
        con.execute(f"CREATE OR REPLACE TEMP TABLE merged AS {select}")
        number(record.country, code, con, report)
        used = con.execute(
            "SELECT "
            + ", ".join(
                [
                    f"count(*) FILTER (used_{n}), count(*) FILTER (NOT present_{n})"
                    for n in range(len(without))
                ]
                + [f"count(*) FILTER (NOT ({any_row}))"]
            )
            + " FROM merged ANTI JOIN dropped USING (ordinal)"
        ).fetchall()[0]
        alone += used[-1]
        credits[code] = [sources[0]]
        for n in range(len(without)):
            without[n] += used[2 * n + 1]
            if used[2 * n]:
                credits[code].append(sources[n + 1])
                via = mappers[n + 1].record.data.get("via")
                if via and links[via["source"]] not in credits[code]:
                    credits[code].append(links[via["source"]])
        emit(record, code, retrieved, out / f"{code}.parquet", con, report)
        con.execute("DROP TABLE merged")
    if without:
        # A parcel that several tables lack counts once.
        report.counts["parcelsWithoutTableRow"] = alone
        for m, n in zip(mappers[1:], without, strict=True):
            report.detail["tables"][m.record.id]["parcelsWithoutRow"] = n
    report.detail["jurisdictions"] = len(credits)
    write_json(out / "sources.json", credits)


def merge_sql(mappers: list[Mapper]) -> str:
    """The SELECT that joins `g` (features) to `t0`, `t1` ... and picks, for each group, the
    one source it comes from: tables by id, then the geometry source."""
    tables = [(f"t{n}", m) for n, m in enumerate(mappers[1:])]
    ranked = [*tables, ("g", mappers[0])]
    columns, used = [], {alias: [] for alias, _ in tables}
    for group, names in GROUPS.items():
        candidates = [(a, m) for a, m in ranked if m.maps_any(names)]
        if not candidates:
            columns += [f"CAST(NULL AS {duck(n)}) AS {sql_name(n)}" for n in names]
            if group == "owner":
                columns += ["CAST(NULL AS VARCHAR) AS name_kind", "FALSE AS withheld"]
            continue
        tests = []
        for alias, mapper in candidates:
            present = [
                f"{alias}.{sql_name(n)} IS NOT NULL"
                + (f" AND {alias}.{sql_name(n)} <> 'unknown'" if n in UNKNOWN else "")
                for n in names
                if mapper.counted(n)
            ]
            tests.append((alias, " OR ".join(f"({p})" for p in present) or "FALSE"))
        # No source has the group: a constant or `unknown` still comes from one of them.
        for alias, _ in candidates:
            tests.append((alias, " OR ".join(f"{alias}.{sql_name(n)} IS NOT NULL" for n in names)))
        picked = " ".join(f"WHEN {test} THEN '{alias}'" for alias, test in tests)
        pick = f"CASE {picked} END"

        def pull(column, pick=pick, candidates=candidates):
            whens = " ".join(f"WHEN '{a}' THEN {a}.{sql_name(column)}" for a, _ in candidates)
            return f"CASE {pick} {whens} END"

        for alias, _ in candidates:
            if alias in used:
                used[alias].append(f"{pick} IS NOT DISTINCT FROM '{alias}'")
        if group != "owner":
            columns += [f"{pull(n)} AS {sql_name(n)}" for n in names]
            continue
        # Any contributing row that withholds the owner wins over every name.
        withheld = " OR ".join(f"coalesce({a}.withheld, FALSE)" for a, _ in candidates)
        mapped = [a for a, m in candidates if "owner_kind" in m.conform]
        by_category = f"{pick} IN ({', '.join(map(sql_text, mapped))})" if mapped else "FALSE"
        # Whether a contributing row has an owner field at all.
        has_field = " OR ".join(
            "TRUE" if a == "g" else f"{a}.key IS NOT NULL" for a, _ in candidates
        )
        for n in names:
            if n == "owner_kind":
                columns.append(
                    f"""CASE WHEN {withheld} THEN 'unknown'
                    WHEN {by_category} THEN {pull(n)}
                    WHEN {has_field} THEN coalesce({pull("name_kind")}, 'unknown')
                    END AS owner_kind"""
                )
            else:
                columns.append(f"CASE WHEN NOT ({withheld}) THEN {pull(n)} END AS {sql_name(n)}")
        columns.append(f"{pull('name_kind')} AS name_kind")
        columns.append(f"({withheld}) AS withheld")
    # Any source that withholds the address or the use does so for the row, whoever has it.
    sources = ["g", *(alias for alias, _ in tables)]
    for mark in ("address_withheld", "use_withheld"):
        columns.append(
            f"({' OR '.join(f'coalesce({a}.{mark}, FALSE)' for a in sources)}) AS {mark}"
        )
    whole = [
        f"bool_or(coalesce({a}.use_withheld, FALSE)) OVER ()"
        for a, m in zip(sources, mappers, strict=True)
        if m.record.withheld_use.get("scope") == "jurisdiction"
    ]
    columns.append(f"({' OR '.join(whole) or 'FALSE'}) AS no_use")
    lists = ", ".join(f"coalesce({a}.names, [])" for a in sources)
    columns.append(f"list_distinct(flatten([{lists}])) AS names")
    for n, (alias, _) in enumerate(tables):
        columns.append(f"({' OR '.join(used[alias]) or 'FALSE'}) AS used_{n}")
        columns.append(f"{alias}.key IS NOT NULL AS present_{n}")
    joins = " ".join(f"LEFT JOIN t{n} ON t{n}.key = g.join_{n}" for n in range(len(tables)))
    return f"""SELECT g.ordinal, g.parcel_id, g.geometry, g.bbox, g.identity, g.area, g.raw,
        {", ".join(columns)} FROM g {joins}"""


UNKNOWN = ("use_class", "owner_kind")
DUCK = {"string": "VARCHAR", "int32": "INTEGER", "float64": "DOUBLE", "date": "DATE"}


def duck(column: str) -> str:
    return DUCK[schema.column(column)["type"]]


def number(country: str, code: str, con, report: Report) -> None:
    """Steps 4 and 5, then the stacks: leaves `dropped`, `suffixed` and `stacks`."""
    con.execute(
        """CREATE OR REPLACE TEMP TABLE repeats AS SELECT merged.* FROM merged SEMI JOIN
        (SELECT parcel_id FROM merged GROUP BY parcel_id HAVING count(*) > 1) r
        USING (parcel_id)"""
    )
    every = ", ".join(sql_name(c) for c in MERGED_NAMES)
    con.execute(
        f"""CREATE OR REPLACE TEMP TABLE dropped AS SELECT ordinal FROM repeats
        QUALIFY row_number() OVER (PARTITION BY parcel_id, identity, {every}
            ORDER BY geometry, raw NULLS FIRST, ordinal) > 1"""
    )
    # Rows of one number may be the same parcel: what one of them withholds, all do. The one
    # that is dropped as a duplicate may be the one that says so.
    con.execute(
        """CREATE OR REPLACE TEMP TABLE spread AS SELECT parcel_id,
            bool_or(address_withheld) AS address_withheld, bool_or(use_withheld) AS use_withheld,
            list_distinct(flatten(list(names))) AS names
        FROM repeats GROUP BY parcel_id"""
    )
    ranked = con.execute(
        f"""SELECT ordinal, parcel_id FROM repeats ANTI JOIN dropped USING (ordinal)
        ORDER BY parcel_id, area DESC, geometry, {ORDER}"""
    ).fetchall()
    # A parcel's own number may look like a suffixed one.
    taken = {
        r[0]
        for r in con.execute(
            "SELECT DISTINCT parcel_id FROM merged WHERE regexp_matches(parcel_id, '#[0-9]+$')"
        ).fetchall()
    }
    keys, previous, repeat = [], None, 1
    for ordinal, parcel_id in ranked:
        if parcel_id != previous:
            previous, repeat = parcel_id, 1
            continue
        repeat += 1
        while f"{parcel_id}#{repeat}" in taken:
            repeat += 1
        keys.append((ordinal, schema.make_key(country, code, parcel_id, repeat)))
    suffixed = pa.table(
        {
            "ordinal": pa.array([k[0] for k in keys], pa.int64()),
            "key": pa.array([k[1] for k in keys], pa.string()),
        }
    )
    con.register("suffixed", suffixed)
    prefix = sql_text(f"{country}/{code}/")
    con.execute(
        f"""CREATE OR REPLACE TEMP VIEW keyed AS
        SELECT m.* REPLACE (
                coalesce(p.address_withheld, m.address_withheld) AS address_withheld,
                coalesce(p.use_withheld, m.use_withheld) OR m.no_use AS use_withheld,
                coalesce(p.names, m.names) AS names),
            coalesce(s.key, {prefix} || m.parcel_id) AS key
        FROM (SELECT * FROM merged ANTI JOIN dropped USING (ordinal)) m
        LEFT JOIN suffixed s USING (ordinal) LEFT JOIN spread p ON p.parcel_id = m.parcel_id"""
    )
    con.execute(
        """CREATE OR REPLACE TEMP TABLE stacks AS
        SELECT identity, count(*)::INTEGER AS size, min(key) AS lead FROM keyed
        GROUP BY identity HAVING count(*) > 1"""
    )
    rows, gone, stacks = con.execute(
        """SELECT (SELECT count(*) FROM merged), (SELECT count(*) FROM dropped),
        (SELECT count(*) FROM stacks)"""
    ).fetchall()[0]
    report.add("exactDuplicates", gone)
    report.add("suffixedKeys", len(keys))
    report.add("parcels", rows - gone)
    report.add("stacks", stacks)


def emit(record: Record, code: str, retrieved: str, path: Path, con, report) -> None:
    """One jurisdiction of conformed/: the columns of the full profile and those of PUBLIC."""
    public = " AND ".join(
        f"{k} IN ({', '.join(map(sql_text, schema.ORGANISATIONS))})"
        for k in ("owner_kind", "name_kind")
    )
    money = " OR ".join(f"{m} IS NOT NULL" for m in MONEY)
    derived = {
        "id": "k.key",
        "country": sql_text(record.country),
        "region": sql_text(record.region),
        "jurisdiction": sql_text(code),
        "source_id": sql_text(record.id),
        "retrieved": f"DATE {sql_text(retrieved)}",
        "currency": f"CASE WHEN {money} THEN {sql_text(CURRENCY[record.country])} END",
        "stack_id": "left(CASE WHEN s.size IS NOT NULL THEN k.identity END, 16)",
        "stack_size": "coalesce(s.size, 1)",
        "stack_lead": "coalesce(k.key = s.lead, TRUE)",
    }
    fields = pa.schema([*schema.arrow_schema(), *PUBLIC])
    if record.id in inspire.PREFIX:
        fields = fields.with_metadata(inspire.metadata(inspire.outputs(con)))
    selected = []
    for f in schema.arrow_schema():
        expression = derived.get(f.name, f"k.{sql_name(f.name)}")
        if f.name.startswith("area_"):
            expression = "CAST(NULL AS VARCHAR)"
        selected.append(f"{expression} AS {sql_name(f.name)}")
    reader = con.sql(
        f"""SELECT {", ".join(selected)},
            CASE WHEN {public} THEN k.owner_name END AS {PUBLIC_NAME},
            k.names, k.address_withheld, k.use_withheld
        FROM keyed k LEFT JOIN stacks s USING (identity)"""
    ).to_arrow_reader(65_536)
    with pq.ParquetWriter(path, fields, compression="zstd", compression_level=1) as out:
        for batch in reader:
            table = pa.table(batch)
            for field, values in zip(PUBLIC, public_view(batch, report), strict=True):
                i = table.schema.get_field_index(field.name)
                made = pa.array(values, field.type)
                table = (
                    table.append_column(field, made) if i < 0 else table.set_column(i, field, made)
                )
            out.write_table(table.select(fields.names).cast(fields))


def public_view(batch: pa.RecordBatch, report: Report) -> tuple[list, list, list]:
    """The columns of PUBLIC for a batch of `emit`, with a count of what each rule withholds.

    The names of every source decide, also those that the merge dropped or the full profile
    withholds: an address can repeat a name that only another source prints."""
    names, withheld, drop = [], [], []
    columns = [*schema.PUBLIC_TEXT, *schema.PUBLIC_NUMBER, PUBLIC_NAME, "names"]
    for row, no_address, no_use in zip(
        batch.select(columns).to_pylist(),
        batch["address_withheld"].to_pylist(),
        batch["use_withheld"].to_pylist(),
        strict=True,
    ):
        row["owner_name"] = name = row.pop(PUBLIC_NAME)
        faults = schema.public_faults(row, row["names"], address_withheld=no_address)
        drop.append("parcel_id" in faults)
        if "parcel_id" in faults:
            reason = REASONS.get(
                faults["parcel_id"],
                "Role" if faults["parcel_id"] == "role" else "FreeText",
            )
            report.add(f"publicRowsDropped{reason}")
            names.append(None)
            withheld.append([])
            continue
        gone = {c for c in faults if c != "owner_name"}
        if no_address and (here := {c for c in ADDRESS if row[c] is not None}):
            gone |= here
            report.add("addressWithheldBySource")
        elif reason := next((faults[c] for c in schema.ADDRESS_LINE if c in faults), None):
            report.add(f"addressWithheld{REASONS.get(reason, 'Shape')}")
            if reason not in REASONS:
                by_reason = report.detail.setdefault("addressWithheldShape", {})
                by_reason[reason] = by_reason.get(reason, 0) + 1
        for c in ("locality", "postcode"):
            if c in faults and not no_address:
                report.add(f"{c}Withheld{REASONS.get(faults[c], 'Shape')}")
        if no_use and (here := {c for c in USE if row[c] is not None}):
            gone |= here
            report.add("useWithheldBySource")
        elif reason := next((faults[c] for c in USE if c in faults), None):
            report.add(f"useWithheld{REASONS.get(reason, 'Shape')}")
        if "owner_name" in faults:
            name = None
            report.add("ownerWithheldOwnerName")
        names.append(name)
        withheld.append(sorted(gone))
    return names, withheld, drop
