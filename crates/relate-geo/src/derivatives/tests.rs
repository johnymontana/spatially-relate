use super::*;

fn feature(geom: &str) -> Value {
    json!({"id":"a","frame":"Lab","geom":geom})
}

#[test]
fn setbacks_preserve_holes_split_and_collapse() {
    let buffer = |geom: &str, radius: f64| {
        run(
            "buffer",
            json!({"features":[feature(geom)],"radiusM":radius}),
        )
        .unwrap()["results"][0]
            .clone()
    };
    let hole = "POLYGON((0 0,10 0,10 10,0 10,0 0),(4 4,4 6,6 6,6 4,4 4))";
    let result = buffer(hole, -1.);
    let part = &result["parts"][0];
    assert!(part["geom"].as_str().unwrap().contains("),("));
    assert!((part["areaM2"].as_f64().unwrap() - 48.8584).abs() < 0.01);
    assert_eq!(buffer(hole, -8.)["emptyReason"], "collapsed");
    let split = "POLYGON((0 0,4 0,4 1.5,8 1.5,8 0,12 0,12 4,8 4,8 2.5,4 2.5,4 4,0 4,0 0))";
    assert_eq!(buffer(split, -0.75)["parts"].as_array().unwrap().len(), 2);
}

#[test]
fn difference_preserves_mask_hole_as_an_island() {
    let mask = feature("POLYGON((0 0,10 0,10 10,0 10,0 0),(4 4,4 6,6 6,6 4,4 4))");
    let lot = feature("POLYGON((0 0,10 0,10 10,0 10,0 0))");
    let result = run("difference", json!({"features":[lot],"masks":[mask]})).unwrap();
    assert_eq!(result["results"][0]["parts"][0]["areaM2"], 4.);
}

#[test]
fn unsupported_requests_fail_as_a_unit() {
    let bad = feature("POLYGON((0 0,1 1,0 1,1 0,0 0))");
    let point = feature("POINT(1 2)");
    let world = json!({"id":"road","frame":"WGS84","geom":"LINESTRING(0 0,1 1)"});
    let polar = json!({"id":"pole","frame":"WGS84","geom":"POINT(0 85)"});
    for item in [
        bad,
        world.clone(),
        polar,
        feature("POINT EMPTY"),
        feature("POINT Z(0 0 1)"),
        feature("LINESTRING(0 0,0 0)"),
    ] {
        assert!(run("buffer", json!({"features":[item],"radiusM":1})).is_err());
    }
    for m in [-1., 0., 1001.] {
        assert!(run("buffer", json!({"features":[point],"radiusM":m})).is_err());
    }
    assert!(run("union", json!({"features":[point]})).is_err());
    assert!(run("clip", json!({"features":[point],"masks":[world]})).is_err());
    assert!(run("difference", json!({"features":[point]})).is_err());
    assert!(run("simplify", json!({"features":[point],"toleranceM":-1})).is_err());
    let huge = vec![point; 129];
    assert!(run("buffer", json!({"features":huge,"radiusM":1}))
        .unwrap_err()
        .to_string()
        .contains("128"));
}

#[test]
fn keep_shared_polygon_edges_and_preserve_line_direction() {
    let left = feature("POLYGON((0 0,1 0,1.01 1,1 2,0 2,0 0))");
    let mut right = feature("POLYGON((1 0,2 0,2 2,1 2,1.01 1,1 0))");
    right["id"] = json!("b");
    let result = run(
        "simplify",
        json!({"features":[left,right],"toleranceM":0.1}),
    )
    .unwrap();
    for row in result["results"].as_array().unwrap() {
        assert_eq!(
            row["display"]["retainedReason"],
            "shared-boundaries-preserved"
        );
        assert_eq!(row["parts"][0]["vertices"], 6);
    }
    let line = feature("LINESTRING(4 2,3 2.05,2 2)");
    let reduced = run("simplify", json!({"features":[line],"toleranceM":0.1})).unwrap();
    assert_eq!(
        reduced["results"][0]["parts"][0]["geom"],
        "LINESTRING(4 2,2 2)"
    );
    let protected = run(
        "simplify",
        json!({"features":[line],"toleranceM":1,"preserveShared":true}),
    )
    .unwrap();
    assert_eq!(protected["results"][0]["parts"][0]["vertices"], 3);
}

#[test]
fn clip_reverse_route_keeps_source_stations_and_rejects_cross_frame() {
    let line = feature("LINESTRING(12 5,-2 5)");
    let mut mask = feature("POLYGON((0 0,10 0,10 10,0 10,0 0),(4 4,4 6,6 6,6 4,4 4))");
    let result = run("clip", json!({"features":[line],"masks":[mask]})).unwrap();
    let parts = &result["results"][0]["parts"];
    assert_eq!(parts[0]["geom"], "LINESTRING(10 5,6 5)");
    assert_eq!(parts[1]["geom"], "LINESTRING(4 5,0 5)");
    assert_eq!(parts[1]["startM"], 8.);
    mask["frame"] = json!("Other");
    assert!(run("clip", json!({"features":[line],"masks":[mask]})).is_err());
}
