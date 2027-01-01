"""Release: normalised public output as a release directory, in the form of release.md.

The stage reads work directories and writes `<base>/<release id>/` and `<base>/latest.json`.
Until the legal review has passed, a gate holds back what the plan's decision D10 names, and
each part of it is lifted by a flag of its own.
"""

from __future__ import annotations

import csv
import datetime
import hashlib
import json
import os
import shutil
from collections.abc import Callable, Iterable
from dataclasses import dataclass
from pathlib import Path
from typing import Any

import jsonschema
import pyarrow as pa
import pyarrow.parquet as pq

from .. import schema
from ..schema import release as contract
from . import boundary, inspire
from .check import check
from .fetch import Client
from .geometry import CORNERS
from .record import Record, load
from .suppress import given_list, of_numbers, owners_by_full, read, sources_of
from .work import (
    PipelineError,
    Report,
    Work,
    read_json,
    sql_name,
    sql_text,
    today,
    unique_members,
    unreadable_as_error,
    write_json,
)
from .write import TREES, groups, partition

LATEST, MANIFEST, SOURCES, AREAS = "latest.json", "manifest.json", "sources.json", "areas.parquet"
ATTRIBUTION, STORES = "ATTRIBUTION.md", "stores.json"
#: The most a reader takes of these files.
LIMITS = {LATEST: 64 << 10, MANIFEST: 64 << 20}
#: What an entry of sources.json repeats from `parcels:sources`.
CREDIT = ("license_class", "license_url", "attribution", "retrieved", "roll_year")
SUFFIXES = ("", *(f".{n}" for n in (*range(1, 10), *range(91, 100))))
NAMES = pa.schema([(n, pa.string()) for n in ("country", "kind", "code", "name")])


@dataclass(frozen=True)
class Gate:
    """What a release may hold before the legal review. Each field lifts one part."""

    countries: frozenset[str] = frozenset()
    presumed: bool = False
    organisation_names: bool = False
    uk_sale_prices: bool = False

    def lifted(self) -> list[str]:
        """The flags that were given, for the report."""
        found = [f"--allow-countries {','.join(sorted(self.countries))}"] if self.countries else []
        for given, flag in (
            (self.presumed, "--allow-presumed"),
            (self.organisation_names, "--publish-organisation-names"),
            (self.uk_sale_prices, "--allow-uk-sale-prices"),
        ):
            found += [flag] if given else []
        return found


@dataclass
class Place:
    """The files of one jurisdiction, and the directory they get in the release."""

    root: Path
    country: str
    region: str
    jurisdiction: str
    files: list[Path]
    credits: list[dict[str, Any]]
    directory: str

    @property
    def label(self) -> str:
        return f"{self.country}/{self.jurisdiction}"


@dataclass(frozen=True)
class Terms:
    """What sources.json says of a source and `parcels:sources` does not."""

    country: str
    region: str
    url: str
    license_text: str


def release(
    work: Work,
    inputs: Iterable[str | Path],
    base: str | Path,
    *,
    gate: Gate | None = None,
    created: str | None = None,
    replaces: str | Path | None = None,
    area_names: str | Path | None = None,
    suppression: str | Path | None = None,
    client: Client | None = None,
    row_group: int = schema.MAX_ROW_GROUP_ROWS,
) -> Report:
    """Write the next release under `base` from the public output of some work directories.

    `replaces` is the latest.json that the new one will replace, a path or a URL; without it
    the one in `base` is taken. `area_names` is a csv with the columns `area` and `name`.
    """
    gate = gate or Gate()
    created = _date(created or today())
    base = Path(base).resolve()
    report = Report("release")
    replaced = _replaced(replaces, base, client)
    if replaced is None:
        report.warn(
            f"no {LATEST} is replaced, so this is a first release: give --replaces when one "
            "was published, or the ids it withdrew are lost"
        )
        replaced = {"release": None, "withdrawn": []}
    names = read_names(area_names) if area_names else None
    listed = given_list(suppression)

    places, terms = [], {}
    for root in inputs:
        _suppressed(Path(root), listed, report)
        with unreadable_as_error(str(root)):
            found, theirs = _read_work(Path(root))
        places += found
        for id, t in theirs.items():
            if terms.setdefault(id, t) != t:
                raise PipelineError(f"{id}: two work directories hold different records of it")
    _one_directory_each(places)
    id = next_id(created, [replaced["release"], *replaced["withdrawn"]])

    with work.scratch("release") as scratch, work.duckdb(scratch) as con:
        _guard(con, places, gate, listed)
        withheld = 0

        def fill(directory: Path) -> None:
            nonlocal withheld
            for place in places:
                for file in place.files:
                    target = directory / place.directory / file.name
                    target.parent.mkdir(parents=True, exist_ok=True)
                    withheld += _copy(con, file, target, gate.organisation_names)

        full = {p.root / TREES["full"]: p for p in places}
        for tree, place in full.items():
            if not tree.is_dir():
                report.warn(
                    f"{place.root.name} has no full profile: a text that repeats the name of an "
                    "owner would not show"
                )
        manifest = assemble(
            work,
            con,
            base,
            id,
            created,
            fill,
            terms,
            names,
            replaced["withdrawn"],
            row_group,
            full,
            permissions={"lifted": gate.lifted()},
        )
    if names is None:
        report.warn("no area has a name: give --area-names")
    report.counts = manifest["totals"] | {
        "areaRows": manifest["files"]["areas"]["rows"],
        "organisationNamesWithheld": withheld,
    }
    report.detail |= {
        "release": id,
        "directory": str(base / id),
        "replaced": replaced["release"],
        "withdrawn": replaced["withdrawn"],
        "gate": {"lifted": gate.lifted()},
    }
    return report.save(work)


# --- what goes in --------------------------------------------------------------------------


def _date(text: str) -> str:
    try:
        return datetime.date.fromisoformat(text).isoformat()
    except ValueError:
        raise PipelineError(f"{text!r} is not a date, YYYY-MM-DD") from None


def _replaced(given: str | Path | None, base: Path, client: Client | None) -> dict | None:
    """The latest.json that the new one replaces; None when there is none."""
    if given is None:
        return read_latest(base)
    text = str(given)
    if text.startswith(("https://", "http://")):
        response = (client or Client()).send("GET", text)
        try:
            if response.status != 200:
                raise PipelineError(f"{LATEST} to replace: the host answered {response.status}")
            return parse(LATEST, response.body.read(LIMITS[LATEST] + 1))
        finally:
            response.close()
    path = Path(given)
    if not path.is_file():
        raise PipelineError(f"{path} does not exist")
    return parse(LATEST, path.read_bytes())


def next_id(created: str, used: Iterable[str | None]) -> str:
    """The first id of the month of `created` that sorts after every id in `used`."""
    month = created[:7].replace("-", ".")
    newest = max((u for u in used if u), default="")
    for suffix in SUFFIXES:
        if month + suffix > newest:
            return month + suffix
    raise PipelineError(f"no release id of {month} is left after {newest}")


def read_names(path: str | Path) -> pa.Table:
    """Area names: a UTF-8 csv with the columns `area`, a selector, and `name`."""
    found: dict[tuple[str, str, str], str] = {}
    try:
        with open(path, encoding="utf-8-sig", newline="") as f:
            reader = csv.DictReader(f)
            if not {"area", "name"} <= set(reader.fieldnames or ()):
                raise PipelineError(f"{path}: the columns area and name are needed")
            for row in reader:
                area, code = schema.parse_area((row["area"] or "").strip())
                name = (row["name"] or "").strip()
                key = (area["country"], area["kind"], code)
                if name and found.setdefault(key, name) != name:
                    raise PipelineError(f"{path}: {row['area']} has two names")
    except (OSError, UnicodeDecodeError, csv.Error, ValueError) as e:
        raise PipelineError(f"{path}: {e}") from None
    return pa.Table.from_pylist(
        [dict(zip(NAMES.names, (*key, name), strict=True)) for key, name in found.items()],
        schema=NAMES,
    )


def _suppressed(root: Path, listed, report: Report) -> None:
    """Whether the work directory went through `suppress`, when there is a list."""
    applied = (read_json(root / "reports/suppress.json") or {}).get("applied") is True
    if listed is not None and not applied:
        raise PipelineError(f"{root}: the suppression list was not applied: run suppress")
    if not applied:
        report.warn(f"{root}: no suppression list was applied")


def _read_work(root: Path) -> tuple[list[Place], dict[str, Terms]]:
    """The jurisdictions under normalised/ of a work directory, and the terms of the sources."""
    tree = root / TREES["public"]
    places = []
    for directory in sorted(tree.glob("country=*/region=*/jurisdiction=*")):
        files = sorted(directory.glob("part-*.parquet"), key=lambda p: int(p.stem[5:]))
        if files:
            country, region, code = (
                p.name.partition("=")[2]
                for p in (directory.parents[1], directory.parents[0], directory)
            )
            places.append(Place(root, country, region, code, files, sources_of(files), ""))
    if not places:
        raise PipelineError(f"{root}: no public file: run write")
    records = {r.id: r for r in map(load, sorted((root / "records").glob("*.json")))}
    terms = {}
    for place in places:
        for credit in place.credits:
            record = records.get(credit["id"])
            if record is None:
                raise PipelineError(f"{root}: no record of {credit['id']}: run conform")
            terms[record.id] = _terms(record, credit)
        boundary.read(place.files, place.country)
        place.directory = _directory(place)
    return places, terms


def _terms(record: Record, credit: dict[str, Any]) -> Terms:
    if record.source_entry(credit["retrieved"], credit["roll_year"]) != credit:
        raise PipelineError(f"{record.id}: its record differs from the files: run conform")
    if record.id == "ca-nb-parcels":
        raise PipelineError("registry parcel numbers collide with assessment accounts in New Brunswick")
    if record.country == "ca" and (record.region == "nb" or record.jurisdiction == "13"):
        # Allow only the reviewed source fields, including the fixed use lookup.
        # A record's credits alone do not bind its mapping.
        expected = {
            "parcel_id": "Pan",
            "roll_year": "Assess_Yr",
            "use_class": {"field": "Descript", "lookup": "nb-assessment-description"},
            "total_value": {"field": "Assess_Val", "kind": "assessed"},
            "value_year": "Assess_Yr",
            "tax_amount": "Tax_Levy",
            "tax_year": "Assess_Yr",
        }
        fields = {k: v for k, v in record.conform.items() if k not in {"srs", "locality"}}
        locality = record.conform.get("locality")
        if (
            record.id != "ca-nb-assessment"
            or fields != expected
            or not isinstance(locality, dict)
            or locality.get("field") != "TA_Desc"
            or set(locality) - {"field", "nulls"}
        ):
            raise PipelineError("New Brunswick requires the assessment account and taxing authority")
    if record.access["protocol"] == "file":
        raise PipelineError(f"{record.id}: a source with the protocol file is not released")
    if record.data["status"] == "candidate" or "reviewed" not in record.data["license"]:
        raise PipelineError(f"{record.id}: nobody has reviewed its licence")
    text = "\n".join(record.data["license"]["text"].splitlines())
    return Terms(record.country, record.region, record.access["url"].replace("{year}", str(record.access.get("year"))), text)


def _directory(place: Place) -> str:
    """Where the files of a jurisdiction go, from the release directory."""
    try:
        license = contract.object_class(place.credits)
    except ValueError as e:
        raise PipelineError(f"{place.label}: {e}") from None
    path = partition(Path(), place.country, place.region, place.jurisdiction).parent
    if license != "share-alike":
        return path.as_posix()
    owners = {
        s
        for f in place.files
        for s in pq.read_table(f, columns=["source_id"], partitioning=None)["source_id"]
        .unique()
        .to_pylist()
    }
    if len(owners) != 1:
        raise PipelineError(f"{place.label}: share-alike parcels of {len(owners)} sources")
    return f"share-alike/{owners.pop()}/{path.as_posix()}"


def _one_directory_each(places: list[Place]) -> None:
    """A jurisdiction lies in one place, so that a key occurs once; and a release holds one
    retrieval of a source."""
    seen, credits = set(), {}
    regions = {}
    for place in places:
        if place.label in seen:
            raise PipelineError(f"{place.label} comes from two inputs")
        seen.add(place.label)
        for credit in place.credits:
            if credit["id"] in inspire.PREFIX:
                root = place.root.resolve()
                if regions.setdefault(credit["id"], root) != root:
                    raise PipelineError("INSPIRE authorities must come from one regional harvest")
            if credits.setdefault(credit["id"], credit) != credit:
                raise PipelineError(f"{credit['id']}: two retrievals of one source")


def _guard(con, places: list[Place], gate: Gate, listed) -> None:
    """Refuse what the gate holds back and what a suppression list names. Nothing is left
    out in silence: the caller says what to release."""
    refused = []
    countries = sorted({p.country for p in places} - {"us"} - gate.countries)
    if countries:
        refused.append(f"sources of {', '.join(countries)} (--allow-countries)")
    presumed = {c["id"] for p in places for c in p.credits if c["license_class"] == "presumed"}
    if presumed and not gate.presumed:
        refused.append(f"presumed sources: {', '.join(sorted(presumed))} (--allow-presumed)")
    for place in places:
        if place.country == "gb" and not gate.uk_sale_prices:
            sql = f"SELECT count(last_sale_price) FROM {read(place.files)}"
            if con.execute(sql).fetchall()[0][0]:
                refused.append(f"sale prices of {place.label} (--allow-uk-sale-prices)")
        if listed is None:
            continue
        keys, owners = listed
        if (
            of_numbers(con, place.files, keys)[0]
            or owners_by_full(con, place.files, [place.root], owners)[0]
        ):
            raise PipelineError(
                f"{place.label} holds a parcel of the suppression list: run suppress"
            )
    if refused:
        raise PipelineError("before the legal review a release has no " + "; no ".join(refused))


def _copy(con, source: Path, target: Path, names: bool) -> int:
    """Copy a data object, without the names of organisations unless `names`. Returns how
    many names were left out. A file that has none is copied byte for byte."""
    found = con.execute(f"SELECT count(owner_name) FROM {read([source])}").fetchall()[0][0]
    if names or not found:
        shutil.copyfile(source, target)
        return 0
    file = pq.ParquetFile(source)
    fields = file.schema_arrow
    at = fields.names.index("owner_name")
    # `schema_arrow` lacks the metadata that `write` adds after the rows.
    metadata = {k: v for k, v in file.metadata.metadata.items() if k != b"ARROW:schema"}
    fields = fields.with_metadata(metadata)
    with pq.ParquetWriter(target, fields, compression="zstd") as out:
        for group in range(file.num_row_groups):
            table = file.read_row_group(group)
            nulls = pa.nulls(table.num_rows, fields.field(at).type)
            out.write_table(table.set_column(at, fields.field(at), nulls))
    return found


# --- writing a release ---------------------------------------------------------------------


def assemble(
    work: Work,
    con,
    base: Path,
    id: str,
    created: str,
    fill: Callable[[Path], None],
    terms: dict[str, Terms],
    names: pa.Table | None,
    withdrawn: Iterable[str],
    row_group: int = schema.MAX_ROW_GROUP_ROWS,
    full: Iterable[Path] = (),
    permissions: dict | None = None,
) -> dict[str, Any]:
    """Write `<base>/<id>/` and then `<base>/latest.json`; returns the manifest.

    `fill` puts the data objects into the directory it is given. `full` lists the trees with
    the full profile of the same parcels, whose owner names the check looks for. Everything is built and
    checked under another name, so a stage that stops leaves no half release behind.
    """
    final = base / id
    if final.exists():
        raise PipelineError(f"{final} exists and no {LATEST} names it: remove it first")
    directory = base / f".{id}.partial"
    shutil.rmtree(directory, ignore_errors=True)
    directory.mkdir(parents=True)
    try:
        fill(directory)
        manifest = _index(con, directory, id, created, terms, names, row_group, permissions)
        entry = digest(directory / MANIFEST)
        roots = [*directory.glob("country=*"), *directory.glob("share-alike/*")]
        problems = check(work, roots, list(full)).detail["problems"]
        if problems:
            rules = sorted({p["rule"] for p in problems})
            raise PipelineError(f"the release breaks the contract: {'; '.join(rules)}")
        verify(con, directory, id, entry)
        os.replace(directory, final)
    finally:
        shutil.rmtree(directory, ignore_errors=True)
    write_latest(base, id, entry, withdrawn)
    return manifest


def write_latest(
    base: Path, id: str | None, entry: dict[str, Any] | None, withdrawn: Iterable[str]
) -> dict:
    document = {
        "version": contract.version(),
        "release": id,
    }
    if id is not None:
        if entry is None:
            raise PipelineError("no manifest for the current release")
        document.update(
            manifest=f"{id}/{MANIFEST}",
            manifest_bytes=entry["bytes"],
            manifest_sha256=entry["sha256"],
        )
    elif entry is not None:
        raise PipelineError("no manifest when there is no current release")
    document["withdrawn"] = sorted(set(withdrawn))
    validate(LATEST, document)
    if len(json.dumps(document, indent=2)) + 1 > LIMITS[LATEST]:
        raise PipelineError("withdrawal history exceeds the latest.json reader limit")
    write_json(base / LATEST, document)
    return document


def _index(con, directory, id, created, terms, names, row_group, permissions) -> dict[str, Any]:
    """Write areas.parquet, sources.json, ATTRIBUTION.md and manifest.json."""
    objects, credits = describe(con, directory)
    areas = directory / AREAS
    con.register("names", names if names is not None else NAMES.empty_table())
    box = ", ".join(f"{c} := {c}" for c in CORNERS)
    reader = con.sql(
        f"""SELECT a.country, a.kind, a.code, n.name, a.path, a.parcels,
            struct_pack({box}) AS bbox
        FROM held a LEFT JOIN names n USING (country, kind, code)
        ORDER BY a.country, a.kind, a.code, a.path"""
    ).to_arrow_reader(row_group)
    fields = contract.areas_schema().with_metadata(
        {"parcels:release": id, "parcels:release-schema": contract.version()}
    )
    rows = 0
    with pq.ParquetWriter(areas, fields, compression="zstd") as out:
        for table in groups(reader, fields, row_group):
            out.write_table(table, row_group_size=row_group)
            rows += table.num_rows
    con.unregister("names")

    head = {"version": contract.version(), "release": id}
    sources = []
    for entry in credits:
        t = terms[entry["id"]]
        if {(o["country"], o["region"]) for o in objects if entry["id"] in o["source_ids"]} != {
            (t.country, t.region)
        }:
            raise PipelineError(f"{entry['id']}: its parcels lie outside its region")
        added = {"license_text": t.license_text, "url": t.url}
        added["coverage"] = {
            "country": t.country,
            "region": t.region,
            "jurisdictions": entry["jurisdictions"],
        }
        order = contract.json_schema("sources")["$defs"]["source"]["required"]
        sources.append({k: (entry | added)[k] for k in order})
    document = head | {"sources": sources}
    if boundaries := boundary.read(directory / o["path"] for o in objects):
        document["boundaries"] = boundaries
    validate(SOURCES, document)
    write_json(directory / SOURCES, document)
    (directory / ATTRIBUTION).write_text(contract.attribution(document, created), encoding="utf-8")

    manifest = head | {
        "created": created,
        "profile": "public",
        "parcel_schema": schema.version(),
        "totals": _totals(objects, sources),
        "files": {
            "areas": {"path": AREAS} | digest(areas) | {"rows": rows},
            "sources": {"path": SOURCES} | digest(directory / SOURCES),
            "attribution": {"path": ATTRIBUTION} | digest(directory / ATTRIBUTION),
        },
        "objects": objects,
    }
    if permissions is not None:
        manifest["gate"] = permissions
    validate(MANIFEST, manifest)
    write_json(directory / MANIFEST, manifest)
    return manifest


def _totals(objects: list[dict], sources: list[dict]) -> dict[str, int]:
    return {
        "objects": len(objects),
        "bytes": sum(o["bytes"] for o in objects),
        "rows": sum(o["rows"] for o in objects),
        "jurisdictions": len({(o["country"], o["jurisdiction"]) for o in objects}),
        "sources": len(sources),
    }


def describe(con, directory: Path) -> tuple[list[dict[str, Any]], list[dict[str, Any]]]:
    """`_describe`, with the data that a library refuses as a PipelineError."""
    with unreadable_as_error("a data object"):
        return _describe(con, directory)


def _describe(con, directory: Path) -> tuple[list[dict[str, Any]], list[dict[str, Any]]]:
    """What the data objects of a release directory say of themselves: their manifest
    entries in release order, and their sources. Leaves the area index in the table `held`."""
    con.execute(
        "CREATE OR REPLACE TEMP TABLE held (country VARCHAR, kind VARCHAR, code VARCHAR, "
        f"path VARCHAR, parcels BIGINT, {', '.join(f'{c} DOUBLE' for c in CORNERS)})"
    )
    box = ", ".join(f"{'min' if c.endswith('min') else 'max'}(bbox.{c})" for c in CORNERS)
    paths = [p.relative_to(directory).as_posix() for p in directory.rglob("part-*.parquet")]
    objects, sources = [], {}
    review = inspire.Review()
    for path in sorted(paths, key=contract.object_order):
        file = directory / path
        metadata = pq.read_metadata(file).metadata
        if metadata.get(b"parcels:profile") != b"public":
            raise PipelineError(f"{path} is not of the public profile")
        if metadata.get(b"parcels:schema", b"").decode() != schema.version():
            raise PipelineError(f"{path} has another parcels:schema")
        credits = json.loads(metadata[b"parcels:sources"])
        rows, retrieved, year, *bounds = con.execute(
            f"SELECT count(*), min(retrieved), max(roll_year), {box} FROM {read([file])}"
        ).fetchall()[0]
        places = con.execute(
            f"SELECT DISTINCT country, region, jurisdiction FROM {read([file])}"
        ).fetchall()
        if len(places) != 1:
            raise PipelineError(f"{path} holds parcels of {len(places)} jurisdictions")
        place = dict(zip(("country", "region", "jurisdiction"), places[0], strict=True))
        own = dict(
            con.execute(f"SELECT source_id, count(*) FROM {read([file])} GROUP BY ALL").fetchall()
        )
        if inspire.KEY in metadata or inspire.PREFIX.keys() & own.keys():
            review.add(con, file)
        if place["country"] == "ca" and (place["region"] == "nb" or place["jurisdiction"] == "13"):
            if (
                place["region"] != "nb" or place["jurisdiction"] != "13"
                or [c["id"] for c in credits] != ["ca-nb-assessment"]
                or set(own) != {"ca-nb-assessment"}
            ):
                raise PipelineError("only assessment accounts may supply New Brunswick parcels")
            # Check the file itself, including when verifying a release from an older harvest.
            if con.execute(
                f"SELECT 1 FROM {read([file])} WHERE address IS NOT NULL OR number IS NOT NULL "
                "OR street IS NOT NULL OR unit IS NOT NULL OR postcode IS NOT NULL "
                "OR use_code IS NOT NULL OR use_desc IS NOT NULL OR owner_name IS NOT NULL "
                "OR last_sale_date IS NOT NULL OR last_sale_year IS NOT NULL "
                "OR last_sale_month IS NOT NULL OR last_sale_price IS NOT NULL LIMIT 1"
            ).fetchone():
                raise PipelineError("New Brunswick excludes sales and free-text locations")
        try:
            license = contract.object_class(credits)
        except ValueError as e:
            raise PipelineError(f"{path}: {e}") from None
        prefix = f"share-alike/{next(iter(own))}/" if license == "share-alike" else ""
        where = partition(Path(), **place).parent.as_posix()
        if path != f"{prefix}{where}/{file.name}" or (prefix and len(own) != 1):
            raise PipelineError(f"{path} is not where its licence and its parcels belong")
        objects.append(
            {"path": path}
            | digest(file)
            | {"rows": rows, "bbox": bounds}
            | place
            | {
                "license_class": license,
                "source_ids": sorted(c["id"] for c in credits),
                "retrieved": retrieved.isoformat(),
                "roll_year": year,
            }
        )
        for credit in credits:
            _add_source(sources, credit, own.get(credit["id"], 0), rows, place["jurisdiction"])
        for area in schema.areas(place["country"]):
            code = sql_name(area["column"])
            con.execute(
                f"""INSERT INTO held SELECT {sql_text(area["country"])}, {sql_text(area["kind"])},
                {code}, {sql_text(path)}, count(*), {box}
                FROM {read([file])} WHERE {code} IS NOT NULL GROUP BY {code}"""
            )
    review.verify(con)
    if not objects:
        raise PipelineError("a release without a parcel")
    directories = {(o["country"], o["jurisdiction"], o["path"].rpartition("/")[0]) for o in objects}
    if len(directories) != len({d[:2] for d in directories}):
        raise PipelineError("a jurisdiction lies in two directories")
    return objects, sorted(sources.values(), key=lambda s: s["id"])


def _add_source(sources: dict, credit: dict, own: int, rows: int, jurisdiction: str) -> None:
    role = "geometry" if own else "table"
    entry = {"id": credit["id"], "role": role} | {k: credit[k] for k in CREDIT}
    known = sources.setdefault(credit["id"], entry | {"parcels": 0, "jurisdictions": []})
    if {k: known[k] for k in entry} != entry:
        raise PipelineError(f"{credit['id']}: its entries in parcels:sources differ")
    known["parcels"] += own or rows
    known["jurisdictions"] = sorted({*known["jurisdictions"], jurisdiction})


# --- reading it back -----------------------------------------------------------------------


def digest(path: Path) -> dict[str, Any]:
    with open(path, "rb") as f:
        return {
            "bytes": path.stat().st_size,
            "sha256": hashlib.file_digest(f, "sha256").hexdigest(),
        }


def validate(name: str, document: Any) -> None:
    """A JSON file against its own entry of release.schema.json."""
    validator = jsonschema.Draft202012Validator(contract.json_schema(Path(name).stem))
    for e in validator.iter_errors(document):
        raise PipelineError(f"{name}: {e.json_path}: {e.message[:200]}")
    if name == LATEST:
        current, withdrawn = document["release"], document["withdrawn"]
        if current in withdrawn or withdrawn != sorted(withdrawn):
            raise PipelineError("invalid withdrawn release list")
        if current and document["manifest"] != f"{current}/{MANIFEST}":
            raise PipelineError("the pointer names another release's manifest")
        if any(not contract.is_release_id(i) for i in withdrawn):
            raise PipelineError("invalid withdrawn release id")


def parse(name: str, data: bytes) -> dict[str, Any]:
    if len(data) > LIMITS.get(name, len(data)):
        raise PipelineError(f"{name} is larger than a reader takes")
    try:
        document = json.loads(data, object_pairs_hook=unique_members)
    except ValueError:
        raise PipelineError(f"{name} is not JSON") from None
    validate(name, document)
    return document


def read_latest(base: Path) -> dict[str, Any] | None:
    path = base / LATEST
    return parse(LATEST, path.read_bytes()) if path.is_file() else None


def entry_of(latest: dict[str, Any]) -> dict[str, Any]:
    if latest["release"] is None:
        raise PipelineError("No current release")
    return {"bytes": latest["manifest_bytes"], "sha256": latest["manifest_sha256"]}


def read_manifest(directory: Path, id: str, entry: dict[str, Any]) -> dict[str, Any]:
    """manifest.json as an importer takes it: with the digest that latest.json states."""
    path = directory / MANIFEST
    if not path.is_file():
        raise PipelineError(f"{directory} holds no {MANIFEST}")
    if digest(path) != entry:
        raise PipelineError(f"{path} is not the file that {LATEST} names")
    manifest = parse(MANIFEST, path.read_bytes())
    if manifest["release"] != id:
        raise PipelineError(f"{path} is of the release {manifest['release']}")
    return manifest


def verify(con, directory: Path, id: str, entry: dict[str, Any]) -> dict[str, Any]:
    """Read a release from its files alone and compare every statement with the data.
    `entry` is the size and digest of its manifest. Returns the manifest."""

    def wrong(what: str):
        raise PipelineError(f"release {id}: {what}")

    manifest = read_manifest(directory, id, entry)
    for file in manifest["files"].values():
        path = directory / file["path"]
        if not path.is_file() or digest(path) != {k: file[k] for k in ("bytes", "sha256")}:
            wrong(f"{file['path']} is not the file of the manifest")
    objects, credits = describe(con, directory)
    if objects != manifest["objects"]:
        wrong("the manifest differs from the data objects")
    found = {p.relative_to(directory).as_posix() for p in directory.rglob("*") if p.is_file()}
    known = {MANIFEST, STORES, *(f["path"] for f in manifest["files"].values())}
    known |= {o["path"] for o in objects}
    if extra := [p for p in sorted(found - known) if not p.startswith("stores/")]:
        wrong(f"{extra[0]} is in no list")
    document = parse(SOURCES, (directory / SOURCES).read_bytes())
    sources = document["sources"]
    if document["release"] != id or manifest["totals"] != _totals(objects, sources):
        wrong("the totals or the release of its files differ")
    stated = [
        {k: s[k] for k in ("id", "role", *CREDIT, "parcels")}
        | {"jurisdictions": s["coverage"]["jurisdictions"]}
        for s in sources
    ]
    if any(c["id"] == "ca-nb-parcels" for c in credits):
        wrong("only assessment accounts may supply New Brunswick parcels")
    if stated != credits:
        wrong(f"{SOURCES} differs from the data objects")
    if document.get("boundaries", []) != boundary.read(directory / o["path"] for o in objects):
        wrong("boundary credits differ from the data objects")
    if "gate" in manifest:
        _check_permissions(con, directory, manifest, credits, wrong)
    text = (directory / ATTRIBUTION).read_bytes()
    if text != contract.attribution(document, manifest["created"]).encode():
        wrong(f"{ATTRIBUTION} is not made from {SOURCES}")
    _verify_areas(con, directory / AREAS, id, manifest["files"]["areas"]["rows"], wrong)
    return manifest


def _check_permissions(con, directory, manifest, credits, wrong):
    """An exception permits values but never requires their presence."""
    lifted = manifest["gate"]["lifted"]
    countries = [f.split()[1] for f in lifted if f.startswith("--allow-countries ")]
    if len(countries) > 1:
        wrong("the gate lists countries more than once")
    allowed = {"us"} | (set(countries[0].split(",")) if countries else set())
    objects = manifest["objects"]
    if any(o["country"] not in allowed for o in objects):
        wrong("the gate does not allow a country in the release")
    if "--allow-presumed" not in lifted and any(c["license_class"] == "presumed" for c in credits):
        wrong("the gate does not allow presumed sources")
    files = [directory / o["path"] for o in objects]
    owner_sql = f"SELECT count(owner_name) FROM {read(files)}"
    if "--publish-organisation-names" not in lifted and con.execute(owner_sql).fetchall()[0][0]:
        wrong("the gate does not allow owner names")
    if "gb" in allowed and "--allow-uk-sale-prices" not in lifted:
        sql = f"SELECT count(last_sale_price) FROM {read(files)} WHERE country = 'gb'"
        if con.execute(sql).fetchall()[0][0]:
            wrong("the gate does not allow UK sale prices")


def _verify_areas(con, path: Path, id: str, rows: int, wrong) -> None:
    """The area index against `held`, which `describe` filled from the data objects."""
    file = pq.ParquetFile(path)
    metadata = file.metadata.metadata
    if file.schema_arrow.remove_metadata() != contract.areas_schema():
        wrong(f"{AREAS} has other columns")
    if (
        metadata.get(b"parcels:release") != id.encode()
        or metadata.get(b"parcels:release-schema") != contract.version().encode()
        or file.metadata.num_rows != rows
    ):
        wrong(f"{AREAS} is of another release")
    for g in range(file.num_row_groups):
        group = file.metadata.row_group(g)
        chunks = [group.column(i) for i in range(group.num_columns)]
        if group.num_rows > schema.MAX_ROW_GROUP_ROWS or any(
            c.compression != "ZSTD" or not c.is_stats_set for c in chunks
        ):
            wrong(f"{AREAS} has a row group that a reader cannot prune")
    source = f"read_parquet({sql_text(path)}, hive_partitioning = false, file_row_number = true)"
    columns = f"country, kind, code, path, parcels, {', '.join(f'bbox.{c}' for c in CORNERS)}"
    differ, moved, named = con.execute(
        f"""WITH f AS MATERIALIZED (SELECT * FROM {source}),
        a AS (SELECT {columns} FROM f)
        SELECT (SELECT count(*) FROM (FROM a EXCEPT ALL FROM held))
                + (SELECT count(*) FROM (FROM held EXCEPT ALL FROM a)),
            (SELECT count(*) FROM (SELECT file_row_number AS n, row_number() OVER
                (ORDER BY country, kind, code, path) - 1 AS want FROM f) WHERE n <> want),
            (SELECT count(*) FROM (SELECT 1 FROM f GROUP BY country, kind, code
                HAVING count(DISTINCT coalesce(name, '')) > 1))"""
    ).fetchall()[0]
    if differ:
        wrong(f"{AREAS} differs from the data objects")
    if moved or named:
        wrong(f"{AREAS} is not in order, or an area has two names")
