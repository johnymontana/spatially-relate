//! Native counterpart of browser/test/regional.test.js.
use e2e::{fixture, Env};
use serde_json::{json, Value};

#[test]
fn base_layers_window_and_parts_refresh_by_key() {
    let Some(env) = Env::new() else {
        return;
    };
    let pkg = "overture-to-graph";
    env.install(pkg);
    let db = env.store("area");
    let base = fixture("overture/regional/base");
    for index in 0..3 {
        let report = env.run_checked(
            pkg,
            &db,
            &[
                &base,
                "--theme",
                "base",
                "--type",
                "water",
                "--type",
                "infrastructure",
                "--max-rows",
                "1",
                "--offset",
                &index.to_string(),
            ],
        );
        let next = if index < 2 {
            json!(index + 1)
        } else {
            Value::Null
        };
        assert_eq!(report["nextOffset"], next);
        assert_eq!(report["nodesCreated"], 1);
    }
    assert_eq!(
        env.count(&db, "MATCH (w:Water {class:'stream'}) RETURN count(w)"),
        1
    );
    assert_eq!(
        env.count(&db, "MATCH (i:Infrastructure) RETURN count(i)"),
        2
    );
    assert_eq!(env.count(&db, "MATCH (n:LandCover) RETURN count(n)"), 0);
    let buildings = fixture("overture/regional/buildings");
    let orphan = env.run_checked(
        pkg,
        &db,
        &[
            &buildings,
            "--theme",
            "buildings",
            "--type",
            "building_part",
        ],
    );
    assert_eq!(orphan["details"]["orphanParts"], 3);
    let loaded = env.run_checked(
        pkg,
        &db,
        &[&buildings, "--theme", "buildings", "--provenance"],
    );
    assert_eq!(loaded["details"]["orphanParts"], 1);
    let repeated = env.run_checked(
        pkg,
        &db,
        &[
            &buildings,
            "--theme",
            "buildings",
            "--type",
            "building",
            "--type",
            "building_part",
        ],
    );
    assert_eq!(repeated["relationshipsCreated"], 0);
    assert_eq!(
        env.count(
            &db,
            "MATCH (p:BuildingPart)-[:PART_OF]->(:Building {key:'bldg-00'}) RETURN count(p)"
        ),
        2
    );
    assert_eq!(
        env.count(
            &db,
            "MATCH (p:BuildingPart {key:'porch'}) WHERE p.minHeight=2.5 RETURN count(p)"
        ),
        1
    );
    let cut = env.store("cut");
    let partial = env.run_checked(
        pkg,
        &cut,
        &[
            &buildings,
            "--theme",
            "buildings",
            "--type",
            "building",
            "--type",
            "building_part",
            "--bbox",
            "-122.67997,45.52015,-122.67992,45.52025",
        ],
    );
    assert_eq!(partial["nodesCreated"], 2);
    assert_eq!(partial["relationshipsCreated"], 1);
    let revised = fixture("overture/regional/revised");
    env.run_checked(
        pkg,
        &db,
        &[&revised, "--theme", "buildings", "--provenance"],
    );
    assert_eq!(
        env.count(
            &db,
            "MATCH (b:Building {key:'bldg-00'}) WHERE b.sourceVersion=5 RETURN count(b)"
        ),
        1
    );
}

#[test]
fn projected_place_and_tagged_arcs_remain_auditable() {
    let Some(env) = Env::new() else {
        return;
    };
    for pkg in ["overture-to-graph", "osm-to-graph", "geo-describe"] {
        env.install(pkg);
    }
    let db = env.store("attributes");
    let places = fixture("overture/regional/places");
    let result = env.run_checked(
        "overture-to-graph",
        &db,
        &[
            &places,
            "--theme",
            "places",
            "--field",
            "names.primary",
            "--field",
            "taxonomy.primary",
            "--field",
            "operating_status",
            "--provenance",
        ],
    );
    assert_eq!(
        result["details"]["unavailableFields"]["place"]["operating_status"],
        1
    );
    let row = &env.query(&db, "MATCH (p:Place) RETURN properties(p) AS props")[0]["props"];
    assert_eq!(row["category"], "cafe");
    for col in ["email", "phone", "address", "operatingStatus"] {
        assert!(row.get(col).is_none());
    }
    let sources: Value = serde_json::from_str(row["sourcesJson"].as_str().unwrap()).unwrap();
    assert_eq!(sources[0]["dataset"], "A");
    assert_eq!(sources[1]["dataset"], "B");
    let streets = fixture("overture/regional/transportation");
    env.run_checked(
        "overture-to-graph",
        &db,
        &[&streets, "--theme", "transportation", "--intervals"],
    );
    let row = &env.query(
        &db,
        "MATCH ()-[r:SEGMENT {key:'seg-oak/0/r'}]->() RETURN r.geom AS geom, r.roadIntervals AS data",
    )[0];
    let data: Value = serde_json::from_str(row["data"].as_str().unwrap()).unwrap();
    assert_eq!(row["geom"], "LINESTRING(-122.679 45.521,-122.68 45.521)");
    assert_eq!(data["units"]["width"], "m");
    assert_eq!(data["fields"]["roadFlags"][0]["local"], json!([0.86, 0.88]));
    assert_eq!(data["fields"]["width"][0]["local"], json!([0.0, 0.25]));
    assert_eq!(data["fields"]["speed"][0]["applies"], false);
    let osm = fixture("osm/contract.osm.pbf");
    env.run_checked(
        "osm-to-graph",
        &db,
        &[
            &osm,
            "--way-tag",
            "width",
            "--way-tag",
            "surface",
            "--way-tag",
            "lanes:forward",
        ],
    );
    let tagged = "MATCH ()-[r:SEGMENT]->() WHERE r.osm_surface='cobblestone' AND r.osmForwardLanes=2 RETURN count(r)";
    assert_eq!(env.count(&db, tagged), 4);
    let before = env.count(&db, "MATCH (r:GeoImportRun) RETURN count(r)");
    let report = env.run_checked(
        "geo-describe",
        &db,
        &[
            "--rel-type",
            "SEGMENT",
            "--field",
            "width",
            "--field",
            "osm_surface",
            "--length-weighted",
        ],
    );
    assert!(!report["recorded"].as_bool().unwrap());
    let cover = &report["details"]["coverage"]["fields"];
    assert_eq!(cover["osm_surface"]["known"], 6);
    assert_eq!(cover["width"]["known"], 4);
    assert!(cover["width"]["knownM"].as_f64().unwrap() > 0.0);
    assert_eq!(
        env.count(&db, "MATCH (r:GeoImportRun) RETURN count(r)"),
        before
    );
}
