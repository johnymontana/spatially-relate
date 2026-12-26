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
    table = sr.to_geoarrow(conn, "Place")               # pyarrow, no GeoPandas
    sr.GraphMap(conn, ["Place"], ["IN_WALKSHED"])       # a map widget in a cell

Everything here reads. The one function that writes is :func:`run`, which
calls a CLI package (``relate run geo-enrich …``) and returns its run record.
:func:`isochrones` and :func:`routes` call ``geo-route`` through it with
``--no-write``: they compute and return. A run that succeeds leaves the
store as it was; one that fails still records itself there (see
:func:`isochrones`).

Only ``relate-db`` is required at import time; ``geopandas``/``shapely``,
``networkx``, ``pandas`` and ``pyarrow`` are imported by the functions that
return them, and ``anywidget`` when :class:`GraphMap` is first used.
"""

from __future__ import annotations

import json
import math
import os
import re
import shutil
import subprocess
from typing import Any, Iterable, Iterator, Mapping

__all__ = [
    "features",
    "layer",
    "relationships",
    "to_geoarrow",
    "to_networkx",
    "trips",
    "labels",
    "frames",
    "to_map",
    "run",
    "isochrones",
    "routes",
    "GraphMap",
]


def __getattr__(name: str):
    # The widget needs anywidget; nothing else here does, so it is imported
    # only when someone asks for it.
    if name == "GraphMap":
        from .graphmap import GraphMap

        return GraphMap
    raise AttributeError(f"module {__name__!r} has no attribute {name!r}")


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


def _label_pages(conn, label: str, where: str | None, limit: int | None) -> Iterator[Mapping[str, Any]]:
    """The properties of every node of a label that carries geometry, read
    in pages keyed on ``id(n)``."""
    label = _ident(label, "label")
    rider = f" AND ({where})" if where else ""
    statement = (
        f"MATCH (n:{label}) WHERE id(n) > $after AND (n.loc IS NOT NULL OR n.geom IS NOT NULL){rider} "
        "RETURN id(n) AS id, properties(n) AS props ORDER BY id(n) LIMIT $limit"
    )
    after, seen = -1, 0
    while True:
        page = PAGE if limit is None else min(PAGE, limit - seen)
        if page <= 0:
            break
        rows = conn.execute(statement, {"after": after, "limit": page}).fetchall()
        for row in rows:
            yield row["props"]
        seen += len(rows)
        if len(rows) < page:
            break
        after = rows[-1]["id"]


def layer(conn, label: str, where: str | None = None, limit: int | None = None):
    """Every node of a label that carries geometry, as a GeoDataFrame.

    ``where`` is a Cypher predicate over ``n`` (your own notebook's text:
    it is not validated). Read in pages keyed on ``id(n)``.
    """
    records, geometries = [], []
    for props in _label_pages(conn, label, where, limit):
        geometry = _geometry(props)
        if geometry is None:
            continue
        records.append({k: _scalar(v) for k, v in props.items() if k not in ("geom", "bbox", "loc")})
        geometries.append(geometry)
    return _frame(records, geometries)


def to_geoarrow(
    db,
    label: str,
    columns: Iterable[str] = (),
    where: str | None = None,
    limit: int | None = None,
):
    """Every node of a label that carries geometry, as a ``pyarrow.Table``
    with GeoArrow columns. GeoPandas is not involved.

    The table comes from the engine's own Arrow output: ``db`` is a
    ``relate.Database`` (``relate.Database(path, read_only=True)``), whose
    ``execute_arrow`` returns the result as an Arrow IPC stream. A
    ``relate.connect`` connection is accepted too, through its private
    native handle (``conn._db`` in relate-db 1.7.0).

    Columns: ``key``, the properties named in ``columns``, ``loc`` (the
    representative point) and ``geometry`` (the node's ``geom``; null for a
    node that has only a ``loc``). Both are WKB tagged ``geoarrow.wkb`` with
    the CRS ``EPSG:4326``, or with none when the label is in a local frame,
    which lonboard and DuckDB (as its ``GEOMETRY`` type) read directly.
    ``loc`` arrives from the engine in that form. ``geom`` is stored as WKT,
    so it is parsed to WKB here with Shapely's vectorised reader: that is
    the one pass over the rows outside Arrow. ``where`` is a Cypher
    predicate over ``n`` (not validated).

    ``cursor.to_arrow()`` is the other Arrow route in relate-db 1.7.0. It
    builds the table from Python rows and cannot convert a point column,
    which is why this does not use it.
    """
    import pyarrow as pa

    native = db if hasattr(db, "execute_arrow") else getattr(db, "_db", None)
    if native is None or not hasattr(native, "execute_arrow"):
        raise TypeError("to_geoarrow needs a relate.Database or a relate connection")
    label = _ident(label, "label")
    names = [_ident(c, "property") for c in columns]
    reserved = {"key", "loc", "geometry"} & set(names)
    if reserved:
        raise ValueError(f"columns {sorted(reserved)} are always returned; do not name them")
    rider = f" AND ({where})" if where else ""
    returns = ", ".join(["n.key AS key", *[f"n.{c} AS {c}" for c in names], "n.loc AS loc", "n.geom AS geometry"])
    statement = (
        f"MATCH (n:{label}) WHERE (n.loc IS NOT NULL OR n.geom IS NOT NULL){rider} "
        f"RETURN {returns} ORDER BY id(n)" + (" LIMIT $limit" if limit is not None else "")
    )
    params = {"limit": limit} if limit is not None else {}
    table = pa.ipc.open_stream(native.execute_arrow(statement, params)).read_all()

    # A Cartesian point is tagged with the engine's SRID 7203, which is not
    # a coordinate reference system anything downstream knows: drop it.
    loc = table.schema.field("loc")
    framed = (loc.metadata or {}).get(b"relate.srid") == b"7203"
    crs = {} if framed else {"crs": "EPSG:4326"}

    def tagged(name: str, kind: str, storage) -> "pa.Field":
        return pa.field(
            name,
            storage,
            metadata={"ARROW:extension:name": kind, "ARROW:extension:metadata": json.dumps(crs)},
        )

    if pa.types.is_binary(loc.type):  # a null column (an empty result) has no points to tag
        table = table.set_column(table.schema.get_field_index("loc"), tagged("loc", "geoarrow.wkb", pa.binary()), table["loc"])
    import shapely

    wkt = table["geometry"].to_numpy(zero_copy_only=False) if table.num_rows else []
    wkb = shapely.to_wkb(shapely.from_wkt(wkt)) if len(wkt) else []
    return table.set_column(
        table.schema.get_field_index("geometry"),
        tagged("geometry", "geoarrow.wkb", pa.binary()),
        pa.array(list(wkb), type=pa.binary()),
    )


def relationships(conn, rel_type: str, limit: int | None = None):
    """Every relationship of a type as a line, in a GeoDataFrame.

    A relationship with its own ``geom`` (a street ``SEGMENT``) is that
    line; one without is the straight line between its endpoints' ``loc``
    points (``straight`` is then ``True``). Columns: the relationship's
    properties, ``source``/``target`` (endpoint keys) and
    ``source_label``/``target_label``. Relationships whose start node is in
    a local frame also carry its ``frame``, and the GeoDataFrame then has no
    CRS (its lines are in the frame's metres).
    """
    import shapely

    rel_type = _ident(rel_type, "relationship type")
    statement = (
        f"MATCH (a)-[r:{rel_type}]->(b) WHERE id(r) > $after "
        "RETURN id(r) AS id, properties(r) AS props, a.key AS source, b.key AS target, "
        "labels(a)[0] AS source_label, labels(b)[0] AS target_label, a.loc AS a_loc, b.loc AS b_loc, "
        "a.frame AS frame ORDER BY id(r) LIMIT $limit"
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
            if row["frame"] is not None:
                record["frame"] = row["frame"]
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
    # Rows as dicts, not namedtuples: a property called ``class`` (every
    # street segment has one) is not a valid field name and would be renamed.
    for i, edge in enumerate(edges.to_dict("records")):
        data = {
            k: v
            for k, v in edge.items()
            if k not in ("source", "target", "source_label", "target_label", "key")
        }
        data["length"] = data.get(weight)
        # The relationship's own key tells parallel edges apart.
        key = edge.get("key")
        G.add_edge(edge["source"], edge["target"], key=i if key is None or key != key else key, **data)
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


#: Metres per degree on the plan sheet a frame with no georeference is laid
#: on (the same figure as the browser app's ``web/src/frames.ts``).
PLAN_METRES_PER_DEGREE = 6371008.8 * math.pi / 180
#: Plans are laid along the equator this far apart.
PLAN_SPACING_DEG = 0.05


def frames(conn) -> dict:
    """The local frames a store records (``docs/conventions.md``, "Local
    frames"), by key: ``{"origin": (lon, lat) or None, "bearingDeg": float,
    "placed": bool}``. A frame with both an origin and a bearing is
    georeferenced (``placed``). One without is a plan: it is given an
    origin on the equator, ``PLAN_SPACING_DEG`` apart in key order, where a
    degree is the same length along both axes, so it can be drawn on a web
    map as a sheet of paper.
    """
    rows = conn.execute(
        "MATCH (f:Frame) RETURN f.key AS key, f.origin AS origin, f.bearingDeg AS bearing ORDER BY f.key"
    ).fetchall()
    out, plans = {}, 0
    for row in rows:
        origin = _xy(row["origin"])
        if origin is not None and row["bearing"] is not None:
            out[row["key"]] = {"origin": origin, "bearingDeg": float(row["bearing"]), "placed": True}
        else:
            out[row["key"]] = {"origin": (plans * PLAN_SPACING_DEG, 0.0), "bearingDeg": 0.0, "placed": False}
            plans += 1
    return out


def _metres_per_degree(lat: float) -> tuple[float, float]:
    """Metres per degree of longitude and of latitude at a latitude, on the
    WGS 84 ellipsoid (the series ``web/src/frames.ts`` uses)."""
    phi = math.radians(lat)
    per_lat = 111132.92 - 559.82 * math.cos(2 * phi) + 1.175 * math.cos(4 * phi) - 0.0023 * math.cos(6 * phi)
    per_lon = 111412.84 * math.cos(phi) - 93.5 * math.cos(3 * phi) + 0.118 * math.cos(5 * phi)
    return max(per_lon, 1e-6), per_lat


def to_map(placement: Mapping[str, Any], x, y):
    """A position in a frame's metres as map longitude and latitude, given
    the frame's entry from :func:`frames`. The frame's +y points along its
    bearing and +x a quarter turn clockwise of it. ``x`` and ``y`` may be
    numbers or numpy arrays.

    This is a flat approximation for drawing (well under a centimetre over
    a building). It is not the geodesic conversion ``geo-export`` does.
    """
    b = math.radians(placement["bearingDeg"])
    east = x * math.cos(b) + y * math.sin(b)
    north = -x * math.sin(b) + y * math.cos(b)
    if placement["placed"]:
        per_lon, per_lat = _metres_per_degree(placement["origin"][1])
    else:
        per_lon = per_lat = PLAN_METRES_PER_DEGREE
    return placement["origin"][0] + east / per_lon, placement["origin"][1] + north / per_lat


def run(extension: str, store: str, *positional: str, config_home: str | None = None, **flags: Any) -> dict:
    """Run a spatially-relate CLI package against a store and return its
    run record: ``run("geo-enrich", "data/pdx", **{"from": "Place", "to":
    "Isochrone", "predicate": "within"})``.

    Flags are the package's own (``relate run <extension> --help``): a key
    becomes ``--key`` (underscores read as hyphens), ``True`` a bare flag,
    a list a repeated flag. The store must not be open for writing
    elsewhere (a notebook's ``read_only=True`` connection is fine).

    ``config_home`` names the relate config directory the packages are
    installed in, when that is not your own: the example build installs
    them under ``examples/data/xdg``. It is passed to the subprocess as an
    absolute ``XDG_CONFIG_HOME`` with ``..`` components resolved. Relate
    ignores relative config paths.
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
    env = None
    if config_home is not None:
        env = {**os.environ, "XDG_CONFIG_HOME": os.path.abspath(config_home)}
    done = subprocess.run(args, capture_output=True, text=True, env=env)
    if done.returncode != 0:
        message = done.stderr.strip() or done.stdout.strip()
        if "://" in message or any("/" in str(a) and str(a) in message for a in args[1:]):
            raise RuntimeError("Spatial command failed. Check the private input and configuration.")
        raise RuntimeError(message)
    return json.loads(done.stdout)


def _position(value) -> str:
    """A node key, or an ``(x, y)`` pair as geo-route's ``x,y``."""
    if isinstance(value, str):
        return value
    x, y = value
    return f"{x},{y}"


def _routed(store: str, config_home: str | None, flags: dict):
    """Run ``geo-route --no-write --out <file>`` and return the features it
    computed as a GeoDataFrame, with the run record in ``attrs["run"]``."""
    import tempfile

    import geopandas as gpd
    import relate

    with tempfile.TemporaryDirectory(prefix="spatially-relate-") as tmp:
        out = os.path.join(tmp, "out.geojson")
        record = run("geo-route", store, config_home=config_home, no_write=True, out=out, **flags)
        with open(out, encoding="utf-8") as f:
            collection = json.load(f)
    # geo-route writes a framed network's results in the frame's metres and
    # the file does not say so: ask the store which space the network is in.
    label = _ident(str(flags.get("node_label", "Junction")), "label")
    conn = relate.connect(store, read_only=True)
    try:
        rows = conn.execute(
            f"MATCH (n:{label}) WHERE n.loc IS NOT NULL RETURN n.frame AS frame LIMIT 1"
        ).fetchall()
    finally:
        conn.close()
    frame = rows[0]["frame"] if rows else None
    crs = None if frame else 4326
    features = collection.get("features", [])
    if features:
        out_frame = gpd.GeoDataFrame.from_features(features, crs=crs)
    else:
        out_frame = gpd.GeoDataFrame({"key": []}, geometry=gpd.GeoSeries([], crs=crs), crs=crs)
    if frame:
        out_frame["frame"] = frame
    out_frame.attrs["run"] = record
    return out_frame


def isochrones(
    store: str,
    origin,
    bands: Iterable[float],
    *,
    profile: str = "walk",
    weight: str = "time",
    config_home: str | None = None,
    **flags: Any,
):
    """Reachability bands around one origin, computed by ``geo-route --mode
    isochrone --no-write`` and returned as a GeoDataFrame: one polygon per
    band, with the properties the package would have stored (``band``,
    ``cost``, ``unit``, ``profile``, ``weight``, ``nodes``, ``areaM2``,
    ``originSnapM`` …). A run that succeeds writes nothing to the store.

    With geo-route 0.4.0, failed no-write requests also leave the graph
    unchanged and raise RuntimeError. Version 0.3.0 could leave a failed
    GeoImportRun. The host may update the manifest. Use a copy when file
    identity matters. To persist bands call run without no_write, adding
    reachable=True to materialize smallest-band junction links.

    ``origin`` is a node key, or an ``(x, y)`` pair to snap (longitude and
    latitude; a frame's metres on a framed network). ``bands`` are in the
    weight's unit: seconds for ``time``, metres for ``distance``. Other
    ``geo-route`` flags pass through (``node_label``, ``edge_type``,
    ``speed_mps``, ``max_snap_m`` …). ``attrs["run"]`` holds the run record.

    Each call starts the package, which loads the network again: a second
    or two on the ``pdx`` example store. That is the cost of asking through
    the CLI; the browser app keeps a router in memory instead.
    """
    return _routed(
        store,
        config_home,
        {"mode": "isochrone", "origin": _position(origin), "bands": list(bands), "profile": profile, "weight": weight, **flags},
    )


def routes(
    store: str,
    pairs: Iterable[tuple],
    *,
    profile: str = "walk",
    weight: str = "time",
    config_home: str | None = None,
    **flags: Any,
):
    """Shortest paths for some origin and destination pairs, computed by
    ``geo-route --mode pairs --no-write`` and returned as a GeoDataFrame:
    one line per pair that has a path (``cost``, ``unit``, ``lengthM``,
    ``originKey``, ``destKey``, ``originSnapM``, ``destSnapM`` …). A run
    with geo-route 0.4.0 leaves the graph unchanged even on failure. See
    :func:`isochrones` for earlier behavior and host manifest changes.

    ``pairs`` is a sequence of ``(from, to)``. Both ends of every pair are
    node keys, or both are ``(x, y)`` positions to snap: the package reads
    one form per run. A pair with no path is left out, and
    ``attrs["run"]["details"]["unreachable"]`` counts them.
    """
    import tempfile

    pairs = list(pairs)
    by_key = [isinstance(a, str) and isinstance(b, str) for a, b in pairs]
    if any(by_key) and not all(by_key):
        raise ValueError("every pair must be two keys, or every pair two positions")
    with tempfile.TemporaryDirectory(prefix="spatially-relate-") as tmp:
        path = os.path.join(tmp, "pairs.csv")
        with open(path, "w", encoding="utf-8") as f:
            if all(by_key) and pairs:
                f.write("fromKey,toKey\n")
                for a, b in pairs:
                    if "," in a or "," in b or "\n" in a or "\n" in b:
                        raise ValueError("a node key with a comma or a newline cannot go in the pairs file")
                    f.write(f"{a},{b}\n")
            else:
                f.write("fromLon,fromLat,toLon,toLat\n")
                for a, b in pairs:
                    f.write(f"{a[0]},{a[1]},{b[0]},{b[1]}\n")
        return _routed(store, config_home, {"mode": "pairs", "pairs": path, "profile": profile, "weight": weight, **flags})
