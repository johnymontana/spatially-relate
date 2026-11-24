"""Tests for the notebook helper package.

Hermetic: every store is built in memory here, in the shape the packages
write (``docs/conventions.md``). Nothing reads ``examples/data``, and
``run`` is exercised with the subprocess call replaced.

    python -m pytest examples/py/tests
"""

import json
import math
import os

import pytest
import relate
import shapely

import spatially_relate as sr


@pytest.fixture
def city():
    """A WGS 84 store: three junctions, four arcs, two places, one band."""
    conn = relate.connect(":memory:")
    conn.execute(
        "UNWIND $rows AS row CREATE (j:Connector:Junction {key: row.key, geom: row.geom, geomType: 'Point', srid: 4326}) "
        "SET j.loc = point({longitude: row.x, latitude: row.y})",
        {
            "rows": [
                {"key": "a", "x": -122.68, "y": 45.52, "geom": "POINT(-122.68 45.52)"},
                {"key": "b", "x": -122.679, "y": 45.52, "geom": "POINT(-122.679 45.52)"},
                {"key": "c", "x": -122.679, "y": 45.521, "geom": "POINT(-122.679 45.521)"},
            ]
        },
    )
    conn.execute(
        "UNWIND $rows AS row MATCH (a:Junction {key: row.a}) MATCH (b:Junction {key: row.b}) "
        "CREATE (a)-[:SEGMENT {key: row.key, lengthM: row.m, name: row.name, geom: row.geom, foot: true, class: 'residential'}]->(b)",
        {
            "rows": [
                {"a": "a", "b": "b", "key": "s1/0/f", "m": 78.0, "name": "Main", "geom": "LINESTRING(-122.68 45.52,-122.679 45.52)"},
                {"a": "b", "b": "a", "key": "s1/0/r", "m": 78.0, "name": "Main", "geom": "LINESTRING(-122.679 45.52,-122.68 45.52)"},
                {"a": "b", "b": "c", "key": "s2/0/f", "m": 111.0, "name": "First", "geom": "LINESTRING(-122.679 45.52,-122.679 45.521)"},
                {"a": "c", "b": "b", "key": "s2/0/r", "m": 111.0, "name": "First", "geom": "LINESTRING(-122.679 45.521,-122.679 45.52)"},
            ]
        },
    )
    conn.execute(
        "CREATE (i:Isochrone {key: 'iso/a/walk/time/600', band: 600.0, geomType: 'Polygon', srid: 4326, "
        "geom: 'POLYGON((-122.681 45.519,-122.678 45.519,-122.678 45.522,-122.681 45.522,-122.681 45.519))', "
        "bbox: [-122.681, 45.519, -122.678, 45.522]}) SET i.loc = point({longitude: -122.6795, latitude: 45.5205})"
    )
    conn.execute(
        "UNWIND $rows AS row CREATE (p:Place {key: row.key, name: row.name, category: row.category, "
        "geom: row.geom, geomType: 'Point', srid: 4326, tags: ['x', 'y']}) "
        "SET p.loc = point({longitude: row.x, latitude: row.y})",
        {
            "rows": [
                {"key": "p1", "name": "Cafe", "category": "cafe", "x": -122.6795, "y": 45.5201, "geom": "POINT(-122.6795 45.5201)"},
                {"key": "p2", "name": "Books", "category": "bookstore", "x": -122.6791, "y": 45.5209, "geom": "POINT(-122.6791 45.5209)"},
            ]
        },
    )
    # A node with a loc and no geom still counts as a feature.
    conn.execute("CREATE (p:Place {key: 'p3', name: 'Bare'}) SET p.loc = point({longitude: -122.67, latitude: 45.53})")
    conn.execute("MATCH (p:Place {key: 'p1'}), (i:Isochrone) CREATE (p)-[:IN_WALKSHED]->(i)")
    yield conn
    conn.close()


@pytest.fixture
def floor():
    """A store in a local frame of metres with no georeference."""
    conn = relate.connect(":memory:")
    conn.execute("CREATE (:Frame {key: 'hall', name: 'hall', unit: 'm'})")
    conn.execute(
        "CREATE (:Room {key: 'r1', name: 'Hall', frame: 'hall', geomType: 'Polygon', "
        "geom: 'POLYGON((0 0,20 0,20 10,0 10,0 0))', loc: point({x: 10.0, y: 5.0})})"
    )
    conn.execute(
        "UNWIND [['w1', 2.0, 2.0], ['w2', 12.0, 2.0]] AS w "
        "CREATE (:Waypoint {key: w[0], frame: 'hall', geomType: 'Point', loc: point({x: w[1], y: w[2]})})"
    )
    conn.execute("MATCH (a:Waypoint {key: 'w1'}), (b:Waypoint {key: 'w2'}) CREATE (a)-[:LANE {lengthM: 10.0}]->(b)")
    yield conn
    conn.close()


# -- reading features ---------------------------------------------------------


def test_layer_reads_geometry_from_geom_then_loc(city):
    places = sr.layer(city, "Place")
    assert places.crs.to_epsg() == 4326
    assert sorted(places["key"]) == ["p1", "p2", "p3"]
    bare = places.set_index("key").loc["p3"]
    assert bare.geometry.equals(shapely.Point(-122.67, 45.53))
    assert {"geom", "bbox", "loc"}.isdisjoint(places.columns)


def test_layer_where_and_limit(city):
    assert list(sr.layer(city, "Place", where="n.category = 'cafe'")["key"]) == ["p1"]
    assert len(sr.layer(city, "Place", limit=2)) == 2


def test_layer_pages_through_everything(city, monkeypatch):
    monkeypatch.setattr(sr, "PAGE", 1)
    assert sorted(sr.layer(city, "Place")["key"]) == ["p1", "p2", "p3"]
    assert len(sr.relationships(city, "SEGMENT")) == 4


def test_a_label_is_checked_before_it_is_spliced(city):
    with pytest.raises(ValueError):
        sr.layer(city, "Place) DETACH DELETE (n")
    with pytest.raises(ValueError):
        sr.relationships(city, "SEGMENT]->() DELETE r //")


def test_features_takes_its_geometry_from_a_node_column(city):
    out = sr.features(city, "MATCH (p:Place)-[:IN_WALKSHED]->(i:Isochrone) RETURN p, i.band AS band", node="p")
    assert list(out["key"]) == ["p1"]
    assert list(out["band"]) == [600.0]
    assert list(out["label"]) == ["Place"]


def test_features_takes_its_geometry_from_a_geom_or_loc_column(city):
    by_geom = sr.features(city, "MATCH (i:Isochrone) RETURN i.key AS key, i.geom AS geom")
    assert by_geom.geometry.iloc[0].geom_type == "Polygon"
    by_loc = sr.features(city, "MATCH (p:Place {key: 'p3'}) RETURN p.key AS key, p.loc AS loc")
    assert by_loc.geometry.iloc[0].equals(shapely.Point(-122.67, 45.53))


def test_relationships_use_their_own_line_or_a_straight_one(city):
    segments = sr.relationships(city, "SEGMENT")
    assert not segments["straight"].any()
    assert set(segments["source"]) == {"a", "b", "c"}
    reach = sr.relationships(city, "IN_WALKSHED")
    assert list(reach["straight"]) == [True]
    assert list(reach.geometry.iloc[0].coords) == [(-122.6795, 45.5201), (-122.6795, 45.5205)]
    assert (reach["source_label"].iloc[0], reach["target_label"].iloc[0]) == ("Place", "Isochrone")
    assert "frame" not in reach.columns


def test_a_local_frame_has_no_crs(floor):
    rooms = sr.layer(floor, "Room")
    assert rooms.crs is None
    assert rooms.geometry.iloc[0].area == 200.0
    lanes = sr.relationships(floor, "LANE")
    assert lanes.crs is None
    assert list(lanes["frame"]) == ["hall"]
    assert lanes.geometry.iloc[0].length == 10.0


def test_to_networkx(city):
    G = sr.to_networkx(city)
    assert G.number_of_nodes() == 3 and G.number_of_edges() == 4
    assert G.graph["crs"] == "EPSG:4326"
    assert G.nodes["a"] == {"x": -122.68, "y": 45.52}
    data = G.edges["a", "b", "s1/0/f"]
    assert data["length"] == 78.0 and data["name"] == "Main"
    assert data["geometry"].geom_type == "LineString"
    # A property whose name is a Python keyword keeps its name.
    assert data["class"] == "residential" and data["foot"] is True


def test_trips():
    conn = relate.connect(":memory:")
    conn.execute(
        "UNWIND [['s1', 0.0], ['s2', 1.0], ['s3', 2.0]] AS s "
        "CREATE (:Stop {key: s[0], loc: point({longitude: s[1], latitude: 0.0})})"
    )
    conn.execute(
        "UNWIND [['t1', 2, 's2', 60], ['t1', 1, 's1', 0], ['t1', 3, 's3', 120], ['t2', 1, 's1', 30]] AS c "
        "MATCH (s:Stop {key: c[2]}) "
        "CREATE (:StopTime {key: c[0] + '/' + toString(c[1]), tripKey: c[0], routeKey: 'r', seq: c[1], departsS: c[3]})-[:AT]->(s)"
    )
    day = sr.trips(conn)
    assert list(day["trip"]) == ["t1"]  # a trip with one call draws nothing
    row = day.iloc[0]
    assert row["stops"] == ["s1", "s2", "s3"] and row["times"] == [0, 60, 120]
    assert row["path"] == [[0.0, 0.0], [1.0, 0.0], [2.0, 0.0]]


def test_labels(city):
    counts = sr.labels(city)
    assert counts["Place"] == 3 and counts["Junction"] == 3 and counts["Connector"] == 3


# -- Arrow --------------------------------------------------------------------


def test_to_geoarrow_tags_both_geometry_columns(city):
    table = sr.to_geoarrow(city, "Place", ["name", "category"])
    assert table.column_names == ["key", "name", "category", "loc", "geometry"]
    assert table.num_rows == 3
    for column in ("loc", "geometry"):
        metadata = table.schema.field(column).metadata
        assert metadata[b"ARROW:extension:name"] == b"geoarrow.wkb"
        assert json.loads(metadata[b"ARROW:extension:metadata"]) == {"crs": "EPSG:4326"}
    rows = {row["key"]: row for row in table.to_pylist()}
    assert shapely.from_wkb(rows["p1"]["loc"]).equals(shapely.Point(-122.6795, 45.5201))
    assert shapely.from_wkb(rows["p1"]["geometry"]).equals(shapely.Point(-122.6795, 45.5201))
    assert rows["p3"]["geometry"] is None  # it has a loc and no geom


def test_to_geoarrow_where_limit_and_a_native_database(city):
    assert sr.to_geoarrow(city, "Place", where="n.category = 'cafe'").num_rows == 1
    assert sr.to_geoarrow(city, "Place", limit=2).num_rows == 2
    assert sr.to_geoarrow(city._db, "Isochrone").num_rows == 1


def test_to_geoarrow_in_a_frame_names_no_crs(floor):
    table = sr.to_geoarrow(floor, "Room", ["name"])
    for column in ("loc", "geometry"):
        assert json.loads(table.schema.field(column).metadata[b"ARROW:extension:metadata"]) == {}
    assert shapely.from_wkb(table["geometry"][0].as_py()).area == 200.0


def test_to_geoarrow_refuses_what_it_cannot_splice_or_name(city):
    with pytest.raises(ValueError):
        sr.to_geoarrow(city, "Place", ["name, n.secret"])
    with pytest.raises(ValueError):
        sr.to_geoarrow(city, "Place", ["key"])
    with pytest.raises(TypeError):
        sr.to_geoarrow(object(), "Place")


# -- frames -------------------------------------------------------------------


def test_frames_lays_an_unplaced_frame_out_as_a_plan(floor):
    placements = sr.frames(floor)
    assert placements == {"hall": {"origin": (0.0, 0.0), "bearingDeg": 0.0, "placed": False}}
    lon, lat = sr.to_map(placements["hall"], sr.PLAN_METRES_PER_DEGREE, 2 * sr.PLAN_METRES_PER_DEGREE)
    assert (lon, lat) == pytest.approx((1.0, 2.0))


def test_frames_reads_a_georeference():
    conn = relate.connect(":memory:")
    conn.execute(
        "CREATE (:Frame {key: 'site', unit: 'm', bearingDeg: 90.0, origin: point({longitude: -122.5, latitude: 45.5})})"
    )
    conn.execute("CREATE (:Frame {key: 'a-plan', unit: 'm'}), (:Frame {key: 'b-plan', unit: 'm'})")
    placements = sr.frames(conn)
    assert placements["site"] == {"origin": (-122.5, 45.5), "bearingDeg": 90.0, "placed": True}
    # Plans are spaced along the equator in key order.
    assert placements["a-plan"]["origin"] == (0.0, 0.0)
    assert placements["b-plan"]["origin"] == (sr.PLAN_SPACING_DEG, 0.0)
    # With +y bearing east, 100 m along +y is 100 m of longitude and no latitude.
    lon, lat = sr.to_map(placements["site"], 0.0, 100.0)
    assert lat == pytest.approx(45.5)
    metres_per_degree_lon = 111412.84 * math.cos(math.radians(45.5)) - 93.5 * math.cos(math.radians(136.5))
    assert (lon + 122.5) * metres_per_degree_lon == pytest.approx(100.0, rel=1e-3)
    # ... and +x is a quarter turn clockwise of that: south.
    lon, lat = sr.to_map(placements["site"], 100.0, 0.0)
    assert lon == pytest.approx(-122.5) and lat < 45.5


# -- run ----------------------------------------------------------------------


class _Done:
    def __init__(self, returncode=0, stdout='{"status": "complete"}', stderr=""):
        self.returncode, self.stdout, self.stderr = returncode, stdout, stderr


def test_run_builds_the_command_line(monkeypatch, tmp_path):
    calls = []
    monkeypatch.setattr(sr.shutil, "which", lambda name: "/bin/relate")
    monkeypatch.setattr(sr.subprocess, "run", lambda args, **kw: calls.append((args, kw)) or _Done())
    record = sr.run(
        "geo-route", "store", "input.csv", mode="isochrone", bands=[300, 600], no_write=True, steps=False, k=None,
        **{"from": "Place"},
    )
    assert record == {"status": "complete"}
    args, kw = calls[0]
    assert args == [
        "/bin/relate", "run", "geo-route", "input.csv", "--mode", "isochrone", "--bands", "300", "--bands", "600",
        "--no-write", "--from", "Place", "--json", "-d", "store",
    ]
    assert kw["env"] is None  # the caller's environment, untouched


def test_run_names_a_config_home_absolutely(monkeypatch, tmp_path):
    seen = {}
    monkeypatch.setattr(sr.shutil, "which", lambda name: "/bin/relate")
    monkeypatch.setattr(sr.subprocess, "run", lambda args, **kw: seen.update(kw) or _Done())
    monkeypatch.chdir(tmp_path)
    sr.run("geo-enrich", "store", config_home="sub/../xdg")
    home = seen["env"]["XDG_CONFIG_HOME"]
    assert home.endswith("/xdg") and ".." not in home and home.startswith("/")


def test_run_raises_with_the_package_s_own_message(monkeypatch):
    monkeypatch.setattr(sr.shutil, "which", lambda name: "/bin/relate")
    monkeypatch.setattr(sr.subprocess, "run", lambda args, **kw: _Done(1, "", "Error: no such label\n"))
    with pytest.raises(RuntimeError, match="no such label"):
        sr.run("geo-enrich", "store")
    monkeypatch.setattr(sr.shutil, "which", lambda name: None)
    with pytest.raises(RuntimeError, match="not on PATH"):
        sr.run("geo-enrich", "store")


# -- geo-route without writing ------------------------------------------------


def _fake_route(monkeypatch, features, calls):
    """Stand in for ``run``: record the call and write the GeoJSON the
    package would have."""

    def fake(extension, store, *positional, config_home=None, **flags):
        entry = {"extension": extension, "store": store, "config_home": config_home, **flags}
        if "pairs" in flags:
            entry["pairs_text"] = open(flags["pairs"]).read()
        calls.append(entry)
        with open(flags["out"], "w") as f:
            json.dump({"type": "FeatureCollection", "features": features}, f)
        return {"status": "dry-run", "details": {"unreachable": 0}}

    monkeypatch.setattr(sr, "run", fake)


def _store_on_disk(tmp_path, statement):
    path = str(tmp_path / "store")
    conn = relate.connect(path)
    conn.execute(statement)
    conn.close()
    return path


BAND = {
    "type": "Feature",
    "geometry": {"type": "Polygon", "coordinates": [[[0, 0], [1, 0], [1, 1], [0, 0]]]},
    "properties": {"key": "iso/a/walk/time/300", "band": 300.0, "unit": "s"},
}


def test_isochrones_computes_without_writing(monkeypatch, tmp_path):
    store = _store_on_disk(tmp_path, "CREATE (:Junction {key: 'a', loc: point({longitude: 0.0, latitude: 0.0})})")
    calls = []
    _fake_route(monkeypatch, [BAND], calls)
    bands = sr.isochrones(store, (-122.68, 45.52), [300, 600], profile="bike", config_home="xdg", max_snap_m=100)
    call = calls[0]
    assert call["extension"] == "geo-route" and call["mode"] == "isochrone"
    assert call["origin"] == "-122.68,45.52" and call["bands"] == [300, 600]
    assert call["profile"] == "bike" and call["weight"] == "time" and call["max_snap_m"] == 100
    assert call["no_write"] is True and call["config_home"] == "xdg"
    assert not os.path.exists(call["out"])  # the scratch file is gone
    assert bands.crs.to_epsg() == 4326 and list(bands["band"]) == [300.0]
    assert bands.attrs["run"]["status"] == "dry-run"
    sr.isochrones(store, "a", [300])
    assert calls[1]["origin"] == "a"


def test_isochrones_on_a_framed_network_have_no_crs(monkeypatch, tmp_path):
    store = _store_on_disk(tmp_path, "CREATE (:Waypoint {key: 'w', frame: 'hall', loc: point({x: 1.0, y: 2.0})})")
    _fake_route(monkeypatch, [BAND], [])
    bands = sr.isochrones(store, (8, -3), [30], weight="distance", node_label="Waypoint", edge_type="LANE")
    assert bands.crs is None and list(bands["frame"]) == ["hall"]


def test_routes_writes_one_form_of_pairs_file(monkeypatch, tmp_path):
    store = _store_on_disk(tmp_path, "CREATE (:Junction {key: 'a', loc: point({longitude: 0.0, latitude: 0.0})})")
    calls = []
    line = {"type": "Feature", "geometry": {"type": "LineString", "coordinates": [[0, 0], [1, 1]]}, "properties": {"cost": 9.0}}
    _fake_route(monkeypatch, [line], calls)
    out = sr.routes(store, [((0, 0), (1, 1)), ((0, 0), (2, 2))])
    assert calls[0]["mode"] == "pairs" and calls[0]["no_write"] is True
    assert calls[0]["pairs_text"] == "fromLon,fromLat,toLon,toLat\n0,0,1,1\n0,0,2,2\n"
    assert list(out["cost"]) == [9.0]
    sr.routes(store, [("a", "b")], profile="drive", weight="distance")
    assert calls[1]["pairs_text"] == "fromKey,toKey\na,b\n" and calls[1]["profile"] == "drive"
    with pytest.raises(ValueError):
        sr.routes(store, [("a", "b"), ((0, 0), (1, 1))])
    with pytest.raises(ValueError):
        sr.routes(store, [("a,b", "c")])


def test_routes_with_no_path_is_an_empty_frame(monkeypatch, tmp_path):
    store = _store_on_disk(tmp_path, "CREATE (:Junction {key: 'a', loc: point({longitude: 0.0, latitude: 0.0})})")
    _fake_route(monkeypatch, [], [])
    out = sr.routes(store, [("a", "b")])
    assert len(out) == 0 and out.crs.to_epsg() == 4326


# -- GraphMap -----------------------------------------------------------------

anywidget = pytest.importorskip("anywidget")


def test_graphmap_reads_layers_and_relationships(city):
    m = sr.GraphMap(city, ["Isochrone", "Place"], ["IN_WALKSHED", "SEGMENT"], basemap=None)
    assert [(l["label"], l["kind"], len(l["features"])) for l in m.node_layers] == [
        ("Isochrone", "polygon", 1),
        ("Place", "point", 3),
    ]
    feature = m.node_layers[1]["features"][0]
    assert feature["properties"] == {"label": "Place", "key": "p1", "name": "Cafe"}
    assert feature["geometry"] == {"type": "Point", "coordinates": [-122.6795, 45.5201]}
    arcs, paths = m.link_layers
    assert arcs["type"] == "IN_WALKSHED" and arcs["lines"][0]["straight"] is True
    assert arcs["lines"][0]["source"] == "p1" and arcs["lines"][0]["target_label"] == "Isochrone"
    assert paths["lines"][0]["straight"] is False and len(paths["lines"][0]["path"]) == 2
    assert m.bounds == [-122.681, 45.519, -122.67, 45.53]
    assert m.plan is False and m.basemap is None
    json.dumps([m.node_layers, m.link_layers])  # what is synced must be JSON


def test_graphmap_names_an_endpoint_by_the_layer_that_draws_it(city):
    # A junction is (:Connector:Junction): the relationship read reports its
    # first label, the layer was asked for as Junction. The selection must
    # use one name for one node.
    m = sr.GraphMap(city, ["Junction"], ["SEGMENT"], basemap=None)
    line = m.link_layers[0]["lines"][0]
    assert (line["source_label"], line["target_label"]) == ("Junction", "Junction")


def test_graphmap_draws_a_frame_as_a_plan(floor):
    m = sr.GraphMap(floor, ["Room", "Waypoint"], ["LANE"])
    assert m.plan is True
    per_degree = sr.PLAN_METRES_PER_DEGREE
    ring = m.node_layers[0]["features"][0]["geometry"]["coordinates"][0]
    assert ring[1] == pytest.approx([20 / per_degree, 0.0])
    assert ring[2] == pytest.approx([20 / per_degree, 10 / per_degree])
    assert m.link_layers[0]["lines"][0]["path"] == [
        pytest.approx([2 / per_degree, 2 / per_degree]),
        pytest.approx([12 / per_degree, 2 / per_degree]),
    ]
    assert m.bounds == pytest.approx([0.0, 0.0, 20 / per_degree, 10 / per_degree])


def test_graphmap_takes_frames_you_already_have(city):
    cafes = sr.layer(city, "Place", where="n.category = 'cafe'")
    m = sr.GraphMap(layers={"Cafe": cafes}, basemap=None)
    assert [f["properties"] for f in m.node_layers[0]["features"]] == [{"label": "Cafe", "key": "p1", "name": "Cafe"}]
    with pytest.raises(ValueError):
        sr.GraphMap(layers=["Place"])  # a label, and no connection to read it from
    with pytest.raises(ValueError):
        sr.GraphMap(layers={"Cafe": cafes.drop(columns="key")})


def test_graphmap_respects_its_limit(city):
    m = sr.GraphMap(city, ["Place"], ["SEGMENT"], limit=2, basemap=None)
    assert len(m.node_layers[0]["features"]) == 2 and len(m.link_layers[0]["lines"]) == 2


def test_graphmap_selection_is_a_synced_trait(city):
    m = sr.GraphMap(city, ["Place"], basemap=None)
    assert m.selection == [] and m.selected() == []
    assert m.traits()["selection"].metadata["sync"] is True
    seen = []
    m.observe(lambda change: seen.append(change["new"]), names="selection")
    m.selection = [{"label": "Place", "key": "p2"}, {"label": "Isochrone", "key": "iso"}]
    assert seen == [m.selection]
    assert m.selected() == ["p2", "iso"] and m.selected("Place") == ["p2"]


def test_graphmap_ships_its_javascript():
    import pathlib

    from spatially_relate import graphmap

    text = (pathlib.Path(graphmap.__file__).parent / "graphmap.js").read_text()
    assert "export default { render }" in text
    assert str(graphmap.GraphMap._esm) == text  # the widget serves that file
