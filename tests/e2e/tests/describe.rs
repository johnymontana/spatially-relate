//! `geo-describe` against the real host: a read-only description that
//! must agree with the store and must not write to it.

use e2e::Env;

#[test]
fn describe_reports_labels_relationships_and_runs() {
    let Some(env) = Env::new() else {
        return;
    };
    env.install("geo-describe");
    env.install("geo-enrich");
    let store = env.store("describe");
    env.query(
        &store,
        "UNWIND range(0, 8) AS i \
         CREATE (p:Shop {key: 's' + toString(i), geomType: 'Point', srid: 4326}) \
         SET p.loc = point({longitude: -122.68 + (i / 3) * 0.001, latitude: 45.5 + (i % 3) * 0.001})",
    );
    env.query(&store, "CREATE (:Note {text: 'no geometry here'})");
    env.run_checked(
        "geo-enrich",
        &store,
        &["--from", "Shop", "--predicate", "knn", "--k", "1"],
    );

    let before = env.totals(&store);
    let d = env.run_checked("geo-describe", &store, &[]);
    assert_eq!(env.totals(&store), before, "describe writes nothing");
    assert_eq!(d["status"], "complete");
    assert_eq!(d["recorded"], false);

    let labels = d["details"]["labels"].as_array().unwrap();
    let shop = labels.iter().find(|l| l["label"] == "Shop").unwrap();
    assert_eq!(shop["nodes"], 9);
    assert_eq!(shop["followsConvention"], true);
    assert_eq!(shop["geometryTypes"][0]["geomType"], "Point");
    let extent = shop["extent"].as_array().unwrap();
    assert!(
        (extent[0].as_f64().unwrap() + 122.68).abs() < 1e-4,
        "{extent:?}"
    );
    assert!(
        (extent[3].as_f64().unwrap() - 45.502).abs() < 1e-4,
        "{extent:?}"
    );
    let note = labels.iter().find(|l| l["label"] == "Note").unwrap();
    assert_eq!(note["followsConvention"], false);
    assert!(
        labels.iter().all(|l| l["label"] != "GeoImportRun"),
        "run records are reported as runs, not as a data label"
    );

    let rels = d["details"]["relationships"].as_array().unwrap();
    assert_eq!(rels.len(), 1);
    assert_eq!(rels[0]["type"], "NEAR");
    assert_eq!(rels[0]["relationships"], 9);
    assert_eq!(
        rels[0]["relationships"].as_i64().unwrap(),
        env.count(&store, "MATCH ()-[r:NEAR]->() RETURN count(r) AS c")
    );

    let runs = d["details"]["runs"].as_array().unwrap();
    assert_eq!(runs.len(), 1);
    assert_eq!(runs[0]["tool"], "geo-enrich");
    assert_eq!(runs[0]["status"], "complete");

    // One label, with its properties.
    let one = env.run_checked("geo-describe", &store, &["--label", "Shop"]);
    let props = one["details"]["labels"][0]["properties"]
        .as_array()
        .unwrap();
    assert!(props.iter().any(|p| p == "loc") && props.iter().any(|p| p == "key"));
    // An unknown label is an error, not an empty success.
    let out = env.run_raw("geo-describe", &store, &["--label", "Nope"], &[]);
    assert!(!out.status.success());
}
