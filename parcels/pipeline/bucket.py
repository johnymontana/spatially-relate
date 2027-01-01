"""An S3-compatible bucket: where releases are published, such as Cloudflare R2.

The endpoint and the credentials come from the environment and from nowhere else. No message
or report repeats one: an error of the client is told by its code alone.
"""

from __future__ import annotations

import base64
import hashlib
from collections.abc import Iterable, Iterator, Mapping
from contextlib import contextmanager
from dataclasses import dataclass, field
from pathlib import Path
from typing import Any

from .work import PipelineError

ENDPOINT, BUCKET = "PARCELS_S3_ENDPOINT", "PARCELS_S3_BUCKET"
KEY_ID, SECRET = "AWS_ACCESS_KEY_ID", "AWS_SECRET_ACCESS_KEY"
PUBLIC = "PARCELS_PUBLIC_BASE"
VARIABLES = (ENDPOINT, BUCKET, KEY_ID, SECRET, PUBLIC)
#: The most one request may upload.
LARGEST = 5 * 10**9
ABSENT = ("404", "NoSuchKey", "NotFound")


@dataclass(frozen=True)
class Settings:
    endpoint: str
    bucket: str
    public: str
    key_id: str = field(repr=False)
    secret: str = field(repr=False)


def missing(environment: Mapping[str, str]) -> list[str]:
    """The variables that are not set or are blank: an unset secret of a workflow is blank."""
    return [v for v in VARIABLES if not environment.get(v, "").strip()]


def settings(environment: Mapping[str, str]) -> Settings:
    if absent := missing(environment):
        raise PipelineError(f"not set: {', '.join(absent)}")
    endpoint, bucket, key_id, secret, public = (environment[v].strip() for v in VARIABLES)
    for name, url in ((ENDPOINT, endpoint), (PUBLIC, public)):
        if not url.startswith("https://") or any(c in url for c in "@?# "):
            raise PipelineError(f"{name} is not an https URL without user, query or fragment")
    return Settings(endpoint, bucket, public.rstrip("/"), key_id, secret)


def connect(given: Settings):
    """A boto3 client."""
    try:
        import boto3
        from botocore.config import Config
    except ImportError:
        raise PipelineError("run pip install -r parcels/requirements-publish.txt") from None
    return boto3.client(
        "s3",
        endpoint_url=given.endpoint,
        aws_access_key_id=given.key_id,
        aws_secret_access_key=given.secret,
        region_name="auto",
        config=Config(
            signature_version="s3v4",
            retries={"mode": "standard", "max_attempts": 5},
            # R2 and other hosts do not take every checksum that boto3 adds by itself. Each
            # upload has a Content-MD5.
            request_checksum_calculation="when_required",
            response_checksum_validation="when_required",
        ),
    )


@contextmanager
def _cut_off(key: str):
    try:
        yield
    except Exception as e:  # noqa: BLE001 - as above
        raise PipelineError(f"bucket: {key}: {type(e).__name__}") from None


@dataclass
class Bucket:
    """The few requests that publishing needs. `client` has the methods of a boto3 client."""

    client: Any
    name: str

    def _call(self, operation: str, **arguments) -> Any:
        """The answer, or None when there is no such object."""
        try:
            return getattr(self.client, operation)(Bucket=self.name, **arguments)
        except Exception as e:  # noqa: BLE001 - boto3 is not there to name its errors
            response = getattr(e, "response", None)
            error = response.get("Error", {}) if isinstance(response, dict) else {}
            code = str(error.get("Code", ""))
            if code in ABSENT:
                return None
            raise PipelineError(f"bucket: {operation}: {code or type(e).__name__}") from None

    def read(self, key: str, limit: int) -> bytes | None:
        """A small object, or None. One byte more than `limit` tells that it is too large."""
        if (answer := self._call("get_object", Key=key)) is None:
            return None
        with _cut_off(key):
            return answer["Body"].read(limit + 1)

    def download(self, key: str, path: Path, *, size: int | None = None) -> None:
        if (answer := self._call("get_object", Key=key)) is None:
            raise PipelineError(f"the bucket has no {key}")
        path.parent.mkdir(parents=True, exist_ok=True)
        with _cut_off(key), open(path, "wb") as f:
            while data := answer["Body"].read(1 << 20):
                if size is not None and f.tell() + len(data) > size:
                    raise PipelineError("unexpected object size")
                f.write(data)
            if size is not None and f.tell() != size:
                raise PipelineError("unexpected object size")

    def matches(self, key: str, entry: dict) -> bool:
        """Absence permits upload. An immutable key with different bytes never does."""
        if (answer := self._call("get_object", Key=key)) is None:
            return False
        digest = hashlib.sha256()
        size = 0
        with _cut_off(key):
            while data := answer["Body"].read(1 << 20):
                size += len(data)
                if size > entry["bytes"]:
                    break
                digest.update(data)
        if size != entry["bytes"] or digest.hexdigest() != entry["sha256"]:
            raise PipelineError("stored archive differs from its digest")
        return True

    def put(self, key: str, path: Path, entry: dict[str, Any], kind: str, cache: str) -> bool:
        """Upload a file unless the bucket has it. `entry` has its bytes and sha256. Returns
        whether it was sent."""
        head = self._call("head_object", Key=key)
        if head and (head["ContentLength"], head.get("Metadata", {}).get("sha256")) == (
            entry["bytes"],
            entry["sha256"],
        ):
            return False
        if entry["bytes"] > LARGEST:
            raise PipelineError(f"{key} is too large for one upload")
        with open(path, "rb") as f:
            md5 = base64.b64encode(hashlib.file_digest(f, "md5").digest()).decode()
            f.seek(0)
            answer = self._call(
                "put_object",
                Key=key,
                Body=f,
                ContentLength=entry["bytes"],
                ContentMD5=md5,
                ContentType=kind,
                CacheControl=cache,
                Metadata={"sha256": entry["sha256"]},
            )
        if answer is None:
            raise PipelineError("bucket: put_object: there is no such bucket")
        return True

    def keys(self, prefix: str) -> Iterator[str]:
        for page in self._pages(Prefix=prefix):
            yield from [o["Key"] for o in page.get("Contents", ())]

    def directories(self) -> Iterator[str]:
        """The names at the top that hold objects."""
        for page in self._pages(Delimiter="/"):
            yield from [p["Prefix"].rstrip("/") for p in page.get("CommonPrefixes", ())]

    def _pages(self, **arguments) -> Iterator[dict[str, Any]]:
        more = {}
        while True:
            page = self._call("list_objects_v2", **arguments, **more)
            if page is None:
                raise PipelineError("bucket: list_objects_v2: there is no such bucket")
            yield page
            if not page.get("IsTruncated"):
                return
            more = {"ContinuationToken": page["NextContinuationToken"]}

    def delete(self, keys: Iterable[str]) -> int:
        count = 0
        for key in keys:
            self._call("delete_object", Key=key)
            count += 1
        return count
