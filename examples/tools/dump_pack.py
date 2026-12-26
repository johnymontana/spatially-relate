#!/usr/bin/env python3
"""Dump a relate-db directory store to a browser store pack.

A pack is how a store built by the CLI reaches the browser app: a directory
of static files the app fetches and loads through the engine's public API
(``RelateDb.execute`` with parameters) — no snapshot injection, no engine
internals. It holds::

    <out-dir>/manifest.json          what the store holds, part by part
    <out-dir>/n-<Labels>.jsonl.gz    one node part per distinct label set
    <out-dir>/r-<From>-<TYPE>-<To>.jsonl.gz   one relationship part per
                                     (start label, type, end label)

Each part is JSON Lines, one row per node or relationship, so the app can
load a part in batches (``UNWIND $rows AS row ...``) and load only the parts
a story, a layer or a query needs. The manifest carries everything needed to
build each part's statement and to describe the store before anything is
loaded: labels, counts, property names, which properties are points or
temporals, and which node parts a relationship part needs first.

Rows:

- a node row is its property map;
- a relationship row is ``{"a": <start key>, "b": <end key>, "p": {...}}``.

Property values are JSON: ``null``, booleans, numbers, strings and lists
pass through. A point is written as ``[x, y]`` (or ``[x, y, z]``) and a
datetime, date or time as its ISO string, to the nanosecond and with its
zone name where it has them; the manifest names those properties per part
(``points``, ``temporals``, the latter with the kind: ``datetime``,
``localdatetime``, ``date``, ``time`` or ``localtime``) so the loader can
rebuild them. Anything else fails the dump with the property named.

Every node must carry a string ``key`` (convention stores do — see
``docs/conventions.md``). Relationship endpoints are matched on their first
label (in sorted order) and that key, which the convention makes unique.
Rows are written in stable key order and the gzip stream carries no
timestamp, so a rebuild of the same store gives the same bytes.

Usage::

    python examples/tools/dump_pack.py <store-dir> <out-dir> [--plain]

``--plain`` writes uncompressed ``.jsonl`` parts: larger, but they diff — the
form the committed fixtures pack uses.
"""

import argparse
import collections
import datetime
import gzip
import hashlib
import json
import math
import os
import re
import shutil
import sys

import relate

# The script also runs with just examples/tools/requirements.txt installed.
sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "py"))
from spatially_relate.timetable import coverage

#: The pack format this dumper writes; the app refuses any other.
FORMAT = 1

# Labels, relationship types and file-name parts must be plain identifiers:
# the engine silently drops backtick-quoted labels, so anything outside this
# shape is refused instead of mis-dumped.
_IDENT = re.compile(r"[A-Za-z_][A-Za-z0-9_]*\Z")

# Rows per paged read; one page stays far below the engine's
# expression-memory limit even for wide timetable nodes.
_PAGE = 10000
# The temporal kinds a pack may name. Each is also the Cypher constructor the
# loader calls on the stored text, so nothing else may appear here.
TEMPORAL_KINDS = ("datetime", "localdatetime", "date", "time", "localtime")


class DumpError(ValueError):
    """A store this dumper cannot faithfully represent as a pack."""


def dump(store_dir, out_dir, rewrite_paths=None, plain=False, gtfs_feed=None, pdx_walkshed=False, curated=False):
    """Dump the store at ``store_dir`` into the pack directory ``out_dir``
    (replaced if it exists).

    ``rewrite_paths`` is an optional list of ``(old, new)`` pairs applied to
    the string properties of dumped ``GeoImportRun`` records.

    Returns the manifest (a dict).
    """
    rewrites = list(rewrite_paths or [])
    conn = relate.connect(store_dir, read_only=True)
    try:
        node_parts, anchors = _read_nodes(conn, rewrites)
        rel_parts = _read_relationships(conn, anchors)
    finally:
        conn.close()

    def nodes(label):
        return (row for labels, part in node_parts.items() if label in labels for row in part.rows)

    def relationships(start, kind, end):
        part = rel_parts.get((kind, start, end))
        return part.rows if part else ()

    walkshed = None
    if pdx_walkshed:
        from walkshed import report
        walkshed = report(nodes, relationships)

    timetable = coverage(nodes("Trip"), nodes("StopTime"), nodes("GeoImportRun"))
    if timetable and gtfs_feed:
        digest = hashlib.sha256()
        with open(gtfs_feed, "rb") as feed:
            for chunk in iter(lambda: feed.read(1024 * 1024), b""):
                digest.update(chunk)
        timetable["feedSha256"] = digest.hexdigest()

    attribution = None
    if curated:
        from credits import credits
        labels = {label for group in node_parts for label in group}
        labels.update(kind for kind, _, _ in rel_parts)
        attribution = credits(os.path.basename(os.path.normpath(store_dir)), labels)

    if os.path.isdir(out_dir):
        shutil.rmtree(out_dir)
    os.makedirs(out_dir)

    parts = []
    drawable_nodes = {}
    for labels, part in sorted(node_parts.items()):
        rows = sorted(part.rows, key=lambda r: r["key"])
        located = sum(1 for r in rows if r.get("loc") is not None or r.get("geom") is not None)
        entry = {
            "id": "n:" + ":".join(labels),
            "kind": "node",
            "labels": list(labels),
            "count": len(rows),
            "located": located,
            "properties": sorted(part.properties),
            "points": dict(sorted(part.points.items())),
            "temporals": dict(sorted(part.temporals.items())),
        }
        _write_part(out_dir, "n-" + "-".join(labels), rows, entry, plain)
        parts.append(entry)
        drawable_nodes.setdefault(labels[0], False)
        drawable_nodes[labels[0]] = drawable_nodes[labels[0]] or located > 0

    for (rel_type, start, end), part in sorted(rel_parts.items()):
        rows = sorted(part.rows, key=lambda r: (r["a"], r["b"], json.dumps(r["p"], sort_keys=True)))
        with_geom = sum(1 for r in rows if r["p"].get("geom") is not None)
        entry = {
            "id": "r:{}-{}-{}".format(start, rel_type, end),
            "kind": "rel",
            "type": rel_type,
            "from": start,
            "to": end,
            "count": len(rows),
            "withGeom": with_geom,
            # Drawable as lines: its own geometry, or both ends located.
            "drawable": with_geom > 0 or (drawable_nodes.get(start, False) and drawable_nodes.get(end, False)),
            "properties": sorted(part.properties),
            "points": dict(sorted(part.points.items())),
            "temporals": dict(sorted(part.temporals.items())),
            # The node parts that hold its endpoints: loaded first.
            "needs": sorted(
                p["id"] for p in parts if p["kind"] == "node" and p["labels"][0] in (start, end)
            ),
        }
        _write_part(out_dir, "r-{}-{}-{}".format(start, rel_type, end), rows, entry, plain)
        parts.append(entry)

    manifest = {
        "format": FORMAT,
        "store": os.path.basename(os.path.normpath(store_dir)),
        "nodes": sum(p["count"] for p in parts if p["kind"] == "node"),
        "relationships": sum(p["count"] for p in parts if p["kind"] == "rel"),
        "bytes": sum(p["bytes"] for p in parts),
        "parts": parts,
    }

    if attribution:
        manifest["credits"] = attribution

    # Include part content. Equal byte lengths and row counts do not imply
    # the same graph, even when just one coordinate has moved.
    manifest["revision"] = hashlib.sha256(json.dumps(manifest, sort_keys=True).encode()).hexdigest()
    if walkshed:
        manifest["walkshed"] = walkshed
    if timetable:
        manifest["timetable"] = timetable
    with open(os.path.join(out_dir, "manifest.json"), "w", encoding="utf-8") as f:
        json.dump(manifest, f, indent=1, sort_keys=True)
        f.write("\n")
    return manifest


class _Part:
    """One part being collected: its rows, and which properties need
    rebuilding on load."""

    def __init__(self):
        self.rows = []
        self.points = {}
        self.temporals = {}
        self.properties = set()

    def encode(self, props, what):
        out = {}
        self.properties.update(props)
        for name, value in props.items():
            try:
                out[name] = self._value(name, value)
            except DumpError as e:
                raise DumpError("{}: property `{}`: {}".format(what, name, e))
        return out

    def _note(self, table, name, kind):
        known = table.setdefault(name, kind)
        if known != kind:
            raise DumpError("is {} in one row and {} in another".format(known, kind))

    def _value(self, name, value):
        if value is None or isinstance(value, (bool, int, str)):
            return value
        if isinstance(value, float):
            if not math.isfinite(value):
                raise DumpError("float {} has no JSON form".format(value))
            return value
        if isinstance(value, relate.Point):
            if value.crs not in ("wgs-84", "wgs-84-3d", "cartesian", "cartesian-3d"):
                raise DumpError("points in CRS {} are not supported".format(value.crs))
            self._note(self.points, name, value.crs)
            xyz = [float(value.x), float(value.y)]
            if value.z is not None:
                xyz.append(float(value.z))
            return xyz
        # A datetime or time with nanoseconds or a named zone comes back as
        # relate's own Temporal, which the stdlib types cannot hold. Run
        # records written on Linux are like that (its clock has nanoseconds;
        # macOS's stops at microseconds). Its text is the engine's own
        # rendering, which the constructor named by `kind` reads back whole.
        if isinstance(value, relate.Temporal):
            if value.kind not in TEMPORAL_KINDS:
                raise DumpError("temporals of kind {} are not supported".format(value.kind))
            self._note(self.temporals, name, value.kind)
            return value.text
        # datetime before date: a datetime is also a date. One with no zone
        # is a local one, under the same name the engine gives it.
        if isinstance(value, datetime.datetime):
            self._note(self.temporals, name, "datetime" if value.tzinfo else "localdatetime")
            return value.isoformat()
        if isinstance(value, datetime.date):
            self._note(self.temporals, name, "date")
            return value.isoformat()
        if isinstance(value, datetime.time):
            self._note(self.temporals, name, "time" if value.tzinfo else "localtime")
            return value.isoformat()
        if isinstance(value, list):
            return [_plain(v) for v in value]
        raise DumpError("values of type {} have no pack encoding".format(type(value).__name__))


def _plain(value):
    """A list element: JSON scalars and nested lists only (the engine's
    property lists are homogeneous scalars)."""
    if value is None or isinstance(value, (bool, int, str)):
        return value
    if isinstance(value, float) and math.isfinite(value):
        return value
    if isinstance(value, list):
        return [_plain(v) for v in value]
    raise DumpError("list elements of type {} have no pack encoding".format(type(value).__name__))


def _read_nodes(conn, rewrites):
    """Return ``({label_set: _Part}, {element_id: (first_label, key)})``.

    Paged per label, ordered by ``key``: an unwindowed ``MATCH (n) RETURN
    n`` blows the engine's expression-memory limit on a large store. A
    multi-label node is seen once per label and kept once, by element id.
    """
    parts = collections.defaultdict(_Part)
    anchors = {}
    label_sets = conn.execute("MATCH (n) RETURN DISTINCT labels(n) AS l").fetchall()
    labels = sorted({l for row in label_sets for l in row["l"]})
    for label in labels:
        _ident(label, "label")
        skip = 0
        while True:
            # `label` passed _ident above: a label cannot be a parameter.
            rows = conn.execute(
                "MATCH (n:" + label + ") RETURN n AS n ORDER BY n.key SKIP $skip LIMIT $limit",
                {"skip": skip, "limit": _PAGE},
            ).fetchall()
            if not rows:
                break
            for row in rows:
                node = row["n"]
                if node.element_id in anchors:
                    continue
                node_labels = tuple(sorted(node.labels))
                props = dict(node.properties)
                if not isinstance(props.get("key"), str):
                    raise DumpError(
                        "node {} has no string `key` property; the convention (docs/conventions.md) "
                        "requires one".format(node.element_id)
                    )
                if "GeoImportRun" in node_labels:
                    props = _rewrite_paths(props, rewrites)
                part = parts[node_labels]
                part.rows.append(part.encode(props, "node {}".format(node.element_id)))
                anchors[node.element_id] = (node_labels[0], props["key"])
            skip += len(rows)
    return parts, anchors


def _read_relationships(conn, anchors):
    """Return ``{(type, start_label, end_label): _Part}``, paged per type."""
    parts = collections.defaultdict(_Part)
    types = sorted(
        row["t"] for row in conn.execute("MATCH ()-[r]->() RETURN DISTINCT type(r) AS t").fetchall()
    )
    for rel_type in types:
        _ident(rel_type, "relationship type")
        skip = 0
        while True:
            # `rel_type` passed _ident above: a type cannot be a parameter.
            rows = conn.execute(
                "MATCH (a)-[r:" + rel_type + "]->(b) "
                "RETURN elementId(a) AS aid, elementId(b) AS bid, r AS r "
                "ORDER BY a.key, b.key, elementId(r) SKIP $skip LIMIT $limit",
                {"skip": skip, "limit": _PAGE},
            ).fetchall()
            if not rows:
                break
            for row in rows:
                rel = row["r"]
                for eid in (row["aid"], row["bid"]):
                    if eid not in anchors:
                        raise DumpError(
                            "relationship {} references unknown node {}".format(rel.element_id, eid)
                        )
                (start_label, start_key), (end_label, end_key) = anchors[row["aid"]], anchors[row["bid"]]
                part = parts[(rel_type, start_label, end_label)]
                props = part.encode(
                    dict(rel.properties), "relationship {} ({})".format(rel.element_id, rel.type)
                )
                part.rows.append({"a": start_key, "b": end_key, "p": props})
            skip += len(rows)
    return parts


def _write_part(out_dir, stem, rows, entry, plain):
    """Write one part's rows as JSON Lines and record its file and size."""
    for piece in stem.split("-"):
        _ident(piece, "label or relationship type")
    text = "".join(json.dumps(r, separators=(",", ":"), ensure_ascii=False) + "\n" for r in rows)
    data = text.encode("utf-8")
    entry["decodedBytes"] = len(data)
    entry["sha256"] = hashlib.sha256(data).hexdigest()
    if plain:
        name = stem + ".jsonl"
    else:
        name = stem + ".jsonl.gz"
        # mtime=0 and no file name: the same rows give the same bytes.
        data = gzip.compress(data, compresslevel=9, mtime=0)
    with open(os.path.join(out_dir, name), "wb") as f:
        f.write(data)
    entry["file"] = name
    entry["bytes"] = len(data)


def _rewrite_paths(props, rewrites):
    """Apply ``(old, new)`` rewrites to the string properties of a
    ``GeoImportRun`` record — its ``args``/``source``/``message`` quote the
    machine-absolute paths the run was invoked with, which must not leak
    into a published pack."""
    out = {}
    for k, v in props.items():
        if isinstance(v, str):
            for old, new in rewrites:
                v = v.replace(old, new)
        out[k] = v
    return out


def _ident(name, what):
    if not _IDENT.match(name):
        raise DumpError(
            "{} {!r} is not a plain identifier; the engine cannot round-trip it".format(what, name)
        )
    return name


def main(argv=None):
    parser = argparse.ArgumentParser(
        description="Dump a relate-db directory store to a browser store pack."
    )
    parser.add_argument("store", help="path to the relate-db directory store")
    parser.add_argument("out", help="the pack directory to write (replaced if it exists)")
    parser.add_argument(
        "--plain",
        action="store_true",
        help="write uncompressed .jsonl parts (they diff; for a committed pack)",
    )
    parser.add_argument(
        "--rewrite-path",
        action="append",
        default=[],
        metavar="OLD=NEW",
        help="replace a path prefix in the dumped GeoImportRun records"
        " (args, source, message); repeatable",
    )
    parser.add_argument("--curated", action="store_true", help="require known sources for every example layer")
    parser.add_argument("--gtfs-feed", help="record the source ZIP digest with timetable coverage")
    parser.add_argument("--pdx-walkshed", action="store_true", help="verify Portland containment with Shapely")
    args = parser.parse_args(argv)

    rewrites = []
    for spec in args.rewrite_path:
        old, sep, new = spec.partition("=")
        if not sep or not old:
            parser.error("--rewrite-path expects OLD=NEW: {}".format(spec))
        rewrites.append((old, new))

    if not os.path.isdir(args.store):
        parser.error("not a directory store: {}".format(args.store))
    manifest = dump(args.store, args.out, rewrite_paths=rewrites, plain=args.plain, gtfs_feed=args.gtfs_feed,
                    pdx_walkshed=args.pdx_walkshed, curated=args.curated)
    print(
        "{}: {} nodes, {} relationships -> {} ({} parts, {:.1f} MB)".format(
            args.store,
            manifest["nodes"],
            manifest["relationships"],
            args.out,
            len(manifest["parts"]),
            manifest["bytes"] / 1e6,
        )
    )
    return 0


if __name__ == "__main__":
    sys.exit(main())
