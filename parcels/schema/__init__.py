"""The parcel contract, loaded from the JSON files beside this module.

`columns.json`, `areas.json`, `owner_names.json`, `public_text.json` and
`source.schema.json` are the source of truth. This module reads them and holds the few rules
that are algorithms: the key, the stack id, the owner key, the owner kind, what a public
text column may not hold, the text of a number and the stored form of a geometry. `parcel.md` states the same rules in prose.

Only the standard library is imported at load time. `arrow_schema` needs pyarrow;
`canonical_geometry` and `stack_id` need shapely 2.1 or newer.
"""

from __future__ import annotations

import hashlib
import json
import re
import unicodedata
from collections import Counter
from collections.abc import Iterable, Mapping
from decimal import Decimal
from functools import cache, lru_cache
from itertools import pairwise
from pathlib import Path
from typing import Any

HERE = Path(__file__).resolve().parent
PROFILES = ("public", "full")
LICENSE_CLASSES = ("open", "attribution", "share-alike", "presumed", "restricted")
#: The most rows a row group of a normalised file may hold. Ten DuckDB vectors: DuckDB
#: rounds a requested size up to a multiple of 2,048.
MAX_ROW_GROUP_ROWS = 20_480
#: The owner kinds whose names may be published.
ORGANISATIONS = ("government", "company")
#: The address columns that are withheld together: each repeats a part of the others.
ADDRESS_LINE = ("address", "number", "street", "unit")
#: The columns of the public profile that copy a source's own text, apart from parcel_id and
#: owner_name.
PUBLIC_TEXT = (*ADDRESS_LINE, "locality", "postcode", "use_code", "use_desc")
#: The number and its provenance, needed by both conform and check.
PUBLIC_NUMBER = ("parcel_id", "source_id", "country", "region", "jurisdiction")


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


def suppressed_numbers(key: str) -> set[str]:
    """The `<country>/<jurisdiction>/<parcel_id>` whose rows an entry of the suppression list
    removes: the key as listed, and without the suffix of a repeat."""
    return {key, re.sub(r"#([2-9]|[1-9][0-9]+)$", "", key)}


def source_text(value: str | float | None) -> str | None:
    """A source value as the text that ids, join keys, lookups and markers compare.

    Text is trimmed. A whole number has no point, exponent or separator; any other number
    is the shortest decimal that reads back as the same float64. None for a blank, and for
    a float too large (2**53) to hold every whole number, whose digits are not reliable.
    """
    if value is None:
        return None
    if isinstance(value, str):
        return value.strip() or None
    if isinstance(value, int):
        return str(value)
    if not abs(value) < 2**53:
        return None
    if value.is_integer():
        return str(int(value))
    return format(Decimal(repr(value)), "f")


def canonical_geometry(geom):
    """The stored form of a geometry: two dimensions, 7 decimals, exterior rings
    counter-clockwise, and a multipolygon or multipoint of one part as that part.

    Vertices keep their order unless rounding made the geometry invalid. Then GEOS repairs
    it on the same 7-decimal grid, and only the polygons of the repair are kept: a spike or
    the shared edge of two parts is lost. What is then neither polygons nor one point comes
    back empty, and the caller drops it. Applying the function twice changes nothing more.
    """
    import numpy as np
    import shapely

    def rounded(g):
        return shapely.transform(g, lambda xy: np.round(xy, 7))

    def stored(g):
        if g.geom_type in ("Point", "Polygon"):
            return g
        parts = shapely.get_parts(shapely.get_parts(g))  # a collection may hold multiparts
        if g.geom_type == "MultiPoint":
            return parts[0] if len(parts) == 1 else shapely.Point()
        polygons = [p for p in parts if p.geom_type == "Polygon" and not p.is_empty]
        return polygons[0] if len(polygons) == 1 else shapely.MultiPolygon(polygons)

    flat = shapely.force_2d(geom)
    geom = stored(rounded(flat))
    if not geom.is_valid:
        repaired = stored(shapely.make_valid(flat))
        geom = stored(rounded(shapely.set_precision(repaired, 1e-7)))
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


def classify_owner(name: str) -> str:
    """The owner kind that a name shows by itself. A name is an organisation's only when
    it is positively recognised as one; every doubt is `individual`."""
    words = _load("owner_names.json")
    normalised = normalise_owner_name(name)
    if not normalised:
        return "unknown"
    endings = words["company_endings"]
    several = (
        any(s in name for s in words["separators"])
        or any(ord(c) > 127 and not c.isalpha() for c in name)
        or any(normalise_owner_name(p) not in ("", *endings) for p in name.split(",")[1:])
    )
    padded = f" {normalised} "
    if several or any(f" {w} " in padded for w in words["person_words"]):
        return "individual"
    if any(normalised.endswith(f" {w}") for w in endings):
        return "company"
    starts = padded.removeprefix(" THE").startswith(
        tuple(f" {w} " for w in words["government_starts"])
    )
    if starts or any(normalised.endswith(f" {w}") for w in words["government_endings"]):
        return "government"
    return "individual"


def may_publish_owner(name: str, kind: str | None) -> bool:
    """Whether the public profile may carry `name`, whatever `kind` was mapped from."""
    return kind in ORGANISATIONS and classify_owner(name) in ORGANISATIONS


# --- what a public text column may not hold --------------------------------------------------


@cache
def _public_words() -> dict[str, Any]:
    """`public_text.json`, its word lists as sets and its patterns compiled."""
    words = _load("public_text.json")
    states = (
        "AL AK AZ AR CA CO CT DE DC FL GA HI ID IL IN IA KS KY LA ME MD MA MI MN MS MO MT NE "
        "NV NH NJ NM NY NC ND OH OK OR PA PR RI SC SD TN TX UT VT VA WA WV WI WY"
    )
    return {
        "ignored": frozenset(words["not_names"]),
        "phrases": tuple(f" {p} " for p in words["not_names_phrases"]),
        "street": frozenset(words["street_words"]),
        "unit": frozenset(words["unit_words"]),
        "role": re.compile(
            rf"(?<= )(?:(?:{'|'.join(words['role_words'])}) |(?:{'|'.join(words['role_endings'])}) $)"
        ),
        "place": re.compile(
            rf"(?:^|[\s,])(?:{states.replace(' ', '|')})[\s,.]*\d{{5}}(?:-?\d{{4}})?$"
        ),
        "uses": re.compile("|".join(f"(?:{p})" for p in words["protected_uses"])),
    }


@lru_cache(maxsize=200_000)
def _kind(name: str) -> str:
    return classify_owner(name)


@lru_cache(maxsize=200_000)
def _folded(text: str) -> str:
    """The normalised form of a name, without accents."""
    if not text.isascii():
        # Handle decomposed accents, smart punctuation and invisible format characters
        # without changing the stable owner key algorithm.
        text = "".join(
            c if c.isalnum() or c.isascii() else " "
            for c in unicodedata.normalize("NFKD", text.replace("’", "'"))
            if not unicodedata.combining(c) and unicodedata.category(c) != "Cf"
        )
    return normalise_owner_name(text)


@lru_cache(maxsize=200_000)
def name_words(name: str) -> tuple[str, ...]:
    """Keep repeated tokens and initials. Exclude generic corporate and civic wording."""
    words = _public_words()
    kind = _kind(name)
    text = f" {_folded(name)} "
    skip = frozenset()
    if kind in ORGANISATIONS:
        skip = words["ignored"] | words["street"]
        for phrase in words["phrases"]:
            text = text.replace(phrase, " ")
    return tuple(
        sorted(
            (w for w in text.split() if w not in skip and not w.isdigit()),
            key=len,
            reverse=True,
        )
    )


def _distinctive_word(word: str) -> bool:
    """An alphabetic token other than a generic role, civic term or street type."""
    words = _public_words()
    return (
        len(word) >= 3
        and word.isalpha()
        and word not in words["ignored"]
        and word not in words["street"]
    )


def holds_name(text: str, name: str) -> bool:
    """One distinctive mononym or two owner tokens in either order.
    Consume each span only once, so two overlapping
    words in a single surname are one hit. Check joined words as well."""
    folded = _folded(text)
    words = name_words(name)
    left = folded.split()
    if len(words) < 2:
        # A distinctive single-token personal name stands on its own.
        if (
            words
            and _kind(name) == "individual"
            and _distinctive_word(_folded(name))
            and words[0] in re.findall(r"[A-Z]+", folded)
        ):
            return True
        # A shape like two adjacent words may have lost its separator in the roll.
        return bool(
            words
            and len(words[0]) >= 5
            and any(a + b == words[0] for a, b in pairwise(left))
        )
    if any(len(w) < 4 for w in words):
        for token in left:
            if any(
                token.startswith(w) and token[len(w) :] in words[:i] + words[i + 1 :]
                for i, w in enumerate(words)
            ):
                return True
    hits = 0
    for word in words:
        if word not in folded:
            continue
        for i, other in enumerate(left):
            if other == word or (
                len(word) >= 2
                and word in other
                and (len(word) >= 4 or hits or len(word) == len(other))
            ):
                left[i] = other.replace(word, " ", 1).strip()
                hits += 1
                if hits == 2:
                    return True
                break
    return False


def is_named_after(text: str, name: str) -> bool:
    """Whether a label without a digit, such as the id of an unnumbered tract, holds even one
    word of an owner's name."""
    if any(c.isdigit() for c in text):
        return False
    return any(len(w) >= 3 and w in name_words(name) for w in _folded(text).split())


def names_a_role(text: str) -> bool:
    """Whether a text says what somebody is to a parcel: OWNER, TRUST, HEIRS, C/O, or PRES at
    its end."""
    if "%" in text or "C/O" in text.upper():
        return True
    return _public_words()["role"].search(f" {_folded(text)} ") is not None


def address_fault(text: str, has_place: bool = False) -> str | None:
    """Why a text does not look like the address of a property, or None when it does.
    `has_place`: the row has a locality or a postcode of its own."""
    words = _public_words()
    if _BREAK.search(text):
        return "line break"
    if names_a_role(text):
        return "role"
    if has_place and words["place"].search(text.upper().strip()):
        return "place"
    folded = _folded(text)
    if re.fullmatch(r"(?:RR \d+ (?:BOX|SITE) \d+[A-Z]?|BOX \d+ RR \d+)", folded):
        return None
    parts = folded.split()
    street = [i for i, p in enumerate(parts) if p in words["street"]]
    if len(parts) < 2 or not any(c.isalpha() for c in folded):
        return "no street"
    if street:
        # A source can append a second party to an otherwise good address.
        i = street[-1]
        tail = parts[i + 1 :]
        if (
            i
            and len(tail) >= 2
            and parts[i] not in _PREFIX
            and tail[0] not in words["unit"] | _SUFFIX
            and all(x.isalpha() for x in tail)
        ):
            return "trailing text"
        return None
    if any(c.isdigit() for c in parts[0]) and (
        len(parts) == 2 or any(c.isdigit() for c in " ".join(parts[1:])) or parts[1] == "THE"
    ):
        return None
    return "no street"


_BREAK = re.compile(r"[\x00-\x1f\x7f-\x9f\u2028\u2029]")
_PREFIX = frozenset(
    ["RUE", "CHEMIN", "RANG", "MONTEE", "AVENUE", "BOULEVARD", "ROUTE", "HWY", "HIGHWAY"]
)
_SUFFIX = frozenset(["BLDG", "FLOOR", "REAR", "NORTH", "SOUTH", "EAST", "WEST"])
_POSTCODE = re.compile(
    r"\d{5}(?:[- ]?\d{4})?|[A-Z]\d[A-Z] ?\d[A-Z]\d|[A-Z]{1,2}\d[A-Z0-9]? ?\d[A-Z]{2}",
    re.IGNORECASE,
)
_HOUSE = re.compile(r"(?=.*\d)[NSEW]{0,2}[0-9A-Z½¼¾./ -]+", re.IGNORECASE)
_UNIT = re.compile(
    r"(?:(?:UNIT|FLAT|APT|APARTMENT|STE|SUITE|LOT|BLDG|ROOM|RM|NO|#) *)?"
    r"(?:[A-Z]{1,2}|(?=[\w./-]*\d)[\w./-]+)",
    re.IGNORECASE,
)


def names_protected_status(text: str) -> bool:
    """Whether the words of a land use tell that somebody is a veteran, disabled, blind, a
    surviving spouse, or has a tax relief for age, need or a homestead."""
    return _public_words()["uses"].search(_folded(text)) is not None


@cache
def _municipal_codes() -> re.Pattern:
    groups = _load("public_text.json")["wisconsin_municipalities"]
    return re.compile("|".join(re.escape(code) for group in groups.values() for code in group))


@lru_cache(maxsize=32)
def _prefix_parts(code: str) -> tuple[Counter, ...]:
    """Every way to split a code into runs of letters, preserving repeated initials."""
    splits = []
    gaps = len(code) - 1
    for mask in range(1 << gaps):
        cuts = [0, *(i + 1 for i in range(gaps) if mask & (1 << i)), len(code)]
        splits.append(Counter(code[i:j] for i, j in pairwise(cuts)))
    return tuple(splits)


def _prefix_owner(code: str, name: str) -> bool:
    """Match the owner tokens that spell a code in any order, or a code inside a name."""
    folded = _folded(name)
    if code in re.sub(r"[^A-Z]", "", folded):
        return True
    # Owner normalisation joins dotted initials. Also try each initial separately.
    for text in (folded, unicodedata.normalize("NFKD", name).upper()):
        parts = Counter(w for w in re.findall(r"[A-Z]+", text) if w in code)
        if parts and any(split <= parts for split in _prefix_parts(code)):
            return True
    return False


def _wisconsin_number(row: Mapping[str, Any], number: str) -> bool:
    """Only the municipal codes and exact numeric layouts reviewed in ADR 0097."""
    if (
        row.get("source_id") != "us-wi-statewide"
        or row.get("country") != "us"
        or row.get("region") != "wi"
    ):
        return False
    county = row.get("jurisdiction")
    codes = _load("public_text.json")["wisconsin_municipalities"].get(county, {})
    prefix = number[:4]
    if prefix not in codes or row["locality"] != codes[prefix] or names_a_role(prefix):
        return False
    suffix = number[4:]
    if county == "55131":
        return re.fullmatch(r" [0-9]{6}(?:[0-9]{3})?", suffix) is not None
    return county == "55133" and re.fullmatch(r"[0-9]{7}(?:[0-9]{3})?", suffix) is not None


@cache
def _new_jersey_layout() -> re.Pattern:
    codes = "|".join(map(re.escape, _load("public_text.json")["new_jersey_qualifiers"]))
    part = r"[0-9]+(?:\.[0-9]+)?"
    return re.compile(rf"([0-9]{{2}})[0-9]{{2}}_{part}_{part}_({codes})")


def _new_jersey_qualifier(row: Mapping[str, Any], number: str) -> str | None:
    """The qualifier of a number in the one layout reviewed in ADR 0115, or None.

    A number starts with the state's code of its county, and the codes 01 to 21 follow the
    order of the county FIPS codes 34001 to 34041."""
    if (
        row.get("source_id") != "us-nj-parcels-modiv"
        or row.get("country") != "us"
        or row.get("region") != "nj"
    ):
        return None
    found = _new_jersey_layout().fullmatch(number)
    if not found or not 1 <= int(found[1]) <= 21:
        return None
    if row.get("jurisdiction") != str(34000 + 2 * int(found[1]) - 1):
        return None
    return found[2]


def public_faults(
    row: Mapping[str, Any], names: Iterable[str] = (), *, address_withheld: bool = False
) -> dict[str, str]:
    """The public text columns of a row whose value must not be published, each with the
    reason: `owner name`, `role`, `line break`, `place`, `no street` or `protected status`.
    `names` are the owner names that any source gives for the row. A fault of `parcel_id`
    means that the whole row is not published: the id cannot be withheld."""
    names = tuple(dict.fromkeys(names))
    faults: dict[str, str] = {}
    number = row["parcel_id"] or ""
    municipal = False
    if any(holds_name(number, n) or is_named_after(number, n) for n in names):
        faults["parcel_id"] = "owner name"
    elif not number.isdigit() and names_a_role(number):
        faults["parcel_id"] = "role"
    elif not number.isdigit() and (
        _BREAK.search(number) or (not any(c.isdigit() for c in number) and len(number) > 2)
    ):
        faults["parcel_id"] = "free text"
    elif not number.isdigit() and (
        re.search(r"[^\W\d_]{4,}", number)
        or (
            row.get("source_id") == "us-wi-statewide"
            and _municipal_codes().search(re.sub(r"[^A-Z]", "", _folded(number)))
        )
    ):
        municipal = not address_withheld and _wisconsin_number(row, number)
        code = number[:4] if municipal else _new_jersey_qualifier(row, number)
        if code is None:
            faults["parcel_id"] = "free text"
        elif any(holds_name(code, n) or _prefix_owner(code, n) for n in names):
            faults["parcel_id"] = "owner name"

    parts = " ".join(row[c] for c in ADDRESS_LINE[1:] if row[c] is not None)
    lines = [t for t in dict.fromkeys((row["address"], parts)) if t]
    place = row["locality"] is not None or row["postcode"] is not None
    reason = None
    if any(holds_name(t, n) for t in lines for n in names) or any(
        row[c] is not None and is_named_after(row[c], n) for c in ("number", "unit") for n in names
    ):
        reason = "owner name"
    else:
        reason = next(filter(None, (address_fault(t, place) for t in lines)), None)
    if (row["number"] and not _HOUSE.fullmatch(row["number"])) or (
        row["unit"] and not _UNIT.fullmatch(row["unit"])
    ):
        reason = reason or "malformed part"
    if reason:
        faults |= {c: reason for c in ADDRESS_LINE if row[c] is not None}

    for c in ("locality", "postcode", "use_code", "use_desc"):
        if row[c] is not None and any(holds_name(row[c], n) for n in names):
            faults[c] = "owner name"
        elif row[c] and (names_a_role(row[c]) or _BREAK.search(row[c])):
            faults[c] = "role"
    if row["postcode"] and not _POSTCODE.fullmatch(row["postcode"]):
        faults.setdefault("postcode", "malformed part")
    if row["use_code"] and re.search(r"[^\W\d_]{4,}", row["use_code"]):
        faults.setdefault("use_code", "free text")
    uses = [c for c in ("use_code", "use_desc") if row[c] is not None]
    if any(names_protected_status(row[c]) for c in uses):
        faults |= dict.fromkeys(uses, "protected status")

    # Two parts of a name can also be split across distinct source columns.
    if names:
        # An already masked token can still be half of another owner's name.
        visible = [c for c in PUBLIC_TEXT if row.get(c)]
        for name in names:
            tokens = set(name_words(name))
            found = {c: tokens.intersection(_folded(row[c]).split()) for c in visible}
            if len(set().union(*found.values())) >= 2:
                for c, match in found.items():
                    if match:
                        faults.setdefault(c, "owner name")
    # A use label may be just one surname from a longer owner name.
    for c in uses:
        word = _folded(row[c])
        if _distinctive_word(word) and any(
            _kind(n) == "individual" and word in name_words(n) for n in names
        ):
            faults.setdefault(c, "owner name")
    # A match across columns can remove just the street after the initial
    # shape check. The line and its parts still form one disclosure decision.
    if any(faults.get(c) == "owner name" for c in ADDRESS_LINE):
        faults.update({c: "owner name" for c in ADDRESS_LINE if row[c] is not None})
    # A municipal code is safe only with its corroborating public locality.
    if municipal and "locality" in faults:
        faults.setdefault("parcel_id", "free text")
    first = row.get("owner_name")
    if (
        len(names) > 1
        and first is not None
        and _kind(first) in ORGANISATIONS
        and any(n != first and _kind(n) == "individual" and holds_name(first, n) for n in names)
    ):
        faults["owner_name"] = "owner name"
    return faults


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
