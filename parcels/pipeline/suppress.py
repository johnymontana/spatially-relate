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
from .work import PipelineError, Report, Work, sql_text
from .write import TREES, write_partition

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
            p.parent.name.partition("=")[2]: p
            for p in sorted(
                work.path(tree).glob("country=*/region=*/jurisdiction=*/part-*.parquet")
            )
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
        "repeatsLeft": 0,
    }
    # Later stages must not bring a suppressed row back from the intermediate files.
    work.clear("conformed", "stamped")
    found_keys, found_owners = set(), set()
    with work.scratch("suppress") as scratch, work.duckdb(scratch) as con:
        for code in sorted({c for tree in files.values() for c in tree}):
            here = [(p, files[p][code]) for p in TREES if code in files[p]]
            reference = files["full"].get(code) or files["public"][code]
            gone, matched = parcels_to_drop(con, code, reference, keys, owners)
            found_owners |= matched
            if not gone:
                continue
            con.register("gone", pa.table({"key": pa.array(sorted(gone), pa.string())}))
            left = con.execute(
                f"""WITH f AS (SELECT key, parcel_id FROM {read(reference)})
                SELECT count(*) FROM f ANTI JOIN gone USING (key)
                WHERE parcel_id IN (SELECT parcel_id FROM f SEMI JOIN gone USING (key))"""
            ).fetchall()[0][0]
            report.add("repeatsLeft", left)
            report.add("suppressed", len(gone))
            found_keys |= gone & keys
            for profile, file in here:
                rewrite(con, file, profile)
            con.unregister("gone")
    report.counts["unmatchedKeys"] = len(keys - found_keys)
    report.counts["unmatchedOwners"] = len(owners - found_owners)
    if report.counts["repeatsLeft"]:
        report.warn("a suppressed parcel shares its number with parcels that stay: look at them")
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


def read(path: Path) -> str:
    return f"read_parquet({sql_text(path)}, hive_partitioning = false)"


def parcels_to_drop(con, code: str, path: Path, keys, owners) -> tuple[set[str], set]:
    """The keys to drop from one jurisdiction, and the owner entries that matched."""
    con.register("listed", pa.table({"key": pa.array(sorted(keys), pa.string())}))
    rows = con.execute(f"SELECT key FROM {read(path)} SEMI JOIN listed USING (key)").fetchall()
    con.unregister("listed")
    gone = {r[0] for r in rows}
    matched = set()
    if owners:
        names = [n for n in ("owner_name", "owner_name_2") if n in pq.read_schema(path).names]
        hits = []
        for column in names:
            for (name,) in con.execute(
                f"SELECT DISTINCT {column} FROM {read(path)} WHERE {column} IS NOT NULL"
            ).fetchall():
                digest = (schema.owner_key(code, name) or "").rpartition("/")[2]
                entries = {(None, digest), (code, digest)} & owners
                if entries:
                    matched |= entries
                    hits.append(name)
        con.register("hits", pa.table({"name": pa.array(hits, pa.string())}))
        for column in names:
            rows = con.execute(
                f"SELECT key FROM {read(path)} SEMI JOIN hits ON {column} = hits.name"
            ).fetchall()
            gone |= {r[0] for r in rows}
        con.unregister("hits")
    return gone, matched


def rewrite(con, path: Path, profile: str) -> None:
    """Write one file again without the parcels of `gone`, its stacks computed anew."""
    metadata = pq.read_metadata(path).metadata
    con.execute(
        f"""CREATE OR REPLACE TEMP VIEW stay AS
        WITH s AS (SELECT * FROM {read(path)} ANTI JOIN gone USING (key)),
        n AS (SELECT stack_id, count(*)::INTEGER AS size, min(key) AS lead FROM s
              WHERE stack_id IS NOT NULL GROUP BY stack_id HAVING count(*) > 1)
        SELECT s.* REPLACE (n.stack_id AS stack_id, coalesce(n.size, 1) AS stack_size,
            coalesce(s.key = n.lead, TRUE) AS stack_lead)
        FROM s LEFT JOIN n ON s.stack_id = n.stack_id"""
    )
    sources = read_sources(metadata)
    if not write_partition(con, "stay", path, profile, sources):
        path.unlink()
        for directory in path.parents:
            if directory.name in TREES.values() or any(directory.iterdir()):
                break
            directory.rmdir()
    con.execute("DROP VIEW stay")


def read_sources(metadata: dict[bytes, bytes]) -> list[dict]:
    return json.loads(metadata[b"parcels:sources"])
