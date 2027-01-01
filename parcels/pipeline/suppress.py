"""Suppress: take the parcels of a private list out of both profiles.

The list identifies protected people. It stays outside the repository, and neither a report
nor an error message repeats an entry.
"""

from __future__ import annotations

import csv
import json
import os
import re
from pathlib import Path

import pyarrow as pa
import pyarrow.parquet as pq

from .. import schema
from . import boundary, inspire
from .work import PipelineError, Report, Work, sql_text
from .write import TREES, restacked, write_partition

VARIABLE = "PARCELS_SUPPRESSION_LIST"
REPOSITORY = Path(__file__).resolve().parents[2]
HASH = re.compile(r"(?:owner/([A-Z0-9]+)/)?([0-9a-f]{16})")


def suppress(work: Work, path: str | Path | None = None) -> Report:
    """Apply the list at `path`, or at $PARCELS_SUPPRESSION_LIST, to normalised/ and full/.

    Without a list nothing changes and the report says so. Stacks are computed again over
    the parcels that stay, and the keys of those do not change. When a list was given and the
    stage fails, normalised/ is removed: it may hold the parcels the list names.
    """
    report = Report("suppress")
    try:
        listed = given_list(path)
        if listed is not None:
            return _apply(work, *listed, report)
    except BaseException:
        work.clear(TREES["public"])
        raise
    report.detail["applied"] = False
    report.warn(f"no suppression list: nothing was suppressed (set --list or {VARIABLE})")
    return report.save(work)


def _apply(work: Work, keys, owners, report: Report) -> Report:
    files = {
        profile: {
            d.name.partition("=")[2]: sorted(d.glob("part-*.parquet"))
            for d in sorted(work.path(tree).glob("country=*/region=*/jurisdiction=*"))
        }
        for profile, tree in TREES.items()
    }
    if not any(files.values()):
        raise PipelineError("nothing to suppress from: run write")
    if owners and set(files["public"]) - set(files["full"]):
        # The public profile lacks the names of people, who are the ones to protect.
        raise PipelineError("owner hashes need the full profile: run write with both profiles")

    report.counts = {
        "listedKeys": len(keys),
        "listedOwners": len(owners),
        "suppressed": 0,
        "unmatchedKeys": 0,
        "unmatchedOwners": 0,
    }
    # Later stages must not bring a suppressed row back from the intermediate files.
    work.clear("conformed", "stamped")
    found_keys, found_owners = set(), set()
    with work.scratch("suppress") as scratch, work.duckdb(scratch) as con:
        for code in sorted({c for tree in files.values() for c in tree}):
            here = [(p, files[p][code]) for p in TREES if code in files[p]]
            reference = files["full"].get(code) or files["public"][code]
            gone, matched = of_owners(con, code, reference, owners)
            found_owners |= matched
            for _, file in here:
                numbered, matched = of_numbers(con, file, keys)
                gone |= numbered
                found_keys |= matched
            if gone:
                report.add("suppressed", len(gone))
                for profile, file in here:
                    rewrite(con, file, profile, gone)
    report.counts["unmatchedKeys"] = len(keys - found_keys)
    report.counts["unmatchedOwners"] = len(owners - found_owners)
    if report.counts["unmatchedKeys"] or report.counts["unmatchedOwners"]:
        report.warn("some entries of the list match no parcel")
    report.detail["applied"] = True
    return report.save(work)


def given_list(path: str | Path | None = None) -> tuple[set[str], set] | None:
    """The entries of the list at `path` or at $PARCELS_SUPPRESSION_LIST; None without one."""
    path = path or os.environ.get(VARIABLE)
    if not path:
        return None
    path = Path(path).resolve()
    if path.is_relative_to(REPOSITORY):
        raise PipelineError("the suppression list lies inside the repository: move it out")
    return read_list(path)


def read_list(path: Path) -> tuple[set[str], set[tuple[str | None, str]]]:
    """Parcel keys, and owners as (jurisdiction or None, hash). The CSV has a header with
    the column `key`, the column `owner_hash`, or both."""
    try:
        with open(path, encoding="utf-8-sig", newline="") as f:
            reader = csv.DictReader(f)
            if not {"key", "owner_hash"} & set(reader.fieldnames or ()):
                raise PipelineError("the suppression list needs a column key or owner_hash")
            keys, owners = set(), set()
            for row in reader:
                if key := (row.get("key") or "").strip():
                    if key.count("/") < 2:
                        raise PipelineError(f"suppression list, line {reader.line_num}: no key")
                    keys.add(key)
                if owner := (row.get("owner_hash") or "").strip():
                    match = HASH.fullmatch(owner)
                    if not match:
                        raise PipelineError(f"suppression list, line {reader.line_num}: no hash")
                    owners.add((match[1], match[2]))
    except (OSError, UnicodeDecodeError, csv.Error) as e:
        raise PipelineError(f"the suppression list cannot be read: {type(e).__name__}") from None
    if not keys and not owners:
        raise PipelineError("the suppression list is empty")
    return keys, owners


def read(paths: list[Path]) -> str:
    return f"read_parquet([{', '.join(map(sql_text, paths))}], hive_partitioning = false)"


def of_numbers(
    con, paths: list[Path], keys: set[str], historical: set[str] | None = None
) -> tuple[set[str], set[str]]:
    """The keys of every row whose number the list names, in the files of one jurisdiction,
    and the entries that matched. All rows of a number may be the same person's."""
    entries = [(number, key) for key in sorted(keys) for number in schema.suppressed_numbers(key)]
    listed = pa.table(
        {
            "number": pa.array([e[0] for e in entries], pa.string()),
            "entry": pa.array([e[1] for e in entries], pa.string()),
        }
    )
    con.register("listed", listed)
    rows = con.execute(
        f"""SELECT f.key, l.entry FROM {read(paths)} f JOIN listed l
        ON concat(f.country, '/', f.jurisdiction, '/', f.parcel_id) = l.number"""
    ).fetchall()
    con.unregister("listed")
    if any("country=gb" in p.parts for p in paths) or any(k.startswith("gb/") for k in keys):
        by_number = {}
        for number, entry in entries:
            by_number.setdefault(number, set()).add(entry)
        for key, overlap in inspire.read(con, paths).items():
            numbers = overlap.numbers(key)
            for number in numbers & by_number.keys():
                rows.extend((key, entry) for entry in by_number[number])
                if historical is not None:
                    historical.update(numbers)
    return {r[0] for r in rows}, {r[1] for r in rows}


def of_owners(con, code: str, paths: list[Path], owners: set) -> tuple[set[str], set]:
    """The keys of the rows that name a listed owner, and the entries that matched."""
    if not owners:
        return set(), set()
    names = [n for n in ("owner_name", "owner_name_2") if n in pq.read_schema(paths[0]).names]
    hits, matched, gone = [], set(), set()
    for column in names:
        for (name,) in con.execute(
            f"SELECT DISTINCT {column} FROM {read(paths)} WHERE {column} IS NOT NULL"
        ).fetchall():
            digest = (schema.owner_key(code, name) or "").rpartition("/")[2]
            if entries := {(None, digest), (code, digest)} & owners:
                matched |= entries
                hits.append(name)
    con.register("hits", pa.table({"name": pa.array(hits, pa.string())}))
    for column in names:
        rows = con.execute(
            f"SELECT key FROM {read(paths)} SEMI JOIN hits ON {column} = hits.name"
        ).fetchall()
        gone |= {r[0] for r in rows}
    con.unregister("hits")
    return gone, matched


def owners_by_full(con, files: list[Path], trees: list[Path], owners: set) -> tuple[set[str], set]:
    """The keys in `files`, the public files of one jurisdiction, of the parcels that name a
    listed owner, and the entries that matched. The public profile lacks the names of people,
    so the full profile of the same harvest, in one of the work directories `trees`, answers."""
    place = Path(*files[0].parent.parts[-3:])
    code = place.name.partition("=")[2]
    label = place.as_posix()
    owners = {o for o in owners if o[0] in (None, code)}
    if not owners:
        return set(), set()
    for tree in trees:
        named = sorted((tree / TREES["full"] / place).glob("part-*.parquet"))
        if not named:
            continue
        missing = con.execute(
            f"SELECT count(*) FROM {read(files)} ANTI JOIN {read(named)} USING (key)"
        ).fetchall()[0][0]
        if missing or sources_of(named) != sources_of(files):
            raise PipelineError(f"{label}: the full profile is not that of the public files")
        gone, matched = of_owners(con, code, named, owners)
        con.register("found", pa.table({"key": pa.array(sorted(gone), pa.string())}))
        rows = con.execute(f"SELECT key FROM {read(files)} SEMI JOIN found USING (key)").fetchall()
        con.unregister("found")
        return {r[0] for r in rows}, matched
    raise PipelineError(f"owner hashes need the full profile of {label}")


def rewrite(con, paths: list[Path], profile: str, gone: set[str]) -> None:
    """Write the files of one jurisdiction again as one file, without the parcels of `gone`
    and with the stacks computed anew."""
    con.register("gone", pa.table({"key": pa.array(sorted(gone), pa.string())}))
    con.execute(
        f"""CREATE OR REPLACE TEMP VIEW stay AS
        {restacked(f"SELECT * FROM {read(paths)} ANTI JOIN gone USING (key)")}"""
    )
    target = paths[0].with_name("part-0.parquet")
    rows = write_partition(
        con, "stay", target, profile, sources_of(paths), boundaries=boundary.read(paths),
        overlaps=inspire.read(con, paths),
    )
    con.execute("DROP VIEW stay")
    con.unregister("gone")
    for path in paths:
        if path != target or not rows:
            path.unlink()
    if rows:
        return
    for directory in target.parents:
        if "=" not in directory.name or any(directory.iterdir()):
            break
        directory.rmdir()


def sources_of(paths: list[Path]) -> list[dict]:
    """The entries of `parcels:sources` of some files, each once."""
    found = {}
    for path in paths:
        for source in json.loads(pq.read_metadata(path).metadata[b"parcels:sources"]):
            found.setdefault(source["id"], source)
    return list(found.values())
