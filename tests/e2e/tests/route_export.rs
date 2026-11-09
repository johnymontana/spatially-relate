//! geo-route + geo-export over a synthetic in-store grid network.
//! Junctions/segments are loaded with plain Cypher (no PBF needed), then
//! routed and exported. Skips when no `relate` binary is available.

use e2e::{fixture, Env};

/// A 3×3 street grid (~100 m blocks) with one-way and slow segments, plus
/// POIs and facilities.
fn load_grid(env: &Env, store: &std::path::Path) {
    // Junctions j<x><y> at (-122.678 + x*0.001, 45.518 + y*0.001).
    let mut junctions = Vec::new();
    for x in 0..3 {
        for y in 0..3 {
            junctions.push(format!(
                "{{key: 'j{x}{y}', lon: {}, lat: {}}}",
                -122.678 + x as f64 * 0.001,
                45.518 + y as f64 * 0.001
            ));
        }
    }
    env.query(
        store,
        &format!(
            "UNWIND [{}] AS j CREATE (n:Junction {{key: j.key}}) SET n.loc = point({{longitude: j.lon, latitude: j.lat}})",
            junctions.join(",")
        ),
    );
    // Bidirectional grid segments + one fast diagonal.
    let mut segs: Vec<String> = Vec::new();
    let seg = |a: &str, b: &str, m: f64, ms: f64| {
        format!("{{a: '{a}', b: '{b}', lengthM: {m}, maxspeedKph: {ms}}}")
    };
    for x in 0..3 {
        for y in 0..3 {
            if x < 2 {
                segs.push(seg(
                    &format!("j{x}{y}"),
                    &format!("j{}{y}", x + 1),
                    78.0,
                    30.0,
                ));
                segs.push(seg(
                    &format!("j{}{y}", x + 1),
                    &format!("j{x}{y}"),
                    78.0,
                    30.0,
                ));
            }
            if y < 2 {
                segs.push(seg(
                    &format!("j{x}{y}"),
                    &format!("j{x}{}", y + 1),
                    111.0,
                    30.0,
                ));
                segs.push(seg(
                    &format!("j{x}{}", y + 1),
                    &format!("j{x}{y}"),
                    111.0,
                    30.0,
                ));
            }
        }
    }
    env.query(
        store,
        &format!(
            "UNWIND [{}] AS s MATCH (a:Junction {{key: s.a}}) MATCH (b:Junction {{key: s.b}}) CREATE (a)-[:SEGMENT {{key: s.a + '-' + s.b, lengthM: s.lengthM, maxspeedKph: s.maxspeedKph}}]->(b)",
            segs.join(",")
        ),
    );
    env.query(
        store,
        "UNWIND [{key: 'home', lon: -122.678, lat: 45.518}, {key: 'cafe', lon: -122.676, lat: 45.5199}] AS p CREATE (n:Place {key: p.key}) SET n.loc = point({longitude: p.lon, latitude: p.lat})",
    );
    env.query(
        store,
        "UNWIND [{key: 'hospital', lon: -122.676, lat: 45.520}] AS f CREATE (n:Facility {key: f.key}) SET n.loc = point({longitude: f.lon, latitude: f.lat})",
    );
}

fn setup() -> Option<(Env, std::path::PathBuf)> {
    let env = Env::new()?;
    env.install("geo-route");
    env.install("geo-export");
    let store = env.store("route");
    load_grid(&env, &store);
    Some((env, store))
}

#[test]
fn pairs_route_and_write_back() {
    let Some((env, store)) = setup() else {
        eprintln!("skipping: no relate binary (set RELATE_BIN)");
        return;
    };
    let pairs = env.dir.path().join("pairs.csv");
    std::fs::write(&pairs, "fromKey,toKey\nj00,j22\nj00,j20\n").unwrap();
    let out = env.run_ext(
        "geo-route",
        &store,
        &[
            "--mode",
            "pairs",
            "--pairs",
            pairs.to_str().unwrap(),
            "--steps",
        ],
    );
    assert!(out.contains("routed 2 pairs"), "{out}");
    let rows = env.query(
        &store,
        "MATCH (r:Route) RETURN r.key, round(r.distanceM) AS m ORDER BY r.key",
    );
    assert_eq!(rows.as_array().unwrap().len(), 2);
    // route-0 is j00→j22: two blocks east + two north = 2*78 + 2*111 = 378 m.
    let m = rows[0]["m"].as_f64().unwrap();
    assert!((m - 378.0).abs() < 30.0, "{m}");
    // Route steps traverse the junctions in order.
    let rows = env.query(
        &store,
        "MATCH (:Route {key: 'route-0'})-[s:ROUTE_STEP]->(j:Junction) RETURN count(s) AS c",
    );
    assert_eq!(rows[0]["c"], 5);
}

#[test]
fn isochrone_bands_are_nested_and_monotone() {
    let Some((env, store)) = setup() else {
        eprintln!("skipping: no relate binary (set RELATE_BIN)");
        return;
    };
    let out = env.run_ext(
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
        ],
    );
    assert!(out.contains("2 bands"), "{out}");
    let rows = env.query(
        &store,
        "MATCH (i:Isochrone) RETURN i.band AS band, i.nodes AS n ORDER BY band",
    );
    assert_eq!(rows.as_array().unwrap().len(), 2);
    let (n1, n2) = (
        rows[0]["n"].as_i64().unwrap(),
        rows[1]["n"].as_i64().unwrap(),
    );
    assert!(n1 < n2, "bands nest: {n1} < {n2}");
    assert!(n1 >= 2, "the 100 m band reaches at least j00 and j10: {n1}");
}

#[test]
fn snap_matrix_and_nearest_facility() {
    let Some((env, store)) = setup() else {
        eprintln!("skipping: no relate binary (set RELATE_BIN)");
        return;
    };
    env.run_ext(
        "geo-route",
        &store,
        &["--mode", "snap", "--snap-label", "Place"],
    );
    let rows = env.query(
        &store,
        "MATCH (:Place)-[r:NEAREST_NODE]->(j:Junction) RETURN count(r) AS c",
    );
    assert_eq!(rows[0]["c"], 2);
    env.run_ext(
        "geo-route",
        &store,
        &["--mode", "matrix", "--snap-label", "Place", "--k", "1"],
    );
    let rows = env.query(
        &store,
        "MATCH (a:Place {key: 'home'})-[r:NETWORK_DISTANCE]->(b:Place {key: 'cafe'}) RETURN round(r.distanceM) AS m",
    );
    // home→cafe ≈ 2 east + 2 north blocks ≈ 378 m.
    let m = rows[0]["m"].as_f64().unwrap();
    assert!((m - 378.0).abs() < 40.0, "{m}");
    env.run_ext(
        "geo-route",
        &store,
        &[
            "--mode",
            "nearest-facility",
            "--snap-label",
            "Place",
            "--facility-label",
            "Facility",
        ],
    );
    let rows = env.query(
        &store,
        "MATCH (p:Place)-[r:NEAREST_FACILITY]->(f:Facility) RETURN p.key, f.key",
    );
    assert_eq!(rows.as_array().unwrap().len(), 2);
    assert!(rows
        .as_array()
        .unwrap()
        .iter()
        .all(|r| r["f.key"] == "hospital"));
}

#[test]
fn export_round_trip_is_a_fixed_point() {
    let Some(env) = Env::new() else {
        eprintln!("skipping: no relate binary (set RELATE_BIN)");
        return;
    };
    env.install("geo-import");
    env.install("geo-export");
    let store = env.store("roundtrip");
    env.run_ext(
        "geo-import",
        &store,
        &[
            &fixture("downtown-buildings.geojson"),
            "--label",
            "Building",
        ],
    );
    let out_path = env.dir.path().join("exported.geojson");
    let out = env.run_ext(
        "geo-export",
        &store,
        &[
            "--label",
            "Building",
            "--format",
            "geojson",
            "--out",
            out_path.to_str().unwrap(),
        ],
    );
    assert!(out.contains("exported 4 features"), "{out}");
    // Re-import the export into a second store: same keys, same bbox values.
    let store2 = env.store("roundtrip2");
    env.run_ext(
        "geo-import",
        &store2,
        &[out_path.to_str().unwrap(), "--label", "Building"],
    );
    let a = env.query(
        &store,
        "MATCH (n:Building) RETURN n.key AS k, n.bbox AS b ORDER BY k",
    );
    let b = env.query(
        &store2,
        "MATCH (n:Building) RETURN n.key AS k, n.bbox AS b ORDER BY k",
    );
    assert_eq!(a, b, "import → export → re-import is a fixed point");
}
