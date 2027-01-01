"""Publish: copy the release that a base's latest.json names to a bucket.

`latest.json` goes last, after the public address has answered as an importer needs. So a
reader never sees an address that does not work yet, and a stage that stops can run again.
"""

from __future__ import annotations

import hashlib
import os
import re
import shutil
from collections.abc import Mapping
from pathlib import Path
from typing import Any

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
    read_manifest,
    verify,
)
from .stores import read_stores
from .work import PipelineError, Report, Work, write_json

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


def upload(
    work: Work, base: Path, bucket: Bucket, given: Settings, web: Client, report: Report
) -> None:
    latest = read_latest(base)
    if latest is None:
        raise PipelineError(f"{base} holds no {LATEST}: run release")
    id, directory = latest["release"], base / latest["release"]
    with work.scratch("publish") as scratch, work.duckdb(scratch) as con:
        manifest = verify(con, directory, id, entry_of(latest))
    stores = read_stores(directory, manifest)
    before = remote_latest(bucket)
    _may_replace(before, latest)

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
        report.counts["deleted"] = bucket.delete(left)
    for path, entry in files:
        _send(bucket, f"{id}/{path}", directory / path, entry, report)
    _check_public(web, given.public, id, manifest, entry_of(latest))
    _send(bucket, LATEST, base / LATEST, digest(base / LATEST), report)
    report.detail |= {
        "release": id,
        "address": f"{given.public}/{id}",
        "replaced": before and before["release"],
        "withdrawn": latest["withdrawn"],
    }


def pull(
    work: Work,
    base: str | Path,
    release: str | None = None,
    *,
    environment: Mapping[str, str] | None = None,
    client: Any = None,
) -> Report:
    """Download the published release with its stores, so that `stores` can add to them.
    Stops when the current release is not `release`."""
    given = settings(os.environ if environment is None else environment)
    bucket = Bucket(client or connect(given), given.bucket)
    base = Path(base).resolve()
    latest = remote_latest(bucket)
    if latest is None:
        raise PipelineError("the bucket has no release")
    id = latest["release"]
    if release not in (None, id):
        raise PipelineError(f"the published release is {id} and not {release}")
    directory = download(bucket, base, latest)
    catalogue = bucket.read(f"{id}/{STORES}", LIMITS[MANIFEST])
    if catalogue is not None:
        for entry in parse(STORES, catalogue)["stores"]:
            bucket.download(f"{id}/{entry['path']}", directory / entry["path"])
        (directory / STORES).write_bytes(catalogue)
    write_json(base / LATEST, latest)
    manifest = read_manifest(directory, id, entry_of(latest))
    report = Report("pull", counts={"stores": len(read_stores(directory, manifest))})
    report.detail |= {"release": id, "directory": str(directory)}
    return report.save(work)


def download(bucket: Bucket, base: Path, latest: dict[str, Any]) -> Path:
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
    if before is None:
        return
    id = after["release"]
    if forgotten := sorted(set(before["withdrawn"]) - set(after["withdrawn"])):
        raise PipelineError(
            f"{LATEST} does not list the withdrawn {', '.join(forgotten)}: build the release "
            "with --replaces and the published one"
        )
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
