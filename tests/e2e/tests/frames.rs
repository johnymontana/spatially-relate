//! Local frames end to end against the real host (ADR 0019,
//! `docs/conventions.md` "Local frames"): a synthetic warehouse whose
//! coordinates are metres from a corner of the floor is imported with
//! `geo-import --frame`, routed with `geo-route` and read back with
//! `geo-describe`. The fixture is `fixtures/warehouse/`, written by
//! `examples/tools/make_warehouse.py`; its navigation lanes are created
//! with plain Cypher, in the network shape the street importers write.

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
    for package in ["geo-import", "geo-route", "geo-describe"] {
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
