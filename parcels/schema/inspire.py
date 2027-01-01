"""The INSPIRE overlap metadata shared by the row checker and streaming pipeline."""

from __future__ import annotations

import json
import re
from dataclasses import dataclass
from hashlib import sha256

from . import column

KEY = b"parcels:inspire"
PREFIX = {"gb-eng-inspire": "E", "gb-wls-inspire": "W"}
SALES = ("last_sale_date", "last_sale_price", "last_sale_year", "last_sale_month")


@dataclass(frozen=True)
class Entry:
    """Only the authority codes and conflict bit go in the footer."""

    number: str
    aliases: tuple[str, ...]
    conflict: bool

    def numbers(self, key: str) -> set[str]:
        canonical = key.split("/", 2)[1]
        return {f"gb/{code}/{self.number}" for code in (canonical, *self.aliases)}


def _unique(pairs):
    result = dict(pairs)
    if len(result) != len(pairs):
        raise ValueError
    return result


def decode(raw: bytes | None, required: bool) -> dict:
    if raw is None:
        if required:
            raise ValueError("missing INSPIRE metadata: rebuild the regional harvest")
        return {}
    try:
        data = json.loads(raw.decode(), object_pairs_hook=_unique)
        if (
            not required
            or not isinstance(data, dict)
            or not all(re.fullmatch("[0-9a-f]{64}", value) for value in data)
        ):
            raise ValueError
        return data
    except (ValueError, RecursionError):
        raise ValueError("invalid INSPIRE metadata") from None


def resolve(data: dict, rows) -> dict[str, Entry]:
    """Each digest has exactly one row in this file. Each alias is a higher code
    in the same country subdivision. A conflicting footprint cannot have sale facts.
    """
    pending = data.copy()
    found = {}
    pattern = column("jurisdiction")["patterns"]["gb"]
    try:
        for digest, key, number, source, code, sold in rows:
            item = pending.pop(digest)
            aliases = item["aliases"]
            conflict = item["conflict"]
            if (
                set(item) != {"aliases", "conflict"}
                or type(conflict) is not bool
                or (conflict and sold)
                or not (aliases or conflict)
                or not isinstance(aliases, list)
                or not all(
                    isinstance(c, str)
                    and c.isascii()
                    and c.startswith(PREFIX[source])
                    and re.fullmatch(pattern, c)
                    for c in [code, *aliases]
                )
                or [code, *aliases] != sorted({code, *aliases})
                or not isinstance(number, str)
                or not key.startswith(f"gb/{code}/")
                or key in found
            ):
                raise ValueError
            found[key] = Entry(number, tuple(aliases), conflict)
        if pending:
            raise ValueError
    except (ValueError, KeyError, TypeError):
        raise ValueError("invalid INSPIRE metadata") from None
    return found


def check(raw: bytes | None, rows: list[dict]) -> list[str]:
    """Reference check for small files, without DuckDB."""
    try:
        data = decode(raw, any(row["source_id"] in PREFIX for row in rows))
        if data:
            resolve(
                data,
                (
                    (
                        digest,
                        row["key"],
                        row["parcel_id"],
                        row["source_id"],
                        row["jurisdiction"],
                        any(row[c] is not None for c in SALES),
                    )
                    for row in rows
                    if row["key"] is not None
                    and (digest := sha256(row["key"].encode()).hexdigest()) in data
                ),
            )
        return []
    except ValueError as exc:
        return [str(exc)]
