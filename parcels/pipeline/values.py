"""The `conform` mapping of one source, applied to Arrow batches.

Each step of source.md runs once per distinct value of a batch, in plain Python, so the
contract's own `source_text` and `classify_owner` decide and not a second version of them.
"""

from __future__ import annotations

import datetime
import json
import math
import re
from collections.abc import Callable
from typing import Any

import numpy as np
import pyarrow as pa
import pyarrow.compute as pc

from .. import schema
from .record import VALUES, YEARS, Record, matches
from .work import PipelineError, Report

NAMES = ("owner_name", "owner_name_2", "owner_mailing")
ADDRESS_PARTS = ("number", "street", "unit")
#: The columns that a source withholds together when it withholds an address.
ADDRESS = (*schema.ADDRESS_LINE, "locality", "postcode")
IDENTITY = ("parcel_id", "jurisdiction")
#: The columns two sources can both supply, in the order of columns.json.
MERGED = [c for c in schema.columns() if c["mapped"] and c["name"] not in IDENTITY]
#: What the presence of a group is not judged by (source.md, Joins).
NOT_COUNTED = ("value_kind", "value_year", "tax_year")
NAME_LIST = pa.list_(pa.string())
NUMBER = re.compile(r"[+-]?(\d+(\.\d*)?|\.\d+)([eE][+-]?\d+)?", re.ASCII)
SHORT_YEAR = re.compile(r"\d{1,2}", re.ASCII)
ISO_DATE = re.compile(r"\d{4}-\d\d-\d\d", re.ASCII)
FAILED = object()
#: A value with no text: bytes that are not UTF-8, or a list or object of a JSON source.
UNREADABLE = object()


def text_of(value: Any) -> str | None:
    """`schema.source_text`, and the ISO form of a native date. A time of day is kept only
    when there is one."""
    if value is UNREADABLE:
        return None
    if isinstance(value, datetime.datetime):
        whole = value.time() == datetime.time()
        return value.date().isoformat() if whole else value.isoformat()
    if isinstance(value, datetime.date):
        return value.isoformat()
    return schema.source_text(value)


class Encoded:
    """A column as its distinct values and, for each row, the index of one of them."""

    def __init__(self, values: list, index: np.ndarray):
        self.values, self.index = values, index

    @classmethod
    def of(cls, array: pa.Array) -> Encoded:
        nested = isinstance(array, pa.ExtensionArray)  # JSON, in a column of a GeoPackage
        coded = (array.storage if nested else array).dictionary_encode()
        values = [*values_of(coded.dictionary), None]
        if nested:
            values = [
                UNREADABLE if isinstance(v, str) and v.lstrip()[:1] in ("[", "{") else v
                for v in values
            ]
        index = coded.indices.fill_null(len(values) - 1).to_numpy(zero_copy_only=False)
        return cls(values, index)

    def map(self, function: Callable[[Any], Any]) -> Encoded:
        return Encoded([function(v) for v in self.values], self.index)

    def rows(self) -> list:
        return [self.values[i] for i in self.index]

    def where(self, test: Callable[[Any], bool]) -> np.ndarray:
        """One boolean per row."""
        return np.array([bool(test(v)) for v in self.values])[self.index]

    def array(self, type: pa.DataType) -> pa.Array:
        return pa.array(self.values, type).take(pa.array(self.index))


def values_of(array: pa.Array) -> list:
    """`to_pylist`, with UNREADABLE for text that is not UTF-8."""
    if isinstance(array, pa.ExtensionArray):
        array = array.storage
    try:
        return array.to_pylist()
    except UnicodeDecodeError:
        return [_decoded(v) for v in array.cast(pa.large_binary()).to_pylist()]


def _decoded(value: bytes | None) -> Any:
    try:
        return None if value is None else value.decode()
    except UnicodeDecodeError:
        return UNREADABLE


class Mapper:
    """Turns batches of one source into the columns of the schema."""

    def __init__(self, record: Record, fields: list[str], report: Report):
        self.record, self.report, self.fields = record, report, fields
        self.nulls = frozenset(record.data.get("nulls", ()))
        self.markers = record.markers()
        self.address_markers = record.address_markers()
        self.actual: dict[str, str] = {}
        self.conform = {
            k: self._resolved(_normal(v)) for k, v in record.conform.items() if k != "srs"
        }
        self.lookups = {k: record.lookup(m) for k, m in self.conform.items()}
        self.kind = next((m["kind"] for m in self.conform.values() if "kind" in m), None)
        self.types = {f.name: f.type for f in schema.arrow_schema()}
        self.roll_year: int | None = None
        self.other = [self._resolved(rule) for rule in record.non_parcel]
        self.address_fields = self._resolved({"field": record.address_fields})["field"]
        used = {f for m in self.conform.values() for f in m.get("field", ())}
        self.unmapped = [f for f in fields if f not in used]
        needed = {f for rule in self.other for f in rule["field"]}
        self.require(used | needed | set(self.address_fields))

    def _resolved(self, mapping: dict[str, Any]) -> dict[str, Any]:
        """A mapping with the field names of this file in place of those of the record."""
        if "field" not in mapping:
            return mapping
        return mapping | {"field": [self.name(f) for f in mapping["field"]]}

    def name(self, field: str) -> str:
        """The name of a field in this file: the record's own, or the only one that differs
        from it in case alone."""
        if field in self.actual:
            return self.actual[field]
        found = field
        if self.record.access.get("ignore_case"):
            same = [f for f in self.fields if f.lower() == field.lower()]
            if len(same) > 1:
                raise PipelineError(
                    f"{self.record.id}: {field} differs from {' and '.join(same)} in case: "
                    "name one of them"
                )
            if same:
                found = same[0]

        self.actual[field] = found
        return found

    def require(self, names) -> None:
        missing = sorted(n for n in set(names) if self.name(n) not in self.fields)
        if missing:
            raise PipelineError(f"{self.record.id}: the source has no field {', '.join(missing)}")

    def key(self, batch: pa.RecordBatch, fields: list[str]) -> list[str | None]:
        """The join key of each row as text, or None when a part of it has no value."""
        columns = [Encoded.of(batch[self.name(f)]) for f in fields]
        for field, column in zip(fields, columns, strict=True):
            if UNREADABLE in column.values:
                # The row might withhold an owner, and nothing says whose.
                raise PipelineError(
                    f"{self.record.id}: the join field {field} holds a value that is not "
                    "UTF-8 text or a number"
                )
        parts = [c.map(self._blank).rows() for c in columns]
        if len(parts) == 1:
            return parts[0]
        return [None if None in row else json.dumps(row) for row in zip(*parts, strict=True)]

    def non_parcels(self, batch: pa.RecordBatch) -> np.ndarray:
        found = np.zeros(batch.num_rows, dtype=bool)
        for rule in self.other:
            test = _tester(rule)
            for field in rule["field"]:
                found |= Encoded.of(batch[field]).where(lambda v, test=test: test(text_of(v)))
        return found

    def columns(self, batch: pa.RecordBatch, scope: str | None) -> dict[str, pa.Array]:
        """Every column of MERGED, `parcel_id` and `jurisdiction` for a geometry source,
        and those the merge needs: `name_kind`, what the first owner's name shows by itself;
        `withheld`, `address_withheld` and `use_withheld`, whether this row withholds the
        owner, the address or the use; and `names`, the owner names it gives."""
        n = batch.num_rows
        out = {name: self._column(name, m, batch) for name, m in self.conform.items()}
        for c in MERGED:
            out.setdefault(c["name"], pa.nulls(n, self.types[c["name"]]))
        self._derive(out)
        if self.record.joins is None:
            fixed = scope or self.record.jurisdiction
            if fixed is not None:
                out["jurisdiction"] = pa.repeat(pa.scalar(fixed), n)
        hit, unreadable = np.zeros(n, dtype=bool), np.zeros(n, dtype=bool)
        for name in NAMES:
            for field in self.conform.get(name, {}).get("field", ()):
                column = Encoded.of(batch[field])
                hit |= column.where(lambda v: text_of(v) in self.markers)
                # It may be a marker.
                unreadable |= column.where(lambda v: v is UNREADABLE)
        if "owner_name" in self.conform:
            self.report.add("redactedOwners", hit.sum())
            hit |= unreadable
            hit |= out["owner_name"].is_null().to_numpy(zero_copy_only=False)
            kinds = Encoded.of(out["owner_name"])
            out["name_kind"] = kinds.map(
                lambda v: "unknown" if v is None else schema.classify_owner(v)
            ).array(pa.string())
        else:
            out["name_kind"] = pa.nulls(n, pa.string())
        out["withheld"] = pa.array(hit)
        out["address_withheld"] = pa.array(self._address_withheld(batch, out))
        test = _tester(self.record.withheld_use)
        use = np.zeros(n, dtype=bool)
        for name in ("use_code", "use_desc"):
            use |= Encoded.of(out[name]).where(
                lambda v: v is not None and (test(v) or schema.names_protected_status(v))
            )
        out["use_withheld"] = pa.array(use)
        names = zip(*(out[c].to_pylist() for c in NAMES[:2]), strict=True)
        out["names"] = pa.array([[x for x in row if x] for row in names], NAME_LIST)
        years = [v for v in out["roll_year"].unique().to_pylist() if v is not None]
        self.roll_year = max([*years, self.roll_year or -math.inf], default=None)
        if self.roll_year == -math.inf:
            self.roll_year = None
        return out

    def _address_withheld(self, batch: pa.RecordBatch, out) -> np.ndarray:
        """The rows in which the source withholds the address: a marker stands in one of its
        fields, or the fields that the record lists are all blank."""
        hit = np.zeros(batch.num_rows, dtype=bool)
        mapped = {f for c in ADDRESS for f in self.conform.get(c, {}).get("field", ())}
        for field in sorted(mapped | set(self.address_fields)):
            hit |= Encoded.of(batch[field]).where(
                lambda v: v is UNREADABLE or text_of(v) in self.address_markers
            )
        # A mapped line or street left blank is itself a withholding signal, even
        # when the other source supplies a complete line or the locality is present.
        for c in ("address", "street"):
            if c in self.conform:
                hit |= out[c].is_null().to_numpy(zero_copy_only=False)
                break
        if self.address_fields:
            blank = np.ones(batch.num_rows, dtype=bool)
            for field in self.address_fields:
                blank &= Encoded.of(batch[field]).where(lambda v: self._blank(v) is None)
            hit |= blank
        self.report.add("redactedAddresses", hit.sum())
        return hit

    def raw(self, batch: pa.RecordBatch) -> pa.Array:
        """A JSON object of the unmapped columns of each row; null when all are empty."""
        names = [f for f in self.unmapped if not _is_binary(batch.schema.field(f).type)]
        columns = []
        for name in names:
            values = values_of(batch[name])
            self._unreadable("raw", sum(v is UNREADABLE for v in values))
            columns.append([_json_value(v) for v in values])
        rows = []
        for values in zip(*columns, strict=True) if columns else ():
            row = {k: v for k, v in zip(names, values, strict=True) if v is not None}
            rows.append(json.dumps(row, ensure_ascii=False, separators=(",", ":")) if row else None)
        return pa.array(rows or [None] * batch.num_rows, pa.string())

    def counted(self, column: str) -> bool:
        """Whether a value of `column` shows that this source has the column's group."""
        mapping = self.conform.get(column)
        return mapping is not None and "value" not in mapping and column not in NOT_COUNTED

    def maps_any(self, columns) -> bool:
        return any(c in self.conform for c in columns)

    # --- one column -------------------------------------------------------------------

    def _blank(self, value: Any) -> str | None:
        """The text of a value, or None for a blank and for the record's `nulls`."""
        text = text_of(value)
        return None if text in self.nulls else text

    def _column(self, name: str, mapping: dict, batch: pa.RecordBatch) -> pa.Array:
        column = schema.column(name)
        kind = self.types[name]
        if "value" in mapping:
            value = self._convert(name, column, schema.source_text(mapping["value"]))
            if value is FAILED:
                raise PipelineError(f"{self.record.id}: {name}: the constant does not fit")
            return pa.repeat(pa.scalar(value, kind), batch.num_rows)

        nulls = self.nulls.union(mapping.get("nulls", ()))
        markers = frozenset()
        if name in NAMES:
            markers = self.markers
        elif name in ADDRESS:
            markers = self.address_markers
        table = self.lookups[name]
        fields = mapping["field"]
        native = len(fields) == 1 and table is None and column["type"] == "date"
        formats = mapping.get("formats") or [f for f in [mapping.get("format")] if f]
        pivot, no_date = mapping.get("pivot"), mapping.get("null_years", ())
        faults: dict[int, str] = {}

        def clean(value):
            text = text_of(value)
            return None if text in markers or text in nulls else text

        def step(value):
            if value is UNREADABLE:
                return None, "unreadableValues"
            if native and isinstance(value, datetime.date):  # a datetime is one as well
                day = value.date() if isinstance(value, datetime.datetime) else value
                return None if day.year in no_date else day
            text = clean(value)
            if text is None:
                lost = isinstance(value, float) and text_of(value) is None
                return (None, "unreliableNumbers") if lost else None
            if table is not None:
                if text not in table:
                    return None, "lookupMisses"
                text = schema.source_text(table[text])
                if text is None:
                    return None
            if formats:
                return _dated(text, formats, pivot, no_date)
            if name in YEARS and SHORT_YEAR.fullmatch(text) and (int(text) or text == "00"):
                if pivot is None:
                    return None, "twoDigitYears"
                text = str(_whole_year(int(text), pivot))
            converted = self._convert(name, column, text, mapping.get("scale"))
            if isinstance(converted, datetime.date) and converted.year in no_date:
                return None
            return (None, "unconverted") if converted is FAILED else converted

        if "fallback" in mapping:
            # Preserve leading zeros. Treat declared nulls as missing before selecting.
            values = pa.nulls(batch.num_rows, type=pa.string())
            for field in fields:
                part = Encoded.of(batch[field])
                self._unreadable(name, part.where(lambda v: v is UNREADABLE).sum())
                values = pc.coalesce(values, part.map(clean).array(pa.string()))
            source = Encoded.of(values)
        elif "sum" in mapping:
            source = self._sum(name, [batch[f] for f in fields], clean)
        elif len(fields) == 1:
            source = Encoded.of(batch[fields[0]])
        else:
            columns = [Encoded.of(batch[f]) for f in fields]
            for c in columns:
                self._unreadable(name, c.where(lambda v: v is UNREADABLE).sum())
            parts = [c.map(clean).rows() for c in columns]
            joined = pa.array(
                [" ".join(p for p in row if p is not None) for row in zip(*parts, strict=True)],
                pa.string(),
            )
            source = Encoded.of(joined)
        values = []
        for i, value in enumerate(source.values):
            result = step(value)
            if isinstance(result, tuple):
                result, faults[i] = result
            if result is None and name in ("use_class", "owner_kind"):
                result = "unknown"
            values.append(result)
        if faults:
            occurrences = np.bincount(source.index, minlength=len(source.values))
            for i, reason in faults.items():
                if occurrences[i]:
                    self._fault(reason, name, occurrences[i])
        return Encoded(values, source.index).array(kind)

    def _sum(self, name: str, columns: list, clean: Callable[[Any], str | None]) -> Encoded:
        """The sum of several fields as text. A blank is left out; a row in which one of them
        is no number has no sum."""
        n = len(columns[0])
        total, some, bad = np.zeros(n), np.zeros(n, dtype=bool), np.zeros(n, dtype=bool)
        for array in columns:
            column = Encoded.of(array)
            self._unreadable(name, column.where(lambda v: v is UNREADABLE).sum())
            texts = column.map(clean)
            # A number too large to be exact has no text, and is not a blank either.
            bad |= column.where(
                lambda v: (
                    v is UNREADABLE
                    or (isinstance(v, float) and not math.isnan(v) and text_of(v) is None)
                )
            )
            bad |= texts.where(lambda t: t is not None and not NUMBER.fullmatch(t))
            numbers = texts.map(lambda t: float(t) if t and NUMBER.fullmatch(t) else None)
            some |= numbers.where(lambda v: v is not None)
            total += np.array([v or 0.0 for v in numbers.values])[numbers.index]
        if bad.any():
            self._fault("unconverted", name, bad.sum())
        # Cents that do not add up in binary: no agency publishes more than six decimals.
        rows = [
            schema.source_text(round(float(t), 6)) if ok else None
            for t, ok in zip(total, some & ~bad, strict=True)
        ]
        return Encoded.of(pa.array(rows, pa.string()))

    def _fault(self, reason: str, name: str, n: int) -> None:
        self.report.add(reason, n)
        by_column = self.report.detail.setdefault(reason, {})
        label = f"{self.record.id}:{name}"
        by_column[label] = by_column.get(label, 0) + int(n)

    def _unreadable(self, name: str, n: int) -> None:
        if n:
            self._fault("unreadableValues", name, n)

    def _convert(self, name: str, column: dict, text: str | None, scale: float | None = None):
        """`text` as the type of a column, or FAILED."""
        if text is None:
            return None
        kind = column["type"]
        if kind == "string":
            if "enum" in column and text not in column["enum"]:
                return FAILED
            if name == "jurisdiction" and not matches(name, self.record.country, text):
                return FAILED
            return text
        if kind == "date":
            try:
                return datetime.date.fromisoformat(text) if ISO_DATE.fullmatch(text) else FAILED
            except ValueError:
                return FAILED
        if not NUMBER.fullmatch(text):
            return FAILED
        number = float(text) * (scale or 1)
        if not math.isfinite(number):
            return FAILED
        if kind == "float64":
            return number
        if not number.is_integer() or not -(2**31) <= number < 2**31:
            return FAILED
        if name == "last_sale_month" and not 1 <= number <= 12:
            return FAILED
        if name == "year_built" and number == 0:
            return None
        return int(number)

    def _derive(self, out: dict[str, pa.Array]) -> None:
        """The columns that follow from others of the same source."""
        if "address" not in self.conform and any(p in self.conform for p in ADDRESS_PARTS):
            parts = [out[p].to_pylist() for p in ADDRESS_PARTS]
            rows = (" ".join(filter(None, row)) or None for row in zip(*parts, strict=True))
            out["address"] = pa.array(rows, pa.string())
        if "last_sale_date" in self.conform:
            date = out["last_sale_date"]
            out["last_sale_year"] = pc.year(date).cast(pa.int32())
            out["last_sale_month"] = pc.month(date).cast(pa.int32())
        elif "last_sale_month" in self.conform:
            known = out["last_sale_year"].is_valid()
            out["last_sale_month"] = pc.if_else(known, out["last_sale_month"], None)
        if any(v in self.conform for v in VALUES):
            n = len(out["value_kind"])
            if self.kind:
                out["value_kind"] = pa.repeat(pa.scalar(self.kind), n)
            some = np.zeros(n, dtype=bool)
            for v in VALUES:
                some |= out[v].is_valid().to_numpy(zero_copy_only=False)
            known = out["value_kind"].is_valid().to_numpy(zero_copy_only=False)
            lost = some & ~known
            if lost.any():
                # A number whose meaning is unknown could be read as the wrong kind.
                self.report.add("valuesWithoutKind", lost.sum())
                for v in VALUES:
                    out[v] = pc.if_else(pa.array(known), out[v], None)
            out["value_kind"] = pc.if_else(pa.array(some), out["value_kind"], None)
        else:
            out["value_kind"] = pa.nulls(len(out["value_kind"]), pa.string())


def _normal(mapping) -> dict[str, Any]:
    """Every form of a mapping as an object, its `field` a list."""
    if isinstance(mapping, str):
        return {"field": [mapping]}
    if isinstance(mapping, list):
        return {"field": mapping}
    if "fallback" in mapping:
        return mapping | {"field": mapping["fallback"]}
    if "sum" in mapping:
        return mapping | {"field": mapping["sum"]}
    if "field" in mapping and isinstance(mapping["field"], str):
        return mapping | {"field": [mapping["field"]]}
    return mapping


def _tester(rule: dict[str, Any]) -> Callable[[str | None], bool]:
    """Whether a text is one of the `values` of a rule or fits its `pattern`."""
    values = frozenset(rule.get("values", ()))
    pattern = re.compile(rule["pattern"]) if "pattern" in rule else None
    return lambda t: (
        t is not None
        and (t in values or (pattern is not None and pattern.fullmatch(t) is not None))
    )


def _whole_year(year: int, pivot: int) -> int:
    return year + (2000 if year <= pivot else 1900)


def _dated(text: str, formats: list[str], pivot: int | None, no_date):
    """The date of a text by the first format that fits it."""
    for format in formats:
        try:
            day = datetime.datetime.strptime(text, format).date()
        except ValueError:
            continue
        if "%y" in format:
            if pivot is None:
                return None, "twoDigitYears"
            try:
                day = day.replace(year=_whole_year(day.year % 100, pivot))
            except ValueError:  # 29 February of 1900
                return None, "unconverted"
        return None if day.year in no_date else day
    return None, "unconverted"


def _is_binary(type: pa.DataType) -> bool:
    return pa.types.is_binary(type) or pa.types.is_large_binary(type)


def _json_value(value: Any) -> Any:
    if isinstance(value, float) and not math.isfinite(value):
        return None
    if isinstance(value, datetime.date):
        return text_of(value)
    return None if value is UNREADABLE or value == "" else value
