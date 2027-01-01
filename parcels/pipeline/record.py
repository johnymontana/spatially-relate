"""Source records: loading, the rules source.md adds to the JSON Schema, and the tables
that join a geometry source."""

from __future__ import annotations

import functools
import json
import re
from dataclasses import dataclass
from pathlib import Path
from typing import Any

import jsonschema

from .. import schema
from .work import PipelineError

VALUES = ("land_value", "improvement_value", "total_value")
#: The columns that hold a year.
YEARS = ("roll_year", "value_year", "tax_year", "year_built", "last_sale_year")
SHARED_LOOKUPS = Path(__file__).resolve().parents[1] / "sources" / "lookups"


@functools.cache
def _validator() -> jsonschema.Draft202012Validator:
    return jsonschema.Draft202012Validator(schema.source_schema())


@dataclass(frozen=True)
class Record:
    """One source record and the directory it was read from."""

    path: Path
    data: dict[str, Any]

    @property
    def id(self) -> str:
        return self.data["id"]

    @property
    def conform(self) -> dict[str, Any]:
        return self.data["conform"]

    @property
    def access(self) -> dict[str, Any]:
        return self.data["access"]

    @property
    def country(self) -> str:
        return self.data["coverage"]["country"]

    @property
    def region(self) -> str:
        return self.data["coverage"]["region"]

    @property
    def jurisdiction(self) -> str | None:
        return self.data["coverage"].get("jurisdiction")

    @property
    def joins(self) -> str | None:
        return self.data.get("joins")

    @property
    def parts(self) -> list[tuple[str | None, str]]:
        """(jurisdiction, url) of each file; the jurisdiction is None without `parts`."""
        return self.parts_of(self.access.get("year"))

    def parts_of(self, year: int | None) -> list[tuple[str | None, str]]:
        """`parts` with `year` in place of the one that the record names."""
        url = self.access["url"]
        parts = self.access.get("parts")
        if not parts:
            return [(None, in_year(url, year))]
        return [
            (code, in_year(url.replace("{part}", part_text(part)), year))
            for code, part in sorted(parts.items())
        ]

    @property
    def layer(self) -> str | None:
        layer = self.access.get("layer")
        return layer and in_year(layer, self.access.get("year"))

    def _part(self, code: str | None) -> dict[str, Any]:
        part = self.access.get("parts", {}).get(code)
        return part if isinstance(part, dict) else {}

    def srs(self, part: str | None = None) -> str | None:
        """The coordinate system of a part; that of the record when it has none of its own."""
        return self._part(part).get("srs", self.conform.get("srs"))

    def join_fields(self, side: str, part: str | None = None) -> list[str]:
        fields = self._part(part).get("join_key", self.data["join_key"])[side]
        return [fields] if isinstance(fields, str) else fields

    def own_keys(self) -> dict[str, list[str]]:
        """The jurisdictions whose part of this table joins by other fields of the geometry
        source, with those fields."""
        return {
            code: self.join_fields("geometry", code)
            for code in self.access.get("parts", {})
            if "join_key" in self._part(code)
        }

    @property
    def non_parcel(self) -> list[dict[str, Any]]:
        """The rules of `non_parcel`, each with a list under `field`."""
        rules = self.data.get("non_parcel", [])
        rules = [rules] if isinstance(rules, dict) else rules
        return [r | {"field": _listed(r["field"])} for r in rules]

    def address_markers(self) -> frozenset[str]:
        """The texts that stand for a withheld address. The text for a withheld name may
        stand there too."""
        given = self.data.get("withheld", {}).get("address", {}).get("markers", [])
        return self.markers() | frozenset(given)

    @property
    def address_fields(self) -> list[str]:
        """The fields that are blank together when the source withholds an address."""
        return self.data.get("withheld", {}).get("address", {}).get("fields", [])

    @property
    def withheld_use(self) -> dict[str, Any]:
        return self.data.get("withheld", {}).get("use", {})

    def markers(self) -> frozenset[str]:
        markers = self.data["owners"].get("upstream_redaction", [])
        return frozenset([markers] if isinstance(markers, str) else markers)

    def lookup(self, mapping: dict[str, Any]) -> dict[str, Any] | None:
        """The lookup table of a mapping, read from the shared tables when it is a name."""
        table = mapping.get("lookup")
        if not isinstance(table, str):
            return table
        for directory in (*(p / "lookups" for p in self.path.parents), SHARED_LOOKUPS):
            file = directory / f"{table}.json"
            if file.is_file():
                return json.loads(file.read_text(encoding="utf-8"))
        raise PipelineError(f"{self.id}: no shared lookup named {table}")

    def source_entry(self, retrieved: str, roll_year: int | None) -> dict[str, Any]:
        """The member of `parcels:sources` for this source."""
        license = self.data["license"]
        return {
            "id": self.id,
            "license_class": license["class"],
            "license_url": license["url"],
            "attribution": license.get("attribution_text"),
            "retrieved": retrieved,
            "roll_year": roll_year,
        }


def _listed(value: str | list[str]) -> list[str]:
    return [value] if isinstance(value, str) else value


def part_text(part: str | dict[str, Any]) -> str:
    """What replaces `{part}`: the part itself, or its member `part`."""
    return part if isinstance(part, str) else part["part"]


def in_year(text: str, year: int | None) -> str:
    return text if year is None else text.replace("{year}", str(year))


def load(path: str | Path) -> Record:
    """Read and validate one record. PipelineError names every fault."""
    path = Path(path).resolve()
    try:
        data = json.loads(path.read_text(encoding="utf-8"))
    except (OSError, ValueError) as e:
        raise PipelineError(f"{path}: {e}") from None
    # First and alone: the other messages quote the record, and so the credential.
    faults = list(_url_faults(data))
    access = data.get("access") if isinstance(data, dict) else None
    if isinstance(access, dict) and access.get("format")=="shapefile" and access.get("encoding")=="utf-16":
        faults.append("a shapefile cannot be utf-16")
    if not faults:
        faults = [f"{e.json_path}: {e.message}" for e in _validator().iter_errors(data)]
    if not faults:
        faults = list(_faults(data))
    if faults:
        raise PipelineError(f"{path.name}: " + "; ".join(sorted(faults)))
    return Record(path, data)


def _url_faults(data: Any):
    """What is wrong with the URLs that a release publishes, without repeating them."""
    if not isinstance(data, dict):
        return
    access, license = (
        v if isinstance(v := data.get(k), dict) else {} for k in ("access", "license")
    )
    urls = {"license.url": license.get("url")}
    if access.get("protocol") != "file":
        urls["access.url"] = url = access.get("url")
        parts = access.get("parts")
        if isinstance(url, str) and isinstance(parts, dict):
            for code, part in parts.items():
                text = part.get("part") if isinstance(part, dict) else part
                urls[f"access.url for the part {code}"] = url.replace("{part}", str(text))
    rule = schema.source_schema()["$defs"]["url"]
    for name, url in urls.items():
        if not isinstance(url, str):
            continue  # the schema says what is missing
        if re.search(rule["not"]["pattern"], url):
            yield (
                f"{name} has a parameter that is named like a credential. A release publishes "
                "this URL, so a source that needs one cannot be described"
            )
        elif re.search(r"^[a-zA-Z]+://[^/?#]*@", url):
            yield f"{name} has user information before the host. A release publishes this URL"
        elif not re.search(rule["pattern"], url):
            yield f"{name} is not an http or https URL without white space"


def _faults(data: dict[str, Any]):
    """The rules of source.md that JSON Schema does not express."""
    conform = data["conform"]
    country, region = data["coverage"]["country"], data["coverage"]["region"]
    if not data["id"].startswith(f"{country}-"):
        yield "the id does not start with the country"
    if not matches("region", country, region):
        yield f"{region!r} is not a region of {country}"
    codes = [data["coverage"].get("jurisdiction"), *data["access"].get("parts", ())]
    for code in codes:
        if code is not None and not matches("jurisdiction", country, code):
            yield f"{code!r} is not a jurisdiction of {country}"
    values = [conform[v] for v in VALUES if v in conform]
    kinds = {m.get("kind") for m in values if isinstance(m, dict)} - {None}
    if len(kinds) > 1:
        yield "the kinds of the value columns differ"
    if values and not kinds and "value_kind" not in conform:
        yield "a value is mapped and nothing says its kind"
    if kinds and "value_kind" in conform:
        yield "value_kind is mapped beside a kind"
    for name, mapping in conform.items():
        if name == "srs" or not isinstance(mapping, dict):
            continue
        type = schema.column(name)["type"]
        for member in ("format", "formats", "null_years"):
            if member in mapping and name != "last_sale_date":
                yield f"{name}: {member} is for a date"
        if "pivot" in mapping and name != "last_sale_date" and name not in YEARS:
            yield f"{name}: a pivot is for a date or a year"
        for member in ("scale", "sum"):
            if member in mapping and type not in ("float64", "int32"):
                yield f"{name}: a {member} is for a number"
        if "sum" in mapping and name in YEARS:
            yield f"{name}: a sum is for an amount"
    if "latest" in data and data["latest"] not in conform:
        derived = data["latest"] == "last_sale_year" and "last_sale_date" in conform
        if not derived:
            yield f"latest names {data['latest']}, which is not mapped"
    if "join_key" in data:
        sides = [data["join_key"][s] for s in ("table", "geometry")]
        if "via" not in data and len({1 if isinstance(s, str) else len(s) for s in sides}) > 1:
            yield "the two sides of join_key differ in length"
    for rule in _rules(data):
        try:
            re.compile(rule["pattern"])
        except re.error as e:
            yield f"a pattern of non_parcel or withheld.use: {e}"
    access = data["access"]
    if "header" in access and access["format"] != "csv":
        yield "access.header requires a csv"
    if "via" in data and ("joins" not in data or not conform or access.get("parts")):
        yield "via requires an unpartitioned table with mapped values"
    # Filtering an ambiguous pair must never discard evidence of withholding.
    sale_fields = {"last_sale_date", "last_sale_price", "last_sale_year", "last_sale_month"}
    if data.get("via", {}).get("unique") and (
        data["owners"]["present"] or "withheld" in data or set(conform) - sale_fields
    ):
        yield "via.unique is for sale facts only, without owners or withholding rules"
    if not conform and "withheld" in data:
        yield "a join lookup cannot carry withholding rules"
    if not conform and (data["owners"]["present"] or access.get("parts") or data["coverage"].get("jurisdiction")):
        yield "a join lookup must be one table without owner names or a jurisdiction"
    for code, part in access.get("parts", {}).items():
        if not isinstance(part, dict):
            continue
        if "srs" in part and "joins" in data:
            yield f"the part {code} has an srs, and a table has no geometry"
        if "join_key" in part and "joins" not in data:
            yield f"the part {code} has a join_key, which belongs to the table that joins"
        if len({len(_listed(f)) for f in part.get("join_key", {}).values()}) > 1:
            yield f"the two sides of the join_key of the part {code} differ in length"
    texts = [access["url"], access.get("layer", "")]
    texts += [part_text(p) for p in access.get("parts", {}).values()]
    if any("{year}" in t for t in texts) != ("year" in access):
        yield "access.year and {year} in access.url, a part or the layer go together"


def _rules(data: dict[str, Any]):
    """The rules of a record that hold a pattern."""
    rules = data.get("non_parcel", [])
    rules = [*([rules] if isinstance(rules, dict) else rules)]
    rules.append(data.get("withheld", {}).get("use", {}))
    return [r for r in rules if "pattern" in r]


def matches(column: str, country: str, value: str) -> bool:
    """Whether `value` has the form a column takes in `country`."""
    return re.fullmatch(schema.column(column)["patterns"][country], value) is not None


def tables_of(record: Record, extra: list[str | Path] | None = None) -> list[Record]:
    """The table sources that join `record`, by id: those in its directory, unless `extra`
    names the files. Retired ones are left out."""
    if record.joins:
        raise PipelineError(f"{record.id} is a table source: give the record it joins")
    if extra is None:
        found = []
        for path in sorted(record.path.parent.glob("*.json")):
            # A table left out would take the names it withholds with it, so a file that
            # cannot be read may not be passed over.
            try:
                joins = json.loads(path.read_text(encoding="utf-8")).get("joins")
            except (OSError, ValueError, AttributeError) as e:
                raise PipelineError(
                    f"{path.name}, beside the record, is not a JSON object: {type(e).__name__}"
                ) from None
            if joins == record.id:
                table = load(path)
                if not table.data.get("manual"):
                    found.append(table)
    else:
        found = [load(p) for p in extra]
        for table in found:
            if table.joins != record.id:
                raise PipelineError(f"{table.id} does not join {record.id}")
    found = [t for t in found if t.data["status"] != "retired"]
    ids = [t.id for t in found]
    if len({record.id, *ids}) != len(ids) + 1:
        raise PipelineError(f"two records of {record.id} and its tables share an id")
    by_id = {t.id: t for t in found}
    for table in found:
        if via := table.data.get("via"):
            link = by_id.get(via["source"])
            if link is None or link.conform:
                raise PipelineError(f"{table.id}: via requires a lookup table with empty conform")
            if table.join_fields("geometry") != link.join_fields("geometry") or (
                len(table.join_fields("table")) != len(_listed(via["field"]))
            ):
                raise PipelineError(f"{table.id}: via keys do not match")
    return sorted(found, key=lambda t: t.id.encode())
