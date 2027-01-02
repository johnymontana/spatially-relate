"""Verified, bounded byte windows for public terrain assets. One writer per destination."""

from __future__ import annotations

import hashlib
import json
import re
from http.client import HTTPException
from pathlib import Path
from urllib.error import HTTPError
from urllib.parse import urlencode
from urllib.request import HTTPRedirectHandler, Request, build_opener

USGS = "https://prd-tnm.s3.amazonaws.com/StagedProducts/"
IMAGERY = (
    "https://naipeuwest.blob.core.windows.net/naip/",
    "https://sentinel2l2a01.blob.core.windows.net/sentinel2-l2/",
)
SIGN = "https://planetarycomputer.microsoft.com/api/sas/v1/sign?"
CHUNK = 1 << 20


class TransferError(ValueError):
    """A safe diagnostic without URLs, temporary signatures or response bodies."""


class _Changed(TransferError):
    pass


class _NoRedirect(HTTPRedirectHandler):
    def redirect_request(self, *args):
        return None


def _read(url, *, head=False, window=None, limit=0):
    fields = {"Accept-Encoding": "identity"}
    if window:
        start, size, etag = window
        fields.update({"Range": f"bytes={start}-{start + limit - 1}", "If-Match": etag})
    try:
        req = Request(url, headers=fields, method="HEAD" if head else "GET")
        with build_opener(_NoRedirect()).open(req, timeout=30) as response:
            h = response.headers
            if window:
                expected = f"bytes {start}-{start + limit - 1}/{size}"
                if (response.status != 206 or h.get("ETag") != etag
                        or h.get("Content-Range") != expected
                        or h.get("Content-Length") != str(limit)
                        or h.get("Content-Encoding", "identity") != "identity"):
                    raise _Changed("Range metadata or validator mismatch")
            elif response.status != 200:
                raise TransferError("Unexpected metadata status")
            return h, b"" if head else response.read(limit)
    except HTTPError as exc:
        exc.close()
        if exc.code == 412:
            raise _Changed("Object validator changed during transfer") from None
        raise TransferError(f"Provider returned HTTP {exc.code}") from None
    except (OSError, HTTPException):
        raise TransferError("Provider request interrupted") from None


def signed(url: str) -> str:
    """Return a short-lived in-memory GDAL URL. Only unsigned identities are inputs."""
    prefix = next((p for p in (USGS, *IMAGERY) if url.startswith(p)), None)
    if not prefix or any(
        part in (".", "..") or not re.fullmatch(r"[A-Za-z0-9_.-]+", part)
        for part in url[len(prefix):].split("/")
    ):
        raise TransferError("Expected an unsigned public terrain asset")
    if prefix == USGS:
        return url
    _, raw = _read(SIGN + urlencode({"href": url}), limit=16384)
    try:
        result = json.loads(raw)["href"]
    except (KeyError, TypeError, ValueError):
        raise TransferError("Invalid signing response") from None
    if (not isinstance(result, str) or not result.startswith(url + "?")
            or not re.search(r"[?&]sig=[^&]+", result) or not result.isprintable()):
        raise TransferError("Signing response did not match the requested object")
    return result


def _metadata(target):
    h, _ = _read(target, head=True)
    size, etag = h.get("Content-Length", ""), h.get("ETag", "")
    # Only strong, quoted validators can be sent back in If-Match.
    return (int(size) if size.isdecimal() else None,
            etag if re.fullmatch(r'"[A-Za-z0-9._:-]+"', etag) else None)


def headers(url: str) -> tuple[int | None, str | None]:
    return _metadata(signed(url))


def fetch_range(url: str, dest: Path | str, *, start: int, length: int,
                etag: str | None = None, max_bytes: int = 8 << 20) -> dict:
    """Write [start, start + length) atomically. Retry with the same args to resume.

    The receipt records the full object's size, the unsigned identity and the
    requested range's SHA-256. A changed validator retires the old partial file.
    """
    if (any(type(v) is not int for v in (start, length, max_bytes))
            or start < 0 or not 0 < length <= max_bytes):
        raise TransferError("Invalid byte range or transfer limit")
    dest = Path(dest)
    part = dest.with_name(dest.name + ".part")
    state = part.with_name(part.name + ".json")

    def quarantine():
        for path in (part, state):
            if path.exists():
                path.replace(path.with_name(path.name + ".quarantine"))

    target = signed(url)
    size, current = _metadata(target)
    if size is None or current is None or start + length > size or (
        etag is not None and etag not in (current, current.strip('"'))
    ):
        quarantine()
        raise TransferError("Missing or changed object validator, size or coverage")
    identity = dict(url=url, size=size, etag=current, start=start, length=length)
    dest.parent.mkdir(parents=True, exist_ok=True)
    digest, done = hashlib.sha256(), 0
    if part.exists() or state.exists():
        try:
            saved = json.loads(state.read_text())
            done = part.stat().st_size
            if done > length:
                raise ValueError
            with part.open("rb") as stream:
                while block := stream.read(CHUNK):
                    digest.update(block)
            if saved != dict(identity, done=done, sha256=digest.hexdigest()):
                raise ValueError
        except (FileNotFoundError, ValueError):
            quarantine()
            digest, done = hashlib.sha256(), 0
    with part.open("ab") as stream:
        while done < length:
            count = min(CHUNK, length - done)
            try:
                _, block = _read(target, window=(start + done, size, current), limit=count)
            except _Changed:
                quarantine()
                raise
            if len(block) != count:
                raise TransferError("Incomplete range response")
            stream.write(block)
            stream.flush()
            digest.update(block)
            done += count
            state.write_text(json.dumps(dict(identity, done=done, sha256=digest.hexdigest())))
    part.replace(dest)
    state.unlink(missing_ok=True)
    return dict(identity, sha256=digest.hexdigest())
