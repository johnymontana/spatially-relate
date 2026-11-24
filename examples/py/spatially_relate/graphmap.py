"""``GraphMap``: a store's layers and relationships on a map, in a notebook cell.

The Python side reads the store with this package's own readers
(:func:`spatially_relate.layer`, :func:`spatially_relate.relationships`) and
hands the widget plain GeoJSON-like data in map coordinates. The JavaScript
side (``graphmap.js``, beside this file) draws it with MapLibre GL and
deck.gl and reports clicks back as the ``selection`` traitlet.
"""

from __future__ import annotations

import json
import pathlib
from typing import Any, Iterable, Mapping

import anywidget
import traitlets

from . import PLAN_SPACING_DEG, frames, layer, relationships, to_map

#: The default basemap: Carto's public Positron style (the tiles pydeck's
#: ``map_style="light"`` draws). ``basemap=None`` draws on a plain sheet.
BASEMAP = "https://basemaps.cartocdn.com/gl/positron-gl-style/style.json"

#: Layer colours, taken in order (RGB).
PALETTE = [
    (31, 119, 180),
    (255, 127, 14),
    (44, 160, 44),
    (148, 103, 189),
    (140, 86, 75),
    (23, 190, 207),
    (188, 189, 34),
    (227, 119, 194),
]


def _kind(geometry) -> str:
    name = geometry.geom_type
    if "Polygon" in name:
        return "polygon"
    if "Line" in name:
        return "line"
    return "point"


def _plain(value: Any) -> Any:
    """A property value as JSON: numbers, strings and booleans pass; the
    rest (lists, points, timestamps, NaN) are left out by the caller."""
    if isinstance(value, bool) or isinstance(value, str):
        return value
    if isinstance(value, (int, float)):
        return value if value == value else None  # NaN is not JSON
    if hasattr(value, "item"):  # a numpy scalar
        return _plain(value.item())
    return None


class GraphMap(anywidget.AnyWidget):
    """A map of a store's node layers with its relationships drawn over
    them, as a Jupyter (or marimo) widget.

    ::

        m = sr.GraphMap(conn, layers=["Place", "Isochrone"], relationships=["IN_WALKSHED"])
        m                      # the map: click a feature to select it
        m.selection            # in a later cell: [{"label": "Place", "key": "…"}]

    ``layers`` are labels and ``relationships`` are relationship types, read
    from ``conn``; either may instead be a mapping of name to a GeoDataFrame
    you already have (from :func:`spatially_relate.layer`,
    :func:`~spatially_relate.relationships` or
    :func:`~spatially_relate.features`), which is how to draw a filtered
    subset. At most ``limit`` features are read per layer and per
    relationship type: everything shown is sent to the browser as JSON, so
    this is for thousands of features, not hundreds of thousands.

    A relationship with its own geometry (a street ``SEGMENT``) is drawn as
    that line; one without is an arc between its endpoints' ``loc`` points.

    **Selection.** A click selects the feature under it; a click on a
    relationship selects both its endpoints; a click on nothing clears;
    shift-click adds to or removes from the selection. ``selection`` is a
    synced traitlet, a list of ``{"label", "key"}``: read it from a later
    cell, observe it, or assign to it from Python to highlight features.
    Relationships touching a selected node are drawn solid and the others
    faint, so one node's connections fan out. Endpoints are matched by key,
    so keys are assumed unique across the layers shown.

    **Local frames.** A layer whose features carry ``frame``
    (``docs/conventions.md``, "Local frames") has coordinates in metres.
    A georeferenced frame is drawn where it is. One that is not is drawn
    as a plan at a meaningless spot on the equator, with no basemap and a
    scale bar that reads true (the approach of the browser app's
    ``web/src/frames.ts``).

    **Needs the network.** The JavaScript loads MapLibre GL 6.19.0 and
    deck.gl 9.4.1 from public CDNs (jsDelivr and esm.sh) when the cell is
    shown, and the basemap's tiles from Carto; offline the cell shows a
    message instead of a map. It is not bundled, and it does not share
    code with the browser app: this is a separate, smaller implementation.

    Not done: a graph (node-link) view linked to the map, lasso selection,
    styling by property, and binary transfer of large layers.
    """

    _esm = pathlib.Path(__file__).parent / "graphmap.js"

    #: ``[{label, kind, color, features}]``: one entry per node layer.
    node_layers = traitlets.List(traitlets.Dict()).tag(sync=True)
    #: ``[{type, color, lines}]``: one entry per relationship type.
    link_layers = traitlets.List(traitlets.Dict()).tag(sync=True)
    #: The selected features: ``[{"label": …, "key": …}]``.
    selection = traitlets.List(traitlets.Dict()).tag(sync=True)
    #: ``[west, south, east, north]`` of everything drawn, in map degrees.
    bounds = traitlets.List(traitlets.Float()).tag(sync=True)
    #: A MapLibre style URL, or ``None`` for a plain sheet.
    basemap = traitlets.Unicode(BASEMAP, allow_none=True).tag(sync=True)
    #: True when everything drawn is in a frame with no georeference.
    plan = traitlets.Bool(False).tag(sync=True)
    #: The map's height in pixels.
    height = traitlets.Int(480).tag(sync=True)

    def __init__(
        self,
        conn=None,
        layers: Iterable[str] | Mapping[str, Any] = (),
        relationships: Iterable[str] | Mapping[str, Any] = (),
        *,
        limit: int = 2000,
        basemap: str | None = BASEMAP,
        height: int = 480,
        **kwargs,
    ):
        super().__init__(basemap=basemap, height=height, **kwargs)
        self._conn = conn
        self._limit = limit
        self._placements: dict = frames(conn) if conn is not None else {}
        self._owner: dict = {}  # key -> the label of the node layer drawing it
        self._spaces: list[bool] = []  # per layer: drawn as a plan?
        self._boxes: list[tuple] = []
        for name, data in self._named(layers):
            self.add_layer(name, data)
        for name, data in self._named(relationships):
            self.add_relationships(name, data)

    @staticmethod
    def _named(items) -> list[tuple[str, Any]]:
        if isinstance(items, Mapping):
            return list(items.items())
        if isinstance(items, str):
            return [(items, None)]
        return [(name, None) for name in items]

    # -- placing a local frame ------------------------------------------------

    def _placement(self, key: str) -> dict:
        """Where a frame is drawn. One the store did not record (or a frame
        met with no connection) is laid out as a plan, in the order met."""
        if key not in self._placements:
            plans = sum(1 for p in self._placements.values() if not p["placed"])
            self._placements[key] = {
                "origin": (plans * PLAN_SPACING_DEG, 0.0),
                "bearingDeg": 0.0,
                "placed": False,
            }
        return self._placements[key]

    def _on_map(self, data):
        """A GeoDataFrame's geometries in map degrees, and whether they are
        drawn as a plan. WGS 84 passes through."""
        import shapely

        geometries = list(data.geometry)
        frame_keys = set(data["frame"].dropna()) if "frame" in data.columns else set()
        if not frame_keys:
            return geometries, False
        if len(frame_keys) > 1:
            raise ValueError(f"one layer in several frames: {sorted(frame_keys)}")
        placement = self._placement(frame_keys.pop())

        def place(coords):
            import numpy as np

            lon, lat = to_map(placement, coords[:, 0], coords[:, 1])
            return np.column_stack([lon, lat])

        return [shapely.transform(g, place) for g in geometries], not placement["placed"]

    def _extend(self, geometries, plan: bool) -> None:
        import shapely

        if not geometries:
            return
        self._boxes.append(tuple(shapely.total_bounds(geometries)))
        self._spaces.append(plan)
        west = min(b[0] for b in self._boxes)
        south = min(b[1] for b in self._boxes)
        east = max(b[2] for b in self._boxes)
        north = max(b[3] for b in self._boxes)
        self.bounds = [float(west), float(south), float(east), float(north)]
        self.plan = all(self._spaces)

    # -- adding what is drawn -------------------------------------------------

    def add_layer(self, label: str, data=None, color: tuple | None = None) -> "GraphMap":
        """Draw a node layer: ``label`` read from the store, or ``data``, a
        GeoDataFrame with a ``key`` column, shown under that label."""
        import shapely

        if data is None:
            if self._conn is None:
                raise ValueError("no connection: pass the layer's GeoDataFrame")
            data = layer(self._conn, label, limit=self._limit)
        else:
            data = data.iloc[: self._limit]
        if len(data) and "key" not in data.columns:
            raise ValueError(f"layer {label!r} has no 'key' column")
        geometries, plan = self._on_map(data)
        names = data["name"] if "name" in data.columns else None
        features = []
        for i, geometry in enumerate(geometries):
            key = data["key"].iloc[i]
            properties = {"label": label, "key": key}
            name = _plain(names.iloc[i]) if names is not None else None
            if name is not None:
                properties["name"] = name
            features.append(
                {"type": "Feature", "properties": properties, "geometry": json.loads(shapely.to_geojson(geometry))}
            )
            self._owner[key] = label
        entry = {
            "label": label,
            "kind": _kind(geometries[0]) if geometries else "point",
            "color": list(color or PALETTE[len(self.node_layers) % len(PALETTE)]),
            "features": features,
        }
        self.node_layers = [*[l for l in self.node_layers if l["label"] != label], entry]
        self._extend(geometries, plan)
        return self

    def add_relationships(self, rel_type: str, data=None, color: tuple | None = None) -> "GraphMap":
        """Draw a relationship type: read from the store, or ``data``, a
        GeoDataFrame shaped like :func:`spatially_relate.relationships`
        returns (``source``, ``target``, their labels, ``straight``)."""
        if data is None:
            if self._conn is None:
                raise ValueError("no connection: pass the relationships' GeoDataFrame")
            data = relationships(self._conn, rel_type, limit=self._limit)
        else:
            data = data.iloc[: self._limit]
        geometries, plan = self._on_map(data)
        lines = []
        for i, geometry in enumerate(geometries):
            row = data.iloc[i]
            lines.append(
                {
                    "source": row["source"],
                    "target": row["target"],
                    "source_label": self._owner.get(row["source"], row["source_label"]),
                    "target_label": self._owner.get(row["target"], row["target_label"]),
                    "straight": bool(row["straight"]),
                    "path": [list(c[:2]) for c in geometry.coords],
                }
            )
        entry = {
            "type": rel_type,
            "color": list(color or PALETTE[(len(self.link_layers) + 3) % len(PALETTE)]),
            "lines": lines,
        }
        self.link_layers = [*[l for l in self.link_layers if l["type"] != rel_type], entry]
        self._extend(geometries, plan)
        return self

    # -- reading the selection ------------------------------------------------

    def selected(self, label: str | None = None) -> list:
        """The selected keys, optionally only those of one label."""
        return [s["key"] for s in self.selection if label is None or s.get("label") == label]
