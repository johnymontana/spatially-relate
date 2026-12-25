//! Feature pages on a real command mount, including join fan-out and nulls.
use e2e::Env;
use serde_json::{json, Value};

#[test]
fn pages_preserve_unique_geometries_and_links_without_recording_inputs() {
    let Some(e) = Env::new() else { return };
    e.install("geo-analyze");
    let db = e.store("pages");
    e.query(&db, "CREATE (a:Part {key:'9007199254740993123', frame:'Lab', geom:'MULTIPOLYGON(((0 0,1 0,1 1,0 0)),((3 3,4 3,4 4,3 3)))', code:9007199254740993}), (b:Part {key:'b', frame:'Lab', geom:'POINT(1 2)', score:0}), (s:Section {key:'s'}), (t:Section {key:'t'}), (s)-[:NEAR {distanceM:5.0}]->(a), (t)-[:NEAR]->(a), (t)-[:NEAR]->(b)");
    let before = e.totals(&db);
    let page = |opts: &Value| {
        let report = e.run_json(
            "geo-analyze",
            &db,
            &[
                "--operation",
                "feature-page",
                "--request",
                &opts.to_string(),
            ],
        );
        assert_eq!(report["recorded"], false);
        assert_eq!(report["rowsSent"], 0);
        report["details"]["result"].clone()
    };
    let mut request = json!({"label":"Part","join":{"from":"Section","type":"NEAR"},"properties":["score","code"],"limit":1});
    let first = page(&request);
    assert_eq!(first["keys"], json!(["9007199254740993123"]));
    assert_eq!(first["next"], first["keys"][0]);
    assert_eq!(first["attributes"]["code"]["values"][0], "9007199254740993");
    assert_eq!(
        first["attributes"]["score"],
        json!({"valid":[0],"values":[0]})
    );
    assert_eq!(first["frame"], "Lab");
    assert_eq!(first["units"], "m");
    assert_eq!(first["types"], json!([6]));
    assert_eq!(first["ringOffsets"], json!([0, 4, 8]));
    assert_eq!(first["partOffsets"], json!([0, 1, 2]));
    assert_eq!(first["featureOffsets"], json!([0, 2]));
    assert_eq!(first["sources"], json!(["s", "t"]));
    assert_eq!(first["targets"], json!([0, 0]));
    assert_eq!(first["distanceM"], json!([5.0, null]));
    request["after"] = first["next"].clone();
    let next = page(&request);
    assert_eq!(next["next"], Value::Null);
    assert_eq!(next["keys"], json!(["b"]));
    assert_eq!(next["coordinates"], json!([1.0, 2.0]));
    assert_eq!(
        next["attributes"]["score"],
        json!({"valid":[1],"values":[0]})
    );
    let unjoined = page(&json!({"label":"Part"}));
    assert!(unjoined.get("sources").is_none());
    for (op, opts) in [
        ("feature-page", r#"{"label":"Part","limit":2049}"#),
        ("feature-page", r#"{"label":"A) DELETE a"}"#),
        ("unknown", "{}"),
        ("project", "[bad JSON"),
        ("points", "@missing.json"),
    ] {
        let out = e.run_raw(
            "geo-analyze",
            &db,
            &["--operation", op, "--request", opts, "--json"],
            &[],
        );
        assert!(!out.status.success(), "{op} {opts}");
    }
    assert_eq!(before, e.totals(&db));
}
