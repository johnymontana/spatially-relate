//! The buildings-and-zoning recipe as a test (plan §7.4: recipes are e2e
//! tests). Skips when no `relate` binary is available.

use e2e::{fixture, Env};
use serde_json::Value;

fn setup() -> Option<(Env, std::path::PathBuf)> {
    let env = Env::new()?;
    env.install("geo-import");
    env.install("geo-enrich");
    let store = env.store("recipe");
    env.run_ext(
        "geo-import",
        &store,
        &[
            &fixture("downtown-buildings.geojson"),
            "--label",
            "Building",
        ],
    );
    env.run_ext(
        "geo-import",
        &store,
        &[
            &fixture("downtown-zoning.geojson"),
            "--label",
            "Zoning",
            "--h3",
            "9",
        ],
    );
    env.run_ext(
        "geo-import",
        &store,
        &[&fixture("downtown-pois.csv"), "--label", "Place"],
    );
    Some((env, store))
}

#[test]
fn import_writes_the_convention() {
    let Some((env, store)) = setup() else {
        eprintln!("skipping: no relate binary (set RELATE_BIN)");
        return;
    };
    let rows = env.query(
        &store,
        "MATCH (n:Building) RETURN n.key, n.geomType, n.srid ORDER BY n.key",
    );
    let Value::Array(rows) = rows else { panic!() };
    assert_eq!(rows.len(), 4);
    assert_eq!(rows[0]["n.geomType"], "Polygon");
    assert_eq!(rows[0]["n.srid"], 4326);
    // The loc is a wire point the engine's point functions can use.
    let rows = env.query(
        &store,
        "MATCH (n:Building) RETURN point.distance(n.loc, n.loc) AS d LIMIT 1",
    );
    assert_eq!(rows[0]["d"], 0.0);
    // The H3 property landed on the zoning import.
    let rows = env.query(
        &store,
        "MATCH (n:Zoning) RETURN n.h3r9 AS cell ORDER BY n.key",
    );
    assert!(rows[0]["cell"].as_str().unwrap().len() == 15);
}

#[test]
fn enrich_writes_topology_and_proximity() {
    let Some((env, store)) = setup() else {
        eprintln!("skipping: no relate binary (set RELATE_BIN)");
        return;
    };
    env.run_ext(
        "geo-enrich",
        &store,
        &[
            "--from",
            "Building",
            "--predicate",
            "touches",
            "--props",
            "sharedBoundaryM",
        ],
    );
    // The dual graph of four blocks: b1-b2, b1-b3 share full edges;
    // b2-b3 touch at one point; b4 touches nobody (it sits SW of the
    // block). TOUCHES admits point contact, so 3 pairs.
    let rows = env.query(&store, "MATCH ()-[r:TOUCHES]->() RETURN count(r) AS c");
    assert_eq!(rows[0]["c"], 3);
    let rows = env.query(
        &store,
        "MATCH ()-[r:TOUCHES]->() RETURN max(r.sharedBoundaryM) AS m",
    );
    // b1–b2 share a full 0.001° edge: ~111 m of shared boundary.
    assert!(rows[0]["m"].as_f64().unwrap() > 50.0);

    env.run_ext(
        "geo-enrich",
        &store,
        &[
            "--from",
            "Building",
            "--to",
            "Zoning",
            "--predicate",
            "within",
        ],
    );
    let rows = env.query(
        &store,
        "MATCH (b:Building)-[:WITHIN]->(z:Zoning) RETURN b.key AS b, z.zone AS zone ORDER BY b",
    );
    assert_eq!(rows.as_array().unwrap().len(), 4);

    // kNN: 4 places × k=2 with the undirected default — reciprocal pairs
    // merge, leaving the 5 unique undirected nearest pairs of this
    // fixture.
    env.run_ext(
        "geo-enrich",
        &store,
        &["--from", "Place", "--predicate", "knn", "--k", "2"],
    );
    let rows = env.query(&store, "MATCH ()-[r:NEAR]->() RETURN count(r) AS c");
    assert_eq!(rows[0]["c"], 5);
}

#[test]
fn windowed_import_equals_one_run() {
    let Some(env) = Env::new() else {
        eprintln!("skipping: no relate binary (set RELATE_BIN)");
        return;
    };
    env.install("geo-import");
    let whole = env.store("whole");
    env.run_ext(
        "geo-import",
        &whole,
        &[
            &fixture("downtown-buildings.geojson"),
            "--label",
            "Building",
        ],
    );
    let windowed = env.store("windowed");
    env.run_ext(
        "geo-import",
        &windowed,
        &[
            &fixture("downtown-buildings.geojson"),
            "--label",
            "Building",
            "--limit",
            "3",
        ],
    );
    env.run_ext(
        "geo-import",
        &windowed,
        &[
            &fixture("downtown-buildings.geojson"),
            "--label",
            "Building",
            "--limit",
            "3",
            "--offset",
            "3",
        ],
    );
    let a = env.query(
        &whole,
        "MATCH (n:Building) RETURN n.key AS k, n.geom AS g, n.bbox AS b ORDER BY k",
    );
    let b = env.query(
        &windowed,
        "MATCH (n:Building) RETURN n.key AS k, n.geom AS g, n.bbox AS b ORDER BY k",
    );
    assert_eq!(a, b, "two windowed runs equal one full run");
}

#[test]
fn reruns_are_idempotent() {
    let Some((env, store)) = setup() else {
        eprintln!("skipping: no relate binary (set RELATE_BIN)");
        return;
    };
    env.run_ext(
        "geo-import",
        &store,
        &[
            &fixture("downtown-buildings.geojson"),
            "--label",
            "Building",
        ],
    );
    let rows = env.query(&store, "MATCH (n:Building) RETURN count(*) AS c");
    assert_eq!(rows[0]["c"], 4);
}

#[test]
fn dry_run_counts_without_writing() {
    let Some((env, store)) = setup() else {
        eprintln!("skipping: no relate binary (set RELATE_BIN)");
        return;
    };
    let out = env.run_ext(
        "geo-enrich",
        &store,
        &[
            "--from",
            "Building",
            "--predicate",
            "intersects",
            "--dry-run",
        ],
    );
    assert!(out.contains("dry run: 6 pairs"), "{out}");
    let rows = env.query(&store, "MATCH ()-[r:INTERSECTS]->() RETURN count(r) AS c");
    assert_eq!(rows[0]["c"], 0);
}
