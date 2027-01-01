"""Helpers of the release tests: the fixture's inputs as work directories, and a bucket in
memory that answers as boto3 and as its public address."""

import hashlib
import importlib.util
import io
import json
import re
import shutil
from pathlib import Path

import pyarrow.parquet as pq

from parcels.pipeline.fetch import Client, Response
from parcels.pipeline.work import write_json
from parcels.schema import release as contract
from parcels.tests.pipeline import FIXTURES

RELEASE = FIXTURES / "release"
CURRENT = RELEASE / "2027.01"
ENVIRONMENT = {
    "PARCELS_S3_ENDPOINT": "https://account.example.org",
    "PARCELS_S3_BUCKET": "parcels",
    "AWS_ACCESS_KEY_ID": "KEYID-do-not-log",
    "AWS_SECRET_ACCESS_KEY": "SECRET-do-not-log",
    "PARCELS_PUBLIC_BASE": "https://data.example.org/",
}


def generator():
    """The module fixtures/parcels/make.py, which holds the terms and the area names."""
    spec = importlib.util.spec_from_file_location("fixture_make", FIXTURES / "make.py")
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


MAKE = generator()


def work_of(root: Path, files: list[Path]) -> Path:
    """A work directory with the files of one jurisdiction and the records of its sources."""
    for file in files:
        target = root / "normalised" / Path(*file.parts[-4:])
        target.parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(file, target)
    for file in files:
        own, *tables = json.loads(pq.read_metadata(file).metadata[b"parcels:sources"])
        for credit in (own, *tables):
            write_json(
                root / "records" / f"{credit['id']}.json",
                fixture_record(credit, file, None if credit is own else own["id"]),
            )
    return root


def fixture_record(credit: dict, file: Path, joins: str | None) -> dict:
    country, region, code = (p.partition("=")[2] for p in file.parts[-4:-1])
    share_alike = credit["license_class"] == "share-alike"
    license = {
        "class": credit["license_class"],
        "url": credit["license_url"],
        "text": MAKE.TERMS[credit["license_class"]],
        "attribution": credit["attribution"] is not None,
        "share-alike": share_alike,
        "reviewed": {"by": "fixture", "on": "2027-01-15"},
    }
    if credit["attribution"]:
        license["attribution_text"] = credit["attribution"]
    record = {
        "id": credit["id"],
        "coverage": {"country": country, "region": region, "jurisdiction": code},
        "status": "verified",
        "access": {
            "protocol": "http",
            "url": f"https://example.org/parcels/{credit['id']}.zip",
            "format": "gpkg",
        },
        "cadence": "annual",
        "license": license,
        "owners": {"present": True},
        "conform": {"srs": "EPSG:4326", "parcel_id": "ID"},
    }
    if joins:
        record |= {
            "joins": joins,
            "join_key": {"table": "ID", "geometry": "ID"},
            "conform": {"use_code": "USE"},
        }
    return record


def fixture_works(root: Path, *codes: str) -> list[Path]:
    """The inputs of the fixture release, one work directory for each jurisdiction."""
    found = {}
    for file in [
        *FIXTURES.glob("normalised/**/*.parquet"),
        *CURRENT.glob("share-alike/**/*.parquet"),
    ]:
        found.setdefault(file.parent.name.partition("=")[2], []).append(file)
    return [work_of(root / c, sorted(found[c])) for c in sorted(found) if not codes or c in codes]


def latest(path: Path, release: str, withdrawn=()) -> Path:
    write_json(
        path,
        {
            "version": contract.version(),
            "release": release,
            "manifest": f"{release}/manifest.json",
            "manifest_bytes": 1,
            "manifest_sha256": "0" * 64,
            "withdrawn": list(withdrawn),
        },
    )
    return path


def area_names(path: Path) -> Path:
    lines = [f"{'/'.join(key)},{name}" for key, name in MAKE.AREA_NAMES.items()]
    path.write_text("\n".join(["area,name", *lines]), encoding="utf-8")
    return path


def rows(directory: Path) -> dict[str, dict]:
    """Every parcel of a release by key."""
    found = {}
    for path in sorted(directory.rglob("part-*.parquet")):
        found |= {r["key"]: r for r in pq.ParquetFile(path).read().to_pylist()}
    return found


class Missing(Exception):
    def __init__(self, code: str):
        # As boto3 may: the message of an error can hold what it was called with.
        super().__init__(f"{code} {ENVIRONMENT['AWS_SECRET_ACCESS_KEY']}")
        self.response = {"Error": {"Code": code}}


class FakeS3:
    """The methods of a boto3 client that the pipeline calls. `log` has every change."""

    def __init__(self, page: int = 3):
        self.objects: dict[str, dict] = {}
        self.log: list[tuple[str, str]] = []
        self.page = page
        self.fail_at: str | None = None

    def _check(self, operation: str, key: str) -> None:
        if self.fail_at and re.search(self.fail_at, f"{operation} {key}"):
            raise Missing("SlowDown")

    def head_object(self, Bucket, Key):
        if Key not in self.objects:
            raise Missing("404")
        o = self.objects[Key]
        return {"ContentLength": len(o["Body"]), "Metadata": o["Metadata"]}

    def get_object(self, Bucket, Key):
        if Key not in self.objects:
            raise Missing("NoSuchKey")
        return {"Body": io.BytesIO(self.objects[Key]["Body"])}

    def put_object(self, Bucket, Key, Body, ContentLength, **more):
        self._check("put", Key)
        data = Body.read()
        assert len(data) == ContentLength
        self.objects[Key] = {"Body": data} | more
        self.log.append(("put", Key))
        return {}

    def delete_object(self, Bucket, Key):
        self._check("delete", Key)
        self.objects.pop(Key, None)
        self.log.append(("delete", Key))
        return {}

    def list_objects_v2(self, Bucket, Prefix="", Delimiter=None, ContinuationToken="0"):
        names = sorted(k for k in self.objects if k.startswith(Prefix))
        if Delimiter:
            names = sorted({k.split("/")[0] + "/" for k in names if "/" in k})
        start = int(ContinuationToken)
        page = names[start : start + self.page]
        more = start + self.page < len(names)
        out = {"IsTruncated": more}
        if more:
            out["NextContinuationToken"] = str(start + self.page)
        if Delimiter:
            return out | {"CommonPrefixes": [{"Prefix": n} for n in page]}
        return out | {"Contents": [{"Key": n} for n in page]}

    def web(self, change=lambda response: response) -> Client:
        """A client whose requests to the public address read this bucket."""

        def transport(method, url, headers):
            base = ENVIRONMENT["PARCELS_PUBLIC_BASE"]
            assert url.startswith(base)
            stored = self.objects.get(url.removeprefix(base))
            if stored is None:
                return Response(404, {}, io.BytesIO(b""))
            data = stored["Body"]
            tag = {"etag": f'"{hashlib.sha256(data).hexdigest()}"'}
            if asked := headers.get("Range"):
                first, last = map(int, asked.removeprefix("bytes=").split("-"))
                tag["content-range"] = f"bytes {first}-{last}/{len(data)}"
                return change(Response(206, tag, io.BytesIO(data[first : last + 1])))
            return change(Response(200, tag, io.BytesIO(data)))

        return Client(transport, delay=0, sleep=lambda _: None)
