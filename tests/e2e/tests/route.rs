//! geo-route against the real host, over networks built with plain
//! Cypher exactly as `docs/conventions.md` ("Network") specifies: one
//! `SEGMENT` per direction of travel, with `foot`/`bike`/`car`, `class`,
//! `lengthM`, `maxspeedKph` and `geom`.
//!
//! The street fixture is a 4x4 grid of 100 m blocks, junctions `j<x><y>`:
//!
//! ```text
//!   j03 - j13 - j23 - j33        row 0 (j00..j30) is one-way eastbound
//!    |     |     |     ‖         for cars; people may walk it both ways
//!   j02 - j12 - j22 - j32        column 3 (‖) is a primary road posted
//!    |     |     |     ‖         at 60 km/h; everything else residential
//!   j01 - j11 - j21 - j31        j00 - j11 is a 140 m footway (no cars)
//!    |  /  |     |     ‖         i0 - i1 is an island 1.5 km to the east
//!   j00 > j10 > j20 > j30
//! ```
//!
//! Every run goes through `run_checked`, so each summary's counters are
//! compared with what actually appeared in the store.

use e2e::Env;
use serde_json::Value;
use std::path::{Path, PathBuf};

const LON0: f64 = -122.68;
const LAT0: f64 = 45.5;
/// 0.00125° of longitude at 45.5°N is 97.5 m; 0.00088° of latitude is
/// 97.8 m: each block's straight line is just under its 100 m `lengthM`.
const DX: f64 = 0.00125;
const DY: f64 = 0.00088;

fn lon(x: f64) -> f64 {
    LON0 + x * DX
}

fn lat(y: f64) -> f64 {
    LAT0 + y * DY
}

struct Arc {
    a: String,
    b: String,
    class: &'static str,
    foot: bool,
    bike: bool,
    car: bool,
    oneway: bool,
    maxspeed: Option<f64>,
    length: f64,
    geom: String,
}

fn line(points: &[(f64, f64)]) -> String {
    let body: Vec<String> = points
        .iter()
        .map(|(x, y)| format!("{:.7} {:.7}", lon(*x), lat(*y)))
        .collect();
    format!("LINESTRING({})", body.join(","))
}

/// The grid's arcs, one per direction of travel.
fn grid_arcs() -> Vec<Arc> {
    let mut arcs = Vec::new();
    let j = |x: usize, y: usize| format!("j{x}{y}");
    let mut two_way = |a: (usize, usize), b: (usize, usize)| {
        let row0 = a.1 == 0 && b.1 == 0;
        let arterial = a.0 == 3 && b.0 == 3;
        for (from, to, forward) in [(a, b, true), (b, a, false)] {
            // Against the one-way: on foot only.
            let against = row0 && !forward;
            let geom = if (from, to) == ((1, 0), (0, 0)) {
                // One arc with a bend, to show paths follow arc geometry.
                line(&[(1.0, 0.0), (0.5, 0.2), (0.0, 0.0)])
            } else {
                line(&[(from.0 as f64, from.1 as f64), (to.0 as f64, to.1 as f64)])
            };
            arcs.push(Arc {
                a: j(from.0, from.1),
                b: j(to.0, to.1),
                class: if arterial { "primary" } else { "residential" },
                foot: true,
                bike: !against,
                car: !against,
                oneway: row0,
                maxspeed: arterial.then_some(60.0),
                length: 100.0,
                geom,
            });
        }
    };
    for x in 0..4 {
        for y in 0..4 {
            if x < 3 {
                two_way((x, y), (x + 1, y));
            }
            if y < 3 {
                two_way((x, y), (x, y + 1));
            }
        }
    }
    for (a, b) in [("j00", "j11"), ("j11", "j00")] {
        let ends = if a == "j00" {
            [(0.0, 0.0), (1.0, 1.0)]
        } else {
            [(1.0, 1.0), (0.0, 0.0)]
        };
        arcs.push(Arc {
            a: a.into(),
            b: b.into(),
            class: "footway",
            foot: true,
            bike: false,
            car: false,
            oneway: false,
            maxspeed: None,
            length: 140.0,
            geom: line(&ends),
        });
    }
    for (a, b, ends) in [
        ("i0", "i1", [(16.0, 0.0), (17.0, 0.0)]),
        ("i1", "i0", [(17.0, 0.0), (16.0, 0.0)]),
    ] {
        arcs.push(Arc {
            a: a.into(),
            b: b.into(),
            class: "residential",
            foot: true,
            bike: true,
            car: true,
            oneway: false,
            maxspeed: None,
            length: 100.0,
            geom: line(&ends),
        });
    }
    arcs
}

fn points_cypher(label: &str, points: &[(String, f64, f64)]) -> String {
    let list: Vec<String> = points
        .iter()
        .map(|(k, x, y)| format!("{{key: '{k}', lon: {:.7}, lat: {:.7}}}", lon(*x), lat(*y)))
        .collect();
    format!(
        "UNWIND [{}] AS p CREATE (n:{label} {{key: p.key}}) \
         SET n.loc = point({{longitude: p.lon, latitude: p.lat}})",
        list.join(",")
    )
}

/// Create features of `label` at grid positions (in block units).
fn add_points(env: &Env, store: &Path, label: &str, points: &[(&str, f64, f64)]) {
    let owned: Vec<(String, f64, f64)> = points
        .iter()
        .map(|(k, x, y)| (k.to_string(), *x, *y))
        .collect();
    env.query(store, &points_cypher(label, &owned));
}

/// The contract-shaped grid: `(:Junction)-[:SEGMENT]->(:Junction)`.
fn load_grid(env: &Env, store: &Path) {
    let mut junctions: Vec<(String, f64, f64)> = Vec::new();
    for x in 0..4 {
        for y in 0..4 {
            junctions.push((format!("j{x}{y}"), x as f64, y as f64));
        }
    }
    junctions.push(("i0".into(), 16.0, 0.0));
    junctions.push(("i1".into(), 17.0, 0.0));
    env.query(store, &points_cypher("Junction", &junctions));
    let list: Vec<String> = grid_arcs()
        .iter()
        .map(|a| {
            let speed = a
                .maxspeed
                .map(|v| format!(", maxspeedKph: {v:.1}"))
                .unwrap_or_default();
            format!(
                "{{a: '{}', b: '{}', props: {{key: '{}-{}', sourceKey: 'w', lengthM: {:.1}, \
                 class: '{}', subtype: 'road', foot: {}, bike: {}, car: {}, oneway: {}, \
                 geom: '{}'{speed}}}}}",
                a.a, a.b, a.a, a.b, a.length, a.class, a.foot, a.bike, a.car, a.oneway, a.geom
            )
        })
        .collect();
    env.query(
        store,
        &format!(
            "UNWIND [{}] AS s MATCH (a:Junction {{key: s.a}}) MATCH (b:Junction {{key: s.b}}) \
             CREATE (a)-[r:SEGMENT]->(b) SET r += s.props",
            list.join(",")
        ),
    );
}

/// A second network under other names, as a user's own graph would be:
/// `(:Other)-[:ROAD {lengthM}]->(:Other)`, keys `o<x><y>`, no access
/// flags, no class, no geometry.
fn load_other_grid(env: &Env, store: &Path) {
    let mut nodes: Vec<(String, f64, f64)> = Vec::new();
    let mut arcs: Vec<String> = Vec::new();
    for x in 0..4 {
        for y in 0..4 {
            nodes.push((format!("o{x}{y}"), x as f64, y as f64));
            for (nx, ny) in [(x + 1, y), (x, y + 1)] {
                if nx < 4 && ny < 4 {
                    arcs.push(format!("{{a: 'o{x}{y}', b: 'o{nx}{ny}'}}"));
                    arcs.push(format!("{{a: 'o{nx}{ny}', b: 'o{x}{y}'}}"));
                }
            }
        }
    }
    env.query(store, &points_cypher("Other", &nodes));
    env.query(
        store,
        &format!(
            "UNWIND [{}] AS s MATCH (a:Other {{key: s.a}}) MATCH (b:Other {{key: s.b}}) \
             CREATE (a)-[:ROAD {{key: s.a + '-' + s.b, lengthM: 100.0}}]->(b)",
            arcs.join(",")
        ),
    );
}

fn setup(name: &str) -> Option<(Env, PathBuf)> {
    let env = Env::new()?;
    env.install("geo-route");
    let store = env.store(name);
    load_grid(&env, &store);
    Some((env, store))
}

fn write_pairs(env: &Env, name: &str, body: &str) -> String {
    let path = env.path(name);
    std::fs::write(&path, body).unwrap();
    path.to_str().unwrap().to_string()
}

fn rows(v: &Value) -> &Vec<Value> {
    v.as_array().expect("rows")
}

fn f(v: &Value) -> f64 {
    v.as_f64().unwrap_or_else(|| panic!("not a number: {v}"))
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-6
}

fn warnings(summary: &Value) -> String {
    summary["warnings"]
        .as_array()
        .map(|w| {
            w.iter()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join(" | ")
        })
        .unwrap_or_default()
}

/// The junction keys of a path, in step order.
fn steps(env: &Env, store: &Path, path_key: &str, label: &str) -> Vec<String> {
    let r = env.query(
        store,
        &format!(
            "MATCH (p:RoutePath {{key: '{path_key}'}})-[s:ROUTE_STEP]->(j:{label}) \
             RETURN j.key AS k ORDER BY s.seq"
        ),
    );
    rows(&r)
        .iter()
        .map(|row| row["k"].as_str().unwrap().to_string())
        .collect()
}

#[test]
fn walk_and_drive_take_different_paths() {
    let Some((env, store)) = setup("pairs") else {
        return;
    };
    // West along the one-way; across the footway; to the island (no
    // path); from a junction that does not exist.
    let pairs = write_pairs(
        &env,
        "pairs.csv",
        "fromKey,toKey\nj30,j00\nj00,j11\nj00,i0\nbogus,j00\n",
    );
    let walk = env.run_checked(
        "geo-route",
        &store,
        &["--mode", "pairs", "--pairs", &pairs, "--steps"],
    );
    assert_eq!(walk["status"], "complete");
    assert_eq!(walk["skipped"], 2, "the island pair and the bogus key");
    let w = warnings(&walk);
    assert!(w.contains("pair 3: no walk path from j00 to i0"), "{w}");
    assert!(
        w.contains("pair 4: no :Junction node with key 'bogus'"),
        "{w}"
    );
    let message = walk["message"].as_str().unwrap();
    assert!(
        message.starts_with("merged 2 route paths (2 created) of 4 pairs (walk by distance)"),
        "{message}"
    );

    let drive = env.run_checked(
        "geo-route",
        &store,
        &[
            "--mode",
            "pairs",
            "--pairs",
            &pairs,
            "--steps",
            "--profile",
            "drive",
        ],
    );
    assert_eq!(drive["details"]["search"], "astar");

    // Keys carry origin, destination, profile and weight (F-38); the
    // label is RoutePath, not the GTFS label Route (F-57).
    let got = env.query(
        &store,
        "MATCH (p:RoutePath) RETURN p.key AS key, p.cost AS cost, p.unit AS unit, \
         p.distanceM AS distanceM, p.profile AS profile, p.weight AS weight, \
         p.originKey AS o, p.destKey AS d, p.geomType AS t ORDER BY p.key",
    );
    let got = rows(&got);
    let keys: Vec<&str> = got.iter().map(|r| r["key"].as_str().unwrap()).collect();
    assert_eq!(
        keys,
        [
            "route/j00/j11/drive/distance",
            "route/j00/j11/walk/distance",
            "route/j30/j00/drive/distance",
            "route/j30/j00/walk/distance",
        ]
    );
    // Exact costs: the footway saves a walker 60 m; the one-way sends a
    // driver round the block (500 m against 300 m on foot).
    let costs: Vec<f64> = got.iter().map(|r| f(&r["cost"])).collect();
    assert_eq!(costs, [200.0, 140.0, 500.0, 300.0]);
    for r in got {
        assert_eq!(r["unit"], "m");
        assert_eq!(r["weight"], "distance");
        assert_eq!(r["distanceM"], r["cost"], "the alias repeats the cost");
        assert_eq!(r["t"], "LineString");
    }
    assert_eq!(got[3]["o"], "j30");
    assert_eq!(got[3]["d"], "j00");
    assert_eq!(env.count(&store, "MATCH (r:Route) RETURN count(r)"), 0);

    // The steps are the junctions in order, per profile.
    assert_eq!(
        steps(&env, &store, "route/j30/j00/walk/distance", "Junction"),
        ["j30", "j20", "j10", "j00"]
    );
    assert_eq!(
        steps(&env, &store, "route/j30/j00/drive/distance", "Junction"),
        ["j30", "j31", "j21", "j11", "j01", "j00"]
    );
    assert_eq!(
        steps(&env, &store, "route/j00/j11/walk/distance", "Junction"),
        ["j00", "j11"]
    );
    assert_eq!(
        steps(&env, &store, "route/j00/j11/drive/distance", "Junction").len(),
        3
    );

    // The line follows the arcs' own geometry: the walk west passes the
    // bend stored on j10 -> j00, which a junction-to-junction line misses.
    let geom = env.query(
        &store,
        "MATCH (p:RoutePath {key: 'route/j30/j00/walk/distance'}) \
         RETURN p.geom AS geom, p.lengthM AS m, p.bbox AS bbox, p.srid AS srid, p.loc AS loc",
    );
    let wkt = geom[0]["geom"].as_str().unwrap();
    let trim = |v: f64| format!("{v:.7}").trim_end_matches('0').to_string();
    let bend = format!("{} {}", trim(lon(0.5)), trim(lat(0.2)));
    assert!(wkt.contains(&bend), "{wkt} should pass {bend}");
    assert_eq!(wkt.matches(',').count(), 4, "five vertices: {wkt}");
    // The full geometry convention is on the node.
    assert!(f(&geom[0]["m"]) > 290.0 && f(&geom[0]["m"]) < 310.0);
    assert_eq!(geom[0]["bbox"].as_array().unwrap().len(), 4);
    assert_eq!(geom[0]["srid"], 4326);
    assert!(geom[0]["loc"].is_object());

    // A re-run replaces rather than piles up: same four keys, nothing
    // created but the steps it deleted and wrote again.
    let again = env.run_checked(
        "geo-route",
        &store,
        &["--mode", "pairs", "--pairs", &pairs, "--steps"],
    );
    assert_eq!(again["nodesCreated"], 0);
    assert_eq!(again["relationshipsDeleted"], 6);
    assert_eq!(again["relationshipsCreated"], 6);
    assert_eq!(env.count(&store, "MATCH (p:RoutePath) RETURN count(p)"), 4);
    // And without --steps the earlier steps of the rewritten paths go.
    let bare = env.run_checked("geo-route", &store, &["--mode", "pairs", "--pairs", &pairs]);
    assert_eq!(bare["relationshipsDeleted"], 6);
    assert_eq!(
        steps(&env, &store, "route/j30/j00/walk/distance", "Junction").len(),
        0
    );
    assert_eq!(
        steps(&env, &store, "route/j30/j00/drive/distance", "Junction").len(),
        6,
        "the drive paths were not part of that run"
    );
}

#[test]
fn time_weights_come_from_the_profile_table_and_unknown_weights_fail() {
    let Some((env, store)) = setup("time") else {
        return;
    };
    let pairs = write_pairs(&env, "pairs.csv", "fromKey,toKey\nj00,j33\n");
    // F-10: `--weight time` used to read a `time` property, find none
    // and "succeed" on an edgeless network.
    let drive = env.run_checked(
        "geo-route",
        &store,
        &[
            "--mode",
            "pairs",
            "--pairs",
            &pairs,
            "--steps",
            "--profile",
            "drive",
            "--weight",
            "time",
        ],
    );
    assert_eq!(drive["details"]["unit"], "s");
    assert_eq!(drive["details"]["arcs"], 47, "the drivable arcs of 52");
    let r = env.query(
        &store,
        "MATCH (p:RoutePath {key: 'route/j00/j33/drive/time'}) \
         RETURN p.cost AS cost, p.costS AS costS, p.unit AS unit, p.distanceM AS distanceM, \
                p.lengthM AS m",
    );
    // Three residential blocks at the 30 km/h default (12 s each), then
    // three on the primary road at its posted 60 km/h (6 s each).
    assert!(close(f(&r[0]["cost"]), 54.0), "{}", r[0]);
    assert!(close(f(&r[0]["costS"]), 54.0));
    assert_eq!(r[0]["unit"], "s");
    assert!(r[0]["distanceM"].is_null(), "seconds are not metres");
    assert!(f(&r[0]["m"]) > 570.0 && f(&r[0]["m"]) < 600.0);
    assert_eq!(
        steps(&env, &store, "route/j00/j33/drive/time", "Junction"),
        ["j00", "j10", "j20", "j30", "j31", "j32", "j33"],
        "east along the one-way, then up the fast road"
    );

    // On foot: the footway (140 m) and four blocks at 5 km/h.
    env.run_checked(
        "geo-route",
        &store,
        &["--mode", "pairs", "--pairs", &pairs, "--weight", "time"],
    );
    let r = env.query(
        &store,
        "MATCH (p:RoutePath {key: 'route/j00/j33/walk/time'}) RETURN p.cost AS cost",
    );
    assert!(close(f(&r[0]["cost"]), 540.0 / (5.0 / 3.6)), "{}", r[0]);

    // A weight property no arc carries is an error, not an empty graph.
    let before = env.totals(&store);
    let out = env.run_raw(
        "geo-route",
        &store,
        &["--mode", "pairs", "--pairs", &pairs, "--weight", "nope"],
        &[],
    );
    assert!(!out.status.success(), "an unknown weight must fail");
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("`nope`"), "{err}");
    assert!(err.contains("52 :SEGMENT arcs"), "{err}");
    let after = env.totals(&store);
    assert_eq!(after.relationships, before.relationships);
    assert_eq!(
        after.nodes,
        before.nodes + 1,
        "only the failed run's record"
    );
    assert_eq!(
        env.count(
            &store,
            "MATCH (r:GeoImportRun {status: 'failed'}) RETURN count(r)"
        ),
        1
    );
    // The same for a profile nothing allows.
    env.query(&store, "MATCH ()-[r:SEGMENT]->() SET r.bike = false");
    let out = env.run_raw(
        "geo-route",
        &store,
        &["--mode", "pairs", "--pairs", &pairs, "--profile", "bike"],
        &[],
    );
    assert!(!out.status.success());
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(
        err.contains("--profile bike") && err.contains("`bike` = true"),
        "{err}"
    );

    // A property that is there is a weight, in its own unit.
    env.query(&store, "MATCH ()-[r:SEGMENT]->() SET r.hops = 1.0");
    let hops = env.run_checked(
        "geo-route",
        &store,
        &["--mode", "pairs", "--pairs", &pairs, "--weight", "hops"],
    );
    assert_eq!(hops["details"]["search"], "dijkstra");
    let r = env.query(
        &store,
        "MATCH (p:RoutePath {key: 'route/j00/j33/walk/hops'}) \
         RETURN p.cost AS cost, p.unit AS unit, p.weight AS weight, p.distanceM AS d, \
                p.costS AS s",
    );
    assert_eq!(f(&r[0]["cost"]), 5.0, "the footway and four blocks");
    assert_eq!(r[0]["unit"], "custom");
    assert_eq!(r[0]["weight"], "hops");
    assert!(r[0]["d"].is_null() && r[0]["s"].is_null());
}

/// F-13: `ROUTE_STEP` and `REACHABLE` hard-coded `:Junction`, so a
/// network under another label wrote neither while reporting success.
#[test]
fn the_node_label_and_edge_type_are_honoured() {
    let Some((env, store)) = setup("labels") else {
        return;
    };
    load_other_grid(&env, &store);
    let pairs = write_pairs(&env, "pairs.csv", "fromKey,toKey\no00,o22\n");
    // No access flags on these arcs: every profile may use them.
    let run = env.run_checked(
        "geo-route",
        &store,
        &[
            "--mode",
            "pairs",
            "--pairs",
            &pairs,
            "--steps",
            "--node-label",
            "Other",
            "--edge-type",
            "ROAD",
            "--profile",
            "drive",
        ],
    );
    assert_eq!(run["details"]["junctions"], 16);
    assert_eq!(run["details"]["arcs"], 48);
    let path = steps(&env, &store, "route/o00/o22/drive/distance", "Other");
    assert_eq!(path.len(), 5, "{path:?}");
    assert_eq!((path[0].as_str(), path[4].as_str()), ("o00", "o22"));
    let r = env.query(
        &store,
        "MATCH (p:RoutePath {key: 'route/o00/o22/drive/distance'}) \
         RETURN p.cost AS cost, p.geomType AS t",
    );
    assert_eq!(f(&r[0]["cost"]), 400.0);
    assert_eq!(
        r[0]["t"], "LineString",
        "straight lines where arcs have no geom"
    );

    let iso = env.run_checked(
        "geo-route",
        &store,
        &[
            "--mode",
            "isochrone",
            "--origin",
            "o00",
            "--bands",
            "100",
            "--bands",
            "200",
            "--reachable",
            "--node-label",
            "Other",
            "--edge-type",
            "ROAD",
        ],
    );
    assert_eq!(iso["status"], "complete");
    assert_eq!(iso["details"]["diagnostics"]["approximateHull"], true);
    assert_eq!(
        env.count(
            &store,
            "MATCH (:Other)-[r:REACHABLE]->(:Isochrone) RETURN count(r)"
        ),
        6,
        "o00, two at 100 m, three at 200 m"
    );
    assert_eq!(
        env.count(
            &store,
            "MATCH (:Isochrone)-[r:ISOCHRONE_OF]->(:Other {key: 'o00'}) RETURN count(r)"
        ),
        2
    );
    // Nothing leaked onto the other network.
    assert_eq!(
        env.count(
            &store,
            "MATCH (:Junction)-[r:REACHABLE|ROUTE_STEP]-() RETURN count(r)"
        ),
        0
    );
}

#[test]
fn isochrone_bands_nest_and_a_rerun_replaces() {
    let Some((env, store)) = setup("iso") else {
        return;
    };
    let first = env.run_checked(
        "geo-route",
        &store,
        &[
            "--mode",
            "isochrone",
            "--origin",
            "j00",
            "--bands",
            "300",
            "--bands",
            "100",
            "--reachable",
        ],
    );
    assert_eq!(first["status"], "complete");
    let bands = env.query(
        &store,
        "MATCH (i:Isochrone) RETURN i.key AS key, i.band AS band, i.nodes AS nodes, \
         i.areaM2 AS area, i.geomType AS t, i.unit AS unit, i.profile AS profile, \
         i.weight AS weight, i.originKey AS origin, i.cost AS cost ORDER BY i.band",
    );
    let bands = rows(&bands);
    assert_eq!(bands.len(), 2);
    // Keys carry origin, profile, weight and band (F-38).
    assert_eq!(bands[0]["key"], "iso/j00/walk/distance/100");
    assert_eq!(bands[1]["key"], "iso/j00/walk/distance/300");
    // Nested and monotone: j00 and its two neighbours within 100 m; ten
    // junctions within 300 m (the footway brings j11 to 140 m).
    assert_eq!(bands[0]["nodes"], 3);
    assert_eq!(bands[1]["nodes"], 10);
    assert!(f(&bands[0]["area"]) > 0.0);
    assert!(f(&bands[0]["area"]) < f(&bands[1]["area"]));
    for b in bands {
        assert_eq!(b["t"], "Polygon");
        assert_eq!(b["unit"], "m");
        assert_eq!(b["profile"], "walk");
        assert_eq!(b["weight"], "distance");
        assert_eq!(b["origin"], "j00");
        assert_eq!(b["cost"], b["band"]);
    }

    // Every REACHABLE points at a band that is a polygon, and each
    // junction at the smallest band that contains it (F-13: they used to
    // point at a bare `iso-<origin>` node that was no band at all).
    let reach = env.query(
        &store,
        "MATCH (j:Junction)-[r:REACHABLE]->(i:Isochrone) \
         RETURN j.key AS j, r.cost AS cost, r.unit AS unit, r.distanceM AS d, i.band AS band, \
                i.geom STARTS WITH 'POLYGON' AS polygon ORDER BY r.cost, j.key",
    );
    let reach = rows(&reach);
    assert_eq!(reach.len(), 10);
    for r in reach {
        assert_eq!(r["polygon"], true, "{r}");
        let want = if f(&r["cost"]) <= 100.0 { 100.0 } else { 300.0 };
        assert_eq!(f(&r["band"]), want, "{r}");
        assert_eq!(r["unit"], "m");
        assert_eq!(r["d"], r["cost"]);
    }
    let at = |key: &str| reach.iter().find(|r| r["j"] == key).unwrap();
    assert_eq!(f(&at("j00")["cost"]), 0.0);
    assert_eq!(f(&at("j11")["cost"]), 140.0);
    assert_eq!(f(&at("j30")["cost"]), 300.0);
    assert_eq!(
        env.count(
            &store,
            "MATCH (j:Junction)-[r:REACHABLE]->() WITH j, count(r) AS c WHERE c > 1 RETURN count(j)"
        ),
        0,
        "one band per junction"
    );
    assert_eq!(
        env.count(
            &store,
            "MATCH (i:Isochrone)-[:ISOCHRONE_OF]->(o:Junction {key: 'j00'}) RETURN count(i)"
        ),
        2
    );

    // Other bands for the same origin, profile and weight: the 100 band
    // goes (F-38: a stale band used to stay beside the new ones).
    let second = env.run_checked(
        "geo-route",
        &store,
        &[
            "--mode",
            "isochrone",
            "--origin",
            "j00",
            "--bands",
            "200",
            "--bands",
            "300",
            "--reachable",
        ],
    );
    assert_eq!(second["nodesDeleted"], 1);
    assert_eq!(second["nodesCreated"], 1);
    let left = env.query(
        &store,
        "MATCH (i:Isochrone) RETURN i.band AS band ORDER BY band",
    );
    let left: Vec<f64> = rows(&left).iter().map(|r| f(&r["band"])).collect();
    assert_eq!(left, [200.0, 300.0]);
    let per_band = env.query(
        &store,
        "MATCH ()-[r:REACHABLE]->(i:Isochrone) RETURN i.band AS band, count(r) AS c ORDER BY band",
    );
    assert_eq!(per_band[0]["c"], 6);
    assert_eq!(per_band[1]["c"], 4);

    // The same question again changes nothing but the edges it rewrites.
    let third = env.run_checked(
        "geo-route",
        &store,
        &[
            "--mode",
            "isochrone",
            "--origin",
            "j00",
            "--bands",
            "200",
            "--bands",
            "300",
            "--reachable",
        ],
    );
    assert_eq!(third["nodesCreated"], 0);
    assert_eq!(third["nodesDeleted"], 0);
    assert_eq!(
        env.count(&store, "MATCH ()-[r:REACHABLE]->() RETURN count(r)"),
        10
    );

    // Another profile or weight is another result, kept beside it. A
    // lon,lat origin (the negative longitude after a space) snaps.
    let origin = format!("{:.6},{:.6}", lon(0.02), lat(0.01));
    let drive = env.run_checked(
        "geo-route",
        &store,
        &[
            "--mode",
            "isochrone",
            "--origin",
            &origin,
            "--bands",
            "30",
            "--profile",
            "drive",
            "--weight",
            "time",
        ],
    );
    assert_eq!(drive["nodesDeleted"], 0);
    let r = env.query(
        &store,
        "MATCH (i:Isochrone {profile: 'drive'}) RETURN i.key AS key, i.unit AS unit, \
         i.costS AS s, i.nodes AS nodes",
    );
    assert_eq!(rows(&r).len(), 1);
    assert_eq!(r[0]["key"], "iso/j00/drive/time/30");
    assert_eq!(r[0]["unit"], "s");
    assert_eq!(f(&r[0]["s"]), 30.0);
    // 30 s at 12 s a block: j00, j10, j01, j20, j11, j02 (the one-way
    // does not hinder leaving j00 eastwards).
    assert_eq!(r[0]["nodes"], 6);
    assert_eq!(env.count(&store, "MATCH (i:Isochrone) RETURN count(i)"), 3);
}

#[test]
fn isochrones_for_every_feature_of_a_label_window_and_continue() {
    let Some((env, store)) = setup("origins") else {
        return;
    };
    // Three schools and a far one that cannot be snapped.
    add_points(
        &env,
        &store,
        "School",
        &[
            ("s1", 0.0, 0.1),
            ("s2", 3.0, 2.9),
            ("lost", 0.0, 60.0),
            ("s3", 2.1, 1.0),
        ],
    );
    env.query(&store, "MATCH (s:School) SET s.kind = 'primary'");
    env.query(&store, "MATCH (s:School {key: 's2'}) SET s.kind = 'high'");
    let args = [
        "--mode",
        "isochrone",
        "--origins-from",
        "School",
        "--bands",
        "100",
        "--bands",
        "200",
    ];
    let mut windowed: Vec<&str> = args.to_vec();
    windowed.extend(["--origins-limit", "2"]);
    let first = env.run_checked("geo-route", &store, &windowed);
    assert_eq!(first["status"], "window");
    assert_eq!(first["details"]["origins"], 2);
    let cont = first["continuation"].as_str().unwrap();
    assert!(
        cont.contains("--origins-from School") && cont.contains("--origins-cursor"),
        "{cont}"
    );
    assert_eq!(env.count(&store, "MATCH (i:Isochrone) RETURN count(i)"), 4);
    let next = first["nextOffset"].as_i64().unwrap().to_string();
    let mut rest: Vec<&str> = windowed.clone();
    rest.extend(["--origins-cursor", &next]);
    let second = env.run_checked("geo-route", &store, &rest);
    assert_eq!(second["status"], "complete");
    assert_eq!(second["details"]["origins"], 1);
    assert_eq!(second["details"]["unsnapped"], 1);
    let w = warnings(&second);
    assert!(
        w.contains("1 of 2 :School origins are farther than 250 m"),
        "{w}"
    );
    assert!(w.contains("lost"), "{w}");

    // originKey is the feature's key and ISOCHRONE_OF points at it.
    let got = env.query(
        &store,
        "MATCH (i:Isochrone)-[:ISOCHRONE_OF]->(s:School) \
         RETURN s.key AS school, i.originKey AS origin, i.key AS key, i.junctionKey AS j \
         ORDER BY i.key",
    );
    let got = rows(&got);
    let keys: Vec<&str> = got.iter().map(|r| r["key"].as_str().unwrap()).collect();
    assert_eq!(
        keys,
        [
            "iso/s1/walk/distance/100",
            "iso/s1/walk/distance/200",
            "iso/s2/walk/distance/100",
            "iso/s2/walk/distance/200",
            "iso/s3/walk/distance/100",
            "iso/s3/walk/distance/200",
        ]
    );
    for r in got {
        assert_eq!(r["school"], r["origin"]);
    }
    assert_eq!(got[0]["j"], "j00");
    assert_eq!(got[2]["j"], "j33");
    assert_eq!(got[4]["j"], "j21");

    // The windows together equal one full run: it creates nothing.
    let full = env.run_checked("geo-route", &store, &args);
    assert_eq!(full["status"], "complete");
    assert_eq!(full["nodesCreated"], 0);
    assert_eq!(full["details"]["origins"], 3);
    assert_eq!(env.count(&store, "MATCH (i:Isochrone) RETURN count(i)"), 6);

    // --origins-where narrows the origins; other origins' bands stay.
    let mut high: Vec<&str> = vec![
        "--mode",
        "isochrone",
        "--origins-from",
        "School",
        "--bands",
        "300",
    ];
    high.extend(["--origins-where", "n.kind = 'high'"]);
    let only = env.run_checked("geo-route", &store, &high);
    assert_eq!(only["details"]["origins"], 1);
    assert_eq!(only["nodesDeleted"], 2, "s2's earlier 100 and 200 bands");
    let left = env.query(
        &store,
        "MATCH (i:Isochrone) RETURN i.originKey AS o, count(i) AS c ORDER BY o",
    );
    let left: Vec<(String, i64)> = rows(&left)
        .iter()
        .map(|r| {
            (
                r["o"].as_str().unwrap().to_string(),
                r["c"].as_i64().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        left,
        [
            ("s1".to_string(), 2),
            ("s2".to_string(), 1),
            ("s3".to_string(), 2)
        ]
    );
    // A fragment that is not a predicate is refused before anything runs.
    let out = env.run_raw(
        "geo-route",
        &store,
        &[
            "--mode",
            "isochrone",
            "--origins-from",
            "School",
            "--bands",
            "300",
            "--origins-where",
            "true) DETACH DELETE n //",
        ],
        &[],
    );
    assert!(!out.status.success());
    assert_eq!(env.count(&store, "MATCH (s:School) RETURN count(s)"), 4);
}

/// F-25: the cost on `(place)-[:NEAREST_FACILITY]->(facility)` is the
/// cost of travelling from the place to the facility. On the one-way
/// street the two directions differ.
#[test]
fn nearest_facility_costs_run_from_the_place_to_the_facility() {
    let Some((env, store)) = setup("facility") else {
        return;
    };
    // The house is on the one-way street at j10. The clinic at j00 is
    // 100 m behind it (against the traffic); the one at j30 is 200 m
    // ahead.
    add_points(&env, &store, "House", &[("h10", 1.0, 0.0)]);
    add_points(
        &env,
        &store,
        "Clinic",
        &[("c00", 0.0, 0.0), ("c30", 3.0, 0.0)],
    );
    let base = [
        "--mode",
        "nearest-facility",
        "--snap-label",
        "House",
        "--facility-label",
        "Clinic",
    ];
    let mut drive: Vec<&str> = base.to_vec();
    drive.extend(["--profile", "drive"]);
    env.run_checked("geo-route", &store, &drive);
    let r = env.query(
        &store,
        "MATCH (h:House)-[r:NEAREST_FACILITY]->(c:Clinic) \
         RETURN c.key AS clinic, r.cost AS cost, r.unit AS unit, r.profile AS profile, \
                r.weight AS weight, r.rank AS rank, r.distanceM AS d",
    );
    assert_eq!(rows(&r).len(), 1);
    // Driving to c00 means going round the block (300 m); from c00 to
    // the house would be 100 m, which is what the old code compared.
    assert_eq!(r[0]["clinic"], "c30");
    assert_eq!(f(&r[0]["cost"]), 200.0);
    assert_eq!(f(&r[0]["d"]), 200.0);
    assert_eq!(r[0]["unit"], "m");
    assert_eq!(r[0]["profile"], "drive");
    assert_eq!(r[0]["weight"], "distance");
    assert_eq!(r[0]["rank"], 1);

    // On foot the one-way does not apply: c00, 100 m. Kept beside the
    // driving answer, told apart by profile.
    env.run_checked("geo-route", &store, &base);
    let r = env.query(
        &store,
        "MATCH (:House)-[r:NEAREST_FACILITY {profile: 'walk'}]->(c:Clinic) \
         RETURN c.key AS clinic, r.cost AS cost",
    );
    assert_eq!(r[0]["clinic"], "c00");
    assert_eq!(f(&r[0]["cost"]), 100.0);
    assert_eq!(
        env.count(&store, "MATCH ()-[r:NEAREST_FACILITY]->() RETURN count(r)"),
        2
    );

    // --k 2 ranks both; going back to one removes the second (F-38).
    let mut two: Vec<&str> = drive.clone();
    two.extend(["--k", "2"]);
    env.run_checked("geo-route", &store, &two);
    let r = env.query(
        &store,
        "MATCH (:House)-[r:NEAREST_FACILITY {profile: 'drive'}]->(c:Clinic) \
         RETURN c.key AS clinic, r.cost AS cost, r.rank AS rank ORDER BY r.rank",
    );
    assert_eq!(rows(&r).len(), 2);
    assert_eq!(r[0]["clinic"], "c30");
    assert_eq!(f(&r[0]["cost"]), 200.0);
    assert_eq!(r[1]["clinic"], "c00");
    assert_eq!(f(&r[1]["cost"]), 300.0);
    let back = env.run_checked("geo-route", &store, &drive);
    assert_eq!(back["relationshipsDeleted"], 2);
    assert_eq!(back["relationshipsCreated"], 1);
    assert_eq!(
        env.count(
            &store,
            "MATCH ()-[r:NEAREST_FACILITY {profile: 'drive'}]->() RETURN count(r)"
        ),
        1
    );
    assert_eq!(
        env.count(
            &store,
            "MATCH ()-[r:NEAREST_FACILITY {profile: 'walk'}]->() RETURN count(r)"
        ),
        1,
        "the walking answer is not this run's to remove"
    );
}

/// F-53: snapping had no maximum distance and no component check, and
/// went to the nearest node rather than the nearest street.
#[test]
fn snapping_respects_the_maximum_distance_and_the_components() {
    let Some((env, store)) = setup("snap") else {
        return;
    };
    add_points(
        &env,
        &store,
        "Place",
        &[
            // 8 m west of j00.
            ("home", -0.08, 0.0),
            ("cafe", 2.0, 2.0),
            // Mid-block on row 1: 45 % of the way from j01 to j11, 20 m north.
            ("mid", 0.45, 1.2),
            // 6 km north of the grid.
            ("far", 1.0, 60.0),
            // 30 m from the island, 1.2 km from the grid.
            ("islander", 16.3, 0.3),
        ],
    );
    let snap = env.run_checked(
        "geo-route",
        &store,
        &["--mode", "snap", "--snap-label", "Place"],
    );
    assert_eq!(snap["details"]["components"], 2);
    assert_eq!(snap["details"]["largestComponentJunctions"], 16);
    assert_eq!(snap["details"]["unsnapped"], 2);
    let w = warnings(&snap);
    assert!(
        w.contains("2 of 5 :Place features are farther than 250 m from the network's largest connected component"),
        "{w}"
    );
    assert!(w.contains("far") && w.contains("islander"), "{w}");
    let got = env.query(
        &store,
        "MATCH (p:Place)-[r:NEAREST_NODE]->(j:Junction) \
         RETURN p.key AS p, j.key AS j, r.distanceM AS d, r.alongM AS along, \
                r.profile AS profile, r.segmentKey AS seg ORDER BY p.key",
    );
    let got = rows(&got);
    let pairs: Vec<(&str, &str)> = got
        .iter()
        .map(|r| (r["p"].as_str().unwrap(), r["j"].as_str().unwrap()))
        .collect();
    assert_eq!(
        pairs,
        [("cafe", "j22"), ("home", "j00"), ("mid", "j01")],
        "nothing snaps to the island or from 6 km away"
    );
    assert!(f(&got[0]["d"]) < 0.01, "the cafe is on its junction");
    assert!((f(&got[1]["d"]) - 7.8).abs() < 0.5, "{}", got[1]);
    // To the street, not the node: 20 m off the block (the junction
    // itself is 49 m away), and 45 m along it from j01.
    assert!((f(&got[2]["d"]) - 19.6).abs() < 0.5, "{}", got[2]);
    assert!((f(&got[2]["along"]) - 45.0).abs() < 1.0, "{}", got[2]);
    assert!(
        ["j01-j11", "j11-j01"].contains(&got[2]["seg"].as_str().unwrap()),
        "{}",
        got[2]
    );
    assert!(got.iter().all(|r| r["profile"] == "walk"));

    // Islands on request; a re-run replaces the earlier snaps.
    let any = env.run_checked(
        "geo-route",
        &store,
        &["--mode", "snap", "--snap-label", "Place", "--any-component"],
    );
    assert_eq!(any["details"]["unsnapped"], 1);
    assert_eq!(any["relationshipsDeleted"], 3);
    assert_eq!(any["relationshipsCreated"], 4);
    let r = env.query(
        &store,
        "MATCH (:Place {key: 'islander'})-[r:NEAREST_NODE]->(j) RETURN j.key AS j, r.distanceM AS d",
    );
    assert_eq!(r[0]["j"], "i0");
    assert!((f(&r[0]["d"]) - 29.3).abs() < 1.0, "{}", r[0]);
    // Back to the default: the islander's snap is removed again.
    let default = env.run_checked(
        "geo-route",
        &store,
        &["--mode", "snap", "--snap-label", "Place"],
    );
    assert_eq!(default["relationshipsDeleted"], 4);
    assert_eq!(
        env.count(&store, "MATCH ()-[r:NEAREST_NODE]->() RETURN count(r)"),
        3
    );
    // A wider maximum reaches the far place too.
    let wide = env.run_checked(
        "geo-route",
        &store,
        &[
            "--mode",
            "snap",
            "--snap-label",
            "Place",
            "--max-snap-m",
            "7000",
        ],
    );
    assert_eq!(wide["details"]["unsnapped"], 0);
    assert_eq!(
        env.count(&store, "MATCH ()-[r:NEAREST_NODE]->() RETURN count(r)"),
        5
    );

    // The matrix relates the snapped places only: home, cafe and mid.
    let matrix = env.run_checked(
        "geo-route",
        &store,
        &["--mode", "matrix", "--snap-label", "Place", "--k", "1"],
    );
    assert_eq!(matrix["details"]["unsnapped"], 2);
    let r = env.query(
        &store,
        "MATCH (a:Place)-[r:NETWORK_DISTANCE]->(b:Place) \
         RETURN a.key AS a, b.key AS b, r.cost AS cost, r.unit AS unit, r.profile AS profile, \
                r.weight AS weight, r.distanceM AS d ORDER BY a.key",
    );
    let got: Vec<(&str, &str, f64)> = rows(&r)
        .iter()
        .map(|x| {
            (
                x["a"].as_str().unwrap(),
                x["b"].as_str().unwrap(),
                f(&x["cost"]),
            )
        })
        .collect();
    // home (j00) and mid (j01) are 100 m apart; the cafe (j22) is nearest
    // mid: j01 - j11 - j21 - j22, 300 m.
    assert_eq!(
        got,
        [
            ("cafe", "mid", 300.0),
            ("home", "mid", 100.0),
            ("mid", "home", 100.0)
        ]
    );
    for x in rows(&r) {
        assert_eq!(x["unit"], "m");
        assert_eq!(x["profile"], "walk");
        assert_eq!(x["weight"], "distance");
        assert_eq!(x["d"], x["cost"]);
    }
    let again = env.run_checked(
        "geo-route",
        &store,
        &["--mode", "matrix", "--snap-label", "Place", "--k", "1"],
    );
    assert_eq!(again["relationshipsDeleted"], 3);
    assert_eq!(again["relationshipsCreated"], 3);
}

/// F-37: `--write` defaulted to true and could not be turned off, so
/// `--out` was unreachable.
#[test]
fn no_write_with_out_writes_the_file_and_nothing_in_the_store() {
    let Some((env, store)) = setup("out") else {
        return;
    };
    let pairs = write_pairs(
        &env,
        "coords.csv",
        &format!(
            "fromLon,fromLat,toLon,toLat\n{:.6},{:.6},{:.6},{:.6}\n",
            lon(3.0),
            lat(0.02),
            lon(0.01),
            lat(0.0)
        ),
    );
    let out = env.path("routes.geojson");
    let before = env.totals(&store);
    let run = env.run_checked(
        "geo-route",
        &store,
        &[
            "--mode",
            "pairs",
            "--pairs",
            &pairs,
            "--no-write",
            "--out",
            out.to_str().unwrap(),
        ],
    );
    assert_eq!(run["status"], "dry-run");
    assert_eq!(run["rowsSent"], 0);
    assert_eq!(
        env.totals(&store),
        before,
        "nothing created, not even a run record"
    );
    let message = run["message"].as_str().unwrap();
    assert!(message.contains("computed 1 route paths"), "{message}");
    let gj: Value = serde_json::from_str(&std::fs::read_to_string(&out).unwrap()).unwrap();
    assert_eq!(gj["type"], "FeatureCollection");
    let features = gj["features"].as_array().unwrap();
    assert_eq!(features.len(), 1);
    assert_eq!(features[0]["id"], "route/j30/j00/walk/distance");
    assert_eq!(features[0]["geometry"]["type"], "LineString");
    assert_eq!(
        features[0]["geometry"]["coordinates"]
            .as_array()
            .unwrap()
            .len(),
        5,
        "the bend on j10 -> j00 is in the line"
    );
    let props = &features[0]["properties"];
    assert_eq!(f(&props["cost"]), 300.0);
    assert_eq!(props["unit"], "m");
    assert_eq!(props["profile"], "walk");

    // Isochrones too.
    let iso = env.path("bands.geojson");
    let run = env.run_checked(
        "geo-route",
        &store,
        &[
            "--mode",
            "isochrone",
            "--origin",
            "j00",
            "--bands",
            "100",
            "--bands",
            "300",
            "--no-write",
            "--out",
            iso.to_str().unwrap(),
        ],
    );
    assert_eq!(run["status"], "dry-run");
    assert_eq!(env.totals(&store), before);
    let gj: Value = serde_json::from_str(&std::fs::read_to_string(&iso).unwrap()).unwrap();
    let features = gj["features"].as_array().unwrap();
    assert_eq!(features.len(), 2);
    assert!(features.iter().all(|x| x["geometry"]["type"] == "Polygon"));
    assert_eq!(features[1]["properties"]["nodes"], 10);

    // --out beside a normal write does both.
    let both = env.path("both.geojson");
    let run = env.run_checked(
        "geo-route",
        &store,
        &[
            "--mode",
            "pairs",
            "--pairs",
            &pairs,
            "--out",
            both.to_str().unwrap(),
        ],
    );
    assert_eq!(run["status"], "complete");
    assert_eq!(run["nodesCreated"], 1);
    assert!(both.exists());
    // --no-write alone would produce nothing: refused.
    let refused = env.run_raw(
        "geo-route",
        &store,
        &["--mode", "pairs", "--pairs", &pairs, "--no-write"],
        &[],
    );
    assert!(!refused.status.success());
    assert!(String::from_utf8_lossy(&refused.stderr).contains("--out"));
}

/// The timetable `gtfs-to-graph --time-expanded` writes, made by hand:
///
/// ```text
/// red:    A 08:00 -> B 08:05 -> X 08:10
/// blue-0: Y 08:11 -> D 08:21     (leaves before the walk from X ends)
/// blue:   Y 08:15 -> D 08:25
/// direct: A 08:02 -> D 08:40     (later, and arrives later)
/// X <-> Y: a TRANSFER, 150 m (108 s at 5 km/h) one way, 120 s the other
/// ```
fn load_timetable(env: &Env, store: &Path) {
    add_points(
        env,
        store,
        "Stop",
        &[
            ("A", 0.0, 0.0),
            ("B", 2.0, 0.0),
            ("X", 4.0, 0.0),
            ("Y", 4.0, 1.5),
            ("D", 8.0, 1.5),
            ("E", 9.0, 9.0),
        ],
    );
    let t = |h: i64, m: i64| h * 3600 + m * 60;
    let calls = [
        ("red", "A", 1, t(8, 0)),
        ("red", "B", 2, t(8, 5)),
        ("red", "X", 3, t(8, 10)),
        ("blue-0", "Y", 1, t(8, 11)),
        ("blue-0", "D", 2, t(8, 21)),
        ("blue", "Y", 1, t(8, 15)),
        ("blue", "D", 2, t(8, 25)),
        ("direct", "A", 1, t(8, 2)),
        ("direct", "D", 2, t(8, 40)),
    ];
    let list: Vec<String> = calls
        .iter()
        .map(|(trip, stop, seq, s)| {
            format!(
                "{{key: '{trip}/{seq}', tripKey: '{trip}', stopKey: '{stop}', routeKey: 'r', \
                 seq: {seq}, arrivesS: {s}, departsS: {s}}}"
            )
        })
        .collect();
    env.query(
        store,
        &format!(
            "UNWIND [{}] AS c CREATE (st:StopTime) SET st += c \
             WITH st MATCH (s:Stop {{key: st.stopKey}}) CREATE (st)-[:AT]->(s)",
            list.join(",")
        ),
    );
    env.query(
        store,
        "MATCH (x:Stop {key: 'X'}), (y:Stop {key: 'Y'}) \
         CREATE (x)-[:TRANSFER {distanceM: 150.0, source: 'proximity'}]->(y), \
                (y)-[:TRANSFER {distanceM: 150.0, minTransferS: 120, source: 'transfers.txt'}]->(x)",
    );
}

#[test]
fn transit_answers_earliest_arrival() {
    let Some(env) = Env::new() else {
        return;
    };
    env.install("geo-route");
    let store = env.store("transit");
    load_timetable(&env, &store);
    let ask = |depart: &'static str| {
        vec![
            "--mode",
            "transit",
            "--from-stop",
            "A",
            "--to-stop",
            "D",
            "--depart",
            depart,
        ]
    };
    let run = env.run_checked("geo-route", &store, &ask("07:55"));
    assert_eq!(run["status"], "complete");
    assert_eq!(run["details"]["connections"], 5);
    let mut args = ask("07:55");
    args.extend(["--coverage", "sampled", "--service-date", "20270112"]);
    let sample = env.run_checked("geo-route", &store, &args);
    let d = &sample["details"]["diagnostics"];
    assert_eq!(d["coverage"], "sampled");
    assert_eq!(d["timetable"]["serviceDate"], "20270112");
    assert_eq!(d["timetable"]["streetAccess"], false);
    assert_eq!(d["timetable"]["connections"], 5);
    let r = env.query(
        &store,
        "MATCH (p:RoutePath) RETURN p.key AS key, p.mode AS mode, p.departS AS departS, \
         p.arriveS AS arriveS, p.cost AS cost, p.costS AS costS, p.unit AS unit, \
         p.transfers AS transfers, p.legs AS legs, p.geomType AS t, p.originKey AS o, \
         p.destKey AS d",
    );
    assert_eq!(rows(&r).len(), 1);
    let p = &r[0];
    assert_eq!(p["key"], "route/A/D/transit/28500");
    assert_eq!(p["mode"], "transit");
    assert_eq!(p["departS"], 7 * 3600 + 55 * 60);
    // One transfer (red, walk X -> Y, blue) arrives at 08:25; the direct
    // trip, which leaves later, arrives at 08:40.
    assert_eq!(p["arriveS"], 8 * 3600 + 25 * 60);
    assert_eq!(f(&p["cost"]), 1800.0);
    assert_eq!(f(&p["costS"]), 1800.0);
    assert_eq!(p["unit"], "s");
    assert_eq!(p["transfers"], 1);
    assert_eq!(p["t"], "LineString");
    assert_eq!(p["o"], "A");
    assert_eq!(p["d"], "D");
    let legs: Value = serde_json::from_str(p["legs"].as_str().unwrap()).unwrap();
    let legs = legs.as_array().unwrap();
    let shape: Vec<(&str, &str, &str, i64, i64)> = legs
        .iter()
        .map(|l| {
            (
                l["tripKey"].as_str().unwrap(),
                l["from"].as_str().unwrap(),
                l["to"].as_str().unwrap(),
                l["departS"].as_i64().unwrap(),
                l["arriveS"].as_i64().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        shape,
        [
            ("red", "A", "X", 28_800, 29_400),
            // 150 m at 5 km/h: 108 s, so the 08:11 departure is missed.
            ("walk", "X", "Y", 29_400, 29_508),
            ("blue", "Y", "D", 29_700, 30_300),
        ]
    );
    assert_eq!(
        steps(&env, &store, "route/A/D/transit/28500", "Stop"),
        ["A", "B", "X", "Y", "D"]
    );

    // Too late for red: the direct trip, no transfers. A second answer,
    // beside the first (the departure is part of the question).
    env.run_checked("geo-route", &store, &ask("08:01"));
    let r = env.query(
        &store,
        "MATCH (p:RoutePath {key: 'route/A/D/transit/28860'}) \
         RETURN p.arriveS AS arriveS, p.transfers AS transfers",
    );
    assert_eq!(r[0]["arriveS"], 8 * 3600 + 40 * 60);
    assert_eq!(r[0]["transfers"], 0);
    assert_eq!(
        steps(&env, &store, "route/A/D/transit/28860", "Stop"),
        ["A", "D"]
    );
    // Asking again replaces: still two paths.
    let again = env.run_checked("geo-route", &store, &ask("07:55"));
    assert_eq!(again["nodesCreated"], 0);
    assert_eq!(env.count(&store, "MATCH (p:RoutePath) RETURN count(p)"), 2);

    // No path: said clearly, a complete run that wrote nothing.
    let none = env.run_checked("geo-route", &store, &ask("09:00"));
    assert_eq!(none["status"], "complete");
    assert_eq!(none["rowsSent"], 0);
    assert_eq!(none["details"]["found"], false);
    let message = none["message"].as_str().unwrap();
    assert!(
        message
            .contains("no transit path from stop 'A' to stop 'D' departing at or after 09:00:00"),
        "{message}"
    );
    let none = env.run_checked(
        "geo-route",
        &store,
        &[
            "--mode",
            "transit",
            "--from-stop",
            "D",
            "--to-stop",
            "E",
            "--depart",
            "06:00",
        ],
    );
    assert_eq!(none["rowsSent"], 0);
    assert_eq!(env.count(&store, "MATCH (p:RoutePath) RETURN count(p)"), 2);

    // --no-write --out: the journey as a line through its stops, and
    // nothing in the store.
    let file = env.path("journey.geojson");
    let before = env.totals(&store);
    let mut dry = ask("07:55");
    dry.extend(["--no-write", "--out", file.to_str().unwrap()]);
    let run = env.run_checked("geo-route", &store, &dry);
    assert_eq!(run["status"], "dry-run");
    assert_eq!(env.totals(&store), before);
    let gj: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
    let feature = &gj["features"][0];
    assert_eq!(feature["id"], "route/A/D/transit/28500");
    assert_eq!(feature["geometry"]["type"], "LineString");
    assert_eq!(
        feature["geometry"]["coordinates"].as_array().unwrap().len(),
        5
    );
    assert_eq!(feature["properties"]["arriveS"], 30_300);

    // A stop that does not exist is a mistake, not an empty answer.
    let out = env.run_raw(
        "geo-route",
        &store,
        &[
            "--mode",
            "transit",
            "--from-stop",
            "A",
            "--to-stop",
            "Q",
            "--depart",
            "08:00",
        ],
        &[],
    );
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("no :Stop with key 'Q'"));
}

#[test]
fn edge_pairs_prorate_time_and_opt_in_custom_weights_without_new_junctions() {
    let Some((env, store)) = setup("edge-pairs") else {
        return;
    };
    let input = write_pairs(
        &env,
        "edge-pairs.csv",
        &format!(
            "fromLon,fromLat,toLon,toLat\n{},{},{},{}\n",
            lon(1.25),
            lat(0.),
            lon(1.75),
            lat(0.)
        ),
    );
    env.query(&store, "MATCH ()-[r:SEGMENT]->() SET r.toll=6.0");
    let args = [
        "--mode",
        "pairs",
        "--pairs",
        &input,
        "--profile",
        "drive",
        "--snap-mode",
        "edge",
        "--steps",
    ];
    for suffix in [
        vec!["--weight", "time", "--speed-mps", "10"],
        vec!["--weight", "toll", "--prorate-custom"],
    ] {
        let mut flags = args.to_vec();
        flags.extend(suffix);
        for _ in 0..2 {
            let summary = env.run_checked("geo-route", &store, &flags);
            assert_eq!(summary["details"]["paths"], 1);
        }
    }
    let got=env.query(&store,"MATCH (p:RoutePath) RETURN p.cost AS cost, p.originFraction AS lo, p.destFraction AS hi, p.originSegmentKey AS arc, p.nodes AS n ORDER BY cost");
    assert_eq!(rows(&got).len(), 2);
    for (p, cost) in rows(&got).iter().zip([3., 5.]) {
        assert!(close(f(&p["cost"]), cost));
        assert!(close(f(&p["lo"]), 0.25) && close(f(&p["hi"]), 0.75));
        assert_eq!(p["arc"], "j10-j20");
        assert_eq!(p["n"], 0);
    }
    let count = env.query(&store, "MATCH (j:Junction) RETURN count(j) AS n");
    assert_eq!(rows(&count)[0]["n"], 18);
}
