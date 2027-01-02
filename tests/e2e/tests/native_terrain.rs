//! Exercise the same requests as the browser comparison in
//! examples/terrain/native/compare.mjs through an installed Relate package.
use e2e::{workspace_root, Env};
use serde_json::json;

#[test]
fn raster_examples_are_read_only_and_return_the_browser_columns() {
    let Some(env) = Env::new() else { return };
    env.install("geo-analyze");
    let store = env.store("terrain");
    let before = env.totals(&store);
    let run = |operation: &str| {
        let path = workspace_root().join(format!("examples/terrain/native/{operation}.json"));
        let summary = env.run_json(
            "geo-analyze",
            &store,
            &[
                "--operation",
                operation,
                "--request",
                &format!("@{}", path.display()),
            ],
        );
        assert_eq!(summary["recorded"], false);
        assert_eq!(summary["details"]["operation"], operation);
        summary["details"]["result"].clone()
    };

    let points = run("points");
    assert_eq!(points["values"], json!([3.0, 8.0, 27.0]));
    assert_eq!(points["resolution"], json!([1.0, 1.0]));
    assert_eq!(points["band"]["datum"], "D");
    assert_eq!(points["usage"]["decodedBytes"], 200);

    let profile = run("profile");
    assert_eq!(profile["validMetres"], json!([4.0, 4.0, 4.0]));
    assert_eq!(
        &profile["values"].as_array().unwrap()[..3],
        &[2.0, 4.0, 6.0]
    );
    assert_eq!(
        &profile["offsetM"].as_array().unwrap()[..3],
        &[-1.0, 0.0, 1.0]
    );
    assert_eq!(profile["limits"]["cacheTiles"], 2);
    assert!(profile["usage"]["peakCacheBytes"].as_u64().unwrap() <= 64);

    let zones = run("zones");
    assert_eq!(zones["zones"][0]["valid"], 7);
    assert_eq!(zones["zones"][0]["coverage"], 0.875);
    assert_eq!(zones["zones"][0]["values"]["median"], 4.0);
    assert!(zones["zones"][2]["values"].is_null());

    let points = run("point-series");
    assert_eq!(points["coordinates"], json!([2000.0, 2001.0, 2004.0]));
    assert_eq!(
        points["values"],
        json!([10.0, 10.5, 12.0, 11.0, 12.5, null])
    );
    assert_eq!(points["selection"][0]["value"], 1000.0);
    let reduced = &points["reduced"];
    assert_eq!(reduced["count"], json!([3, 2]));
    assert!((reduced["trend"][0].as_f64().unwrap() - 0.5).abs() < 1e-12);
    assert!(reduced["trend"][1].is_null());
    // The middle slice of the first point is exactly on the threshold.
    assert_eq!(
        reduced["thresholds"],
        json!([
            {"greaterThan": 10.5, "passed": [1.0, null]},
            {"atLeast": 10.5, "passed": [2.0, null]},
        ])
    );

    let zones = run("zone-series");
    assert_eq!(zones["mean"], json!([10.5, 11.5, 12.0]));
    assert_eq!(zones["coverage"], json!([1.0, 1.0, 0.5]));
    assert_eq!(zones["reduced"]["sum"], json!([34.0]));
    assert_eq!(
        zones["reduced"]["thresholds"],
        json!([
            {"greaterThan": 11.0, "passed": [2.0]},
            {"atMost": 11.5, "passed": [2.0]},
        ])
    );

    let sight = run("visibility");
    assert_eq!(sight["rows"][0]["blocker"], "shed");
    assert_eq!(sight["rows"][2]["state"], "outOfView");
    assert_eq!(sight["rows"][3]["state"], "visible");
    assert_eq!(sight["windows"].as_array().unwrap().len(), 3);
    assert_eq!(sight["completeObstacles"], false);

    let horizon = run("horizon");
    assert_eq!(horizon["rows"][0]["state"], "blocked");
    assert_eq!(horizon["rows"][1]["minimumHeightM"], 6.);
    assert_eq!(horizon["rows"][2]["state"], "visible");
    assert_eq!(horizon["rows"][2]["crest"]["distanceM"], 2.);

    let surface = run("surface-from-height");
    assert_eq!(surface["values"], json!([3.0, null, 39.0]));
    assert_eq!(surface["valid"], json!([1, 0, 1]));
    assert_eq!(surface["sources"][1]["kind"], "height");

    let mut bad: serde_json::Value = serde_json::from_str(include_str!(
        "../../../examples/terrain/native/profile.json"
    ))
    .unwrap();
    bad["limits"]["maxCells"] = json!(2);
    let denied = env.run_raw(
        "geo-analyze",
        &store,
        &[
            "--operation",
            "profile",
            "--request",
            &bad.to_string(),
            "--json",
        ],
        &[],
    );
    assert!(!denied.status.success());
    assert!(
        String::from_utf8_lossy(&denied.stderr).contains("budget"),
        "{denied:?}"
    );
    assert_eq!(env.totals(&store), before);
}
