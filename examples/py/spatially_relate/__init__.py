"""Helpers for working with a spatially-relate store from Python.

A store follows the geometry-as-properties convention (``docs/conventions.md``):
every feature node carries a stable ``key``, a ``loc`` point and, when it is
more than a point, its geometry as WKT in ``geom``. These helpers turn that
into the objects the geospatial Python stack works with, so a notebook does
not have to spell the convention out each time::

    import relate
    import spatially_relate as sr

    conn = relate.connect("examples/data/pdx", read_only=True)
    buildings = sr.layer(conn, "Building")              # GeoDataFrame
    reach = sr.relationships(conn, "IN_WALKSHED")       # GeoDataFrame of lines
    G = sr.to_networkx(conn)                            # the street network
    day = sr.trips(conn)                                # one row per trip

Everything here reads. The one function that writes is :func:`run`, which
calls a CLI package (``relate run geo-enrich …``) and returns its run record.

Only ``relate-db`` is required at import time; ``geopandas``/``shapely``,
``networkx`` and ``pandas`` are imported by the functions that return them.
"""

from __future__ import annotations

import json
import re
import shutil
import subprocess
from typing import Any, Iterable, Mapping

__all__ = [
    "features",
    "layer",
    "relationships",
    "to_networkx",
    "trips",
    "labels",
    "run",
]

_IDENT = re.compile(r"[A-Za-z_][A-Za-z0-9_]*\Z")

#: Rows per page when a whole label or relationship type is read.
PAGE = 20_000


def _ident(name: str, what: str) -> str:
    """A label or relationship type, checked: it is spliced into Cypher
    (neither can be a parameter), so only a plain identifier passes."""
    if not _IDENT.match(name):
        raise ValueError(f"{what} {name!r} is not a plain identifier")
    return name


def _xy(point: Any):
    """A point's coordinates: ``(lon, lat)`` for WGS 84, ``(x, y)`` in the
    metres of a local frame; ``None`` for anything that is not a point."""
    if hasattr(point, "srid") and hasattr(point, "x") and hasattr(point, "y"):
        return (point.x, point.y)
    return None


def _scalar(value: Any) -> Any:
    """A property value as a DataFrame cell: a point becomes its pair."""
    xy = _xy(value)
    return value if xy is None else xy


def _geometry(props: Mapping[str, Any]):
    """The shapely geometry of a convention node: ``geom`` WKT, else ``loc``."""
    import shapely

    wkt = props.get("geom")
    if isinstance(wkt, str):
        return shapely.from_wkt(wkt)
    xy = _xy(props.get("loc"))
    return None if xy is None else shapely.Point(*xy)


def _frame(records: list[dict], geometries: list):
    """The GeoDataFrame of some features. Features in a local frame
    (``docs/conventions.md``, "Local frames") are in metres on a plane, so
    their frame has no CRS; everything else is WGS 84."""
    import geopandas as gpd

    crs = None if any(r.get("frame") for r in records) else 4326
    return gpd.GeoDataFrame(records, geometry=gpd.GeoSeries(geometries, crs=crs), crs=crs)


def features(conn, cypher: str, params: Mapping[str, Any] | None = None, node: str | None = None):
    """Run a query and return its rows as a GeoDataFrame.

    The geometry comes from the first of: a node column (named by ``node``,
    or the only node column there is), whose properties become the frame's
    columns; or a WKT column called ``geom``; or a point column called
    ``loc``. Rows with no geometry are dropped.
    """
    rows = conn.execute(cypher, dict(params or {})).fetchall()
    records, geometries = [], []
    for row in rows:
        data = dict(row)
        if node is None:
            nodes = [k for k, v in data.items() if hasattr(v, "labels") and hasattr(v, "properties")]
            node_column = nodes[0] if len(nodes) == 1 else None
        else:
            node_column = node
        if node_column is not None:
            n = data.pop(node_column)
            props = dict(n.properties)
            geometry = _geometry(props)
            record = {k: _scalar(v) for k, v in props.items() if k not in ("geom", "bbox", "loc")}
            record["label"] = sorted(n.labels)[0]
            record.update({k: _scalar(v) for k, v in data.items()})
        else:
            geometry = _geometry(data)
            record = {k: _scalar(v) for k, v in data.items() if k not in ("geom", "loc")}
        if geometry is None:
            continue
        records.append(record)
        geometries.append(geometry)
    return _frame(records, geometries)


def layer(conn, label: str, where: str | None = None, limit: int | None = None):
    """Every node of a label that carries geometry, as a GeoDataFrame.

    ``where`` is a Cypher predicate over ``n`` (your own notebook's text:
    it is not validated). Read in pages keyed on ``id(n)``.
    """
    label = _ident(label, "label")
    rider = f" AND ({where})" if where else ""
    statement = (
        f"MATCH (n:{label}) WHERE id(n) > $after AND (n.loc IS NOT NULL OR n.geom IS NOT NULL){rider} "
        "RETURN id(n) AS id, properties(n) AS props ORDER BY id(n) LIMIT $limit"
    )
    records, geometries = [], []
    after = -1
    while True:
        page = PAGE if limit is None else min(PAGE, limit - len(records))
        if page <= 0:
            break
        rows = conn.execute(statement, {"after": after, "limit": page}).fetchall()
        for row in rows:
            props = row["props"]
            geometry = _geometry(props)
            if geometry is None:
                continue
            records.append({k: _scalar(v) for k, v in props.items() if k not in ("geom", "bbox", "loc")})
            geometries.append(geometry)
        if len(rows) < page:
            break
        after = rows[-1]["id"]
    return _frame(records, geometries)


def relationships(conn, rel_type: str, limit: int | None = None):
    """Every relationship of a type as a line, in a GeoDataFrame.

    A relationship with its own ``geom`` (a street ``SEGMENT``) is that
    line; one without is the straight line between its endpoints' ``loc``
    points (``straight`` is then ``True``). Columns: the relationship's
    properties, ``source``/``target`` (endpoint keys) and
    ``source_label``/``target_label``.
    """
    import shapely

    rel_type = _ident(rel_type, "relationship type")
    statement = (
        f"MATCH (a)-[r:{rel_type}]->(b) WHERE id(r) > $after "
        "RETURN id(r) AS id, properties(r) AS props, a.key AS source, b.key AS target, "
        "labels(a)[0] AS source_label, labels(b)[0] AS target_label, a.loc AS a_loc, b.loc AS b_loc "
        "ORDER BY id(r) LIMIT $limit"
    )
    records, geometries = [], []
    after = -1
    while True:
        page = PAGE if limit is None else min(PAGE, limit - len(records))
        if page <= 0:
            break
        rows = conn.execute(statement, {"after": after, "limit": page}).fetchall()
        for row in rows:
            props = row["props"]
            wkt = props.get("geom")
            a, b = row["a_loc"], row["b_loc"]
            if isinstance(wkt, str):
                geometry, straight = shapely.from_wkt(wkt), False
            elif a is not None and b is not None:
                geometry = shapely.LineString([_xy(a), _xy(b)])
                straight = True
            else:
                continue
            record = {k: _scalar(v) for k, v in props.items() if k not in ("geom", "bbox")}
            record.update(
                source=row["source"],
                target=row["target"],
                source_label=row["source_label"],
                target_label=row["target_label"],
                straight=straight,
            )
            records.append(record)
            geometries.append(geometry)
        if len(rows) < page:
            break
        after = rows[-1]["id"]
    return _frame(records, geometries)


def to_networkx(conn, node_label: str = "Junction", edge_type: str = "SEGMENT", weight: str = "lengthM"):
    """The stored network as a ``networkx.MultiDiGraph``.

    Nodes are keyed by ``key`` with ``x``/``y`` (longitude/latitude); edges
    carry the relationship's properties, with ``length`` set from ``weight``
    and ``geometry`` from the stored line. The graph's ``crs`` is set, so
    OSMnx's converters and routing work on it as on one of its own.
    """
    import networkx as nx

    node_label = _ident(node_label, "label")
    G = nx.MultiDiGraph(crs="EPSG:4326")
    after = -1
    while True:
        rows = conn.execute(
            f"MATCH (n:{node_label}) WHERE id(n) > $after AND n.loc IS NOT NULL "
            "RETURN id(n) AS id, n.key AS key, n.loc AS loc ORDER BY id(n) LIMIT $limit",
            {"after": after, "limit": PAGE},
        ).fetchall()
        for row in rows:
            G.add_node(row["key"], x=row["loc"].x, y=row["loc"].y)
        if len(rows) < PAGE:
            break
        after = rows[-1]["id"]
    edges = relationships(conn, edge_type)
    for i, edge in enumerate(edges.itertuples(index=False)):
        data = {
            k: v
            for k, v in edge._asdict().items()
            if k not in ("source", "target", "source_label", "target_label", "key")
        }
        data["length"] = data.get(weight)
        # The relationship's own key tells parallel edges apart.
        G.add_edge(edge.source, edge.target, key=getattr(edge, "key", i), **data)
    return G


def trips(conn):
    """The time-expanded timetable as one row per trip.

    Columns: ``trip``, ``route``, ``path`` (the stops it calls at, in order,
    as ``[lon, lat]`` pairs), ``times`` (when it leaves each, in seconds
    since the service day's midnight) and ``stops`` (their keys). Reads
    ``(:StopTime)-[:AT]->(:Stop)`` (``docs/conventions.md``, "Transit").
    """
    import pandas as pd

    statement = (
        "MATCH (st:StopTime)-[:AT]->(s:Stop) WHERE id(st) > $after "
        "RETURN id(st) AS id, st.tripKey AS trip, st.routeKey AS route, st.seq AS seq, "
        "st.departsS AS departs, s.key AS stop, s.loc AS loc ORDER BY id(st) LIMIT $limit"
    )
    calls: dict[str, list] = {}
    routes: dict[str, str] = {}
    after = -1
    while True:
        rows = conn.execute(statement, {"after": after, "limit": PAGE}).fetchall()
        for row in rows:
            if row["loc"] is None:
                continue
            routes[row["trip"]] = row["route"]
            calls.setdefault(row["trip"], []).append(
                (row["seq"], row["loc"].x, row["loc"].y, row["departs"], row["stop"])
            )
        if len(rows) < PAGE:
            break
        after = rows[-1]["id"]
    records = []
    for trip, seq in calls.items():
        if len(seq) < 2:
            continue
        seq.sort()
        records.append(
            {
                "trip": trip,
                "route": routes[trip],
                "path": [[c[1], c[2]] for c in seq],
                "times": [c[3] for c in seq],
                "stops": [c[4] for c in seq],
            }
        )
    return pd.DataFrame(records)


def labels(conn):
    """What the store holds, by label: ``{label: node count}``."""
    rows = conn.execute("MATCH (n) UNWIND labels(n) AS label RETURN label, count(*) AS n").fetchall()
    return {row["label"]: row["n"] for row in sorted(rows, key=lambda r: -r["n"])}


def run(extension: str, store: str, *positional: str, **flags: Any) -> dict:
    """Run a spatially-relate CLI package against a store and return its
    run record: ``run("geo-enrich", "data/pdx", **{"from": "Place", "to":
    "Isochrone", "predicate": "within"})``.

    Flags are the package's own (``relate run <extension> --help``): a key
    becomes ``--key`` (underscores read as hyphens), ``True`` a bare flag,
    a list a repeated flag. The store must not be open for writing
    elsewhere (a notebook's ``read_only=True`` connection is fine).
    """
    relate_bin = shutil.which("relate")
    if relate_bin is None:
        raise RuntimeError("the relate binary is not on PATH")
    args: list[str] = [relate_bin, "run", extension, *positional]
    for key, value in flags.items():
        flag = "--" + key.replace("_", "-")
        if value is True:
            args.append(flag)
        elif value is False or value is None:
            continue
        elif isinstance(value, (list, tuple)):
            for item in value:
                args.extend([flag, str(item)])
        else:
            args.extend([flag, str(value)])
    args.extend(["--json", "-d", store])
    done = subprocess.run(args, capture_output=True, text=True)
    if done.returncode != 0:
        raise RuntimeError(done.stderr.strip() or done.stdout.strip())
    return json.loads(done.stdout)
