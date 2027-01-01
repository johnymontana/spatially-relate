"""Stores: the catalogue of prebuilt stores of a release, stores.json.

The stage builds no store. It takes a directory with an archive `<id>.tar.gz` and a report
`<id>.json` for each store, checks both against the release, and copies the archives under
the names that the catalogue gives them.
"""

from __future__ import annotations

import re
import shutil
import tarfile
from pathlib import Path, PurePosixPath
from typing import Any

import pyarrow.compute as pc
import pyarrow.parquet as pq

from .. import schema
from ..schema import release as contract
from .bucket import LARGEST, Bucket
from .release import (
    AREAS,
    ATTRIBUTION,
    CREDIT,
    LATEST,
    SOURCES,
    STORES,
    digest,
    entry_of,
    parse,
    read_latest,
    read_manifest,
    validate,
)
from .work import PipelineError, Report, Work, read_json, write_json

#: What the report of a store holds. `layers` are those beside the parcels.
REPORT = ("release", "area", "relate_version", "parcels", "relationships", "layers")


def stores(
    work: Work, base: str | Path, archives: str | Path, *, other_layers: bool = False
) -> Report:
    """Write stores.json of the current release of `base` from the archives in `archives`.
    The stores of other areas that it lists already stay.

    A store with a layer that is not from the release is refused unless `other_layers`: the
    terms of a mixed store are not settled.
    """
    base, archives = Path(base).resolve(), Path(archives)
    latest = read_latest(base)
    if latest is None:
        raise PipelineError(f"{base} holds no {LATEST}: run release")
    if latest["release"] is None:
        raise PipelineError("No current release")
    directory = base / latest["release"]
    manifest = read_manifest(directory, latest["release"], entry_of(latest))
    found = sorted(archives.glob("*.tar.gz"))
    if not found:
        raise PipelineError(f"{archives} holds no archive")
    report = Report("stores")
    made = [_entry(directory, manifest, path, other_layers, report) for path in found]
    new = {entry["id"] for entry, _ in made}
    kept = [entry for entry in read_stores(directory, manifest) if entry["id"] not in new]
    if any(len(entry["layers"]) > 1 for entry in kept) and not other_layers:
        raise PipelineError(
            f"{STORES} lists a store with a layer that is not from the release "
            "(--allow-other-layers)"
        )
    entries = sorted([*kept, *(entry for entry, _ in made)], key=lambda e: e["id"].encode())
    document = {
        "version": contract.version(),
        "release": manifest["release"],
        "stores": entries,
    }
    validate(STORES, document)
    for entry, path in made:
        target = directory / entry["path"]
        target.parent.mkdir(parents=True, exist_ok=True)
        if not target.is_file() or digest(target) != digest(path):
            shutil.copyfile(path, target)
    write_json(directory / STORES, document)
    read_stores(directory, manifest)
    report.counts |= {
        "stores": len(entries),
        "bytes": sum(e["bytes"] for e in entries),
        "parcels": sum(e["parcels"] for e in entries),
        "parcelsLeftOut": sum(e["parcels_left_out"] for e in entries),
    }
    report.detail |= {
        "release": manifest["release"],
        "gate": {"lifted": ["--allow-other-layers"] if other_layers else []},
    }
    return report.save(work)


def read_stores(directory: Path, manifest: dict[str, Any]) -> list[dict[str, Any]]:
    """The entries of stores.json, each checked against the release and its archive. None
    without the file."""
    path = directory / STORES
    if not path.is_file():
        return []
    entries = _entries(directory, manifest, path.read_bytes())
    for entry in entries:
        archive = directory / entry["path"]
        if not archive.is_file() or digest(archive) != {k: entry[k] for k in ("bytes", "sha256")}:
            raise PipelineError(f"{STORES}: {entry['path']} is not the archive it describes")
    return entries


def _entries(directory: Path, manifest: dict, data: bytes) -> list[dict]:
    """Check the catalogue against the release before using any of its paths."""
    document = parse(STORES, data)
    if document["release"] != manifest["release"]:
        raise PipelineError(f"{STORES} is of the release {document['release']}")
    ids = [s["id"] for s in document["stores"]]
    if ids != sorted(set(ids), key=str.encode):
        raise PipelineError(f"{STORES}: the ids are not in order, or one occurs twice")
    for entry in document["stores"]:
        made = expected(directory, manifest, entry["area"], entry)
        if {k: entry[k] for k in made} != made:
            raise PipelineError(f"{STORES}: {entry['id']} does not agree with the release")
    return document["stores"]


def restore_stores(directory: Path, manifest: dict, bucket: Bucket, data: bytes) -> None:
    """Restore only the current, parcel-only catalogue into a fresh protected workspace."""
    release = manifest["release"]
    for entry in _entries(directory, manifest, data):
        count, _, sources = held(directory, manifest, entry["area"])
        if (
            not count
            or entry["bytes"] > LARGEST
            or entry["layers"] != [parcel_layer(directory, release, sources, entry["parcels"])]
        ):
            raise PipelineError("unverified store size, layers or credits")
        archive = directory / entry["path"]
        bucket.download(f"{release}/{entry['path']}", archive, size=entry["bytes"])
        if digest(archive)["sha256"] != entry["sha256"]:
            raise PipelineError("previous store digest differs from the catalogue")
        _check_archive(archive, entry, release)
    (directory / STORES).write_bytes(data)


def expected(directory: Path, manifest: dict, area: str, given: dict) -> dict[str, Any]:
    """The members of an entry that follow from the release, and from the version, digest,
    number of parcels and relationships in `given`."""
    kept, left_out, _ = held(directory, manifest, area)
    id = area.replace("/", "-")
    if given["parcels"] > kept:
        raise PipelineError(f"{id}: the release has {kept} of its {given['parcels']} parcels")
    each = (
        contract.MEMORY_PER_PARCEL_WITH_ADJACENCY
        if "TOUCHES" in given["relationships"]
        else contract.MEMORY_PER_PARCEL
    )
    name = f"{id}-{given['sha256'][:12]}.tar.gz"
    return {
        "id": id,
        "path": f"stores/relate-{given['relate_version']}/{name}",
        "parcels_left_out": left_out,
        "memory_estimate_bytes": given["parcels"] * each,
    }


def held(directory: Path, manifest: dict, area: str) -> tuple[int, int, list[str]]:
    """How many parcels of an area a store may hold, how many lie under share-alike/, and
    the sources of the objects that hold the first."""
    try:
        kind, code = schema.parse_area(area)
    except ValueError as e:
        raise PipelineError(str(e)) from None
    wanted = (
        (pc.field("country") == kind["country"])
        & (pc.field("kind") == kind["kind"])
        & (pc.field("code") == code)
    )
    rows = pq.read_table(
        directory / AREAS, columns=["path", "parcels"], filters=wanted, partitioning=None
    ).to_pylist()
    objects = {o["path"]: o for o in manifest["objects"]}
    if len(objects) != len(manifest["objects"]):
        raise PipelineError("a release object occurs twice")
    kept, left_out, sources = 0, 0, set()
    seen = set()
    for row in rows:
        path = row["path"]
        if path not in objects or path in seen:
            raise PipelineError("the area index names an unknown or repeated object")
        seen.add(path)
        obj = objects[path]
        bound = obj["license_class"] == "share-alike"
        if path.startswith("share-alike/") != bound:
            raise PipelineError("path and licence class disagree")
        if bound:
            left_out += row["parcels"]
        else:
            kept += row["parcels"]
            sources.update(obj["source_ids"])
    return kept, left_out, sorted(sources)


def parcel_layer(directory: Path, release: str, sources: list[str], parcels: int) -> dict[str, Any]:
    """The layer `parcels` of a store, with the credits that the release has for `sources`."""
    document = parse(SOURCES, (directory / SOURCES).read_bytes())
    known = {s["id"]: s for s in document["sources"]}
    if (
        document["release"] != release
        or len(known) != len(document["sources"])
        or not set(sources) <= known.keys()
        or any(known[s]["license_class"] == "share-alike" for s in sources)
    ):
        raise PipelineError("the parcel sources disagree with the release")
    return {
        "name": "parcels",
        "origin": f"parcels {release}",
        "nodes": parcels,
        "credits": [{k: known[s][k] for k in ("id", *CREDIT)} for s in sources]
        + document.get("boundaries", []),
    }


def _entry(
    directory: Path, manifest: dict, archive: Path, other_layers: bool, report: Report
) -> tuple[dict[str, Any], Path]:
    name = archive.name.removesuffix(".tar.gz")
    given = read_json(archive.with_name(f"{name}.json"))
    if not isinstance(given, dict) or set(given) != set(REPORT):
        raise PipelineError(f"{name}.json must hold exactly {', '.join(REPORT)}")
    kinds = (str, str, str, int, dict, list)
    if not all(isinstance(given[k], t) for k, t in zip(REPORT, kinds, strict=True)):
        raise PipelineError(f"{name}.json has a member of another type")
    if given["release"] != manifest["release"]:
        raise PipelineError(f"{name} was built from the release {given['release']}")
    if given["area"].replace("/", "-") != name:
        raise PipelineError(f"{archive.name} holds the area {given['area']}")
    if given["layers"] and not other_layers:
        raise PipelineError(
            f"{name} has a layer that is not from the release, and the terms of such a store "
            "are not settled (--allow-other-layers)"
        )
    kept, _, sources = held(directory, manifest, given["area"])
    if not kept:
        raise PipelineError(f"{name}: the release has no parcel of the area for a store")
    if given["parcels"] < kept:
        report.warn(f"{name} holds {given['parcels']} of the {kept} parcels of its area")
    parcels = parcel_layer(directory, manifest["release"], sources, given["parcels"])
    made = digest(archive)
    follows = expected(directory, manifest, given["area"], given | made)
    entry = {
        "id": follows["id"],
        "area": given["area"],
        "path": follows["path"],
        **made,
        "relate_version": given["relate_version"],
        "parcels": given["parcels"],
        "parcels_left_out": follows["parcels_left_out"],
        "relationships": given["relationships"],
        "layers": [parcels, *given["layers"]],
        "memory_estimate_bytes": follows["memory_estimate_bytes"],
    }
    validate(
        STORES, {"version": contract.version(), "release": manifest["release"], "stores": [entry]}
    )
    _check_archive(archive, entry, manifest["release"])
    return entry, archive


def _check_archive(archive: Path, entry: dict[str, Any], release: str) -> None:
    """An archive holds a directory named after the store and ATTRIBUTION.md, nothing else,
    and that file says what the catalogue says."""
    text, files = None, 0
    try:
        with tarfile.open(archive, "r:gz") as tar:
            for member in tar:
                path = PurePosixPath(member.name)
                if not (member.isfile() or member.isdir()) or ".." in path.parts:
                    raise PipelineError(f"{archive.name}: {member.name} is not a plain file")
                if path == PurePosixPath(ATTRIBUTION) and member.isfile():
                    if text is not None or member.size > 16_000_000:
                        raise PipelineError("duplicate or oversized store attribution")
                    text = tar.extractfile(member).read().decode("utf-8")
                elif path.parts[:1] != (entry["id"],):
                    raise PipelineError(f"{archive.name}: {member.name} does not belong in it")
                elif member.isfile():
                    files += 1
    except (tarfile.TarError, OSError, EOFError, UnicodeDecodeError) as e:
        raise PipelineError(f"{archive.name} cannot be read: {type(e).__name__}") from None
    if not files or text is None:
        raise PipelineError(f"{archive.name} lacks the store or its {ATTRIBUTION}")
    said = [release, entry["area"], entry["parcels_left_out"]]
    for layer in entry["layers"]:
        said += [layer["name"], layer["origin"]]
        for credit in layer["credits"]:
            said += [v for v in credit.values() if v is not None]
    for value in said:
        if str(value) not in text:
            raise PipelineError(f"{archive.name}: its {ATTRIBUTION} does not say {value!r}")

    # The release month is a prefix of every replacement in that month.
    # Accept a sentence-ending period but never a longer release identifier.
    origin = re.escape(f"parcels {release}")
    if not re.search(rf"(?<!\w){origin}\.?(?=\s|$)", text):
        raise PipelineError("the archive names a different parcel release")
