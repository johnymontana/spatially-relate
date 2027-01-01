"""Overlaps within a regional harvest of HM Land Registry INSPIRE polygons."""

from __future__ import annotations

import json
import re
from dataclasses import dataclass
from hashlib import sha256
from pathlib import Path

import pyarrow as pa
import pyarrow.parquet as pq

from .record import Record, matches
from .work import PipelineError, Report, sql_text

KEY = b"parcels:inspire"
PREFIX = {"gb-eng-inspire": "E", "gb-wls-inspire": "W"}
SALES = ("last_sale_date", "last_sale_price", "last_sale_year", "last_sale_month")


def validate(record: Record, tables: list[Record]) -> None:
    """The only values shared across authorities must be sales joined to the same ID.
    A source with local facts or redactions would need to reconcile them before dropping rows.
    """
    if record.id not in PREFIX:
        return
    parcel_id = record.conform.get("parcel_id")
    if (
        record.country != "gb"
        or record.id != f"gb-{record.region}-inspire"
        or not isinstance(parcel_id, str)
        or set(record.conform) - {"srs", "parcel_id"}
        or not record.access.get("parts")
        or any(not code.startswith(PREFIX[record.id]) for code in record.access["parts"])
        or any(r.data["owners"]["present"] or "withheld" in r.data for r in [record, *tables])
        or any(
            t.access.get("parts")
            or t.jurisdiction
            or t.join_fields("geometry") != [parcel_id]
            or set(t.conform) - set(SALES)
            or ("via" in t.data and not t.data["via"].get("unique"))
            for t in tables
        )
    ):
        raise PipelineError(
            "INSPIRE overlaps require authority files with geometry and ID only "
            "and unpartitioned sales joined by ID without owners or redactions"
        )


def prepare(con, scratch: Path, report: Report) -> None:
    """Only repeated IDs need a regional comparison. Keep the usual jurisdiction-specific
    geometry identity for stacks and use a second, authority-independent one for this step.
    """
    path = sql_text(scratch / "features/jurisdiction=*/*.parquet")
    con.execute(f"""CREATE TEMP VIEW occurrences AS
        SELECT parcel_id, footprint, jurisdiction, identity
        FROM read_parquet({path}, hive_partitioning = true)""")
    con.execute("""CREATE TEMP TABLE inspire_overlaps AS
        WITH repeated AS (SELECT parcel_id FROM occurrences GROUP BY parcel_id HAVING count(*) > 1),
        shapes AS (
            SELECT parcel_id, footprint, jurisdiction, identity, count(*) AS copies
            FROM occurrences SEMI JOIN repeated USING (parcel_id) GROUP BY ALL
        )
        SELECT parcel_id, jurisdiction, identity, copies,
            list(jurisdiction ORDER BY jurisdiction) OVER (PARTITION BY parcel_id, footprint)
                AS authorities,
            count(DISTINCT footprint) OVER (PARTITION BY parcel_id) > 1 AS conflict
        FROM shapes""")
    duplicates, conflicts = con.execute("""SELECT
        coalesce(sum(copies) FILTER (jurisdiction <> authorities[1]), 0),
        count(DISTINCT parcel_id) FILTER (conflict) FROM inspire_overlaps""").fetchone()
    report.add("inspireDuplicates", duplicates)
    report.add("inspireConflictingIds", conflicts)
    if conflicts:
        report.warn(f"{conflicts} INSPIRE IDs have distinct footprints: sales withheld")


def survivors(source: str, tables: int) -> str:
    """Do not attach a transaction to several different footprints of one ID."""
    clear = ", ".join(
        f"CASE WHEN NOT coalesce(o.conflict, FALSE) THEN f.join_{i} END AS join_{i}"
        for i in range(tables)
    )
    replace = f" REPLACE ({clear})" if clear else ""
    return f"""SELECT f.*{replace} FROM {source} f
        LEFT JOIN inspire_overlaps o USING (parcel_id, identity)
        WHERE o.jurisdiction IS NULL OR o.jurisdiction = o.authorities[1]"""


@dataclass(frozen=True)
class Entry:
    """Only the authority codes and conflict bit go in the footer."""

    number: str
    aliases: tuple[str, ...]
    conflict: bool

    def numbers(self, key: str) -> set[str]:
        canonical = key.split("/", 2)[1]
        return {f"gb/{code}/{self.number}" for code in (canonical, *self.aliases)}


def outputs(con) -> dict[str, Entry]:
    rows = con.execute("""SELECT k.key, k.parcel_id, o.authorities, o.conflict FROM keyed k
        JOIN inspire_overlaps o USING (parcel_id, identity) WHERE o.conflict OR len(o.authorities) > 1""")
    return {
        key: Entry(number, tuple(codes[1:]), conflict)
        for key, number, codes, conflict in rows.fetchall()
    }


def metadata(entries: dict[str, Entry]) -> dict[bytes, bytes]:
    data = {
        sha256(key.encode()).hexdigest(): {"aliases": e.aliases, "conflict": e.conflict}
        for key, e in entries.items()
    }
    return {KEY: json.dumps(data, sort_keys=True, separators=(",", ":")).encode()}


def _unique(pairs):
    result = dict(pairs)
    if len(result) != len(pairs):
        raise ValueError
    return result


def read(con, paths: list[Path]) -> dict[str, Entry]:
    """Resolve each digest against its own file before a removal or rewrite. A bad alias
    could leave a parcel published. Never repeat the value in an error.
    """
    found = {}
    for path in paths:
        raw = (pq.read_metadata(path).metadata or {}).get(KEY)
        if raw is None:
            # A current INSPIRE file with no overlaps carries an explicit {}.
            # Inspect actual geometry sources, even without credits or a partition path.
            sources = ", ".join(map(sql_text, PREFIX))
            if con.execute(f"""SELECT 1 FROM read_parquet({sql_text(path)}, hive_partitioning = false)
                WHERE source_id IN ({sources}) LIMIT 1""").fetchall():
                raise PipelineError("missing INSPIRE metadata: rebuild the regional harvest")
            continue
        try:
            data = json.loads(raw, object_pairs_hook=_unique)
            if not isinstance(data, dict) or not all(
                re.fullmatch("[0-9a-f]{64}", value) for value in data
            ):
                raise ValueError
            if not data:
                continue
            con.register("inspire_keys", pa.table({"digest": list(data)}))
            try:
                sale = " OR ".join(f"{c} IS NOT NULL" for c in SALES)
                rows = con.execute(f"""SELECT digest, key, parcel_id, source_id, jurisdiction,
                    {sale} FROM read_parquet({sql_text(path)}, hive_partitioning = false)
                    JOIN inspire_keys ON sha256(key) = digest""").fetchall()
            finally:
                con.unregister("inspire_keys")
            for digest, key, number, source, code, sold in rows:
                item = data.pop(digest)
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
                        and matches("jurisdiction", "gb", c)
                        for c in [code, *aliases]
                    )
                    or [code, *aliases] != sorted({code, *aliases})
                    or key in found
                ):
                    raise ValueError
                found[key] = Entry(number, tuple(aliases), conflict)
            if data:
                raise ValueError
        except (ValueError, KeyError, TypeError, RecursionError):
            raise PipelineError("invalid INSPIRE metadata") from None
    return found


def compare(con, public: list[Path], full: list[Path]) -> None:
    """All alias information on shared keys must agree, including omissions."""
    expected = read(con, full)
    actual = read(con, public)
    if expected == actual:
        return
    changed = [k for k in expected.keys() | actual.keys() if expected.get(k) != actual.get(k)]
    con.register("changed_ins", pa.table({"key": changed}))
    try:
        source = ", ".join(map(sql_text, public))
        if con.execute(f"""SELECT 1 FROM read_parquet([{source}], hive_partitioning = false)
            SEMI JOIN changed_ins USING (key) LIMIT 1""").fetchall():
            raise PipelineError("INSPIRE metadata differs from the full profile")
    finally:
        con.unregister("changed_ins")
