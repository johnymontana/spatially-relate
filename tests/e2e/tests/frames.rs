//! Local frames end to end against the real host (ADR 0019,
//! `docs/conventions.md` "Local frames"): a synthetic warehouse whose
//! coordinates are metres from a corner of the floor is imported with
//! `geo-import --frame`, routed with `geo-route` and read back with
//! `geo-describe`. The fixture is `fixtures/warehouse/`, written by
//! `examples/tools/make_warehouse.py`; its navigation lanes are created
//! with plain Cypher, in the network shape the street importers write.
//!
//! The second half is the rest of the packages on the same floor:
//! `geo-enrich` joining in the frame's metres, `geo-export` writing a
//! framed label as CSV in metres or (georeferenced) as WGS 84 GeoJSON,
//! `geo-inspect --frame`, and the two spaces kept apart throughout.

use e2e::{fixture, Env};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};

/// One test at a time (see `import.rs`: a freshly installed executable is
/// vetted on its first run).
static SERIAL: Mutex<()> = Mutex::new(());

const FRAME: &str = "warehouse";

fn env() -> Option<(MutexGuard<'static, ()>, Env)> {
    let serial = SERIAL
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let env = Env::new()?;
    for package in [
        "geo-import",
        "geo-route",
        "geo-describe",
        "geo-enrich",
        "geo-export",
        "geo-inspect",
    ] {
        env.install(package);
    }
    Some((serial, env))
}

fn rows(env: &Env, store: &Path, cypher: &str) -> Vec<Value> {
    env.query(store, cypher)
        .as_array()
        .cloned()
        .unwrap_or_else(|| panic!("no rows from {cypher}"))
}

/// Run a package that must refuse; its error text.
fn refused(env: &Env, package: &str, store: &Path, args: &[&str]) -> String {
    let out = env.run_raw(package, store, args, &[]);
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(!out.status.success(), "expected a refusal, got: {text}");
    text
}

fn import(env: &Env, store: &Path, file: &str, label: &str, extra: &[&str]) -> Value {
    let path = fixture(&format!("warehouse/{file}"));
    let mut args = vec![
        path.as_str(),
        "--label",
        label,
        "--frame",
        FRAME,
        "--floor",
        "0",
    ];
    args.extend_from_slice(extra);
    env.run_checked("geo-import", store, &args)
}

/// The whole warehouse: rooms, waypoints and shelves through `geo-import`,
/// then the lanes between waypoints, one relationship per direction.
fn warehouse(env: &Env, name: &str) -> PathBuf {
    let store = env.store(name);
    import(env, &store, "rooms.geojson", "Room", &[]);
    import(env, &store, "waypoints.geojson", "Waypoint", &[]);
    import(env, &store, "shelves.csv", "Shelf", &["--key", "key"]);
    let lanes: Vec<String> = std::fs::read_to_string(fixture("warehouse/lanes.csv"))
        .unwrap()
        .lines()
        .skip(1)
        .map(|line| {
            let p: Vec<&str> = line.split(',').collect();
            format!("{{a: '{}', b: '{}', m: {}}}", p[0], p[1], p[2])
        })
        .collect();
    env.query(
        &store,
        &format!(
            "UNWIND [{}] AS l MATCH (a:Waypoint {{key: l.a}}), (b:Waypoint {{key: l.b}}) \
             CREATE (a)-[:LANE {{key: l.a + '>' + l.b, lengthM: l.m}}]->(b)",
            lanes.join(",")
        ),
    );
    store
}

#[test]
fn a_floor_plan_is_stored_in_metres_not_reprojected() {
    let Some((_serial, env)) = env() else { return };
    let store = env.store("frame-import");
    let summary = import(&env, &store, "rooms.geojson", "Room", &[]);
    assert_eq!(summary["status"], "complete", "{summary}");
    assert_eq!(summary["details"]["frame"], FRAME, "{summary}");
    // Three rooms, and the frame they are in.
    assert_eq!(summary["nodesCreated"], 4, "{summary}");

    let hall = &rows(
        &env,
        &store,
        "MATCH (r:Room {key: 'hall'}) RETURN r.loc.x AS x, r.loc.y AS y, r.loc.srid AS pointSrid, \
         r.areaM2 AS area, r.perimeterM AS perimeter, r.frame AS frame, r.floor AS floor, \
         r.srid AS srid, r.bbox AS bbox, r.geom AS geom",
    )[0];
    // A 56 m by 36 m hall: planar measures, a Cartesian point, no WGS 84 srid.
    assert_eq!(
        (hall["x"].as_f64(), hall["y"].as_f64()),
        (Some(28.0), Some(18.0))
    );
    assert_eq!(hall["pointSrid"], 7203, "a Cartesian point: {hall}");
    assert_eq!(hall["area"].as_f64(), Some(2016.0));
    assert_eq!(hall["perimeter"].as_f64(), Some(184.0));
    assert_eq!(hall["frame"], FRAME);
    assert_eq!(hall["floor"], 0);
    assert!(hall["srid"].is_null(), "{hall}");
    assert_eq!(hall["bbox"], serde_json::json!([0.0, 0.0, 56.0, 36.0]));
    assert_eq!(hall["geom"], "POLYGON((0 0,56 0,56 36,0 36,0 0))");

    let frame = &rows(
        &env,
        &store,
        "MATCH (f:Frame) RETURN f.key AS key, f.unit AS unit",
    )[0];
    assert_eq!(
        (frame["key"].as_str(), frame["unit"].as_str()),
        (Some(FRAME), Some("m"))
    );

    // A second run merges on the same keys: nothing new, the frame included.
    let again = import(&env, &store, "rooms.geojson", "Room", &[]);
    assert_eq!(again["nodesCreated"], 0, "{again}");
}

#[test]
fn a_frame_and_wgs_84_do_not_mix() {
    let Some((_serial, env)) = env() else { return };
    let store = env.store("frame-mixing");
    import(&env, &store, "rooms.geojson", "Room", &[]);
    let rooms = fixture("warehouse/rooms.geojson");

    // The same label cannot take WGS 84 features afterwards…
    let err = refused(
        &env,
        "geo-import",
        &store,
        &[
            fixture("downtown-buildings.geojson").as_str(),
            "--label",
            "Room",
        ],
    );
    assert!(err.contains("one space throughout"), "{err}");
    // …nor another frame's.
    let err = refused(
        &env,
        "geo-import",
        &store,
        &[rooms.as_str(), "--label", "Room", "--frame", "annex"],
    );
    assert!(err.contains("the local frame 'warehouse'"), "{err}");

    // A frame is not reprojected, has no H3 cells, and its flags need it.
    for (args, says) in [
        (
            vec!["--frame", "w", "--srid", "2913"],
            "--frame and --srid do not go together",
        ),
        (
            vec!["--frame", "w", "--h3", "9"],
            "H3 cells are on the globe",
        ),
        (vec!["--floor", "2"], "--floor needs --frame"),
    ] {
        let mut all = vec![rooms.as_str(), "--label", "Other"];
        all.extend(args);
        let err = refused(&env, "geo-import", &store, &all);
        assert!(err.contains(says), "expected '{says}': {err}");
    }
}

#[test]
fn routing_in_a_frame_is_planar_and_takes_a_speed() {
    let Some((_serial, env)) = env() else { return };
    let store = warehouse(&env, "frame-route");
    let network = ["--node-label", "Waypoint", "--edge-type", "LANE"];

    // Dock 1 to the cold room: 4 m up to the hall, 40 m across and 32 m up
    // its aisles, 6 m to the door, 6 m in.
    let pairs = env.path("pairs.csv");
    std::fs::write(&pairs, "fromKey,toKey\ndock1,cold-in\n").unwrap();
    let mut args = vec!["--mode", "pairs", "--pairs", pairs.to_str().unwrap()];
    args.extend(network);
    let summary = env.run_checked("geo-route", &store, &args);
    assert_eq!(summary["status"], "complete", "{summary}");
    assert_eq!(summary["details"]["frame"], FRAME, "{summary}");
    let path = &rows(
        &env,
        &store,
        "MATCH (p:RoutePath) RETURN p.cost AS cost, p.unit AS unit, p.lengthM AS length, \
         p.frame AS frame, p.loc.srid AS pointSrid, p.geom AS geom",
    )[0];
    assert_eq!(path["cost"].as_f64(), Some(88.0), "{path}");
    assert_eq!(path["unit"], "m");
    assert_eq!(
        path["length"].as_f64(),
        Some(88.0),
        "a planar length: {path}"
    );
    assert_eq!(path["frame"], FRAME);
    assert_eq!(path["pointSrid"], 7203);
    assert!(
        path["geom"]
            .as_str()
            .unwrap()
            .starts_with("LINESTRING(8 -4,8 0"),
        "{path}"
    );

    // The same route at half a metre a second.
    let mut args = vec![
        "--mode",
        "pairs",
        "--pairs",
        pairs.to_str().unwrap(),
        "--weight",
        "time",
        "--speed-mps",
        "0.5",
    ];
    args.extend(network);
    env.run_checked("geo-route", &store, &args);
    let timed = &rows(
        &env,
        &store,
        "MATCH (p:RoutePath {weight: 'time'}) RETURN p.cost AS cost, p.unit AS unit",
    )[0];
    assert_eq!(
        (timed["cost"].as_f64(), timed["unit"].as_str()),
        (Some(176.0), Some("s"))
    );

    // Reach from a point given in the frame's own coordinates: a band in
    // square metres of floor, not a patch of the globe.
    let mut args = vec![
        "--mode",
        "isochrone",
        "--origin",
        "8,-3",
        "--bands",
        "12",
        "--reachable",
    ];
    args.extend(network);
    env.run_checked("geo-route", &store, &args);
    let band = &rows(
        &env,
        &store,
        "MATCH (i:Isochrone) RETURN i.areaM2 AS area, i.frame AS frame, i.nodes AS nodes, \
         i.originSnapM AS snap",
    )[0];
    assert_eq!(band["frame"], FRAME);
    let area = band["area"].as_f64().unwrap();
    assert!(area > 1.0 && area < 500.0, "square metres of floor: {band}");
    assert!(
        (band["snap"].as_f64().unwrap() - 1.0).abs() < 1e-6,
        "one metre from dock 1: {band}"
    );

    // Shelves snap to the waypoint they are reached from, two metres away.
    let mut args = vec![
        "--mode",
        "snap",
        "--snap-label",
        "Shelf",
        "--max-snap-m",
        "5",
    ];
    args.extend(network);
    let snapped = env.run_checked("geo-route", &store, &args);
    assert_eq!(snapped["details"]["unsnapped"], 0, "{snapped}");
    let far = env.count(
        &store,
        "MATCH (:Shelf)-[n:NEAREST_NODE]->(:Waypoint) WHERE abs(n.distanceM - 2.0) > 1e-6 \
         RETURN count(n) AS c",
    );
    assert_eq!(far, 0, "every shelf is 2 m from its aisle");

    // A WGS 84 label cannot be snapped to a network in a frame.
    env.query(
        &store,
        "CREATE (:Place {key: 'p1', loc: point({longitude: -122.68, latitude: 45.52})})",
    );
    let mut args = vec!["--mode", "snap", "--snap-label", "Place"];
    args.extend(network);
    let err = refused(&env, "geo-route", &store, &args);
    assert!(err.contains("cannot be routed together"), "{err}");

    // --speed-mps is a travel time.
    let mut args = vec![
        "--mode",
        "pairs",
        "--pairs",
        pairs.to_str().unwrap(),
        "--speed-mps",
        "1",
    ];
    args.extend(network);
    let err = refused(&env, "geo-route", &store, &args);
    assert!(err.contains("needs --weight time"), "{err}");
}

#[test]
fn describe_lists_the_frame_and_its_labels() {
    let Some((_serial, env)) = env() else { return };
    let store = env.store("frame-describe");
    import(
        &env,
        &store,
        "rooms.geojson",
        "Room",
        &[
            "--frame-origin",
            "-122.6794,45.5189",
            "--frame-bearing",
            "20",
        ],
    );
    let report = env.run_json("geo-describe", &store, &[]);
    let frames = report["details"]["frames"].as_array().unwrap();
    assert_eq!(frames.len(), 1, "{report}");
    assert_eq!(frames[0]["key"], FRAME);
    assert_eq!(frames[0]["unit"], "m");
    assert_eq!(frames[0]["origin"], serde_json::json!([-122.6794, 45.5189]));
    assert_eq!(frames[0]["bearingDeg"].as_f64(), Some(20.0));
    let room = report["details"]["labels"]
        .as_array()
        .unwrap()
        .iter()
        .find(|l| l["label"] == "Room")
        .unwrap_or_else(|| panic!("no Room label in {report}"));
    assert_eq!(room["frame"], FRAME, "{report}");
    assert_eq!(room["followsConvention"], true);
    // The extent is the floor's, in metres.
    assert_eq!(room["extent"], serde_json::json!([0.0, -8.0, 56.0, 48.0]));
}

#[test]
fn enrich_in_a_frame_joins_on_the_floor_s_metres() {
    let Some((_serial, env)) = env() else { return };
    let store = warehouse(&env, "frame-enrich");
    import(&env, &store, "chargers.csv", "Charger", &["--key", "key"]);
    let shelves = env.count(&store, "MATCH (s:Shelf) RETURN count(s) AS c");
    assert_eq!(shelves, 84);

    // Containment is the plane's: every shelf is in the storage hall.
    let within = env.run_checked(
        "geo-enrich",
        &store,
        &["--from", "Shelf", "--to", "Room", "--predicate", "within"],
    );
    assert_eq!(within["details"]["frame"], FRAME, "{within}");
    assert_eq!(within["relationshipsCreated"], shelves, "{within}");
    let elsewhere = env.count(
        &store,
        "MATCH (:Shelf)-[:WITHIN]->(r:Room) WHERE r.key <> 'hall' RETURN count(*) AS c",
    );
    assert_eq!(elsewhere, 0);

    // A radius is the frame's metres: the shelves within 8 m of a charger
    // are the ones the engine's own Cartesian distance says, to the metre.
    let near = env.run_checked(
        "geo-enrich",
        &store,
        &[
            "--from",
            "Shelf",
            "--to",
            "Charger",
            "--predicate",
            "dwithin",
            "--distance-m",
            "8",
            "--type",
            "NEAR_CHARGER",
            "--props",
            "distanceM",
        ],
    );
    let expected = env.count(
        &store,
        "MATCH (s:Shelf), (c:Charger) WHERE point.distance(s.loc, c.loc) <= 8 \
         RETURN count(*) AS c",
    );
    assert!(expected > 0, "the fixture has shelves near a charger");
    assert_eq!(near["relationshipsCreated"], expected, "{near}");
    let off = env.count(
        &store,
        "MATCH (s:Shelf)-[r:NEAR_CHARGER]->(c:Charger) \
         WHERE abs(r.distanceM - point.distance(s.loc, c.loc)) > 1e-6 RETURN count(r) AS c",
    );
    assert_eq!(off, 0, "distanceM is the straight line on the floor");

    // Nearest neighbours rank by the same metres; --bbox is read in them.
    let knn = env.run_checked(
        "geo-enrich",
        &store,
        &[
            "--from",
            "Charger",
            "--to",
            "Shelf",
            "--predicate",
            "knn",
            "--k",
            "1",
            "--type",
            "NEAREST_SHELF",
            "--props",
            "distanceM",
            "--bbox",
            "0,0,20,40",
        ],
    );
    assert_eq!(
        knn["relationshipsCreated"], 1,
        "one charger in the box: {knn}"
    );
    let nearest = &rows(
        &env,
        &store,
        "MATCH (c:Charger)-[r:NEAREST_SHELF]->(s:Shelf) \
         WITH c, r, s MATCH (o:Shelf) \
         RETURN c.key AS charger, r.distanceM AS d, min(point.distance(c.loc, o.loc)) AS best",
    )[0];
    assert_eq!(nearest["charger"], "charger1", "{nearest}");
    assert!(
        (nearest["d"].as_f64().unwrap() - nearest["best"].as_f64().unwrap()).abs() < 1e-6,
        "{nearest}"
    );

    // Rooms that share a wall touch, and the shared wall is measured on
    // the plane: the cold room's 22.4 m, the loading bay's 56 m.
    let touches = env.run_checked(
        "geo-enrich",
        &store,
        &[
            "--from",
            "Room",
            "--predicate",
            "touches",
            "--props",
            "sharedBoundaryM",
        ],
    );
    assert_eq!(touches["relationshipsCreated"], 2, "{touches}");
    let walls = rows(
        &env,
        &store,
        "MATCH (a:Room)-[t:TOUCHES]-(b:Room {key: 'hall'}) \
         RETURN a.key AS room, t.sharedBoundaryM AS wall ORDER BY room",
    );
    let wall = |i: usize| walls[i]["wall"].as_f64().unwrap();
    assert_eq!(walls[0]["room"], "bay");
    assert!((wall(0) - 56.0).abs() < 1e-6, "{walls:?}");
    assert!((wall(1) - 22.4).abs() < 1e-6, "{walls:?}");

    // A mesh over the waypoints is triangulated on the floor.
    let mesh = env.run_checked(
        "geo-enrich",
        &store,
        &[
            "--from",
            "Waypoint",
            "--predicate",
            "delaunay",
            "--type",
            "MESH",
        ],
    );
    assert!(
        mesh["relationshipsCreated"].as_i64().unwrap() > 60,
        "{mesh}"
    );
    let off = env.count(
        &store,
        "MATCH (a:Waypoint)-[r:MESH]->(b:Waypoint) \
         WHERE abs(r.distanceM - point.distance(a.loc, b.loc)) > 1e-6 RETURN count(r) AS c",
    );
    assert_eq!(off, 0);

    // The two spaces are never joined, and H3 is on the globe.
    env.query(
        &store,
        "CREATE (:Place {key: 'p1', loc: point({longitude: -122.68, latitude: 45.52}), \
                 geom: 'POINT(-122.68 45.52)', geomType: 'Point'})",
    );
    let err = refused(
        &env,
        "geo-enrich",
        &store,
        &[
            "--from",
            "Shelf",
            "--to",
            "Place",
            "--predicate",
            "knn",
            "--k",
            "1",
        ],
    );
    assert!(err.contains("never joins two spaces"), "{err}");
    assert!(err.contains("the local frame 'warehouse'"), "{err}");
    let err = refused(
        &env,
        "geo-enrich",
        &store,
        &["--from", "Shelf", "--predicate", "h3"],
    );
    assert!(err.contains("H3 cells are on the globe"), "{err}");
    assert_eq!(
        env.count(&store, "MATCH (:Shelf)-[r]->(:Place) RETURN count(r) AS c"),
        0
    );
}

#[test]
fn export_writes_a_frame_as_metres_or_converts_a_georeferenced_one() {
    let Some((_serial, env)) = env() else { return };
    let store = env.store("frame-export");
    import(&env, &store, "rooms.geojson", "Room", &[]);
    import(&env, &store, "shelves.csv", "Shelf", &["--key", "key"]);

    // With no origin on record there is no longitude to write.
    let out = env.path("rooms.geojson");
    let err = refused(
        &env,
        "geo-export",
        &store,
        &["--label", "Room", "--out", out.to_str().unwrap()],
    );
    assert!(err.contains("has no origin and bearing on record"), "{err}");
    assert!(err.contains("--format csv"), "{err}");
    assert!(!out.exists(), "a refused export leaves no file");

    // CSV carries the frame's metres as they are stored; --bbox is in them.
    let csv = env.path("shelves.csv");
    let summary = env.run_json(
        "geo-export",
        &store,
        &[
            "--label",
            "Shelf",
            "--out",
            csv.to_str().unwrap(),
            "--bbox",
            "0,0,12,10",
        ],
    );
    assert_eq!(summary["details"]["frame"], FRAME, "{summary}");
    assert_eq!(summary["details"]["coordinates"], "frame", "{summary}");
    assert_eq!(summary["details"]["features"], 4, "{summary}");
    let text = std::fs::read_to_string(&csv).unwrap();
    assert!(text.contains("POINT(6 4)"), "{text}");
    assert!(text.lines().next().unwrap().contains("frame"), "{text}");

    // The same file imports back into the frame unchanged.
    let back = env.store("frame-export-back");
    env.run_checked(
        "geo-import",
        &back,
        &[
            csv.to_str().unwrap(),
            "--label",
            "Shelf",
            "--key",
            "key",
            "--wkt-column",
            "geom",
            "--frame",
            FRAME,
        ],
    );
    let moved = env.count(
        &back,
        "MATCH (s:Shelf) WHERE s.loc.x < 0 OR s.loc.x > 12 OR s.loc.y > 10 RETURN count(s) AS c",
    );
    assert_eq!(moved, 0);
    assert_eq!(env.count(&back, "MATCH (s:Shelf) RETURN count(s) AS c"), 4);

    // Georeferenced, the hall goes out as WGS 84: its corner is the
    // origin, its long wall runs 56 m along the bearing, and its area on
    // the ellipsoid is still the floor's.
    import(
        &env,
        &store,
        "rooms.geojson",
        "Room",
        &[
            "--frame-origin",
            "-122.6794,45.5189",
            "--frame-bearing",
            "0",
        ],
    );
    let summary = env.run_json(
        "geo-export",
        &store,
        &["--label", "Room", "--out", out.to_str().unwrap()],
    );
    assert_eq!(summary["details"]["coordinates"], "wgs84", "{summary}");
    assert!(
        summary["message"]
            .as_str()
            .unwrap()
            .contains("converted from the local frame 'warehouse' to WGS 84"),
        "{summary}"
    );
    let doc: Value = serde_json::from_str(&std::fs::read_to_string(&out).unwrap()).unwrap();
    let hall = doc["features"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["id"] == "hall")
        .unwrap_or_else(|| panic!("no hall in {doc}"));
    let ring = hall["geometry"]["coordinates"][0].as_array().unwrap();
    let at = |i: usize| (ring[i][0].as_f64().unwrap(), ring[i][1].as_f64().unwrap());
    assert!(
        ring.iter()
            .any(|c| (c[0].as_f64().unwrap() + 122.6794).abs() < 1e-7
                && (c[1].as_f64().unwrap() - 45.5189).abs() < 1e-7),
        "the frame's origin is a corner: {ring:?}"
    );
    // With +y north, the hall lies east and north of its origin.
    assert!(ring
        .iter()
        .all(|c| c[0].as_f64().unwrap() >= -122.6794 - 1e-7
            && c[1].as_f64().unwrap() >= 45.5189 - 1e-7));
    let _ = at(0);

    // Re-imported as WGS 84, the converted hall measures what the floor does.
    let globe = env.store("frame-export-globe");
    env.run_checked(
        "geo-import",
        &globe,
        &[out.to_str().unwrap(), "--label", "Room"],
    );
    let hall = &rows(
        &env,
        &globe,
        "MATCH (r:Room {key: 'hall'}) RETURN r.areaM2 AS area, r.perimeterM AS perimeter",
    )[0];
    assert!(
        (hall["area"].as_f64().unwrap() - 2016.0).abs() < 1.0,
        "{hall}"
    );
    assert!(
        (hall["perimeter"].as_f64().unwrap() - 184.0).abs() < 0.05,
        "{hall}"
    );
}

#[test]
fn inspect_reads_a_floor_plan_as_metres_and_import_simplifies_on_the_plane() {
    let Some((_serial, env)) = env() else { return };
    let store = env.store("frame-inspect");
    let rooms = fixture("warehouse/rooms.geojson");
    let report = env.run_json("geo-inspect", &store, &[rooms.as_str(), "--frame", FRAME]);
    assert_eq!(report["details"]["crs"]["source"], "frame", "{report}");
    assert_eq!(report["details"]["crs"]["frame"], FRAME, "{report}");
    assert_eq!(
        report["details"]["extent"],
        serde_json::json!([0.0, -8.0, 56.0, 48.0])
    );
    let command = report["details"]["suggestedCommand"].as_str().unwrap();
    assert!(command.contains("--frame warehouse"), "{command}");

    // A lane surveyed with a 3 cm wobble straightens under a 1 m tolerance
    // read on the floor; read as degrees, 1 m would not move a vertex of
    // a line "two thousand kilometres" long.
    let lane = env.path("lane.geojson");
    std::fs::write(
        &lane,
        r#"{"type":"FeatureCollection","features":[{"type":"Feature","id":"lane1","properties":{},
           "geometry":{"type":"LineString","coordinates":[[0,0],[5,0.03],[10,0],[10,20]]}}]}"#,
    )
    .unwrap();
    env.run_checked(
        "geo-import",
        &store,
        &[
            lane.to_str().unwrap(),
            "--label",
            "Survey",
            "--frame",
            FRAME,
            "--simplify-m",
            "1",
        ],
    );
    let stored = &rows(
        &env,
        &store,
        "MATCH (s:Survey) RETURN s.geom AS geom, s.lengthM AS length",
    )[0];
    assert_eq!(stored["geom"], "LINESTRING(0 0,10 0,10 20)", "{stored}");
    assert_eq!(stored["length"].as_f64(), Some(30.0));
}

#[test]
fn a_longitude_and_latitude_on_a_framed_network_is_caught() {
    let Some((_serial, env)) = env() else { return };
    let store = warehouse(&env, "frame-origin");
    let network = ["--node-label", "Waypoint", "--edge-type", "LANE"];
    let isochrone = |origin: &'static str| {
        let mut args = vec!["--mode", "isochrone", "--origin", origin, "--bands", "12"];
        args.extend(network);
        args
    };

    // No georeference: the numbers cannot be told apart, so a position
    // outside the floor is routed as metres and the run says so.
    let summary = env.run_json("geo-route", &store, &isochrone("-122.6794,45.5189"));
    let warnings = summary["warnings"].to_string();
    assert!(
        warnings.contains("outside the network's extent")
            && warnings.contains("not as longitude and latitude"),
        "{summary}"
    );
    // A position on the floor says nothing.
    let summary = env.run_json("geo-route", &store, &isochrone("8,-3"));
    assert!(
        !summary["warnings"].to_string().contains("extent"),
        "{summary}"
    );

    // Georeferenced, the frame can tell: the building's own longitude and
    // latitude is refused, with the frame coordinates to pass instead.
    import(
        &env,
        &store,
        "rooms.geojson",
        "Room",
        &[
            "--frame-origin",
            "-122.6794,45.5189",
            "--frame-bearing",
            "0",
        ],
    );
    // 8 m east and 3 m south of the origin: dock 1's apron.
    let err = refused(
        &env,
        "geo-route",
        &store,
        &isochrone("-122.679297,45.518873"),
    );
    assert!(err.contains("is a longitude and latitude"), "{err}");
    assert!(err.contains("pass 8"), "the frame coordinates: {err}");
    // The frame's own metres still route.
    let summary = env.run_checked("geo-route", &store, &isochrone("8,-3"));
    assert_eq!(summary["status"], "complete", "{summary}");
}

/// `--no-write` and `--dry-run` leave the store as they found it, also
/// when the run fails: no relationship, no node, no run record.
#[test]
fn a_run_that_was_to_write_nothing_leaves_nothing_when_it_fails() {
    let Some((_serial, env)) = env() else { return };
    let store = warehouse(&env, "frame-dry-failure");
    let out = env.path("reach.geojson");
    // An origin a kilometre off the floor cannot be snapped.
    let err = refused(
        &env,
        "geo-route",
        &store,
        &[
            "--mode",
            "isochrone",
            "--origin",
            "-1000,-1000",
            "--bands",
            "12",
            "--node-label",
            "Waypoint",
            "--edge-type",
            "LANE",
            "--no-write",
            "--out",
            out.to_str().unwrap(),
        ],
    );
    assert!(err.contains("farther than"), "{err}");
    // A dry run across two spaces is refused.
    env.query(
        &store,
        "CREATE (:Place {key: 'p1', loc: point({longitude: -122.68, latitude: 45.52}), \
                 geom: 'POINT(-122.68 45.52)', geomType: 'Point'})",
    );
    let before = env.totals(&store);
    let err = refused(
        &env,
        "geo-enrich",
        &store,
        &[
            "--from",
            "Waypoint",
            "--to",
            "Place",
            "--predicate",
            "knn",
            "--dry-run",
        ],
    );
    assert!(err.contains("never joins two spaces"), "{err}");
    assert_eq!(env.totals(&store), before, "nothing was written");
    assert_eq!(
        env.count(
            &store,
            "MATCH (r:GeoImportRun {status: 'failed'}) RETURN count(r) AS c"
        ),
        0,
        "a failed dry run leaves no record"
    );
}
