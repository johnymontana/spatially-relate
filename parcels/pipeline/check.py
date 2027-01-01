"""Check: a whole normalised tree against the contract.

`parcels.schema.check` is the reference, row by row. This stage asks the same questions of
millions of rows: the values in SQL, the geometry in arrays, the files through the
reference's own functions. It returns an aggregate count for each rule that is broken.
"""

from __future__ import annotations

import json
import re
from pathlib import Path

import numpy as np
import pyarrow as pa
import pyarrow.parquet as pq
import shapely

from .. import schema
from ..schema import check as reference
from . import geometry as geo
from . import inspire
from .work import PipelineError, Report, Work, sql_name, sql_text
from .write import TREES, input_rows

_PART = re.compile(r"^part-(0|[1-9]\d*)\.parquet$")
KINDS = {0: "Point", 3: "Polygon", 6: "MultiPolygon"}


#: What no tree can show, in the report of every check of a public one.
UNCHECKED = ("whether a name stands in a text when no source gives that name for the parcel",)


def check(
    work: Work,
    trees: list[str | Path] | None = None,
    full: list[str | Path] | None = None,
) -> Report:
    """Check normalised/ and full/, or the trees given. `report.detail["problems"]` is empty
    when everything keeps the contract.

    The names that a public file must not hold stand in the full profile of the same
    harvest. `full` lists the trees to look in for it; without trees it is that of `work`."""
    if full is None:
        full = [Path(t) for t in trees or () if Path(t).name == TREES["full"]]
        if not trees:
            full = [work.path(TREES["full"])]
    named = [Path(t) for t in full or ()]
    roots = [Path(t) for t in trees] if trees else [work.path(t) for t in TREES.values()]
    report = Report("check")
    report.counts = {"files": 0, "parcels": 0, "problems": 0}
    problems: list[dict] = []
    roots = [r for r in roots if trees or r.is_dir()]
    found = [(r, sorted(r.rglob("*.parquet"))) for r in roots]
    if not any(files for _, files in found):
        raise PipelineError("no file to check: run write")
    with work.scratch("check") as scratch, work.duckdb(scratch) as con:
        for root, files in found:
            if not files:
                problems.append({"path": str(root), "rule": "no file", "rows": 0, "keys": []})
            places: dict[Path, list[Path]] = {}
            for path in files:
                places.setdefault(path.parent, []).append(path)
            # A work tree holds one profile. A full file among the public ones is a leak.
            expected = None if trees else {v: k for k, v in TREES.items()}[root.name]
            review = inspire.Review()
            for place, parts in places.items():
                check_place(con, scratch, root, place, parts, expected, problems, report, named, review)
            try:
                review.verify(con)
            except PipelineError as exc:
                problems.append({"path": "country=gb", "rule": str(exc), "rows": 0, "keys": []})
    if report.detail.get("publicJurisdictions"):
        missing = report.detail["notChecked"] = list(UNCHECKED)
        if report.detail.get("withoutFullProfile"):
            missing.append(
                "no matching full profile for these jurisdictions: cannot compare private names"
            )
        if report.detail.get("withoutPrivacyDecisions"):
            missing.append(
                "no private decisions for these jurisdictions: cannot check discarded join evidence"
            )
    report.counts["problems"] = len(problems)
    report.detail["problems"] = problems
    return report.save(work)


def check_place(con, scratch, root, place, parts, expected, problems, report, named, review) -> None:
    """The files of one jurisdiction."""
    where = place.relative_to(root).as_posix()

    def bad(rule: str, rows: int = 0, path: str = where) -> None:
        problems.append({"path": path, "rule": rule, "rows": int(rows), "keys": []})

    readable, profiles = True, set()
    for path in parts:
        name = path.relative_to(root).as_posix()
        report.add("files")
        try:
            file = pq.ParquetFile(path)
        except (pa.ArrowException, OSError) as e:
            bad(f"not a Parquet file: {type(e).__name__}", path=name)
            readable = False
            continue
        report.add("parcels", file.metadata.num_rows)
        metadata = {
            k.decode(): v.decode() for k, v in (file.metadata.metadata or {}).items()
            if k != inspire.KEY
        }
        profile = metadata.get("parcels:profile")
        profiles.add(profile)
        faults = reference.check_layout(file)
        if metadata.get("parcels:schema") != schema.version():
            faults.append(f"parcels:schema is {metadata.get('parcels:schema')!r}")
        if profile not in schema.PROFILES:
            faults.append(f"parcels:profile is {profile!r}")
            readable = False
        else:
            if expected and profile != expected:
                faults.append(f"a file of the {profile} profile")
            shape = reference.check_columns(file.schema_arrow.empty_table(), profile)
            faults += shape
            readable &= not shape
        if not reference.PARTITION.search(path.as_posix()):
            faults.append("the path is not a partition path")
        if readable:
            rows = [
                {"source_id": r[0]}
                for r in con.execute(f"SELECT DISTINCT source_id FROM {read([path])}").fetchall()
            ]
            faults += reference.check_sources(metadata.get("parcels:sources"), rows, profile)
            if inspire.KEY in file.metadata.metadata or any(
                r["source_id"] in inspire.PREFIX for r in rows
            ):
                try:
                    review.add(con, path)
                except PipelineError as exc:
                    faults.append(str(exc))
        for fault in faults:
            bad(fault, path=name)
    numbers = sorted(int(m[1]) for p in parts if (m := _PART.search(p.name)))
    if numbers != list(range(len(parts))):
        bad("the parts are not numbered from 0")
    if len(profiles) > 1:
        bad("the parts are of different profiles")
        readable = False
    if not readable:
        return
    profile = profiles.pop()

    con.execute(f"CREATE OR REPLACE TEMP VIEW f AS SELECT * FROM {read(parts)}")
    check_values(con, profile, place, bad)
    check_owners(con, profile, bad)
    if profile == "public":
        check_public_text(con, place, parts, named, bad, report)
    check_geometry(con, scratch / "shapes.parquet", parts, root, bad, report)
    con.execute("DROP VIEW f")


def read(paths: list[Path]) -> str:
    return f"read_parquet([{', '.join(map(sql_text, paths))}], hive_partitioning = false)"


def rules(profile: str, place: Path) -> dict[str, str]:
    """Each rule about values, as the SQL condition of a row that breaks it."""
    found: dict[str, str] = {}
    areas = {a["column"]: a for a in schema.areas()}

    def full(column, pattern):
        return f"NOT regexp_full_match({sql_name(column)}, {sql_text(pattern)})"

    for c in schema.columns(profile):
        name, q = c["name"], sql_name(c["name"])
        if c["required"]:
            found[f"{name} is null"] = f"{q} IS NULL"
        if c["type"] == "string":
            found[f"{name} is an empty string"] = f"{q} = ''"
        if c["type"] == "float64":
            found[f"{name} is not finite"] = f"NOT isfinite({q})"
        if "enum" in c:
            values = ", ".join(map(sql_text, c["enum"]))
            found[f"{name} is not one of its values"] = f"{q} NOT IN ({values})"
        if "pattern" in c:
            found[f"{name} does not match its pattern"] = full(name, c["pattern"])
        for country, pattern in c.get("patterns", {}).items():
            found[f"{name} is not a code of {country}"] = (
                f"country = {sql_text(country)} AND {full(name, pattern)}"
            )
        if name in areas:
            found[f"{name} is set in another country"] = (
                f"{q} IS NOT NULL AND country <> {sql_text(areas[name]['country'])}"
            )
            found[f"{name} does not match its pattern"] = full(name, areas[name]["pattern"])
    base = "concat(country, '/', jurisdiction, '/', parcel_id)"
    suffix = f"substr(key, length({base}) + 1)"
    money = " OR ".join(f"{m} IS NOT NULL" for m in reference.MONEY)
    values = " OR ".join(f"{v} IS NOT NULL" for v in reference.VALUES)
    found |= {
        "id is not the key": "id <> key",
        "key is not made of its parts": f"""key <> {base} AND NOT (starts_with(key, {base})
            AND regexp_full_match({suffix}, '#([2-9]|[1-9][0-9]+)'))""",
        "money without a currency": f"currency IS NULL AND ({money})",
        "value_kind is not set exactly when a value is": f"(value_kind IS NOT NULL) <> ({values})",
        "last_sale_year or last_sale_month differs from last_sale_date": """last_sale_date
            IS NOT NULL AND (last_sale_year IS DISTINCT FROM year(last_sale_date)
            OR last_sale_month IS DISTINCT FROM month(last_sale_date))""",
        "last_sale_month is not a month of a year": """last_sale_month IS NOT NULL
            AND (last_sale_year IS NULL OR last_sale_month NOT BETWEEN 1 AND 12)""",
        "an owner name without an owner_kind": "owner_name IS NOT NULL AND owner_kind IS NULL",
    }
    for directory in (place, *place.parents)[:3]:
        name, _, value = directory.name.partition("=")
        if name in ("country", "region", "jurisdiction"):
            found[f"{name} differs from the partition"] = f"{name} <> {sql_text(value)}"
    if profile == "full":
        found["raw is not a JSON object"] = (
            "raw IS NOT NULL AND (NOT json_valid(raw) OR json_type(raw) <> 'OBJECT')"
        )
    return found


def check_values(con, profile: str, place: Path, bad) -> None:
    broken = rules(profile, place)
    counted = ", ".join(f"count(*) FILTER ({sql})" for sql in broken.values())
    counts = con.execute(f"SELECT {counted} FROM f").fetchall()[0]
    for (rule, sql), rows in zip(broken.items(), counts, strict=True):
        if rows:
            bad(rule, rows)
    repeated = "SELECT key FROM f WHERE key IS NOT NULL GROUP BY key HAVING count(*) > 1"
    rows = con.execute(f"SELECT count(*) FROM ({repeated})").fetchall()[0][0]
    if rows:
        bad("key is not unique", rows)


def check_owners(con, profile: str, bad) -> None:
    """The publication rule, by the contract's own classifier on every distinct name."""
    if profile != "public":
        return
    reader = con.sql(
        "SELECT DISTINCT owner_name, owner_kind FROM f WHERE owner_name IS NOT NULL"
    ).to_arrow_reader(65_536)
    names, kinds = [], []
    for batch in reader:
        for row in batch.to_pylist():
            if not schema.may_publish_owner(row["owner_name"], row["owner_kind"]):
                names.append(row["owner_name"])
                kinds.append(row["owner_kind"])
    if not names:
        return
    con.register(
        "secret", pa.table({"n": pa.array(names, pa.string()), "k": pa.array(kinds, pa.string())})
    )
    sql = (
        "SELECT key FROM f SEMI JOIN secret ON owner_name = n AND owner_kind IS NOT DISTINCT FROM k"
    )
    rows = con.execute(f"SELECT count(*) FROM ({sql})").fetchall()[0][0]
    # The problem names the parcels and never the owner.
    bad("an owner name that must be withheld", rows)
    con.unregister("secret")


def check_public_text(con, place: Path, parts, named: list[Path], bad, report) -> None:
    """The rules of `schema.public_faults`, with the names that the full profile gives."""
    report.detail["publicJurisdictions"] = report.detail.get("publicJurisdictions", 0) + 1
    label = Path(*place.parts[-3:])
    found = next((f for t in named if (f := sorted((t / label).glob("part-*.parquet")))), None)
    if found and sources_in(found) != sources_in(parts):
        bad("the full profile is of another harvest")
        found = None
    names, join = "f.owner_name AS name, NULL AS name_2", ""
    audit = None
    if found:
        if "country=gb" in label.parts:
            try:
                inspire.compare(con, parts, found)
            except PipelineError as exc:
                bad(str(exc))
        audit = found[0].parents[4] / "privacy" / (place.name.partition("=")[2] + ".parquet")
        con.execute(f"CREATE OR REPLACE TEMP VIEW whole AS SELECT * FROM {read(found)}")
        names = "w.owner_name AS name, w.owner_name_2 AS name_2"
        join = "LEFT JOIN whole w USING (key)"
        # A public field can only be the corresponding full value or null.
        changed = " OR ".join(
            f"(f.{sql_name(c)} IS NOT NULL AND f.{sql_name(c)} IS DISTINCT FROM w.{sql_name(c)})"
            for c in (*schema.PUBLIC_TEXT, "owner_name", *schema.PUBLIC_NUMBER)
        )
        differences = con.execute(f"SELECT count(*) FROM f {join} WHERE {changed}").fetchall()[0][0]
        if differences:
            bad("a public text differs from the full profile", differences)
        lone = "SELECT key FROM f ANTI JOIN whole USING (key)"
        rows = con.execute(f"SELECT count(*) FROM ({lone})").fetchall()[0][0]
        if rows:
            bad("a parcel that the full profile lacks", rows)
    else:
        report.detail.setdefault("withoutFullProfile", []).append(label.as_posix())
    if audit and audit.is_file():
        restored = " OR ".join(
            f"(list_contains(public_withheld, {sql_text(c)}) AND f.{sql_name(c)} IS NOT NULL)"
            for c in schema.PUBLIC_TEXT
        )
        count = con.execute(f"""SELECT count(*) FROM f JOIN {input_rows(audit)} p
            ON sha256(f.key) = p.fingerprint
            WHERE public_drop OR (anonymous AND f.owner_name IS NOT NULL) OR {restored}""").fetchall()[
            0
        ][0]
        if count:
            bad("a public row restores withheld data", count)
    else:
        report.detail.setdefault("withoutPrivacyDecisions", []).append(label.as_posix())
    columns = ", ".join(f"f.{sql_name(c)}" for c in (*schema.PUBLIC_TEXT, *schema.PUBLIC_NUMBER))
    reader = con.sql(
        f"SELECT f.key, {columns}, f.owner_name, {names} FROM f {join}"
    ).to_arrow_reader(65_536)
    broken: dict[str, int] = {}
    for batch in reader:
        for row in batch.to_pylist():
            given = {row.pop("name"), row.pop("name_2"), row["owner_name"]} - {None}
            for column, reason in schema.public_faults(row, sorted(given)).items():
                rule = f"{column} must be withheld: {reason}"
                broken[rule] = broken.get(rule, 0) + 1
    for rule, count in broken.items():
        bad(rule, count)


def sources_in(paths: list[Path]) -> set[tuple]:
    """What the files of one jurisdiction were made from: each source and its date."""
    found = set()
    for path in paths:
        text = (pq.read_metadata(path).metadata or {}).get(b"parcels:sources", b"[]")
        found |= {(s.get("id"), s.get("retrieved")) for s in json.loads(text)}
    return found


def check_geometry(con, scratch: Path, parts, root, bad, report) -> None:
    broken: dict[str, int] = {}
    fields = pa.schema(
        [
            ("key", pa.string()),
            ("identity", pa.string()),
            ("stack_id", pa.string()),
            ("stack_size", pa.int32()),
            ("stack_lead", pa.bool_()),
        ]
    )
    columns = [
        "key",
        "country",
        "jurisdiction",
        "geometry",
        "bbox",
        "stack_id",
        "stack_size",
        "stack_lead",
    ]
    boxes = []
    with pq.ParquetWriter(scratch, fields) as out:
        for path in parts:
            file = pq.ParquetFile(path)
            examples_of: dict[str, bytes] = {}
            for batch in file.iter_batches(65_536, columns=columns):
                wkb = np.array(batch["geometry"].to_pylist(), dtype=object)
                shapes = geo.read_wkb(wkb)
                sound, faults = shape_faults(shapes, batch["bbox"])
                for rule, rows in faults.items():
                    if rows.any():
                        broken[rule] = broken.get(rule, 0) + int(rows.sum())
                for kind, name in KINDS.items():
                    at = np.flatnonzero(shapely.get_type_id(shapes) == kind)
                    if len(at):
                        examples_of.setdefault(name, wkb[at[0]])
                places = [
                    f"{c}/{j}"
                    for c, j in zip(
                        batch["country"].to_pylist(), batch["jurisdiction"].to_pylist(), strict=True
                    )
                ]
                at = np.flatnonzero(sound)
                digests = geo.identity([places[i] for i in at], shapes[at])
                taken = pa.array(at)
                out.write_table(
                    pa.table(
                        [
                            batch["key"].take(taken),
                            pa.array(digests, pa.string()),
                            *(batch[n].take(taken) for n in fields.names[2:]),
                        ],
                        schema=fields,
                    )
                )
                boxes.append(
                    np.stack(
                        [batch["bbox"].field(c).to_numpy(zero_copy_only=False) for c in geo.CORNERS]
                    )
                )
            # One geometry of each type is enough to compare geometry_types.
            text = (file.metadata.metadata or {}).get(b"geo", b"").decode()
            for fault in reference.check_geo(text, [{"geometry": w} for w in examples_of.values()]):
                bad(fault, path=path.relative_to(root).as_posix())
    for rule, count in broken.items():
        bad(rule, count)
    check_stacks(con, scratch, bad)
    check_order(np.concatenate(boxes, axis=1), report)


def shape_faults(shapes, bbox) -> tuple[np.ndarray, dict[str, np.ndarray]]:
    """Which shapes can be compared with others, and the rows that break each rule."""
    missing = shapely.is_missing(shapes)
    kind = np.isin(shapely.get_type_id(shapes), list(KINDS))
    whole = ~shapely.is_empty(shapes) & ~shapely.has_z(shapes) & shapely.is_valid(shapes)
    sound = ~missing & kind & whole
    at = np.flatnonzero(sound)
    form = np.zeros(len(shapes), dtype=bool)
    form[at] = ~shapely.equals_exact(shapes[at], geo.stored(shapes[at])[0], tolerance=0)
    x0, y0, x1, y1 = shapely.bounds(shapes).T
    a0, b0, a1, b1 = (
        bbox.field(c).to_numpy(zero_copy_only=False).astype(float) for c in geo.CORNERS
    )
    with np.errstate(invalid="ignore"):
        degrees = sound & ((x0 < -180) | (x1 > 180) | (y0 < -90) | (y1 > 90))
        covered = (a0 <= x0) & (b0 <= y0) & (a1 >= x1) & (b1 >= y1)
    return sound, {
        "geometry is not WKB": missing,
        "geometry is not a Polygon, MultiPolygon or Point": ~missing & ~kind,
        "geometry is empty, three-dimensional or invalid": ~missing & kind & ~whole,
        "geometry is not in its stored form": form,
        "geometry is not in degrees": degrees,
        "bbox does not cover the geometry": sound & ~covered,
    }


def check_stacks(con, path: Path, bad) -> None:
    sql = f"""WITH s AS (SELECT * FROM read_parquet({sql_text(path)})),
        n AS (SELECT identity, count(*) AS size, min(key) AS lead FROM s GROUP BY identity)
        SELECT s.key FROM s JOIN n USING (identity)
        WHERE s.stack_id IS DISTINCT FROM CASE WHEN n.size > 1 THEN left(identity, 16) END
            OR s.stack_size IS DISTINCT FROM n.size
            OR s.stack_lead IS DISTINCT FROM (s.key = n.lead)"""
    rows = con.execute(f"SELECT count(*) FROM ({sql})").fetchall()[0][0]
    if rows:
        bad("the stack columns do not describe the stack", rows)


def check_order(boxes: np.ndarray, report: Report) -> None:
    """A warning only: a writer may use another Hilbert curve than this pipeline does."""
    if not np.isfinite(boxes).all() or not boxes.size:
        return
    extent = (boxes[0].min(), boxes[1].min(), boxes[2].max(), boxes[3].max())
    at = geo.hilbert((boxes[0] + boxes[2]) / 2, (boxes[1] + boxes[3]) / 2, extent)
    if (np.diff(at) < 0).any():
        report.warn("a jurisdiction is not in the order of this pipeline's Hilbert curve")
