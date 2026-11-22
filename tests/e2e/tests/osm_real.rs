//! `osm-to-graph` over a real OpenStreetMap extract. Opt-in: it needs a
//! file this repository does not ship and this test does not download.
//! Fetch an extract yourself (a city or a small region; OpenStreetMap
//! data is ODbL) and point `OSM_PBF` at it:
//!
//! ```sh
//! OSM_PBF=/path/to/extract.osm.pbf \
//!   cargo test -p e2e --test osm_real -- --ignored --nocapture
//! ```
//!
//! It checks that the summary's counts are the store's, that every node
//! and arc follows the network contract, and that the graph is routable
//! end to end in plain Cypher.

use e2e::Env;
use serde_json::Value;

const PKG: &str = "osm-to-graph";

fn phase<'a>(summary: &'a Value, name: &str) -> &'a Value {
    summary["phases"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["name"] == name)
        .unwrap_or_else(|| panic!("no phase {name}: {summary}"))
}

#[test]
#[ignore = "needs an OpenStreetMap extract: set OSM_PBF=/path/to/extract.osm.pbf"]
fn a_real_extract_becomes_a_routable_network() {
    let Ok(pbf) = std::env::var("OSM_PBF") else {
        eprintln!("skipping: set OSM_PBF to an .osm.pbf extract");
        return;
    };
    let Some(env) = Env::new() else {
        return;
    };
    env.install(PKG);
    let store = env.store("osm");
    let summary = env.run_checked(PKG, &store, &[&pbf, "--network", "drive", "--pois"]);
    eprintln!("{}", summary["message"]);
    assert_eq!(summary["status"], "complete", "{summary}");

    // The summary's counts are the store's (a fresh store, so everything
    // merged was created).
    let junctions = env.count(&store, "MATCH (j:Junction) RETURN count(j)");
    let segments = env.count(&store, "MATCH ()-[s:SEGMENT]->() RETURN count(s)");
    let places = env.count(&store, "MATCH (p:Place) RETURN count(p)");
    assert!(junctions > 0 && segments > 0, "an empty network: {summary}");
    assert_eq!(phase(&summary, "junctions")["nodesCreated"], junctions);
    assert_eq!(phase(&summary, "junctions")["rowsSent"], junctions);
    assert_eq!(
        phase(&summary, "segments")["relationshipsCreated"],
        segments
    );
    assert_eq!(phase(&summary, "segments")["rowsSent"], segments);
    if places > 0 {
        assert_eq!(phase(&summary, "places")["nodesCreated"], places);
    }
    assert_eq!(
        summary["details"]["waysWritten"],
        summary["details"]["waysSelected"]
    );
    // Simplification: fewer junctions than nodes on the selected ways.
    assert!(
        summary["details"]["junctionsInFile"].as_i64().unwrap()
            <= summary["details"]["nodesIndexed"].as_i64().unwrap()
    );

    // Every junction carries the geometry convention.
    assert_eq!(
        env.count(
            &store,
            "MATCH (j:Junction) WHERE j.loc IS NULL OR j.geom IS NULL OR j.bbox IS NULL \
             OR j.geomType <> 'Point' OR j.srid <> 4326 OR NOT j.key STARTS WITH 'n' \
             RETURN count(j)"
        ),
        0
    );
    // Every arc joins two junctions and carries the contract's properties.
    assert_eq!(
        env.count(
            &store,
            "MATCH (:Junction)-[s:SEGMENT]->(:Junction) RETURN count(s)"
        ),
        segments
    );
    assert_eq!(
        env.count(
            &store,
            "MATCH ()-[s:SEGMENT]->() WHERE s.key IS NULL OR s.sourceKey IS NULL \
             OR s.lengthM IS NULL OR s.class IS NULL OR s.highway IS NULL \
             OR s.subtype <> 'road' OR s.foot IS NULL OR s.bike IS NULL OR s.car IS NULL \
             OR s.oneway IS NULL OR s.geom IS NULL OR s.bbox IS NULL \
             OR NOT (s.foot OR s.bike OR s.car) RETURN count(s)"
        ),
        0
    );
    // Arc keys are unique, and name their way, piece and direction.
    assert_eq!(
        env.count(
            &store,
            "MATCH ()-[s:SEGMENT]->() RETURN count(DISTINCT s.key)"
        ),
        segments
    );
    assert_eq!(
        env.count(
            &store,
            "MATCH ()-[s:SEGMENT]->() WHERE NOT s.key STARTS WITH s.sourceKey + '/' \
             OR NOT (s.key ENDS WITH '/f' OR s.key ENDS WITH '/r') RETURN count(s)"
        ),
        0
    );
    // A drive import selects ways a car may use: every way has a car arc.
    assert_eq!(
        env.count(
            &store,
            "MATCH ()-[s:SEGMENT]->() WITH s.sourceKey AS way, max(CASE WHEN s.car THEN 1 ELSE 0 END) AS drivable \
             WHERE drivable = 0 RETURN count(way)"
        ),
        0
    );
    // Routable end to end. Pick a start: the junction with the most ways
    // out for a car. Drive up to eight arcs away from it, never returning
    // to a junction already visited and preferring the turn that leaves
    // the most ways onward, to pick the destination.
    let start = env.query(
        &store,
        "MATCH (a:Junction)-[s:SEGMENT {car: true}]->() \
         RETURN a.key AS key, count(s) AS out ORDER BY out DESC, key LIMIT 1",
    );
    let start = start[0]["key"]
        .as_str()
        .expect("a start junction")
        .to_string();
    let mut visited = vec![start.clone()];
    for _ in 0..8 {
        let here = visited.last().unwrap();
        let seen: Vec<String> = visited.iter().map(|k| format!("'{k}'")).collect();
        let seen = seen.join(", ");
        let next = env.query(
            &store,
            &format!(
                "MATCH (:Junction {{key: '{here}'}})-[:SEGMENT {{car: true}}]->(b:Junction) \
                 WHERE NOT b.key IN [{seen}] \
                 OPTIONAL MATCH (b)-[:SEGMENT {{car: true}}]->(c:Junction) \
                 WHERE NOT c.key IN [{seen}] \
                 RETURN b.key AS key, count(DISTINCT c) AS onward \
                 ORDER BY onward DESC, key LIMIT 1"
            ),
        );
        match next.get(0).and_then(|row| row["key"].as_str()) {
            Some(key) => visited.push(key.to_string()),
            None => break,
        }
    }
    let hops = visited.len() - 1;
    assert!(
        hops >= 3,
        "could not drive three arcs away from the busiest junction {start}: {visited:?}"
    );
    let dest = visited.last().unwrap();
    // The assertion itself, in Cypher: a variable-length SEGMENT path a
    // car may take joins the two junctions.
    let path = env.query(
        &store,
        &format!(
            "MATCH p = (:Junction {{key: '{start}'}})-[:SEGMENT*1..{hops} {{car: true}}]->\
             (:Junction {{key: '{dest}'}}) \
             RETURN length(p) AS hops, reduce(m = 0.0, s IN relationships(p) | m + s.lengthM) AS metres \
             ORDER BY hops LIMIT 1"
        ),
    );
    let found = path[0]["hops"]
        .as_u64()
        .unwrap_or_else(|| panic!("no drivable SEGMENT path from {start} to {dest}"));
    assert!(found >= 1 && found <= hops as u64);
    assert!(path[0]["metres"].as_f64().unwrap() > 0.0);
    eprintln!(
        "{junctions} junctions, {segments} segments, {places} places; \
         drove {start} -> {dest} in {found} arcs ({:.0} m)",
        path[0]["metres"].as_f64().unwrap()
    );
    // A second run changes nothing.
    let again = env.run_checked(PKG, &store, &[&pbf, "--network", "drive", "--pois"]);
    assert_eq!(again["nodesCreated"], 0);
    assert_eq!(again["relationshipsCreated"], 0);
}
