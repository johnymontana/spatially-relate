"""Probe and fetch: whether a source changed, and its files under raw/<source id>/.

Requests go one at a time, with a pause after each and a wait that doubles after an error.
An unchanged file costs one conditional request, and a broken download goes on from where
it stopped.
"""

from __future__ import annotations

import email.utils
import hashlib
import http.client
import http.cookiejar
import json
import os
import shutil
import tempfile
import time
import urllib.error
import urllib.parse
import urllib.request
from collections.abc import Callable
from dataclasses import dataclass, field
from functools import partial
from pathlib import Path
from typing import Any, BinaryIO

from .gdal import SUFFIXES
from .record import Record, load
from .state import local_path, read_state, write_state
from .work import PipelineError, Report, Work, read_json, today, write_json

USER_AGENT = "spatially-relate-parcels/0.1"
CHUNK = 1 << 20
BUSY = (408, 429, 500, 502, 503, 504)


@dataclass
class Response:
    """An HTTP response whatever its status. `headers` has lower-case names."""

    status: int
    headers: dict[str, str]
    body: BinaryIO

    def close(self) -> None:
        self.body.close()


#: Sends one request: method, URL and headers in, response out. OSError when the host
#: cannot be reached. Tests pass their own.
Transport = Callable[[str, str, dict[str, str]], Response]


class _Redirect(urllib.request.HTTPRedirectHandler):
    """Keep a metadata probe a HEAD even after a redirect. urllib otherwise changes it to GET."""

    def redirect_request(self, req, fp, code, msg, headers, newurl):
        target = urllib.parse.urlsplit(newurl)
        if (
            target.scheme not in ("http", "https")
            or target.username is not None
            or (req.type == "https" and target.scheme != "https")
        ):
            return None
        request = super().redirect_request(req, fp, code, msg, headers, newurl)
        request.method = req.get_method()
        return request


def _opener() -> urllib.request.OpenerDirector:
    # Host-only cookies stay on that host. urllib keeps Cookie out of the headers
    # it forwards on redirects and asks the jar again for the destination URL.
    policy = http.cookiejar.DefaultCookiePolicy(
        strict_ns_domain=http.cookiejar.DefaultCookiePolicy.DomainStrictNonDomain
    )
    cookies = http.cookiejar.CookieJar(policy)
    return urllib.request.build_opener(_Redirect(), urllib.request.HTTPCookieProcessor(cookies))


def urllib_transport(method: str, url: str, headers: dict[str, str], *, opener=None) -> Response:
    request = urllib.request.Request(url, method=method, headers=headers)
    try:
        got = (opener or _opener()).open(request, timeout=120)
    except urllib.error.HTTPError as e:
        got = e
    return Response(got.status, {k.lower(): v for k, v in got.headers.items()}, got)


@dataclass
class _Download:
    """An HTTP file fetched in this session, and the records that have used it."""

    path: Path
    entry: dict[str, Any]
    retrieved: str
    readers: set[Path]


@dataclass
class Client:
    """A transport with manners: a pause after each request and a wait after an error."""

    transport: Transport = field(
        default_factory=lambda: partial(urllib_transport, opener=_opener())
    )
    delay: float = 1.0
    retries: int = 4
    sleep: Callable[[float], None] = time.sleep
    _downloads: dict[tuple[Path, str], _Download] = field(
        default_factory=dict, init=False, repr=False
    )

    def send(self, method: str, url: str, headers: dict[str, str] | None = None) -> Response:
        headers = {"User-Agent": USER_AGENT, "Accept-Encoding": "identity"} | (headers or {})
        for attempt in range(self.retries + 1):
            try:
                response = self.transport(method, url, headers)
            except OSError as e:
                wait, failure = None, e
            else:
                if response.status not in BUSY or attempt == self.retries:
                    return response
                wait, failure = _retry_after(response.headers), None
                response.close()
            if attempt == self.retries:
                raise PipelineError(f"{_host(url)} cannot be reached: {type(failure).__name__}")
            self.backoff(attempt, wait)
        raise AssertionError

    def backoff(self, attempt: int, wait: float | None = None) -> None:
        self.sleep(min(300.0, wait if wait is not None else max(self.delay, 1.0) * 2**attempt))

    def pause(self) -> None:
        self.sleep(self.delay)

    def json(self, url: str, params: dict[str, Any]) -> dict[str, Any]:
        """A JSON document of an ArcGIS server, which reports errors with status 200."""
        full = f"{url}?{urllib.parse.urlencode(params)}"
        for attempt in range(self.retries + 1):
            response = self.send("GET", full)
            try:
                if response.status != 200:
                    raise PipelineError(f"{_host(url)} answered {response.status}")
                value = json.loads(response.body.read())
            except (OSError, ValueError) as e:  # a cut body, or an HTML error page
                value = {"error": {"code": 500, "message": f"not JSON: {type(e).__name__}"}}
            finally:
                response.close()
            self.pause()
            error = value.get("error") if isinstance(value, dict) else {"message": "not an object"}
            if not error:
                return value
            if error.get("code") not in BUSY or attempt == self.retries:
                raise PipelineError(f"{_host(url)}: {error.get('message')} ({error.get('code')})")
            self.backoff(attempt)
        raise AssertionError


# --- probe ---------------------------------------------------------------------------------


def probe(record: str | Path | Record, work: Work, client: Client | None = None) -> Report:
    """Whether the source can be reached, and whether it changed since the last fetch.

    `changed` is null when the source says nothing to compare. No file is downloaded.
    """
    record = record if isinstance(record, Record) else load(record)
    client = client or Client()
    state = read_state(record, work)
    known = {(f["part"], f["url"]): f for f in (state or {}).get("files", ())}
    report = Report("probe", record.id)
    files, changes = [], []
    refused = set()

    def visit(code, url):
        host = _host(url)
        try:
            if host in refused:
                raise PipelineError(f"{host}: no further requests after a refusal")
            return {"part": code, "reachable": True, **_probe_one(record, code, url, client)}
        except PipelineError as e:
            if isinstance(e, _Refused):
                refused.add(host)
            return {"part": code, "reachable": False, "error": str(e)}

    current = dict(record.parts)
    for code, url in current.items():
        found = visit(code, url)
        files.append(found)
        if not found["reachable"]:
            report.warn(found["error"])
            continue
        before = known.get((code, url))
        found["changed"] = True if before is None else _changed(before, found)
        changes.append(found["changed"])

    # Ask for the next vintage only where it changes the HTTP URL. A new
    # vintage may have different terms or fields. Never fetch it on discovery.
    year = record.access.get("year")
    if record.access["protocol"] == "http" and year and year < 2999:
        next_files = []
        for code, url in record.parts_of(year + 1):
            if url == current[code]:
                continue
            if urllib.parse.urlsplit(url).netloc != urllib.parse.urlsplit(current[code]).netloc:
                raise PipelineError(f"{record.id}: a year must not change the host")
            next_files.append(visit(code, url))
        if next_files:
            report.detail["nextVintage"] = {
                "year": year + 1,
                "reachable": all(f["reachable"] for f in next_files),
                "files": next_files,
            }
    report.add("files", len(files))
    report.add("unreachable", sum(not f["reachable"] for f in files))
    changed = True if True in changes else None if None in changes or not changes else False
    report.detail |= {
        "reachable": not report.counts["unreachable"],
        "changed": changed,
        "fetched": (state or {}).get("retrieved"),
        "files": files,
    }
    return report.save(work)


class _Refused(PipelineError):
    """A host has refused access. Do not try another method or another part there."""


def _probe_one(record: Record, code: str | None, url: str, client: Client) -> dict[str, Any]:
    protocol = record.access["protocol"]
    if protocol == "file":
        path = local_path(record, url)
        if not path.exists():
            raise PipelineError(f"{path} does not exist")
        return {"sha256": _digest(path)}
    if protocol == "esri":
        return Layer.read(record, url, client).properties(record.srs(code))
    response = client.send("HEAD", url)
    response.close()
    if response.status in (404, 405, 501):  # a server that does not answer HEAD
        client.pause()
        response = client.send("GET", url, {"Range": "bytes=0-0"})
        response.close()
    client.pause()
    if response.status in (401, 403):
        raise _Refused(f"{_host(url)} answered {response.status}")
    if response.status not in (200, 206):
        raise PipelineError(f"{_host(url)} answered {response.status}")
    return _validators(response)


def _changed(before: dict[str, Any], now: dict[str, Any]) -> bool | None:
    """The strongest evidence both sides have, or None when they share none."""
    for name in ("count", "where", "srs"):
        if name in now and before.get(name) != now[name]:
            return True
    for name in ("sha256", "etag", "last_modified", "last_edit"):
        if before.get(name) is not None and now.get(name) is not None:
            return before[name] != now[name]
    if before.get("bytes") is not None and now.get("bytes") is not None:
        return True if before["bytes"] != now["bytes"] else None
    return None


def _validators(response: Response) -> dict[str, Any]:
    """ETag, Last-Modified and the size of the whole file, where the server gives them."""
    headers = response.headers
    size = headers.get("content-length")
    if response.status == 206:
        size = headers.get("content-range", "").rpartition("/")[2]
    found = {"etag": headers.get("etag"), "last_modified": headers.get("last-modified")}
    return found | {"bytes": int(size) if size and size.isdigit() else None}


# --- fetch ---------------------------------------------------------------------------------


def fetch(record: str | Path | Record, work: Work, client: Client | None = None) -> Report:
    """Download what changed. `retrieved` stays the date of the download when the source
    answers that nothing did."""
    record = record if isinstance(record, Record) else load(record)
    client = client or Client()
    state = read_state(record, work) or {}
    known = {(f["part"], f["url"]): f for f in state.get("files", ())}
    report = Report("fetch", record.id)
    report.counts = {"files": 0, "downloaded": 0, "unchanged": 0, "resumed": 0}
    protocol = record.access["protocol"]
    files, changed = [], []
    for code, url in record.parts:
        before = known.get((code, url))
        name = "data" if code is None else code
        retrieved, shared = today(), False
        if protocol == "file":
            entry = {"path": None} | _probe_one(record, code, url, client)
            new = before is None or before.get("sha256") != entry["sha256"]
        elif protocol == "esri":
            entry, new = _fetch_layer(record, url, code, before, work, client, report)
        else:
            target = work.dir("raw", record.id) / f"{name}{_suffix(url, record.access['format'])}"
            key = (work.root, url)
            previous = client._downloads.get(key)
            if previous and target not in previous.readers and _reuse(previous, target):
                entry = previous.entry | {"path": target.name}
                previous.readers.add(target)
                for suffix in (".partial", ".partial.json"):
                    (target.parent / f"{name}{suffix}").unlink(missing_ok=True)
                retrieved, shared = previous.retrieved, True
                new = before is None or before.get("sha256") != entry["sha256"]
            else:
                # Repeating a fetch for the same record still revalidates it.
                entry, new = _fetch_file(record, url, name, before, work, client, report)
                source = target.parent / entry["path"]
                client._downloads[key] = _Download(
                    source, entry, retrieved if new else state["retrieved"], {source}
                )
        files.append({"part": code, "url": url, **entry})
        report.add("files")
        report.add("shared" if shared else "downloaded" if new else "unchanged")
        if new:
            changed.append(retrieved)
    retrieved = max(changed) if changed else state["retrieved"]
    # Written last: a fetch that stops half-way leaves the earlier state in place.
    write_state(
        record, work, {"id": record.id, "retrieved": retrieved, "checked": today(), "files": files}
    )
    report.detail |= {"retrieved": retrieved, "changed": bool(changed)}
    return report.save(work)


def _reuse(download: _Download, target: Path) -> bool:
    """Materialise a completed file under another record's own name.

    The old source path may have been reused for another URL. Compare the
    digest before publishing the link or copy. Future fetches replace paths
    atomically so a new vintage leaves other records' bytes alone.
    """
    source = download.path
    if source.is_symlink() or not source.is_file():
        return False
    with tempfile.TemporaryDirectory(dir=target.parent) as directory:
        staged = Path(directory) / target.name
        try:
            os.link(source, staged)
        except OSError:
            shutil.copyfile(source, staged)
        if _digest(staged) != download.entry["sha256"]:
            return False
        os.replace(staged, target)
    return True


def _fetch_file(record, url, name, before, work, client, report) -> tuple[dict[str, Any], bool]:
    directory = work.dir("raw", record.id)
    conditions = {}
    if before and (directory / before["path"]).is_file():
        if before.get("etag"):
            conditions["If-None-Match"] = before["etag"]
        elif before.get("last_modified"):
            conditions["If-Modified-Since"] = before["last_modified"]
    partial, note = directory / f"{name}.partial", directory / f"{name}.partial.json"
    for attempt in range(client.retries + 1):
        begun = read_json(note) if partial.is_file() else None
        headers = dict(conditions)
        if begun and begun["url"] == url and partial.stat().st_size:
            headers = {"Range": f"bytes={partial.stat().st_size}-", "If-Range": begun["validator"]}
        response = client.send("GET", url, headers)
        try:
            if response.status == 304 and conditions:
                entry = {k: v for k, v in before.items() if k not in ("part", "url")}
                return entry, False
            if response.status == 416:
                partial.unlink(missing_ok=True)
                continue
            if response.status not in (200, 206):
                raise PipelineError(f"{_host(url)} answered {response.status}")
            found = _validators(response)
            start = 0
            if response.status == 206:
                start = partial.stat().st_size if "Range" in headers else -1
                if response.headers.get("content-range", "").split("-")[0] != f"bytes {start}":
                    raise PipelineError(f"{_host(url)} sent another range than asked for")
                report.add("resumed")
            validator = _strong(found, response.headers.get("date"))
            if validator:
                write_json(note, {"url": url, "validator": validator})
            else:
                note.unlink(missing_ok=True)
            complete = _save(response.body, partial, start, found["bytes"])
        finally:
            response.close()
        client.pause()
        if complete:
            break
        report.warn(f"{_host(url)}: a download was cut off and tried again")
        client.backoff(attempt)
    else:
        raise PipelineError(f"{_host(url)}: the download did not finish: run fetch again")
    target = directory / f"{name}{_suffix(url, record.access['format'])}"
    os.replace(partial, target)
    note.unlink(missing_ok=True)
    if before and before["path"] != target.name:
        (directory / before["path"]).unlink(missing_ok=True)
    found |= {"path": target.name, "bytes": target.stat().st_size, "sha256": _digest(target)}
    report.add("bytes", found["bytes"])
    return found, True


def _save(body: BinaryIO, path: Path, start: int, size: int | None) -> bool:
    """Write the body from `start` on. False when it ended before `size`."""
    with open(path, "r+b" if start else "wb") as out:
        out.seek(start)
        while True:
            try:
                chunk = body.read(CHUNK)
            except (OSError, http.client.HTTPException) as e:
                # What arrived before the cut is good and is kept.
                out.write(getattr(e, "partial", b""))
                return False
            if not chunk:
                break
            out.write(chunk)
        out.truncate()
        return size is None or out.tell() == size


def _strong(found: dict[str, Any], date: str | None) -> str | None:
    """A validator that proves the rest belongs to the same file. A weak ETag does not, nor
    a Last-Modified of the last minute (RFC 9110, 8.8.2.2)."""
    etag, modified = found["etag"], found["last_modified"]
    if etag:
        return None if etag.startswith("W/") else etag
    if modified and date:
        try:
            age = email.utils.parsedate_to_datetime(date) - email.utils.parsedate_to_datetime(
                modified
            )
        except ValueError:
            return None
        return modified if age.total_seconds() >= 60 else None
    return None


def _suffix(url: str, format: str) -> str:
    """The suffix GDAL needs to know the file by."""
    name = urllib.parse.urlparse(url).path.lower()
    if name.endswith(".zip"):
        return ".zip"
    for suffix in SUFFIXES[format]:
        if name.endswith(suffix):
            return suffix
    return SUFFIXES[format][0]


# --- an ArcGIS REST layer --------------------------------------------------------------------


@dataclass
class Layer:
    """What the metadata of a layer says about reading it."""

    url: str
    where: str
    oid: str
    page: int
    last_edit: int | None
    count: int

    def properties(self, srs: str | None) -> dict[str, Any]:
        return {
            "last_edit": self.last_edit,
            "count": self.count,
            "where": self.where,
            "srs": srs,
        }

    @classmethod
    def read(cls, record: Record, url: str, client: Client) -> Layer:
        url = url.rstrip("/")
        about = client.json(url, {"f": "json"})
        fields = about.get("fields") or []
        oids = [f["name"] for f in fields if f.get("type") == "esriFieldTypeOID"]
        oid = about.get("objectIdField") or next(iter(oids), None)
        if oid is None:
            raise PipelineError(f"{record.id}: the layer has no object id to page by")
        if record.joins is None and not about.get("geometryType"):
            raise PipelineError(f"{record.id}: the layer has no geometry")
        editing = about.get("editingInfo") or {}
        where = record.access.get("where", "1=1")
        count = client.json(
            f"{url}/query", {"where": where, "returnCountOnly": "true", "f": "json"}
        ).get("count")
        if not isinstance(count, int):
            raise PipelineError(f"{record.id}: the layer does not count its rows")
        last_edit = editing.get("dataLastEditDate") or editing.get("lastEditDate")
        return cls(url, where, oid, int(about.get("maxRecordCount") or 1000), last_edit, count)


def _fetch_layer(record, url, code, before, work, client, report) -> tuple[dict[str, Any], bool]:
    """Page a layer by object id. Every page is a file, so a stopped fetch goes on after
    the last one it wrote."""
    directory = work.dir("raw", record.id)
    layer = Layer.read(record, url, client)
    name = "data" if code is None else code
    found = layer.properties(record.srs(code))
    if before and (directory / before["path"]).is_dir() and _changed(before, found) is False:
        return {k: v for k, v in before.items() if k not in ("part", "url")}, False

    pages = directory / f"{name}.pages.partial"
    begun = read_json(pages / "begun.json")
    asked = found | {"url": layer.url, "oid": layer.oid}
    # Without an edit date the pages of two runs may be of two versions.
    if begun is None or begun["asked"] != asked or layer.last_edit is None:
        shutil.rmtree(pages, ignore_errors=True)
        pages.mkdir(parents=True)
        begun = {"asked": asked, "pages": 0, "rows": 0, "last": None}
    elif begun["pages"]:
        report.add("resumed")
    params = {"outFields": "*", "orderByFields": f"{layer.oid} ASC", "f": "json"}
    params["resultRecordCount"] = layer.page
    if record.joins is None:
        params |= {"returnGeometry": "true", "returnZ": "false", "returnM": "false"}
        params["outSR"] = found["srs"].removeprefix("EPSG:")
    else:
        params["returnGeometry"] = "false"
    while True:
        where = layer.where
        if begun["last"] is not None:
            where = f"({where}) AND {layer.oid} > {begun['last']}"
        page = client.json(f"{layer.url}/query", params | {"where": where})
        rows = page.get("features") or []
        if not rows:
            break
        last = max(int(f["attributes"][layer.oid]) for f in rows)
        if begun["last"] is not None and last <= begun["last"]:
            raise PipelineError(f"{record.id}: the layer does not page by {layer.oid}")
        file = pages / f"page-{begun['pages']:06}.json"
        file.write_text(json.dumps(page, ensure_ascii=False), encoding="utf-8")
        begun |= {"pages": begun["pages"] + 1, "rows": begun["rows"] + len(rows), "last": last}
        write_json(pages / "begun.json", begun)
        if begun["rows"] >= layer.count and not page.get("exceededTransferLimit"):
            break
    if begun["rows"] < layer.count:
        raise PipelineError(
            f"{record.id}: the layer counts {layer.count} rows and gave {begun['rows']}"
        )
    if begun["rows"] > layer.count:
        report.warn(f"{record.id}: the layer grew from {layer.count} to {begun['rows']} rows")
    if not begun["pages"]:
        raise PipelineError(f"{record.id}: the layer has no rows")
    digest = _page_digest(pages)
    (pages / "begun.json").unlink()
    target = directory / f"{name}.pages"
    shutil.rmtree(target, ignore_errors=True)
    pages.rename(target)
    report.add("rows", begun["rows"])
    return found | {"path": target.name, "sha256": digest}, True


# --- shared ----------------------------------------------------------------------------------


def _page_digest(pages: Path) -> str:
    """The SHA-256 of the digests of the raw ArcGIS pages, in page order."""
    digest = hashlib.sha256()
    for file in sorted(pages.glob("page-*.json")):
        digest.update(bytes.fromhex(_digest(file)))
    return digest.hexdigest()


def _digest(path: Path) -> str:
    """SHA-256 of a file, or of the names and contents of a directory (a geodatabase)."""
    if path.is_dir():
        whole = hashlib.sha256()
        for file in sorted(p for p in path.rglob("*") if p.is_file()):
            whole.update(f"{file.relative_to(path).as_posix()}\0{_digest(file)}\n".encode())
        return whole.hexdigest()
    with open(path, "rb") as f:
        return hashlib.file_digest(f, "sha256").hexdigest()


def _host(url: str) -> str:
    return urllib.parse.urlparse(url).hostname or url


def _retry_after(headers: dict[str, str]) -> float | None:
    value = headers.get("retry-after", "")
    return float(value) if value.isdigit() else None
