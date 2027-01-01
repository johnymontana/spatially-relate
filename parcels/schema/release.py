"""The release contract: what `release.md` states as a rule that is an algorithm.

`release.schema.json` is the source of truth for the JSON files. Only the standard library
is imported at load time; `areas_schema` needs pyarrow.
"""

from __future__ import annotations

import json
import re
from collections.abc import Iterable
from functools import cache
from pathlib import Path
from typing import Any

SCHEMA = Path(__file__).resolve().parent / "release.schema.json"
#: The classes of a release, in the order of ATTRIBUTION.md.
CLASSES = ("open", "attribution", "presumed", "share-alike")
#: What opening a store takes, in bytes for each parcel. Estimates from one US state.
MEMORY_PER_PARCEL = 2_900
MEMORY_PER_PARCEL_WITH_ADJACENCY = 5_700

ABOUT = {
    "open": "The grant has no conditions.",
    "attribution": "The grant asks for the credit below.",
    "presumed": "The agency publishes a disclaimer and no licence. A person read the terms and "
    "found nothing that forbids redistribution. The data is removed when the agency asks.",
    "share-alike": "Data derived from these sources takes the same terms. Their files are under "
    "`share-alike/` and hold no source with other terms.",
}
USE = (
    "This data is not a consumer report. It must not be used for decisions about credit, "
    "employment, insurance or tenancy. To ask for the removal of a parcel, open a private report "
    "at https://github.com/johnymontana/spatially-relate/security/advisories/new."
)


@cache
def _schema() -> dict[str, Any]:
    return json.loads(SCHEMA.read_text(encoding="utf-8"))


def version() -> str:
    """The version of the release layout, `<major>.<minor>`."""
    return _schema()["$defs"]["version"]["const"]


def json_schema(name: str) -> dict[str, Any]:
    """The JSON Schema of one file: `latest`, `manifest`, `sources` or `stores`."""
    whole = _schema()
    if {"$ref": f"#/$defs/{name}"} not in whole["anyOf"]:
        raise ValueError(f"no file {name}.json in a release")
    kept = {k: v for k, v in whole.items() if k not in ("anyOf", "title", "description")}
    return kept | {"$ref": f"#/$defs/{name}"}


def is_release_id(text: str) -> bool:
    """Whether `text` is a release id, and so names a pinned release and not a base."""
    return re.fullmatch(_schema()["$defs"]["release"]["pattern"], text) is not None


def object_class(sources: Iterable[dict[str, Any]]) -> str:
    """The licence class of a data object from the entries of its `parcels:sources`.
    ValueError when the sources may not be in one public file."""
    terms = {(s["license_class"], s["license_url"]) for s in sources}
    found = {name for name, _ in terms}
    if not found or not found <= set(CLASSES):
        raise ValueError(f"classes that may not be published: {sorted(found)}")
    if "share-alike" in found and len(found) > 1:
        raise ValueError("a share-alike source beside others")
    if "share-alike" in found and len(terms) > 1:
        raise ValueError("share-alike sources with different licences")
    return max(found, key=CLASSES.index)


def object_order(path: str) -> tuple[bytes, int]:
    """The sort key of release order: the directory in byte order, its closing slash
    included, then the number of the part."""
    directory, name = re.fullmatch(r"(.*/)part-(\d+)\.parquet", path).groups()
    return directory.encode(), int(name)


def areas_schema():
    """The pyarrow schema of areas.parquet, without metadata."""
    import pyarrow as pa

    text = [pa.field(n, pa.string()) for n in ("country", "kind", "code", "name", "path")]
    corners = [(c, pa.float64()) for c in ("xmin", "ymin", "xmax", "ymax")]
    return pa.schema([*text, pa.field("parcels", pa.int64()), pa.field("bbox", pa.struct(corners))])


def attribution(document: dict[str, Any], created: str) -> str:
    """ATTRIBUTION.md from the document of sources.json and the manifest's `created`."""
    lines = [
        "# Attribution",
        "",
        (
            f"Parcel release {document['release']}, created {created}. Whoever republishes the "
            "data keeps the credits of the sources used."
        ),
        "",
        USE,
    ]
    for name in CLASSES:
        sources = [s for s in document["sources"] if s["license_class"] == name]
        if not sources:
            continue
        lines += ["", f"## Licence class: {name}", "", ABOUT[name]]
        for s in sorted(sources, key=lambda s: s["id"].encode()):
            at = s["coverage"]
            year = "not stated" if s["roll_year"] is None else s["roll_year"]
            lines += [
                "",
                f"### {s['id']}",
                "",
                f"- Credit: {s['attribution'] or 'none required'}",
                f"- Licence: <{s['license_url']}>",
                f"- Source: <{s['url']}>",
                f"- Retrieved: {s['retrieved']}",
                f"- Roll year: {year}",
                (
                    f"- Coverage: {at['country']}/{at['region']}, {len(at['jurisdictions'])} "
                    f"jurisdiction(s), {s['parcels']} parcel(s)"
                ),
                "",
                "Terms, word for word:",
                "",
                *(f"> {line}".rstrip() for line in s["license_text"].splitlines()),
            ]
    if document.get("boundaries"):
        lines += ["", "## Boundary sources"]
        for s in document["boundaries"]:
            lines += [
                "",
                f"### {s['id']}",
                "",
                s["attribution"],
                "",
                f"Retrieved {s['retrieved']} under [{s['license_class']}]({s['license_url']}).",
            ]
    return "\n".join(lines) + "\n"
