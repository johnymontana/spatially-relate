"""Opt-in, local WGS 84 source history. Requires the geo extra.

Each change set is one complete revision of one namespace. Materialize
historical features separately from the active graph and field observations.
"""
from contextlib import closing
from datetime import datetime
from hashlib import sha256
import json
import sqlite3

from shapely.geometry import shape


def _encode(value):
    return json.dumps(value, sort_keys=True, separators=(",", ":"), allow_nan=False)


def _name(value):
    if not isinstance(value, str) or not value.strip() or len(value) > 256:
        raise ValueError("Expected a non-empty identifier up to 256 characters")
    return value


def _time(value):
    if not isinstance(value, str) or len(value) != 20:
        raise ValueError("Expected whole UTC seconds in YYYY-MM-DDTHH:MM:SSZ")
    datetime.strptime(value, "%Y-%m-%dT%H:%M:%SZ")
    return value


def _geometry(value):
    if not isinstance(value, dict) or set(value) != {"type", "coordinates"}:
        raise ValueError("Supply a GeoJSON geometry in WGS 84")
    geom = shape(value)
    if geom.is_empty or not geom.is_valid or geom.has_z:
        raise ValueError("Expected valid, non-empty 2D geometry")
    west, south, east, north = geom.bounds
    if not (-180 <= west <= east <= 180 and -90 <= south <= north <= 90) or east - west > 180:
        raise ValueError("Expected regional, non-wrapping WGS 84 coordinates")
    return geom


def _transition(change, previous):
    op = change.get("op")
    if op not in ("insert", "update", "delete"):
        raise ValueError("Unknown change operation")
    if (op == "insert") != (previous is None):
        raise ValueError("Insert requires an absent ID. Other operations require a live ID")
    if op == "delete":
        if set(change) != {"op", "id"}:
            raise ValueError("Delete cannot carry feature data")
        return None
    if set(change) - {"op", "id", "properties", "geometry"}:
        raise ValueError("Unknown feature change field")
    feature = previous or {"type": "Feature", "id": change["id"], "properties": {}}
    if "geometry" in change:
        feature["geometry"] = change["geometry"]
    _geometry(feature.get("geometry"))
    props = change.get("properties", {})
    if not isinstance(props, dict):
        raise ValueError("Expected a property patch")
    for name, value in props.items():
        _name(name)
        if value is None:
            feature["properties"].pop(name, None)
        else:
            feature["properties"][name] = value
    if len(_encode(feature).encode()) > 512 * 1024:
        raise ValueError("Materialized feature exceeds 512 KiB")
    return feature


def _head(db, source):
    return db.execute("SELECT revision, valid_from FROM batches WHERE source=? "
                      "ORDER BY revision DESC LIMIT 1", (source,)).fetchone() or (0, "")


class SourceHistory:
    """Single-file ledger with atomic, ordered revisions and explicit tombstones."""

    def __init__(self, path):
        if str(path) in ("", ":memory:"):
            raise ValueError("History needs a persistent SQLite path")
        self.path = path
        with closing(sqlite3.connect(path)) as db:
            db.executescript("""
                CREATE TABLE IF NOT EXISTS batches(
                    source TEXT, revision INTEGER, valid_from TEXT, digest TEXT, dependencies TEXT,
                    PRIMARY KEY(source, revision));
                CREATE TABLE IF NOT EXISTS edits(
                    source TEXT, id TEXT, revision INTEGER, owner TEXT, feature TEXT,
                    PRIMARY KEY(source, id, revision));
                CREATE INDEX IF NOT EXISTS by_batch ON edits(source, revision);
            """)

    def apply(self, batch, *, preview=False):
        """Validate the full batch. Return affected IDs or recognize a committed replay."""
        fields = {"source", "partition", "revision", "base", "validFrom", "dependencies",
                  "complete", "count", "changes"}
        if set(batch) != fields:
            raise ValueError("Incomplete or unknown change set fields")
        source, owner = _name(batch["source"]), _name(batch["partition"])
        at = _time(batch["validFrom"])
        revision, base = batch["revision"], batch["base"]
        if type(base) is not int or type(revision) is not int or not 0 <= base < 2**63 - 1 or revision != base + 1:
            raise ValueError("Expected consecutive integer revisions")
        changes, deps = batch["changes"], batch["dependencies"]
        if (batch["complete"] is not True or not isinstance(changes, list)
                or type(batch["count"]) is not int or not 1 <= len(changes) == batch["count"] <= 1024):
            raise ValueError("Expected a complete delivery of 1 to 1,024 changes")
        if not isinstance(deps, dict) or source in deps or len(deps) > 64:
            raise ValueError("Expected up to 64 external source dependencies")
        data = _encode(batch).encode()
        if len(data) > 2 * 1024 * 1024:
            raise ValueError("Delivery exceeds 2 MiB")
        digest = sha256(data).hexdigest()
        with closing(sqlite3.connect(self.path)) as db, db:
            db.execute("BEGIN" if preview else "BEGIN IMMEDIATE")
            seen = db.execute("SELECT digest FROM batches WHERE source=? AND revision=?",
                              (source, revision)).fetchone()
            report = {"revision": revision, "source": source, "affectedKeys": [], "replay": bool(seen)}
            if seen:
                if seen[0] != digest:
                    raise ValueError("Conflicting replay")
                return report
            current, start = _head(db, source)
            if current != base or at <= start:
                raise ValueError("Stale base, sequence gap or out-of-order validity time")
            for name, expected in deps.items():
                actual, since = _head(db, _name(name))
                if type(expected) is not int or actual == 0 or actual != expected or since > at:
                    raise ValueError("Missing or incompatible dependency " + name)
            keys = set()
            for change in changes:
                if not isinstance(change, dict):
                    raise ValueError("Expected an object per change")
                key = _name(change.get("id"))
                if key in keys:
                    raise ValueError("Duplicate change ID")
                keys.add(key)
                row = db.execute("SELECT owner, feature FROM edits WHERE source=? AND id=? "
                                 "ORDER BY revision DESC LIMIT 1", (source, key)).fetchone()
                if row and row[0] != owner:
                    raise ValueError("Partition ownership conflict")
                previous = row[1] if row else None
                result = _transition(change, json.loads(previous) if previous else None)
                encoded = _encode(result) if result else None
                if encoded == previous:
                    continue
                report["affectedKeys"].append(key)
                if not preview:
                    db.execute("INSERT INTO edits VALUES (?,?,?,?,?)", (source, key, revision, owner, encoded))
            if not preview:
                db.execute("INSERT INTO batches VALUES (?,?,?,?,?)",
                           (source, revision, at, digest, _encode(deps)))
            return report

    def snapshot(self, source, *, revision=None, at=None, intersects=None):
        """Return an ordered GeoJSON collection as of a revision or UTC instant.

        The optional intersects argument is a regional GeoJSON geometry.
        """
        if revision is not None and at is not None:
            raise ValueError("Choose a revision or UTC time")
        if revision is not None and (type(revision) is not int or not 0 < revision < 2**63):
            raise ValueError("Invalid revision")
        region = _geometry(intersects) if intersects is not None else None
        with closing(sqlite3.connect(self.path)) as db:
            db.execute("BEGIN")
            cutoff = _time(at) if at is not None else "9999-12-31T23:59:59Z"
            row = db.execute("SELECT revision, valid_from, digest, dependencies FROM batches "
                             "WHERE source=? AND valid_from<=? AND (? IS NULL OR revision=?) "
                             "ORDER BY revision DESC LIMIT 1",
                             (_name(source), cutoff, revision, revision)).fetchone()
            if not row:
                raise ValueError("No matching revision")
            number, start, digest, dependencies = row
            end = db.execute("SELECT valid_from FROM batches WHERE source=? AND revision=?",
                             (source, number + 1)).fetchone()
            features = []
            rows = db.execute("""
                SELECT e.feature FROM edits e JOIN (
                    SELECT id, max(revision) AS latest FROM edits
                    WHERE source=? AND revision<=? GROUP BY id
                ) x ON e.id=x.id AND e.revision=x.latest
                WHERE e.source=? AND e.feature IS NOT NULL ORDER BY e.id
            """, (source, number, source))
            for text, in rows:
                feature = json.loads(text)
                if region is None or region.intersects(shape(feature["geometry"])):
                    features.append(feature)
            return {"type": "FeatureCollection", "source": source, "revision": number,
                    "validFrom": start, "validUntil": end[0] if end else None, "batchSHA256": digest,
                    "dependencies": json.loads(dependencies), "features": features}
