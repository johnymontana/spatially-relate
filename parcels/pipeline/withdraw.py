"""Withdraw: take suppressed parcels out of what is published.

The next release is the current one without the listed parcels. The pointer moves to it, and
every release that holds such a parcel is deleted from the bucket and from the local base.
The list identifies protected people: no report or message repeats an entry.
"""

from __future__ import annotations

import os
import shutil
from collections.abc import Iterable, Mapping
from pathlib import Path
from typing import Any

import pyarrow as pa

from ..schema import release as contract
from .bucket import Bucket, connect, settings
from .fetch import Client
from .publish import remote_latest, upload
from .release import (
    AREAS,
    LATEST,
    MANIFEST,
    NAMES,
    SOURCES,
    Terms,
    assemble,
    entry_of,
    next_id,
    parse,
    read_manifest,
    verify,
    write_latest,
)
from .suppress import given_list, of_numbers, owners_by_full, read, rewrite
from .work import PipelineError, Report, Work, sql_text, today


def withdraw(
    work: Work,
    base: str | Path,
    *,
    suppression: str | Path | None = None,
    full: Iterable[str | Path] = (),
    created: str | None = None,
    environment: Mapping[str, str] | None = None,
    client: Any = None,
    web: Client | None = None,
) -> Report:
    """Build, publish and point to a release without the listed parcels, then delete every
    release that holds one. Running it again finishes what a stop left undone.

    `full` names the work directories whose full/ holds the owner names of the current
    release. They are needed for a list with owner hashes. Unlike `publish`, the stage fails
    when a variable is missing: a takedown that did nothing must not look done.
    """
    given = settings(os.environ if environment is None else environment)
    listed = given_list(suppression)
    if listed is None:
        raise PipelineError("give the suppression list with --list")
    keys, owners = listed
    bucket = Bucket(client or connect(given), given.bucket)
    base = Path(base).resolve()
    report = Report("withdraw")
    before = remote_latest(bucket)
    if before is None:
        raise PipelineError("the bucket has no release")
    current = before["release"]
    gone_before = set(before["withdrawn"])

    with work.scratch("withdraw") as scratch, work.duckdb(scratch) as con:
        directory = _local(bucket, base, before)
        manifest = verify(con, directory, current, entry_of(before))
        places: dict[str, list[str]] = {}
        for o in manifest["objects"]:
            places.setdefault(o["path"].rpartition("/")[0], []).append(o["path"])
        gone, numbers, found_keys, found_owners = {}, set(keys), set(), set()
        trees = [Path(f) for f in full]
        for place, paths in places.items():
            files = [directory / p for p in paths]
            drop, matched = of_numbers(con, files, keys)
            found_keys |= matched
            named, matched = owners_by_full(con, files, trees, owners)
            found_owners |= matched
            if named:
                numbers |= _numbers(con, files, named)
                drop |= named
            if drop:
                gone[place] = drop
        others = {i for i in bucket.directories() if contract.is_release_id(i)}
        others -= {current, *gone_before}
        doomed = {i for i in others if _holds(con, bucket, i, numbers, scratch / "older")}
        kept = others - doomed
        doomed |= {current} if gone else set()
        withdrawn = gone_before | doomed
        removed = sum(map(len, gone.values()))
        if removed == manifest["totals"]["rows"]:
            # A release holds at least one parcel, so there is no next one to point to.
            raise PipelineError(
                f"the list names every parcel of {current}, and a release cannot be empty. "
                f"Nothing was changed and the parcels are still published: delete {LATEST} and "
                f"then {', '.join(f'{i}/' for i in sorted(doomed))} from the bucket by hand"
            )
        if gone:
            id = next_id(created or today(), [current, *withdrawn])
            if (base / id).exists():
                shutil.rmtree(base / id)  # of an earlier run that did not reach the pointer
            _build(work, con, base, directory, id, created or today(), places, gone, withdrawn)
        else:
            id = current
            write_latest(base, id, entry_of(before), withdrawn)

    upload(work, base, bucket, given, web or Client(), report)
    sent = report.counts
    deleted = 0
    for id in sorted(withdrawn):
        # The manifest first: a reader of a deleted release then finds no manifest.
        deleted += bucket.delete(
            sorted(bucket.keys(f"{id}/"), key=lambda k, id=id: k != f"{id}/{MANIFEST}")
        )
        shutil.rmtree(base / id, ignore_errors=True)
    report.counts = {
        "listedKeys": len(keys),
        "listedOwners": len(owners),
        "unmatchedKeys": len(keys - found_keys),
        "unmatchedOwners": len(owners - found_owners),
        "parcelsRemoved": removed,
        "releasesDeleted": len(doomed),
        "objectsDeleted": deleted + sent["deleted"],
        "sent": sent["sent"],
    }
    if gone:
        report.warn("the new release has no prebuilt stores: build them again")
    if report.counts["unmatchedKeys"] or report.counts["unmatchedOwners"]:
        report.warn("some entries of the list match no parcel of the current release")
    if owners and kept:
        report.warn(
            f"{', '.join(sorted(kept))}: not searched by owner, because a release has no names "
            "of people. Only the numbers listed or found in the current release were looked for: "
            "list the keys of parcels that an owner had earlier"
        )
    if doomed:
        report.warn("caches may hold deleted objects for a day: purge them at the host")
        report.warn("tell whoever keeps a mirror to delete the withdrawn releases")
    return report.save(work)


def _local(bucket: Bucket, base: Path, latest: dict[str, Any]) -> Path:
    """The current release under `base`, downloaded when it is not there."""
    id, entry = latest["release"], entry_of(latest)
    directory = base / id
    if directory.exists():
        return directory
    partial = base / f".{id}.download"
    shutil.rmtree(partial, ignore_errors=True)
    try:
        bucket.download(f"{id}/{MANIFEST}", partial / MANIFEST)
        manifest = read_manifest(partial, id, entry)
        paths = [o["path"] for o in manifest["objects"]]
        for path in [*paths, *(f["path"] for f in manifest["files"].values())]:
            bucket.download(f"{id}/{path}", partial / path)
        os.replace(partial, directory)
    finally:
        shutil.rmtree(partial, ignore_errors=True)
    return directory


def _numbers(con, files: list[Path], keys: set[str]) -> set[str]:
    """The numbers of some parcels, in the form of a list entry."""
    con.register("found", pa.table({"key": pa.array(sorted(keys), pa.string())}))
    rows = con.execute(
        f"""SELECT DISTINCT concat(country, '/', jurisdiction, '/', parcel_id)
        FROM {read(files)} SEMI JOIN found USING (key)"""
    ).fetchall()
    con.unregister("found")
    return {r[0] for r in rows}


def _holds(con, bucket: Bucket, id: str, numbers: set[str], scratch: Path) -> bool:
    """Whether a release of the bucket has a parcel with one of `numbers`. It goes by the
    objects and not by a manifest, which an upload that stopped lacks."""
    places = {tuple(n.split("/")[:2]) for n in numbers}
    for key in bucket.keys(f"{id}/"):
        parts = dict(p.split("=", 1) for p in key.split("/") if "=" in p)
        if not key.endswith(".parquet") or (
            (parts.get("country"), parts.get("jurisdiction")) not in places
        ):
            continue
        path = scratch / "object.parquet"
        bucket.download(key, path)
        if of_numbers(con, [path], numbers)[0]:
            return True
    return False


def _build(work, con, base, directory, id, created, places, gone, withdrawn) -> None:
    """The release `id`: the one in `directory` without the parcels of `gone`."""
    document = parse(SOURCES, (directory / SOURCES).read_bytes())
    terms = {
        s["id"]: Terms(
            s["coverage"]["country"], s["coverage"]["region"], s["url"], s["license_text"]
        )
        for s in document["sources"]
    }
    source = f"read_parquet({sql_text(directory / AREAS)}, hive_partitioning = false)"
    names = (
        con.sql(f"SELECT DISTINCT country, kind, code, name FROM {source} WHERE name IS NOT NULL")
        .to_arrow_table()
        .cast(NAMES)
    )

    def fill(target: Path) -> None:
        for place, paths in places.items():
            for path in paths:
                (target / path).parent.mkdir(parents=True, exist_ok=True)
                shutil.copyfile(directory / path, target / path)
            if place in gone:
                rewrite(con, [target / p for p in paths], "public", gone[place])
        for empty in target.glob("share-alike/*"):
            if not any(empty.iterdir()):
                empty.rmdir()

    # Preserve an older build's disclosure, including the absence of one.
    permissions = parse(MANIFEST, (directory / MANIFEST).read_bytes()).get("gate")
    assemble(work, con, base, id, created, fill, terms, names, withdrawn, permissions=permissions)
