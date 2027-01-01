"""Publish: copy the release that a base's latest.json names to a bucket.

`latest.json` goes last, after the public address has answered as an importer needs. So a
reader never sees an address that does not work yet, and a stage that stops can run again.
"""

from __future__ import annotations

import hashlib
import os
import re
from collections.abc import Mapping
from pathlib import Path
from typing import Any

from ..schema import release as contract
from .bucket import Bucket, Settings, connect, missing, settings
from .fetch import Client
from .release import (
    LATEST,
    LIMITS,
    MANIFEST,
    STORES,
    digest,
    entry_of,
    parse,
    read_latest,
    verify,
    write_latest,
)
from .stores import read_stores
from .work import PipelineError, Report, Work

KINDS = {
    ".parquet": "application/vnd.apache.parquet",
    ".json": "application/json",
    ".md": "text/markdown; charset=utf-8",
    ".gz": "application/gzip",
}
#: A longer time would keep a deleted object alive in caches. `no-transform` keeps a host from
#: compressing what an importer reads by ranges.
POINTER = "public, max-age=60, no-transform"
FIXED = "public, max-age=86400, no-transform"


def publish(
    work: Work,
    base: str | Path,
    *,
    environment: Mapping[str, str] | None = None,
    client: Any = None,
    web: Client | None = None,
) -> Report:
    """Upload the current release of `base`, its stores included, and then move the pointer.

    With a variable missing nothing is done and the report says which. `client` stands in for
    the boto3 client and `web` for the client that reads the public address.
    """
    environment = os.environ if environment is None else environment
    report = Report("publish")
    if absent := missing(environment):
        report.detail |= {"skipped": True, "missing": absent}
        report.warn(f"nothing was published: not set: {', '.join(absent)}")
        return report.save(work)
    given = settings(environment)
    bucket = Bucket(client or connect(given), given.bucket)
    upload(work, Path(base).resolve(), bucket, given, web or Client(), report)
    report.detail["skipped"] = False
    return report.save(work)


def remote_latest(bucket: Bucket) -> dict[str, Any] | None:
    data = bucket.read(LATEST, LIMITS[LATEST])
    return None if data is None else parse(LATEST, data)


STORE_LIMIT = 16_000_000


def publish_stores(
    bucket: Bucket, directory: Path, manifest: dict, current: dict, previous: bytes | None,
    selection: set[str],
) -> None:
    """Add one protected batch. Do not rewrite the release pointer or parcel objects."""
    release = current["release"]
    key = f"{release}/{STORES}"

    def unchanged():
        if remote_latest(bucket) != current or bucket.read(key, STORE_LIMIT) != previous:
            raise PipelineError("release or store catalogue changed during the batch")

    data = (directory / STORES).read_bytes()
    if len(data) > STORE_LIMIT:
        raise PipelineError("store catalogue is too large")
    entries = read_stores(directory, manifest)
    if not selection or not selection <= {e["area"] for e in entries}:
        raise PipelineError("missing selected store")
    prior = parse(STORES, previous) if previous is not None else {"release": release, "stores": []}
    if not release or manifest["release"] != release or prior["release"] != release:
        raise PipelineError("wrong release for store batch")
    if [e for e in entries if e["area"] not in selection] != [
        e for e in prior["stores"] if e["area"] not in selection
    ]:
        raise PipelineError("store batch changed an unselected area")
    unchanged()
    for entry in entries:
        if entry["area"] in selection:
            path = entry["path"]
            archive = f"{release}/{path}"
            if not bucket.matches(archive, entry):
                bucket.put(archive, directory / path, entry, KINDS[".gz"], FIXED)
                if not bucket.matches(archive, entry):
                    raise PipelineError("missing uploaded store")
    unchanged()
    bucket.put(key, directory / STORES, digest(directory / STORES), KINDS[".json"], POINTER)
    if remote_latest(bucket) != current or bucket.read(key, STORE_LIMIT) != data:
        raise PipelineError("could not confirm the store catalogue")


def upload(
    work: Work, base: Path, bucket: Bucket, given: Settings, web: Client, report: Report,
    *, withdraw_from: dict | None = None,
) -> None:
    latest = read_latest(base)
    if latest is None:
        raise PipelineError(f"{base} holds no {LATEST}: run release")
    before = remote_latest(bucket)
    if withdraw_from is not None and before != withdraw_from:
        raise PipelineError("release changed during withdrawal")
    if latest["release"] is None:
        if withdraw_from is None or withdraw_from["release"] is None:
            raise PipelineError("No current release to publish")
        if not {withdraw_from["release"], *withdraw_from["withdrawn"]} <= set(latest["withdrawn"]):
            raise PipelineError("empty pointer would forget a release")
        report.counts = {"files": 1, "sent": 0, "alreadyThere": 0, "deleted": 0}
        _commit(base, bucket, given, report, before, latest)
        return
    id, directory = latest["release"], base / latest["release"]
    with work.scratch("publish") as scratch, work.duckdb(scratch) as con:
        manifest = verify(con, directory, id, entry_of(latest))
    stores = read_stores(directory, manifest)
    _may_replace(before, latest)
    previous = before["release"] if before else None
    if previous != id:
        # A failed promotion can leave a complete manifest between the
        # current and proposed IDs. Retire all older release prefixes.
        old = {i for i in bucket.directories() if contract.is_release_id(i) and i < id}
        if previous:
            old.add(previous)
        latest = write_latest(base, id, entry_of(latest), [*latest["withdrawn"], *old])
    elif withdraw_from is None and set(latest["withdrawn"]) != set(before["withdrawn"]):
        raise PipelineError("a store update cannot withdraw an unrelated release")

    files = [(o["path"], o) for o in manifest["objects"]]
    files += [(s["path"], s) for s in stores]
    files += [(f["path"], f) for f in _small(manifest)]
    files.append((MANIFEST, digest(directory / MANIFEST)))
    if stores or (directory / STORES).is_file():
        files.append((STORES, digest(directory / STORES)))
    report.counts = {"files": len(files) + 1, "sent": 0, "alreadyThere": 0, "deleted": 0}
    if before is None or before["release"] != id:
        # What an upload that stopped left under this id. No pointer has named it.
        wanted = {f"{id}/{path}" for path, _ in files}
        left = [k for k in bucket.keys(f"{id}/") if k not in wanted]
        report.counts["deleted"] = _discard(bucket, id, left, before)
    for path, entry in files:
        _send(bucket, f"{id}/{path}", directory / path, entry, report)
    _check_public(web, given.public, id, manifest, entry_of(latest))
    _commit(base, bucket, given, report, before, latest)


def _commit(base, bucket, given, report, before, latest):
    """Switch the pointer last. Its durable withdrawal list is also the retry queue."""
    if remote_latest(bucket) != before or read_latest(base) != latest:
        raise PipelineError("release changed before the pointer switch")
    _send(bucket, LATEST, base / LATEST, digest(base / LATEST), report)
    if remote_latest(bucket) != latest:
        raise PipelineError("could not confirm the new release pointer")
    id = latest["release"]
    report.add("deleted", retire(bucket, latest))
    report.detail |= {
        "release": id,
        "address": f"{given.public}/{id}" if id else None,
        "replaced": before and before["release"],
        "withdrawn": latest["withdrawn"],
    }


def retire(bucket: Bucket, latest: dict) -> int:
    """Remove entire withdrawn prefixes, including stores. Never remove an active edition."""
    deleted = 0
    pending = set(latest["withdrawn"]).intersection(bucket.directories())
    for id in sorted(pending):
        keys = sorted(bucket.keys(f"{id}/"), key=lambda k: k != f"{id}/{MANIFEST}")
        deleted += _discard(bucket, id, keys, latest)
    return deleted


def _discard(bucket: Bucket, id: str, keys: list[str], expected: dict | None) -> int:
    """Check the complete listing and re-read the pointer after pagination."""
    if not contract.is_release_id(id) or any(not k.startswith(f"{id}/") for k in keys):
        raise PipelineError("bucket listed an object outside the expected release")
    if (expected and expected["release"] == id) or remote_latest(bucket) != expected:
        raise PipelineError("release changed during cleanup")
    return bucket.delete(keys)


def _small(manifest: dict[str, Any]) -> list[dict[str, Any]]:
    order = ("areas", "sources", "attribution")
    return [manifest["files"][name] for name in order]


def _send(bucket: Bucket, key: str, path: Path, entry: dict[str, Any], report: Report) -> None:
    cache = POINTER if path.name in (LATEST, STORES) else FIXED
    sent = bucket.put(key, path, entry, KINDS[path.suffix], cache)
    report.add("sent" if sent else "alreadyThere")


def _may_replace(before: dict[str, Any] | None, after: dict[str, Any]) -> None:
    """Whether the published pointer may become `after`: ids only go forward, no id is used
    twice, and no withdrawn id is forgotten."""
    id = after["release"]
    if (before is None or before["release"] != id) and id <= max(after["withdrawn"], default=""):
        raise PipelineError("a release must be newer than all withdrawn ids")
    if before is None:
        return
    if forgotten := sorted(set(before["withdrawn"]) - set(after["withdrawn"])):
        raise PipelineError(
            f"{LATEST} does not list the withdrawn {', '.join(forgotten)}: build the release "
            "with --replaces and the published one"
        )
    if before["release"] is None:
        return
    if id < before["release"]:
        raise PipelineError(f"{id} is older than the published {before['release']}")
    if id == before["release"] and entry_of(after) != entry_of(before):
        raise PipelineError(f"{id} is published with other content: build a new release")


def _check_public(
    web: Client, public: str, id: str, manifest: dict[str, Any], entry: dict[str, Any]
) -> None:
    """Whether the public address gives the manifest whole and a data object by ranges."""

    def wrong(what: str):
        raise PipelineError(f"the public address {what}. {LATEST} was not changed")

    response = web.send("GET", f"{public}/{id}/{MANIFEST}")
    try:
        data = response.body.read(entry["bytes"] + 1) if response.status == 200 else b""
    finally:
        response.close()
    if response.status != 200:
        wrong(f"answers {response.status} for {MANIFEST}")
    if hashlib.sha256(data).hexdigest() != entry["sha256"]:
        wrong(f"gives another {MANIFEST}")
    first = manifest["objects"][0]
    url = f"{public}/{id}/{first['path']}"
    response = web.send("GET", url, {"Range": "bytes=0-3"})
    try:
        data = response.body.read(5) if response.status == 206 else b""
    finally:
        response.close()
    if data != b"PAR1" or response.headers.get("content-range") != f"bytes 0-3/{first['bytes']}":
        wrong("does not answer a range request for a data object")
    if response.headers.get("content-encoding", "identity") != "identity":
        wrong("compresses data objects")
    if not re.fullmatch(r'"[^"]+"', response.headers.get("etag", "")):
        wrong("gives no strong ETag")
