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
        url = self.access["url"]
        parts = self.access.get("parts")
        if not parts:
            return [(None, url)]
        return [(code, url.replace("{part}", text)) for code, text in sorted(parts.items())]

    def join_fields(self, side: str) -> list[str]:
        fields = self.data["join_key"][side]
        return [fields] if isinstance(fields, str) else fields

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


def load(path: str | Path) -> Record:
    """Read and validate one record. PipelineError names every fault."""
    path = Path(path).resolve()
    try:
        data = json.loads(path.read_text(encoding="utf-8"))
    except (OSError, ValueError) as e:
        raise PipelineError(f"{path}: {e}") from None
    # First and alone: the other messages quote the record, and so the credential.
    faults = list(_url_faults(data))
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
            for code, text in parts.items():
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
        if "format" in mapping and name != "last_sale_date":
            yield f"{name}: a format is for a date"
        if "scale" in mapping and schema.column(name)["type"] not in ("float64", "int32"):
            yield f"{name}: a scale is for a number"
    if "latest" in data and data["latest"] not in conform:
        derived = data["latest"] == "last_sale_year" and "last_sale_date" in conform
        if not derived:
            yield f"latest names {data['latest']}, which is not mapped"
    if "join_key" in data:
        sides = [data["join_key"][s] for s in ("table", "geometry")]
        if len({1 if isinstance(s, str) else len(s) for s in sides}) > 1:
            yield "the two sides of join_key differ in length"
    use = data.get("withheld", {}).get("use", {})
    if "pattern" in use:
        try:
            re.compile(use["pattern"])
        except re.error as e:
            yield f"withheld.use.pattern: {e}"
    if "non_parcel" in data and "pattern" in data["non_parcel"]:
        try:
            re.compile(data["non_parcel"]["pattern"])
        except re.error as e:
            yield f"non_parcel.pattern: {e}"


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
                found.append(load(path))
    else:
        found = [load(p) for p in extra]
        for table in found:
            if table.joins != record.id:
                raise PipelineError(f"{table.id} does not join {record.id}")
    found = [t for t in found if t.data["status"] != "retired"]
    ids = [t.id for t in found]
    if len({record.id, *ids}) != len(ids) + 1:
        raise PipelineError(f"two records of {record.id} and its tables share an id")
    return sorted(found, key=lambda t: t.id.encode())
