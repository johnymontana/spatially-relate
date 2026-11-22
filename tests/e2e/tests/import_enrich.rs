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
        return;
    };
    let touches = env.run_checked(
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
    assert_eq!(touches["relationshipsCreated"], 3);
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

    env.run_checked(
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

    // kNN is not symmetric, so it is always directed: 4 places × k=2 is
    // 8 relationships, two out of every place, ranked 1 and 2.
    let knn = env.run_checked(
        "geo-enrich",
        &store,
        &["--from", "Place", "--predicate", "knn", "--k", "2"],
    );
    assert_eq!(knn["relationshipsCreated"], 8);
    let rows = env.query(
        &store,
        "MATCH (p:Place)-[r:NEAR]->() RETURN p.key AS p, collect(r.rank) AS ranks ORDER BY p",
    );
    assert_eq!(rows.as_array().unwrap().len(), 4);
    for row in rows.as_array().unwrap() {
        let mut ranks: Vec<i64> = row["ranks"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| r.as_i64().unwrap())
            .collect();
        ranks.sort_unstable();
        assert_eq!(ranks, vec![1, 2], "{row}");
    }
}

#[test]
fn windowed_import_equals_one_run() {
    let Some(env) = Env::new() else {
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
        return;
    };
    let again = env.run_checked(
        "geo-import",
        &store,
        &[
            &fixture("downtown-buildings.geojson"),
            "--label",
            "Building",
        ],
    );
    assert_eq!(again["rowsSent"], 4, "the re-run merges all four");
    assert_eq!(again["nodesCreated"], 0, "and creates none");
    let rows = env.query(&store, "MATCH (n:Building) RETURN count(*) AS c");
    assert_eq!(rows[0]["c"], 4);
}

#[test]
fn dry_run_counts_without_writing() {
    let Some((env, store)) = setup() else {
        return;
    };
    // b1-b2, b1-b3 and b2-b3 intersect: three unordered pairs. (The old
    // dry run printed 6, counting each pair from both ends.)
    let dry = env.run_checked(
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
    assert_eq!(dry["status"], "dry-run");
    assert_eq!(dry["details"]["pairs"], 3);
    assert_eq!(dry["recorded"], false);
    let rows = env.query(&store, "MATCH ()-[r:INTERSECTS]->() RETURN count(r) AS c");
    assert_eq!(rows[0]["c"], 0);
}
