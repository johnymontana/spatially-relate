"""The parcel contract, loaded from the JSON files beside this module.

`columns.json`, `areas.json` and `source.schema.json` are the source of truth. This module
reads them and holds the few rules that are algorithms: the key, the stack id, the owner
key and the canonical form of a geometry. `parcel.md` states the same rules in prose.

Only the standard library is imported at load time. `arrow_schema` needs pyarrow;
`canonical_geometry` and `stack_id` need shapely 2.1 or newer.
"""

from __future__ import annotations

import hashlib
import json
import re
from functools import cache
from pathlib import Path
from typing import Any

HERE = Path(__file__).resolve().parent
PROFILES = ("public", "full")
LICENSE_CLASSES = ("open", "attribution", "share-alike", "presumed", "restricted")
#: The most rows a row group of a normalised file may hold.
MAX_ROW_GROUP_ROWS = 20_000


@cache
def _load(name: str) -> dict[str, Any]:
    return json.loads((HERE / name).read_text(encoding="utf-8"))


def version() -> str:
    """The schema version, `<major>.<minor>`."""
    return _load("columns.json")["version"]


def columns(profile: str = "full") -> list[dict[str, Any]]:
    """The columns a profile may carry, in file order."""
    if profile not in PROFILES:
        raise ValueError(f"unknown profile {profile!r}")
    every = _load("columns.json")["columns"]
    return [c for c in every if profile == "full" or c["profile"] == "public"]


def column(name: str) -> dict[str, Any]:
    """One column by name; KeyError when the schema has none."""
    for c in columns():
        if c["name"] == name:
            return c
    raise KeyError(name)


def mapped_columns() -> list[str]:
    """The columns a source record's `conform` may map. Conform derives the others."""
    return [c["name"] for c in columns() if c["mapped"]]


def areas(country: str | None = None) -> list[dict[str, Any]]:
    """The area kinds, of one country when given."""
    every = _load("areas.json")["areas"]
    return [a for a in every if country is None or a["country"] == country]


def parse_area(selector: str) -> tuple[dict[str, Any], str]:
    """Split `<country>/<kind>/<code>` into its area kind and code, or raise ValueError."""
    parts = selector.split("/")
    if len(parts) != 3:
        raise ValueError(f"{selector!r} is not <country>/<kind>/<code>")
    country, kind, code = parts
    for a in areas(country):
        if a["kind"] == kind:
            if not re.fullmatch(a["pattern"], code):
                raise ValueError(f"{code!r} is not a {country}/{kind} code ({a['pattern']})")
            return a, code
    raise ValueError(f"no area kind {country}/{kind}")


def source_schema() -> dict[str, Any]:
    """The JSON Schema of a source record."""
    return _load("source.schema.json")


def arrow_schema(profile: str = "full"):
    """The pyarrow schema of a profile's columns, without metadata.

    Every field is nullable: `required` is a rule about the data, and common writers
    cannot declare a Parquet column REQUIRED.
    """
    import pyarrow as pa

    double = pa.float64()
    types = {
        "string": pa.string(),
        "int32": pa.int32(),
        "int64": pa.int64(),
        "float64": double,
        "bool": pa.bool_(),
        "date": pa.date32(),
        "binary": pa.binary(),
        "bbox": pa.struct([(f, double) for f in ("xmin", "ymin", "xmax", "ymax")]),
    }
    return pa.schema([(c["name"], types[c["type"]]) for c in columns(profile)])


def make_key(country: str, jurisdiction: str, parcel_id: str, repeat: int = 1) -> str:
    """The parcel key. `repeat` counts from 1; the second and later get `#<repeat>`."""
    base = f"{country}/{jurisdiction}/{parcel_id}"
    return base if repeat == 1 else f"{base}#{repeat}"


def canonical_geometry(geom):
    """The stored form of a geometry: two dimensions, 7 decimals, exterior rings
    counter-clockwise, and a one-part multipolygon as a polygon.

    Vertices keep their order unless rounding made the geometry invalid. Then GEOS snaps
    it to the same 7-decimal grid as a valid one, which can leave nothing: the caller
    drops an empty result. Applying the function twice changes nothing more.
    """
    import numpy as np
    import shapely

    def rounded(g):
        return shapely.transform(g, lambda xy: np.round(xy, 7))

    flat = shapely.force_2d(geom)
    geom = rounded(flat)
    if not geom.is_valid:
        geom = rounded(shapely.set_precision(shapely.make_valid(flat), 1e-7))
    if geom.geom_type == "MultiPolygon" and len(geom.geoms) == 1:
        geom = geom.geoms[0]
    return shapely.orient_polygons(geom)


def stack_id(country: str, jurisdiction: str, geom) -> str:
    """The id shared by the parcels of a jurisdiction whose stored geometry is `geom`."""
    import shapely

    wkb = shapely.to_wkb(shapely.normalize(geom), byte_order=1, output_dimension=2)
    return hashlib.sha256(f"{country}/{jurisdiction}/".encode() + wkb).hexdigest()[:16]


_DELETED = re.compile(r"[.']")
_SPACED = re.compile(r"[\x00-\x2f\x3a-\x40\x5b-\x60\x7b-\x7f]+")


def normalise_owner_name(name: str) -> str:
    """The form of an owner's name that its key hashes: upper case, no full stops or
    apostrophes, and one space for each run of other ASCII non-alphanumerics."""
    return _SPACED.sub(" ", _DELETED.sub("", name.upper())).strip(" ")


def owner_key(jurisdiction: str, name: str) -> str | None:
    """The Owner node's key, or None when nothing is left of the name."""
    normalised = normalise_owner_name(name)
    if not normalised:
        return None
    digest = hashlib.sha256(normalised.encode("utf-8")).hexdigest()[:16]
    return f"owner/{jurisdiction}/{digest}"


def column_table() -> str:
    """The Markdown column table of parcel.md."""
    lines = [
        "| Column | Type | Null | Profile | Property | Meaning | Example |",
        "| --- | --- | --- | --- | --- | --- | --- |",
    ]
    for c in columns():
        meaning = c["description"].replace("<", "&lt;").replace(">", "&gt;")
        if "enum" in c:
            meaning += " One of " + ", ".join(f"`{v}`" for v in c["enum"]) + "."
        prop = f"`{c['property']}`" if c["property"] else "none"
        if c["property"] and "option" in c:
            prop += f" with `{c['option']}`"
        example = c["example"]
        example = example if isinstance(example, str) else json.dumps(example)
        cells = [
            f"`{c['name']}`",
            c["type"],
            "no" if c["required"] else "yes",
            c["profile"],
            prop,
            meaning,
            f"`{example}`",
        ]
        lines.append("| " + " | ".join(x.replace("|", "\\|") for x in cells) + " |")
    return "\n".join(lines) + "\n"


def area_table() -> str:
    """The Markdown area table of parcel.md."""
    lines = [
        "| Selector | Column | Property | Code | Derived from |",
        "| --- | --- | --- | --- | --- |",
    ]
    for a in areas():
        cells = [
            f"`{a['country']}/{a['kind']}/{a['example']}`",
            f"`{a['column']}`",
            f"`{a['property']}`",
            a["description"],
            a["derivation"],
        ]
        lines.append("| " + " | ".join(cells) + " |")
    return "\n".join(lines) + "\n"


def rendered_reference(text: str) -> str:
    """`text` (parcel.md) with its generated tables brought up to date."""
    for name, table in (("columns", column_table()), ("areas", area_table())):
        begin, end = f"<!-- begin {name} -->\n", f"<!-- end {name} -->"
        head, rest = text.split(begin)
        _, tail = rest.split(end)
        text = f"{head}{begin}\n{table}\n{end}{tail}"
    return text
