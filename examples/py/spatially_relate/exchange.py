"""Bounded WGS84 exchange for a frozen Relate snapshot. Install [exchange]."""

from collections import Counter
from contextlib import closing, contextmanager
from hashlib import sha256
import json
import math
from pathlib import Path
import sqlite3
import tempfile

import pyarrow as pa
import pyarrow.parquet as pq
from pyproj import CRS
import shapely

from . import _geometry, _ident


TYPES = {"text": pa.string(), "number": pa.float64(), "integer": pa.int64(), "boolean": pa.bool_()}
EDGE = ["sourceLabel", "sourceKey", "targetLabel", "targetKey", "type", "direction", "key"]
GEO = {
    "version": "1.0.0",
    "primary_column": "geometry",
    "columns": {
        "geometry": {
            "encoding": "WKB",
            "geometry_types": [],
            "crs": CRS.from_user_input("OGC:CRS84").to_json_dict(),
        }
    },
}


def digest(path):
    h = sha256()
    with open(path, "rb") as stream:
        for block in iter(lambda: stream.read(65536), b""):
            h.update(block)
    return h.hexdigest()


@contextmanager
def staged(target):
    """Publish to a new sibling directory only after every file has closed."""
    target = Path(target)
    if target.exists():
        raise FileExistsError(target)
    with tempfile.TemporaryDirectory(dir=target.parent, prefix=".exchange-") as folder:
        root = Path(folder) / "payload"
        root.mkdir()
        yield root
        if target.exists():
            raise FileExistsError(target)
        root.rename(target)


def _schema(fields, edge=False):
    names = EDGE if edge else ["key"]
    columns = [pa.field(k, pa.string(), nullable=False) for k in names]
    reserved = {n.lower() for n in (*names, "geometry", "fid", "geom", "loc", "srid", "frame")}
    for name, kind in fields.items():
        _ident(name, "selected field")
        if name.lower() in reserved or kind not in TYPES:
            raise ValueError(f"Invalid or reserved field {name} / {kind}")
        reserved.add(name.lower())
        columns.append(pa.field(name, TYPES[kind]))
    if edge:
        return pa.schema(columns)
    columns.append(pa.field("geometry", pa.binary(), nullable=False))
    return pa.schema(columns, metadata={b"geo": json.dumps(GEO).encode()})


def _fields(source, fields, losses, edge):
    omitted = {"key"} if edge else {"key", "loc", "srid", "geom", "frame"}
    for name in source.keys() - fields.keys() - omitted:
        losses[f"omitted.{name}"] += 1
    result = {}
    for name, kind in fields.items():
        value = source.get(name)
        if value is not None:
            if kind == "text" and type(value) is int:
                value = str(value)
                losses[f"integer-to-text.{name}"] += 1
            elif not (
                (kind == "text" and isinstance(value, str))
                or (
                    kind == "number"
                    and type(value) in (int, float)
                    and math.isfinite(value)
                    and (type(value) is float or abs(value) <= 2**53 - 1)
                )
                or (kind == "integer" and type(value) is int and -(2**63) <= value < 2**63)
                or (kind == "boolean" and type(value) is bool)
            ):
                losses[f"unsupported-to-null.{name}"] += 1
                value = None
        result[name] = value
    return result


def _key(value):
    if type(value) is int:
        return str(value)
    if not isinstance(value, str) or not value.strip():
        raise ValueError("Expected an exact string or integer key")
    return value


def _rows(conn, name, edge, page):
    query = (
        f"MATCH (a)-[r:{name}]->(b) WHERE id(r)>$after RETURN id(r) AS cursor, "
        "properties(r) AS props, labels(a) AS al, labels(b) AS bl, a.key AS ak, b.key AS bk"
        if edge
        else f"MATCH (a:{name}) WHERE id(a)>$after RETURN id(a) AS cursor, properties(a) AS props"
    )
    after = -1
    while True:
        batch = conn.execute(
            query + " ORDER BY cursor LIMIT $limit", {"after": after, "limit": page}
        ).fetchall()
        if not batch:
            return
        for row in batch:
            if row["cursor"] <= after:
                raise ValueError("Non-advancing snapshot cursor")
            after = row["cursor"]
            yield row


def _records(conn, names, fields, edge, page, index, losses, cancelled):
    for name in names:
        for raw in _rows(conn, name, edge, page):
            if cancelled():
                raise InterruptedError("Cancelled GIS export")
            props = raw["props"]
            key = _key(props.get("key"))
            result = {"key": key, **_fields(props, fields, losses, edge)}
            if edge:
                for prefix, side in [("source", "a"), ("target", "b")]:
                    node = _key(raw[side + "k"])
                    matching = [
                        label
                        for label in raw[side + "l"]
                        if index.execute(
                            "SELECT 1 FROM nodes WHERE label=? AND key=?", (label, node)
                        ).fetchone()
                    ]
                    if len(matching) != 1:
                        raise ValueError("Edge needs exactly one selected layer per endpoint")
                    result[prefix + "Label"], result[prefix + "Key"] = matching[0], node
                result.update(type=name, direction="forward")
                index.execute("INSERT INTO edges VALUES (?,?,?,?,?,?,?)", [result[k] for k in EDGE])
            else:
                if (
                    props.get("frame") is not None
                    or props.get("srid", getattr(props.get("loc"), "srid", None)) != 4326
                ):
                    raise ValueError("Expected EPSG:4326, reproject before exchange")
                shape = _geometry(props)
                if (
                    shape is None
                    or shape.is_empty
                    or not shape.is_valid
                    or shapely.get_coordinate_dimension(shape) != 2
                ):
                    raise ValueError("Expected valid nonempty XY geometry")
                w, s, e, n = shape.bounds
                if not (-180 <= w <= e <= 180 and -90 <= s <= n <= 90):
                    raise ValueError("Outside WGS84 domain")
                index.execute("INSERT INTO nodes VALUES (?,?)", (name, key))
                result["geometry"] = shapely.to_wkb(shape, byte_order=1)
            yield result


def _write(path, schema, records, page, budget, cancelled):
    count = high = pending = 0
    batch = []
    with pq.ParquetWriter(path, schema, compression="zstd", use_dictionary=False) as writer:

        def flush():
            nonlocal high, count, pending
            if not batch:
                return
            if cancelled():
                raise InterruptedError("Cancelled GIS export")
            table = pa.Table.from_pylist(batch, schema=schema)
            if table.nbytes > budget:
                raise ValueError("Arrow batch exceeded the buffer budget")
            high = max(high, table.nbytes)
            writer.write_table(table)
            count += table.num_rows
            pending = 0
            batch.clear()

        for row in records:
            estimate = sum(
                16
                + (len(v.encode()) if isinstance(v, str) else len(v) if isinstance(v, bytes) else 8)
                for v in row.values()
            )
            if estimate > budget:
                raise ValueError("A single feature exceeds the buffer budget")
            if len(batch) >= page or pending + estimate > budget:
                flush()
            batch.append(row)
            pending += estimate
        flush()
    return {
        "rows": count,
        "maxArrowBytes": high,
        "bytes": path.stat().st_size,
        "sha256": digest(path),
    }


def export_snapshot(
    conn,
    target,
    *,
    edition,
    layers,
    relationships=(),
    edge_fields=None,
    page=512,
    buffer_bytes=2**20,
    cancelled=lambda: False,
):
    """Stream selected WGS84 layers and keyed, directed edges to a new directory.

    Supply a stable read-only snapshot, a label → {field: type} mapping, relationship
    types and a shared edge field schema. Keys, geometries and endpoints are implicit.
    """
    if not isinstance(edition, str) or not edition.strip() or not layers:
        raise ValueError("Supply an edition and at least one feature layer")
    if not 1 <= page <= 4096 or not 1024 <= buffer_bytes <= 64 * 2**20:
        raise ValueError("Invalid page or Arrow budget")
    edges = tuple(relationships)
    for name in (*layers, *edges):
        _ident(name, "layer or relationship")
    if len({n.lower() for n in (*layers, "relationships")}) != len(layers) + 1 or len(
        set(edges)
    ) != len(edges):
        raise ValueError("Colliding layer or relationship names")
    files = {}
    report = {
        "schema": 1,
        "edition": edition,
        "layers": layers,
        "edgeTypes": list(edges),
        "edgeFields": edge_fields or {},
        "pageRows": page,
        "bufferBytes": buffer_bytes,
        "axis": "longitude,latitude",
        "files": files,
    }
    with staged(target) as root:
        with closing(sqlite3.connect(root.parent / "identities.sqlite")) as index:
            index.executescript("""
                PRAGMA cache_size=-2048;
                CREATE TABLE nodes(label TEXT,key TEXT,PRIMARY KEY(label,key)) WITHOUT ROWID;
                CREATE TABLE edges(a,b,c,d,e,f,g,PRIMARY KEY(a,b,c,d,e,f,g)) WITHOUT ROWID;
            """)
            for label, fields in [*layers.items(), ("relationships", edge_fields or {})]:
                edge = label == "relationships"
                schema = _schema(fields, edge)
                losses = Counter()
                rows = _records(
                    conn, edges if edge else [label], fields, edge, page, index, losses, cancelled
                )
                filename = label + ".parquet"
                files[filename] = _write(
                    root / filename, schema, rows, page, buffer_bytes, cancelled
                )
                files[filename]["losses"] = dict(losses)
        if cancelled():
            raise InterruptedError("Cancelled before publish")
        (root / "manifest.json").write_text(
            json.dumps(report, indent=2, sort_keys=True) + "\n", encoding="utf8"
        )
    return report
