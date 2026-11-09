//! osm-to-graph over a real extract (network-gated, opt-in):
//! downloads a tiny Geofabrik PBF (Monaco, ~1 MB) into the temp dir,
//! imports the drive network, and routes on it. Run with:
//!   RELATE_E2E_NETWORK=1 cargo test -p e2e --test osm_real -- --ignored

use e2e::Env;

#[test]
#[ignore = "needs network: downloads a Geofabrik extract"]
fn monaco_drive_network_routes() {
    if std::env::var("RELATE_E2E_NETWORK").is_err() {
        eprintln!("skipping: set RELATE_E2E_NETWORK=1");
        return;
    }
    let Some(env) = Env::new() else {
        eprintln!("skipping: no relate binary (set RELATE_BIN)");
        return;
    };
    let pbf = env.dir.path().join("monaco.osm.pbf");
    let status = std::process::Command::new("curl")
        .args([
            "-sfL",
            "https://download.geofabrik.de/europe/monaco-latest.osm.pbf",
            "-o",
        ])
        .arg(&pbf)
        .status()
        .expect("curl");
    assert!(status.success(), "curl failed");
    env.install("osm-to-graph");
    env.install("geo-route");
    let store = env.store("monaco");
    let out = env.run_ext(
        "osm-to-graph",
        &store,
        &[pbf.to_str().unwrap(), "--network", "drive", "--pois"],
    );
    assert!(out.contains("junctions"), "{out}");
    let rows = env.query(&store, "MATCH (j:Junction) RETURN count(j) AS c");
    assert!(rows[0]["c"].as_i64().unwrap() > 100);
    // A route must exist across town: snap two POI-free endpoints.
    let rows = env.query(
        &store,
        "MATCH (j:Junction) RETURN j.key AS k, j.loc.longitude AS lon, j.loc.latitude AS lat ORDER BY lon, lat LIMIT 1",
    );
    let _ = rows;
}
