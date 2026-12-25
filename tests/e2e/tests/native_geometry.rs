//! Exercise the same inputs as browser/test/{routes,crossings}.test.js
//! through an installed Relate command, including its JSON run envelope.
use e2e::{fixture, workspace_root, Env};
use serde_json::{json, Value};

fn example(op: &str) -> String {
    let file = workspace_root()
        .join("examples/geometry")
        .join(format!("{op}.json"));
    format!("@{}", file.display())
}

fn analyze(env: &Env, op: &str, request: &str) -> Value {
    let report = env.run_checked(
        "geo-analyze",
        &env.store("geometry"),
        &["--operation", op, "--request", request],
    );
    assert_eq!(report["recorded"], false);
    assert_eq!(report["details"]["operation"], op);
    report["details"]["result"].clone()
}

#[test]
fn corridor_clips_base_and_line_measures_keep_original_edges() {
    let Some(env) = Env::new() else { return };
    env.install("geo-analyze");
    let polygon = analyze(&env, "corridor", &example("corridor"));
    assert_eq!(polygon["frame"], "WGS84");
    assert_eq!(polygon["type"], "MultiPolygon");
    env.install("overture-to-graph");
    let db = env.store("clipped");
    env.run_checked(
        "overture-to-graph",
        &db,
        &[
            &fixture("overture/regional/base"),
            "--theme",
            "base",
            "--type",
            "infrastructure",
            "--polygon",
            &polygon.to_string(),
        ],
    );
    assert_eq!(
        env.query(&db, "MATCH (i:Infrastructure) RETURN i.key AS k"),
        json!([{"k":"wall"}])
    );

    let cut = analyze(&env, "substring", &example("substring"));
    let mut request: Value =
        serde_json::from_str(include_str!("../../../examples/geometry/substring.json")).unwrap();
    request["start"] = json!(250);
    request["end"] = json!(750);
    request.as_object_mut().unwrap().remove("unit");
    assert_eq!(analyze(&env, "substring", &request.to_string()), cut);
    assert_eq!(cut["lengthM"], 500.);
    let part = &cut["parts"][0];
    assert_eq!(
        part["geometry"]["coordinates"],
        json!([[250., 0.], [500., 0.], [500., 0.], [750., 0.]])
    );
    assert_eq!(part["spans"][0]["segmentId"], "west");
    assert_eq!(part["spans"][1]["edge"], 2);
    assert_eq!(part["spans"][1]["segmentId"], "east");

    let hits = analyze(&env, "project", &example("project"));
    assert_eq!(hits[0]["status"], "ambiguous");
    assert_eq!(hits[0]["candidates"].as_array().unwrap().len(), 2);
    assert_eq!(hits[1]["status"], "unique");
    assert_eq!(hits[1]["candidates"][0]["segmentId"], "deck");
}

#[test]
fn overlay_windows_and_review_keep_repeat_visits_separate() {
    let Some(env) = Env::new() else { return };
    env.install("geo-analyze");
    let path = fixture("terrain/overlay.json");
    let mut input: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    let rows = analyze(&env, "overlay", &format!("@{path}"));
    let windows = analyze(
        &env,
        "overlay-windows",
        &json!({"input":input, "segments":1}).to_string(),
    );
    let windows = windows.as_array().unwrap();
    assert_eq!(windows.len(), 4);
    assert_eq!(windows[0]["rows"], json!([]));
    assert_eq!(windows[3]["complete"], true);
    let flat = windows
        .iter()
        .flat_map(|w| w["rows"].as_array().unwrap())
        .cloned()
        .collect();
    assert_eq!(rows, Value::Array(flat));
    assert_eq!(
        analyze(&env, "interior-metres", &json!({"rows":rows}).to_string()),
        60.
    );
    let inside: Vec<_> = rows
        .as_array()
        .unwrap()
        .iter()
        .filter(|r| r["target"] == "forest" && r["kind"] == "inside")
        .map(|r| json!([r["startM"], r["endM"]]))
        .collect();
    assert_eq!(json!(inside), json!([[10., 30.], [40., 80.]]));

    input["routes"][0]["geom"] = json!("LINESTRING(0 0,100 0,0 0)");
    input["targets"]
        .as_array_mut()
        .unwrap()
        .retain(|t| t["id"] == "river");
    let visits = analyze(&env, "overlay", &input.to_string());
    assert_eq!(visits.as_array().unwrap().len(), 2);
    assert_ne!(visits[0]["occurrence"], visits[1]["occurrence"]);
    let mut evidence: Value =
        serde_json::from_str(include_str!("../../../fixtures/terrain/crossing.json")).unwrap();
    for (i, visit) in visits.as_array().unwrap().iter().enumerate() {
        assert_eq!(visit["kind"], "crossing");
        evidence["occurrence"] = visit["occurrence"].clone();
        evidence["atM"] = visit["startM"].clone();
        evidence["lengthM"] = visit["lengthM"].clone();
        let review = analyze(&env, "assess-crossing", &evidence.to_string());
        assert_eq!(review["occurrence"], visit["occurrence"]);
        assert_eq!(review["topology"], "unknown");
        if i == 0 {
            assert_eq!(review["structures"], json!(["unknown", {"known":"bridge"}]));
            assert_eq!(review["vertical"], "secondAbove");
        } else {
            assert_eq!(review["applied"], json!([]));
            assert_eq!(review["vertical"], "unknown");
        }
    }
    assert_eq!(env.totals(&env.store("geometry")).relationships, 0);
}
