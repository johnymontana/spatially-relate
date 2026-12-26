//! Run the synthetic fork, island and recorded track from browser/test/routes.test.js
//! through the installed extension. Verify the graph even for failed requests.
use e2e::{fixture, workspace_root, Env};
use serde_json::{json, Value};

fn example(name: &str) -> String {
    let path = workspace_root().join("examples/routing").join(name);
    format!("@{}", path.display())
}

fn lab() -> Option<Env> {
    let env = Env::new()?;
    env.install("geo-route");
    env.query(
        &env.store("lab"),
        include_str!("../../../examples/routing/network.cypher"),
    );
    Some(env)
}

fn route(env: &Env, mode: &str, request: &str) -> Value {
    let r = env.run_checked(
        "geo-route",
        &env.store("lab"),
        &[
            "--mode",
            mode,
            "--request",
            request,
            "--profile",
            "drive",
            "--snap-mode",
            "edge",
            "--max-snap-m",
            "20",
            "--weight",
            "time",
            "--speed-mps",
            "10",
        ],
    );
    assert_eq!(r["status"], "complete");
    assert_eq!(r["recorded"], false);
    assert_eq!(r["details"]["mode"], mode);
    r["details"]["result"].clone()
}

#[test]
fn ordered_pins_and_closures_are_query_local() {
    let Some(env) = lab() else { return };
    let via = route(&env, "waypoints", &example("waypoints.json"));
    assert_eq!(via["cost"], 100.);
    assert_eq!(via["legs"][1]["cost"], 0.);
    assert_eq!(via["legs"][1]["geometry"]["type"], "Point");
    assert_eq!(via["legs"][0]["to"], via["legs"][1]["from"]);
    assert_eq!(
        via["geometry"]["coordinates"],
        json!([[0., 0.], [250., 0.], [1000., 0.]])
    );
    let request = r#"{"stops":[[250,4],[750,0]]}"#;
    let partial = route(&env, "waypoints", request);
    assert_eq!(partial["cost"], 50.);
    assert_eq!(partial["lengthM"], 500.);
    assert_eq!(partial["legs"][0]["from"]["approachM"], 4.);
    assert_eq!(partial["legs"][0]["segments"][0]["key"], "road/0/f");
    let custom = env.run_checked(
        "geo-route",
        &env.store("lab"),
        &[
            "--mode",
            "waypoints",
            "--request",
            request,
            "--profile",
            "drive",
            "--weight",
            "toll",
            "--snap-mode",
            "edge",
            "--prorate-custom",
        ],
    );
    assert_eq!(custom["details"]["result"]["cost"], 6.);
    let via_c = route(&env, "waypoints", r#"{"stops":["a","c","b"]}"#);
    assert_eq!(via_c["cost"], 160.);
    let unreachable = route(&env, "waypoints", r#"{"stops":["a","b","d"]}"#);
    assert_eq!(
        unreachable,
        json!({"ok":false,"leg":1,"stop":null,"reason":"unreachable"})
    );
    let unsnapped = route(&env, "waypoints", r#"{"stops":["a",[1500,0],"b"]}"#);
    assert_eq!(
        unsnapped,
        json!({"ok":false,"leg":0,"stop":1,"reason":"unsnapped"})
    );
    let closed = route(
        &env,
        "waypoints",
        r#"{"stops":["a","b"],"closed":[[500,0]]}"#,
    );
    assert_eq!(closed["cost"], 160.);
    let reverse = route(
        &env,
        "waypoints",
        r#"{"stops":["b","a"],"closed":[[500,0]]}"#,
    );
    assert_eq!(reverse["reason"], "unreachable");
    assert_eq!(route(&env, "waypoints", request), partial);
}

#[test]
fn bounded_alternatives_keep_mandatory_stops_and_unmodified_costs() {
    let Some(env) = lab() else { return };
    let choices = route(&env, "alternatives", &example("alternatives.json"));
    assert_eq!(choices["routes"].as_array().unwrap().len(), 2);
    assert_eq!(choices["routes"][0]["cost"], 100.);
    assert_eq!(choices["routes"][1]["cost"], 160.);
    assert_eq!(
        choices,
        route(&env, "alternatives", r#"{"stops":["a","b"]}"#)
    );
    let bounded = route(&env, "alternatives", r#"{"stops":["a","b"],"budget":1}"#);
    assert_eq!(bounded["reason"], "budget");
    assert_eq!(bounded["attempted"], 1);
    let via = route(&env, "alternatives", r#"{"stops":["a","c","b"],"count":1}"#);
    assert_eq!(via["routes"][0]["cost"], 160.);
    let closed = route(
        &env,
        "alternatives",
        r#"{"stops":["a","b"],"closed":[[500,0]]}"#,
    );
    assert_eq!(closed["routes"][0]["cost"], 160.);
}

#[test]
fn matching_preserves_boundaries_and_excludes_private_fields() {
    let Some(env) = lab() else { return };
    let result = route(&env, "match-track", &example("match-track.json"));
    assert!((result["lengthM"].as_f64().unwrap() - 150.).abs() < 1e-6);
    let part = &result["parts"][0];
    assert_eq!(
        part["gaps"],
        json!([{"index":2,"reason":"no-plausible-transition"}])
    );
    assert_eq!(part["intervals"][0]["segments"][0]["key"], "road/0/f");
    assert_eq!(part["samples"][1]["residualM"], 1.);
    let geo = json!({"type":"FeatureCollection","frame":"Lab","features":[
        {"type":"Feature","geometry":{"type":"MultiLineString","coordinates":[
            [[100,0,9999],[200,1]],[[800,1],[850,0]]]},"properties":{"contact":"private"}}
    ]});
    let request = json!({"track":geo, "headings":[[90,null],[null,90]]});
    let result = route(&env, "match-track", &request.to_string());
    assert_eq!(result["parts"].as_array().unwrap().len(), 2);
    assert_eq!(result["parts"][1]["intervals"][0]["start"], 0);
    assert!(!result.to_string().contains("private"));
    let path = env.path("feature.geojson");
    std::fs::write(&path, geo.to_string()).unwrap();
    let direct = route(&env, "match-track", &format!("@{}", path.display()));
    assert_eq!(direct, result);
}

#[test]
fn local_gpx_retains_each_segment_without_a_run_record() {
    let Some(env) = Env::new() else { return };
    let db = env.store("gps");
    env.install("osm-to-graph");
    env.install("geo-route");
    env.run_checked("osm-to-graph", &db, &[&fixture("osm/contract.osm.pbf")]);
    let inline =
        json!({"track":include_str!("../../../examples/routing/segments.gpx"),"radiusM":150});
    for request in [example("segments.gpx"), inline.to_string()] {
        let report = env.run_checked(
            "geo-route",
            &db,
            &["--mode", "match-track", "--request", &request],
        );
        assert_eq!(report["recorded"], false);
        assert!(!report.to_string().contains("private"));
        assert!(!report.to_string().contains("2025-06-12"));
        let parts = report["details"]["result"]["parts"].as_array().unwrap();
        assert_eq!(parts.len(), 2);
        for p in parts {
            assert_eq!(p["intervals"].as_array().unwrap().len(), 1);
        }
    }
}

#[test]
fn invalid_flags_and_traces_never_write_a_run_record() {
    let Some(env) = lab() else { return };
    let db = env.store("lab");
    for (mode, request, expected) in [
        ("pairs", r#"{"track":"secret"}"#, "does not apply"),
        ("match-track", r#"{"track":"@secret.gpx"}"#, "inline"),
        ("match-track", r#"{"track":"<secret>"}"#, "invalid GPX"),
        (
            "match-track",
            r#"{"track":{"type":"LineString","coordinates":[[10,0]]}}"#,
            "same frame",
        ),
        ("alternatives", r#"{"stops":["a","b"],"count":33}"#, "count"),
    ] {
        let output = env.run_raw(
            "geo-route",
            &db,
            &["--mode", mode, "--profile", "drive", "--request", request],
            &[],
        );
        let err = String::from_utf8_lossy(&output.stderr);
        assert!(!output.status.success() && err.contains(expected), "{err}");
        assert!(!err.contains("secret"), "{err}");
    }
    assert_eq!(env.count(&db, "MATCH (n:GeoImportRun) RETURN count(n)"), 0);
}

#[test]
fn route_diagnostics_identify_bounds_approach_and_one_way_failure() {
    let Some(env) = lab() else { return };
    let ask = |snap: &str, stops: &str| {
        env.run_checked(
            "geo-route",
            &env.store("lab"),
            &[
                "--mode",
                "waypoints",
                "--request",
                stops,
                "--profile",
                "drive",
                "--snap-mode",
                snap,
                "--network-revision",
                "yard-v2",
                "--coverage",
                "clipped",
                "--max-snap-m",
                "20",
            ],
        )
    };
    let request = r#"{"stops":[[100,0],[250,0]]}"#;
    let ends = ask("junction", request);
    let edges = ask("edge", request);
    let d = &ends["details"]["diagnostics"];
    assert_eq!(d["coverage"], "clipped");
    assert_eq!(d["revision"], "yard-v2");
    assert_eq!(d["snap"]["method"], "nearer-end");
    assert_eq!(d["network"]["weakComponents"], 2);
    assert_eq!(d["turnRestrictions"], "ignored");
    assert_eq!(d["approachM"], 250.);
    assert_eq!(ends["details"]["result"]["cost"], 0.);
    assert_eq!(edges["details"]["result"]["cost"], 150.);
    assert_eq!(edges["details"]["diagnostics"]["approachM"], 0.);
    let far = ask("edge", r#"{"stops":["a",[2500,0]]}"#);
    assert_eq!(far["details"]["diagnostics"]["outsideExtent"], 1);
    assert_eq!(far["details"]["diagnostics"]["outcome"], "unsnapped");
    let reverse = ask("edge", r#"{"stops":["e","d"]}"#);
    assert_eq!(reverse["details"]["diagnostics"]["outcome"], "unreachable");
    assert_eq!(reverse["details"]["result"]["leg"], 0);
    assert_eq!(
        ask("edge", r#"{"stops":["d","e"]}"#)["details"]["result"]["cost"],
        100.
    );
}
