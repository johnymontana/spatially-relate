//! The two tutorials in `docs/tutorials/` promise exact output. Run their
//! commands against the real host and check the numbers the pages show,
//! so a lesson cannot drift from what a reader will see.

use e2e::{fixture, Env};
use serde_json::{json, Value};

fn setup(packages: &[&str]) -> Option<Env> {
    let env = Env::new()?;
    for package in packages {
        env.install(package);
    }
    Some(env)
}

/// `docs/tutorials/first-graph.md`.
#[test]
fn the_first_graph_tutorial_shows_what_it_says() {
    let Some(env) = setup(&["geo-inspect", "geo-import", "geo-enrich", "geo-export"]) else {
        return;
    };
    let store = env.store("town");
    let buildings = fixture("downtown-buildings.geojson");

    // 1. Inspect.
    let seen = env.run_ext("geo-inspect", &store, &[&buildings]);
    assert!(
        seen.starts_with("GeoJSON, 4 features (exact), EPSG:4326, 2 columns"),
        "{seen}"
    );
    assert!(seen.contains("4 Polygon"), "{seen}");

    // 2. Import three layers.
    let said = env.run_ext("geo-import", &store, &[&buildings, "--label", "Building"]);
    assert!(
        said.starts_with("merged 4 features into :Building (4 created)"),
        "{said}"
    );
    let said = env.run_ext(
        "geo-import",
        &store,
        &[&fixture("downtown-zoning.geojson"), "--label", "Zone"],
    );
    assert!(
        said.starts_with("merged 2 features into :Zone (2 created)"),
        "{said}"
    );
    let said = env.run_ext(
        "geo-import",
        &store,
        &[
            &fixture("downtown-pois.csv"),
            "--label",
            "Place",
            "--key",
            "name",
        ],
    );
    assert!(
        said.starts_with("merged 4 features into :Place (4 created)"),
        "{said}"
    );

    // 3. The first query's table.
    let rows = env.query(
        &store,
        "MATCH (b:Building) RETURN b.key AS key, b.name AS name, b.geomType AS type, \
         round(b.areaM2) AS areaM2 ORDER BY key",
    );
    assert_eq!(
        rows[0],
        json!({"key": "b1", "name": "Pioneer Tower", "type": "Polygon", "areaM2": 8684.0})
    );
    assert_eq!(rows[3]["areaM2"], 2171.0);

    // 4. The two relationships.
    let said = env.run_ext(
        "geo-enrich",
        &store,
        &[
            "--from",
            "Building",
            "--to",
            "Zone",
            "--predicate",
            "within",
        ],
    );
    assert!(
        said.starts_with("merged 4 :WITHIN relationships (4 created) from 4 :Building nodes"),
        "{said}"
    );
    let said = env.run_ext(
        "geo-enrich",
        &store,
        &[
            "--from",
            "Place",
            "--to",
            "Building",
            "--predicate",
            "dwithin",
            "--distance-m",
            "150",
            "--props",
            "distanceM",
        ],
    );
    assert!(
        said.starts_with("merged 7 :NEAR relationships (7 created) from 4 :Place nodes (:Place → :Building, within 150 m)"),
        "{said}"
    );

    // 5. The traversals.
    let rows = env.query(
        &store,
        "MATCH (z:Zone)<-[:WITHIN]-(b:Building) WITH z, b ORDER BY b.name \
         RETURN z.zone AS zone, collect(b.name) AS buildings ORDER BY zone",
    );
    assert_eq!(
        rows[0],
        json!({"zone": "CX", "buildings": ["Alder House", "Morrison Block", "Pioneer Tower"]})
    );
    assert_eq!(
        rows[1],
        json!({"zone": "RX", "buildings": ["Yamhill Lofts"]})
    );
    let rows = env.query(
        &store,
        "MATCH (p:Place)-[n:NEAR]->(b:Building)-[:WITHIN]->(z:Zone) RETURN p.name AS place, \
         b.name AS building, round(n.distanceM) AS metres, z.zone AS zone ORDER BY metres LIMIT 3",
    );
    let nearest: Vec<(&str, &str, f64)> = rows
        .as_array()
        .unwrap()
        .iter()
        .map(|r| {
            (
                r["place"].as_str().unwrap(),
                r["building"].as_str().unwrap(),
                r["metres"].as_f64().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        nearest,
        [
            ("Pioneer Courthouse", "Pioneer Tower", 33.0),
            ("Pioneer Square", "Pioneer Tower", 44.0),
            ("Pioneer Square", "Alder House", 67.0),
        ]
    );

    // 6. A repeat creates nothing, and every run left a record.
    let said = env.run_ext("geo-import", &store, &[&buildings, "--label", "Building"]);
    assert!(
        said.starts_with("merged 4 features into :Building (0 created)"),
        "{said}"
    );
    let runs = env.query(&store, "MATCH (r:GeoImportRun) RETURN r.status AS status");
    let runs = runs.as_array().unwrap();
    assert_eq!(runs.len(), 6);
    assert!(runs.iter().all(|r| r["status"] == "complete"));

    // 7. Export.
    let out = env.path("buildings.geojson");
    let said = env.run_ext(
        "geo-export",
        &store,
        &["--label", "Building", "--out", out.to_str().unwrap()],
    );
    assert!(
        said.starts_with("exported 4 features from :Building"),
        "{said}"
    );
    // The byte count is not shown: a measure's last digit differs by platform.
    assert!(said.contains("(GeoJSON, "), "{said}");
    let file: Value = serde_json::from_slice(&std::fs::read(&out).unwrap()).unwrap();
    assert_eq!(file["features"].as_array().unwrap().len(), 4);
}

/// `docs/tutorials/first-route.md`.
#[test]
fn the_first_route_tutorial_shows_what_it_says() {
    let Some(env) = setup(&["osm-to-graph", "geo-route"]) else {
        return;
    };
    let store = env.store("streets");
    let said = env.run_ext("osm-to-graph", &store, &[&fixture("osm/contract.osm.pbf")]);
    assert!(
        said.starts_with(
            "merged 13 junctions (13 created) and 27 segments (27 created) from 11 of 11 ways"
        ),
        "{said}"
    );

    let trips = env.path("trips.csv");
    std::fs::write(
        &trips,
        "fromLon,fromLat,toLon,toLat\n-122.680,45.520,-122.677,45.522\n",
    )
    .unwrap();
    let trips = trips.to_str().unwrap();
    for profile in ["walk", "drive"] {
        let said = env.run_ext(
            "geo-route",
            &store,
            &["--mode", "pairs", "--pairs", trips, "--profile", profile],
        );
        assert!(
            said.starts_with(&format!(
                "merged 1 route paths (1 created) of 1 pairs ({profile} by distance)"
            )),
            "{said}"
        );
    }
    let rows = env.query(
        &store,
        "MATCH (p:RoutePath) RETURN p.profile AS profile, p.destKey AS endsAt, \
         round(p.destSnapM) AS metresFromPin, round(p.lengthM) AS metres, p.geom AS geom ORDER BY profile",
    );
    let shown = |row: &Value| {
        json!([
            row["profile"],
            row["endsAt"],
            row["metresFromPin"],
            row["metres"]
        ])
    };
    assert_eq!(shown(&rows[0]), json!(["drive", "n4", 111.0, 346.0]));
    assert_eq!(shown(&rows[1]), json!(["walk", "n13", 78.0, 379.0]));
    assert_eq!(
        rows[1]["geom"].as_str().unwrap().matches(',').count(),
        4,
        "five points"
    );

    let said = env.run_ext(
        "geo-route",
        &store,
        &[
            "--mode",
            "isochrone",
            "--origin",
            "-122.680,45.520",
            "--bands",
            "200",
            "--profile",
            "walk",
            "--reachable",
        ],
    );
    assert!(
        said.starts_with(
            "merged 1 isochrone bands (1 created) for 1 origins (walk by distance; bands 200 m), \
             2 REACHABLE relationships (2 created)"
        ),
        "{said}"
    );
    let rows = env.query(
        &store,
        "MATCH (j:Junction)-[:REACHABLE]->(i:Isochrone) RETURN count(j) AS junctions, round(i.areaM2) AS areaM2",
    );
    assert_eq!(rows[0], json!({"junctions": 2, "areaM2": 8336.0}));

    let before = env.totals(&store);
    let out = env.path("walk.geojson");
    let said = env.run_ext(
        "geo-route",
        &store,
        &[
            "--mode",
            "pairs",
            "--pairs",
            trips,
            "--profile",
            "walk",
            "--no-write",
            "--out",
            out.to_str().unwrap(),
        ],
    );
    assert!(
        said.starts_with("computed 1 route paths of 1 pairs (walk by distance)"),
        "{said}"
    );
    assert!(said.contains("nothing written to the store"), "{said}");
    assert_eq!(env.totals(&store), before);
    assert!(out.is_file());
}
