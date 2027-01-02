use relate_geo_raster::{
    horizon::{Horizon, HorizonQuery},
    visibility::State,
    Band, Limits, Raster,
};
use serde_json::{json, Value};
use std::{
    future::Future,
    task::{Context, Poll, Waker},
};

fn fixture() -> Value {
    serde_json::from_str(include_str!(
        "../../../examples/terrain/native/horizon.json"
    ))
    .unwrap()
}

fn run(f: &Value) -> relate_geo::Result<Horizon> {
    let data: Vec<f64> = serde_json::from_value(f["data"].clone()).unwrap();
    let band: Band = serde_json::from_value(f["band"].clone()).unwrap();
    let q: HorizonQuery = serde_json::from_value(f["input"].clone()).unwrap();
    let limits: Limits =
        serde_json::from_value(f.get("limits").cloned().unwrap_or(json!({}))).unwrap();
    let mut grid = Raster::from_array(band, &data, None, limits)?;
    let mut future = std::pin::pin!(grid.horizon(q));
    match future
        .as_mut()
        .poll(&mut Context::from_waker(Waker::noop()))
    {
        Poll::Ready(v) => v,
        _ => panic!("array reader suspended"),
    }
}

#[test]
fn wall_threshold_is_monotone_and_deck_is_absolute() {
    let mut f = fixture();
    f["input"]["stepM"] = json!(1000);
    let rows = run(&f).unwrap().rows;
    assert_eq!(
        rows.iter().map(|r| r.state).collect::<Vec<_>>(),
        [State::Blocked, State::Visible, State::Visible]
    );
    for (i, row) in rows.iter().enumerate() {
        assert_eq!(row.target_index, i);
        assert_eq!(row.minimum_height_m, Some(6.));
        assert_eq!(row.margin_m, Some(i as f64 - 1.));
        assert_eq!(row.min_clearance_m, Some((i as f64 - 1.) / 2.));
        assert_eq!(row.horizon_deg, Some(45.));
        let crest = row.crest.as_ref().unwrap();
        assert_eq!(crest.distance_m, 2.);
        assert_eq!(crest.point, [2., 2., 104.]);
    }
}

#[test]
fn hill_ring_includes_duplicate_north_and_a_clear_counterexample() {
    let mut f = fixture();
    f["data"] = json!(vec![100; 25]);
    f["data"][7] = json!(105);
    f["input"]["observers"][0]["deck"] = json!([2, 2, 100.5]);
    f["input"]["targets"] = json!([
        [2, 4, 103],
        [4, 2, 103],
        [2, 0, 103],
        [0, 2, 103],
        [2, 4, 103]
    ]);
    f["input"]["maxRays"] = json!(5);
    let rows = run(&f).unwrap().rows;
    for (row, azimuth) in rows.iter().zip([0., 90., 180., 270., 0.]) {
        assert_eq!(row.azimuth_deg, Some(azimuth));
        if azimuth == 0. {
            assert_eq!(row.state, State::Blocked);
            assert_eq!(row.crest.as_ref().unwrap().point, [2., 3., 105.]);
            assert_eq!(row.minimum_height_m, Some(8.));
        } else {
            assert_eq!(row.state, State::Visible);
            assert_eq!(row.minimum_height_m, Some(0.));
        }
    }
}

#[test]
fn curvature_drops_target_as_well_as_terrain() {
    let mut f = fixture();
    f["band"]["affine"] = json!([5000, 0, 0, 0, -5000, 20000]);
    f["data"] = json!(vec![100; 25]);
    f["input"]["stepM"] = json!(100.);
    f["input"]["targets"] = json!([[20000, 2, 102]]);
    assert_eq!(run(&f).unwrap().rows[0].state, State::Visible);
    f["input"]["curvatureCoefficient"] = json!(1.);
    let row = run(&f).unwrap().rows.pop().unwrap();
    assert_eq!(row.state, State::Blocked);
    let tangent_distance = (4_f64 * 6_378_137.).sqrt();
    let threshold = (20_000. - tangent_distance).powi(2) / (2. * 6_378_137.);
    assert!((row.crest.unwrap().distance_m - tangent_distance).abs() < 51.);
    assert!((row.minimum_height_m.unwrap() - threshold).abs() < 0.002);
}

#[test]
fn gaps_blocked_eye_and_incomplete_cover_cannot_clear() {
    let mut f = fixture();
    f["input"]["completeObstacles"] = json!(false);
    let partial = run(&f).unwrap();
    assert_eq!(partial.rows[0].state, State::Blocked);
    assert_eq!(partial.rows[2].state, State::Unknown);
    assert_eq!(partial.rows[2].reason, "partialModel");
    assert_eq!(partial.rows[2].minimum_height_m, Some(6.));
    f["input"]["completeObstacles"] = json!(true);
    f["input"]["canopyM"] = json!(3.);
    assert_eq!(run(&f).unwrap().rows[0].reason, "blockedEye");
    f["input"]["clearingM"] = json!(2.);
    let row = run(&f).unwrap().rows.pop().unwrap();
    assert_eq!(row.state, State::Blocked);
    assert_eq!(row.reason, "canopy");
    assert_eq!(row.minimum_height_m, Some(12.));
    f["band"]["noData"] = json!(-9999);
    for index in [10, 11, 12, 13, 14] {
        let mut gap = f.clone();
        gap["data"][index] = json!(-9999);
        let row = run(&gap).unwrap().rows.pop().unwrap();
        assert_eq!(row.state, State::Unknown);
        assert_eq!(row.reason, "terrainGap");
        assert!(row.minimum_height_m.is_none() && row.crest.is_none());
    }
    f["input"]["observers"][0]["deck"][2] = json!(98.);
    assert_eq!(run(&f).unwrap().rows[0].reason, "blockedEye");
}

#[test]
fn complete_observer_pages_match_the_full_order() {
    let mut f = fixture();
    f["input"]["observers"] = json!([
        {"deck":[0,2,100.5],"eyeHeightM":1.5},
        {"deck":[0,1,100.5],"eyeHeightM":1.5},
        {"deck":[0,0,100.5],"eyeHeightM":1.5}
    ]);
    f["input"]["maxRays"] = json!(9);
    let full = run(&f).unwrap();
    f["input"]["maxRays"] = json!(7);
    let mut first = run(&f).unwrap();
    assert_eq!(first.next_station, Some(2));
    assert!(!first.complete);
    f["input"]["offset"] = json!(first.next_station);
    let rest = run(&f).unwrap();
    assert!(rest.complete && rest.next_station.is_none());
    first.rows.extend(rest.rows);
    assert_eq!(json!(full.rows), json!(first.rows));
}

#[test]
fn incompatible_frames_bad_parameters_and_failed_budgets() {
    for (key, value) in [
        ("stepM", json!(0)),
        ("canopyM", json!(-1)),
        ("curvatureCoefficient", json!(-0.1)),
        ("frame", json!("elsewhere")),
        ("datum", json!("unknown")),
        ("offset", json!(2)),
        ("maxRays", json!(2)),
    ] {
        let mut f = fixture();
        f["input"][key] = value;
        assert!(run(&f).is_err(), "{key}");
    }
    let mut f = fixture();
    for limits in [json!({"maxBytes": 100}), json!({"maxCells": 8})] {
        f["limits"] = limits;
        assert!(run(&f).is_err());
    }
}
