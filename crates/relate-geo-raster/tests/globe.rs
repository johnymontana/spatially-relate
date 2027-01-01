//! Cell areas and the edges of the chart on WGS 84 grids: the seam, the
//! poles and centres the grid does not store.
use relate_geo::Space;
use relate_geo_raster::{
    sample::Samples,
    stats::{Summary, Values},
    Band, Kind, Limits, Raster, Reader,
};
use serde_json::{json, Value};
use std::{
    f64::consts::PI,
    future::Future,
    task::{Context, Poll, Waker},
};

const WORLD: &str = "POLYGON((-180 -90,-90 -90,0 -90,90 -90,180 -90,180 0,180 90,\
    90 90,0 90,-90 90,-180 90,-180 0,-180 -90))";
const ELLIPSOID_M2: f64 = 510_065_621_724_089.;

// The array reader never suspends.
fn now<T>(f: impl Future<Output = T>) -> T {
    match std::pin::pin!(f).poll(&mut Context::from_waker(Waker::noop())) {
        Poll::Ready(result) => result,
        Poll::Pending => panic!("unexpected asynchronous I/O"),
    }
}
fn grid(affine: [f64; 6], pixel: &str, width: u32, height: u32) -> Band {
    serde_json::from_value(json!({
        "source": "model", "layer": "field", "kind": "continuous", "frame": "WGS84",
        "datum": "unknown", "units": "K", "affine": affine,
        "pixel": pixel, "width": width, "height": height,
    }))
    .unwrap()
}
// A value per column and row.
fn field(band: &Band, f: impl Fn(u32, u32) -> f64) -> Vec<f64> {
    (0..band.height)
        .flat_map(|row| (0..band.width).map(move |col| (col, row)))
        .map(|(col, row)| f(col, row))
        .collect()
}
fn open<'a>(band: &Band, data: &'a [f64]) -> Raster<impl Reader + 'a> {
    Raster::from_array(band.clone(), data, None, Limits::default()).unwrap()
}
fn nearest(band: &Band, data: &[f64], at: &[[f64; 2]]) -> Samples {
    let q = json!({"frame": band.frame, "points": at});
    now(open(band, data).points(serde_json::from_value(q).unwrap())).unwrap()
}
fn zone(band: &Band, data: &[f64], geometries: &[&str], options: Value) -> Summary {
    let mut q = json!({"frame": "WGS84", "zones": [{"id": "zone", "geometries": geometries}]});
    q.as_object_mut()
        .unwrap()
        .extend(options.as_object().unwrap().clone());
    now(open(band, data).zones(serde_json::from_value(q).unwrap()))
        .unwrap()
        .remove(0)
}
fn counts(s: &Summary) -> (u32, u32, u32) {
    (s.included, s.valid, s.outside)
}
fn rect(west: f64, south: f64, east: f64, north: f64) -> String {
    format!("POLYGON(({west} {south},{east} {south},{east} {north},{west} {north},{west} {south}))")
}

// The integral of f over the whole ellipsoid's strip between two
// parallels, by the midpoint rule in the sine of latitude s, where area
// grows as π b² ds / (1 - e² s²)² per half turn. Independent of the kernel.
fn strip(south: f64, north: f64, f: impl Fn(f64) -> f64) -> f64 {
    let (flattening, a) = (1. / 298.257223563, 6_378_137.);
    let (e2, b) = (flattening * (2. - flattening), a * (1. - flattening));
    let (low, high) = (south.to_radians().sin(), north.to_radians().sin());
    let n = 4000;
    let step = (high - low) / n as f64;
    (0..n)
        .map(|i| {
            let s = low + step * (i as f64 + 0.5);
            f(s) * 2. * PI * b * b * step / (1. - e2 * s * s).powi(2)
        })
        .sum()
}

#[test]
fn cell_areas_are_exact_between_parallels_at_every_width() {
    for (columns, rows) in [
        (1, 18),
        (2, 18),
        (3, 18),
        (4, 18),
        (8, 18),
        (72, 36),
        (360, 180),
    ] {
        let (dx, dy) = (360. / columns as f64, 180. / rows as f64);
        for pixel in ["corner", "center"] {
            // Samples on the poles add a row, whose cells are polar caps.
            let height = rows + u32::from(pixel == "center");
            let mut band = grid([dx, 0., -180., 0., -dy, 90.], pixel, columns, height);
            band.kind = Kind::Class;
            let data = field(&band, |_, row| row as f64);
            let all = zone(&band, &data, &[WORLD], json!({"weights": "area"}));
            assert_eq!(all.coverage, 1.);
            assert!((all.valid_area_m2 / ELLIPSOID_M2 - 1.).abs() < 1e-12);
            let Some(Values::Class {
                area_m2: Some(areas),
                ..
            }) = all.values
            else {
                panic!()
            };
            assert_eq!(areas.len(), height as usize);
            let shift = if pixel == "center" { 0.5 } else { 0. };
            for (row, area) in areas {
                let north = (90. - dy * (row as f64 - shift)).min(90.);
                let south = (90. - dy * (row as f64 + 1. - shift)).max(-90.);
                let exact = strip(south, north, |_| 1.);
                assert!((area / exact - 1.).abs() < 1e-6, "{columns} {row}");
            }
        }
    }
}

#[test]
fn small_cells_keep_their_precision_and_agree_with_the_polygon() {
    // Geodesic and parallel sides coincide as cells shrink.
    for (step, tolerance) in [(0.1, 1e-6), (1e-3, 1e-7), (1e-5, 1e-7)] {
        for lat in [0., 45., 80., -60.] {
            let band = grid([step, 0., 10., 0., -step, lat], "corner", 1, 1);
            let cell = rect(10., lat - step, 10. + step, lat);
            let area = zone(&band, &[1.], &[&cell], json!({})).valid_area_m2;
            let polygon = relate_geo::wkt_io::parse(&cell).unwrap();
            let geo::Geometry::Polygon(polygon) = polygon else {
                panic!()
            };
            let geodesic = Space::Geographic.area_m2(&polygon);
            assert!((area / geodesic - 1.).abs() < tolerance, "{step} {lat}");
        }
    }
}

#[test]
fn zonal_mean_columns_give_the_mean_over_the_surface() {
    // T = 288 - 40 sin²(lat) at the centre of one-degree rows.
    let warmth = |s: f64| 288. - 40. * s * s;
    let exact = strip(-90., 90., warmth) / ELLIPSOID_M2;
    for columns in [1, 2, 3, 4, 12, 360] {
        let band = grid(
            [360. / columns as f64, 0., -180., 0., -1., 90.],
            "corner",
            columns,
            180,
        );
        let data = field(&band, |_, row| {
            warmth((89.5 - row as f64).to_radians().sin())
        });
        let all = zone(
            &band,
            &data,
            &[WORLD],
            json!({"weights": "area", "minCoverage": 1}),
        );
        let Some(Values::Continuous {
            mean,
            median,
            max,
            std: Some(std),
            ..
        }) = all.values
        else {
            panic!("no values with {columns} columns")
        };
        // The rest, 0.00034, is the value taken at the centre of each row.
        assert!((mean - exact).abs() < 5e-4, "{columns}: {mean} {exact}");
        assert!(median < max && std > 10.);
        // The default statistics report the same area.
        let plain = zone(&band, &data, &[WORLD], json!({}));
        assert_eq!(plain.valid_area_m2, all.valid_area_m2);
    }
}

#[test]
fn a_grid_stored_by_longitude_has_the_areas_of_one_stored_by_latitude() {
    let warmth = |row: u32, dy: f64| {
        let lat = 90. - dy * (row as f64 + 0.5);
        288. - 40. * lat.to_radians().sin().powi(2)
    };
    for (columns, rows) in [(1, 180), (2, 180), (4, 180), (72, 36)] {
        let (dx, dy) = (360. / columns as f64, 180. / rows as f64);
        let by_row = grid([dx, 0., -180., 0., -dy, 90.], "corner", columns, rows);
        let by_column = grid([0., dx, -180., -dy, 0., 90.], "corner", rows, columns);
        let results = [
            (&by_row, field(&by_row, |_, row| warmth(row, dy))),
            (&by_column, field(&by_column, |col, _| warmth(col, dy))),
        ]
        .map(|(band, data)| {
            let all = zone(band, &data, &[WORLD], json!({"weights": "area"}));
            assert!((all.valid_area_m2 / ELLIPSOID_M2 - 1.).abs() < 1e-12);
            let Some(Values::Continuous { mean, .. }) = all.values else {
                panic!("no values with {columns} columns")
            };
            mean
        });
        assert!((results[0] - results[1]).abs() < 1e-9, "{results:?}");
    }
}

#[test]
fn cells_without_area_give_no_area_weighted_values() {
    // A residue of rotation makes this a skewed grid, measured corner to
    // corner. Its cells are a full turn wide, so the corners coincide.
    let mut band = grid([0., 360., -180., -10., 1e-17, 90.], "corner", 18, 1);
    let data = field(&band, |col, _| col as f64);
    let all = zone(&band, &data, &[WORLD], json!({"weights": "area"}));
    assert_eq!((all.included, all.valid, all.coverage), (18, 18, 0.));
    assert_eq!(all.included_area_m2, Some(0.));
    assert!(all.values.is_none());
    assert!(zone(&band, &data, &[WORLD], json!({})).values.is_some());
    // A series leaves such a slice without a value, and does not fail.
    let mut stack = serde_json::to_value(&band).unwrap();
    stack["axes"] = json!([{"name": "time", "units": "days", "values": [0, 1]}]);
    let stack: Band = serde_json::from_value(stack).unwrap();
    for (weights, valued) in [("area", false), ("equal", true)] {
        let q = json!({"frame": "WGS84", "weights": weights, "along": {"axis": "time"},
            "zones": [{"id": "zone", "geometries": [WORLD]}]});
        let twice = [data.clone(), data.clone()].concat();
        let series =
            now(open(&stack, &twice).zone_series(serde_json::from_value(q).unwrap())).unwrap();
        assert_eq!(
            (series.valid, series.valid_area_m2),
            (vec![18; 2], vec![0.; 2])
        );
        assert!(series.mean.iter().all(|mean| mean.is_finite() == valued));
    }
    band.kind = Kind::Class;
    let all = zone(&band, &data, &[WORLD], json!({"weights": "area"}));
    assert!(all.values.is_none());
}

#[test]
fn centres_on_a_missing_pole_row_count_as_outside() {
    let north = |south: f64| {
        format!(
            "POLYGON((-180 {south},-90 {south},0 {south},90 {south},180 {south},\
                180 90,90 90,0 90,-90 90,-180 90,-180 {south}))"
        )
    };
    for west in [0., -180., -179., -179.5] {
        // The same field with a row of no-data on each pole, and without.
        let full = grid([1., 0., west, 0., -1., 90.], "center", 360, 181);
        let missing = field(&full, |_, row| if row % 180 == 0 { f64::NAN } else { 5. });
        let short = grid([1., 0., west, 0., -1., 89.], "center", 360, 179);
        let data = vec![5.; 360 * 179];
        for south in [85., 88.5] {
            for weights in ["equal", "area"] {
                let q = json!({"weights": weights, "minCoverage": 0.9});
                let a = zone(&full, &missing, &[&north(south)], q.clone());
                let b = zone(&short, &data, &[&north(south)], q);
                assert_eq!((a.included, a.valid), (b.included, b.valid));
                assert_eq!((a.outside, b.outside), (0, 360));
                assert!((a.coverage / b.coverage - 1.).abs() < 1e-12);
                assert_eq!(a.values.is_some(), b.values.is_some());
            }
        }
        let all = zone(&short, &data, &[WORLD], json!({}));
        assert_eq!(counts(&all), (65160, 64440, 720));
        // No row lies beyond a pole.
        let short = grid([1., 0., west, 0., -1., 80.], "center", 360, 10);
        let all = zone(&short, &data[..3600], &[&north(75.5)], json!({}));
        assert_eq!(counts(&all), (15 * 360, 5 * 360, 10 * 360));
    }
    // Steps without an exact binary form still find the row on the pole.
    for n in [1800, 2040, 1690] {
        let step = 180. / n as f64;
        let short = grid([1., 0., 0., 0., -step, 90. - step], "center", 360, 9);
        let cap = north(90. - 9.5 * step);
        let all = zone(&short, &vec![1.; 3240], &[&cap], json!({}));
        assert_eq!(counts(&all), (3600, 3240, 360), "{n}");
    }
}

#[test]
fn centres_on_a_missing_antimeridian_column_count_once() {
    let pacific = "MULTIPOLYGON(((177 0,180 0,180 5,177 5,177 0)),\
        ((-180 0,-179.5 0,-179.5 5,-180 5,-180 0)))";
    let east = grid([1., 0., 160., 0., -1., 10.], "center", 20, 20);
    let data = vec![1.; 400];
    assert_eq!(
        counts(&zone(&east, &data, &[pacific], json!({}))),
        (12, 8, 4)
    );
    // The same column, stored as no-data.
    let wider = grid([1., 0., 160., 0., -1., 10.], "center", 21, 20);
    let masked = field(&wider, |col, _| if col == 20 { f64::NAN } else { 1. });
    assert_eq!(
        counts(&zone(&wider, &masked, &[pacific], json!({}))),
        (12, 8, 0)
    );
    // From the west the missing column is the one at -180°.
    let west = grid([1., 0., -179., 0., -1., 10.], "center", 20, 20);
    let wide = pacific.replace("-179.5", "-176.5");
    assert_eq!(
        counts(&zone(&west, &data, &[&wide], json!({}))),
        (24, 12, 12)
    );
    // Neither side meets the meridian: nothing to add.
    assert_eq!(
        counts(&zone(&east, &data, &[&rect(177., 0., 180., 5.)], json!({}))),
        (8, 8, 0)
    );
    // An excluded strip across the meridian takes the column out again.
    let q = json!({"frame": "WGS84", "zones": [{"id": "z", "geometries": [pacific],
        "exclude": ["MULTIPOLYGON(((179.5 0,180 0,180 5,179.5 5,179.5 0)),\
            ((-180 0,-179.5 0,-179.5 5,-180 5,-180 0)))"]}]});
    let cut = now(open(&east, &data).zones(serde_json::from_value(q).unwrap())).unwrap();
    assert_eq!(counts(&cut[0]), (8, 8, 0));
    // A column on both 180° and a pole is one centre, not two.
    let cap = "MULTIPOLYGON(((177 88.5,180 88.5,180 90,177 90,177 88.5)),\
        ((-180 88.5,-177 88.5,-177 90,-180 90,-180 88.5)))";
    let east = grid([1., 0., 160., 0., -1., 90.], "center", 20, 20);
    assert_eq!(counts(&zone(&east, &data, &[cap], json!({}))), (10, 4, 6));
}

#[test]
fn a_centre_on_the_antimeridian_counts_once_at_any_step() {
    // Rounding of a longitude near 180° grows past any fixed fraction of a
    // cell on fine grids. Centres lie k steps from ±180°, k from -8 to 8.
    for n in [
        1, 7, 60, 1200, 3600, 10_800, 36_000, 43_200, 50_000, 100_000, 108_000, 200_000, 360_000,
        500_000, 1_000_000,
    ] {
        let step = 1. / n as f64;
        let [west, east, south] = [180. - 8.5 * step, -180. + 8.5 * step, 10. - 1.5 * step];
        let strip = format!(
            "MULTIPOLYGON((({west} {south},180 {south},180 10,{west} 10,{west} {south})),\
                ((-180 {south},{east} {south},{east} 10,-180 10,-180 {south})))"
        );
        // The first of five columns. The last three grids store the one on
        // the meridian.
        for first in [
            -180. + step,
            -180. + 3. * step,
            180. - 5. * step,
            -180. - 5. * step,
            180. + step,
            -180.,
            180. - 4. * step,
            -180. - 2. * step,
        ] {
            let band = grid([step, 0., first, 0., -step, 10.], "center", 5, 5);
            let all = zone(&band, &[1.; 25], &[&strip], json!({}));
            assert_eq!(counts(&all), (17, 5, 12), "1/{n} {first}");
        }
    }
}

#[test]
fn members_that_meet_on_the_chart_edge_stay_apart() {
    let band = grid([1., 0., 0., 0., -1., 90.], "center", 360, 181);
    let data = vec![1.; 360 * 181];
    let [low_east, low_west] = [[177.5, 180.], [-180., -177.5]].map(|[w, e]| rect(w, -1.5, e, 0.));
    let [high_east, high_west] = [[177.5, 180.], [-180., -177.5]].map(|[w, e]| rect(w, 0., e, 1.5));
    let count = |zones: &[&String]| {
        let zones: Vec<_> = zones.iter().map(|z| z.as_str()).collect();
        zone(&band, &data, &zones, json!({})).included
    };
    assert_eq!(count(&[&low_east, &low_west]), 5);
    assert_eq!(count(&[&high_east, &high_west]), 5);
    // Row zero lies on the members' common edge, at 180° as elsewhere.
    assert_eq!(count(&[&low_east, &low_west, &high_east, &high_west]), 10);
    // One side in one piece does not join the two on the other.
    let tall_west = rect(-180., -1.5, -177.5, 1.5);
    assert_eq!(
        count(&[&low_east, &high_east, &tall_west]),
        2 * 2 + 3 * 2 + 2
    );
    // A third member over the gap closes it.
    let over = [[177.5, 180.], [-180., -177.5]].map(|[w, e]| rect(w, -0.5, e, 0.5));
    assert_eq!(
        count(&[&low_east, &low_west, &high_east, &high_west, &over[0], &over[1]]),
        15
    );
    // A vertex of one ring on the meridian is not an end.
    let east = "POLYGON((177.5 -1.5,180 -1.5,180 0,180 1.5,177.5 1.5,177.5 -1.5))".to_string();
    assert_eq!(count(&[&east, &tall_west]), 15);
    // Along a pole, one centre per row on the common edge at 12°.
    let caps = [rect(9.5, 88.5, 12., 90.), rect(12., 88.5, 14.5, 90.)];
    assert_eq!(count(&[&caps[0], &caps[1]]), 8);
    let cap = "POLYGON((9.5 88.5,14.5 88.5,14.5 90,12 90,9.5 90,9.5 88.5))".to_string();
    assert_eq!(count(&[&cap]), 10);
}

#[test]
fn the_cell_budget_counts_each_candidate_once() {
    let area = rect(-160., -30., -60., 30.);
    let data = vec![1.; 600_000];
    let mut usage = vec![];
    for west in [200., -160.] {
        let band = grid([0.1, 0., west, 0., -0.1, 30.], "corner", 1000, 600);
        let mut raster = open(&band, &data);
        let q = json!({"frame": "WGS84", "zones": [{"id": "zone", "geometries": [&area]}]});
        let all = now(raster.zones(serde_json::from_value(q).unwrap())).unwrap();
        assert_eq!(counts(&all[0]), (600_000, 600_000, 0));
        usage.push(raster.usage().cells);
    }
    assert_eq!(usage, [600_000; 2]);
    // Centres off the grid stay in the count, on both sides of it.
    let band = grid([1., 0., 200., 0., -1., 5.], "corner", 10, 10);
    let all = zone(
        &band,
        &[1.; 100],
        &[&rect(-170., -5., -140., 5.)],
        json!({}),
    );
    assert_eq!(counts(&all), (300, 100, 200));
}

#[test]
fn nearest_sampling_at_180_reads_the_column_at_minus_180() {
    for n in [360, 720, 1440, 2040, 4080, 7080] {
        let step = 360. / n as f64;
        let band = grid([step, 0., -180., 0., -0.5, 2.], "corner", n, 4);
        let data = field(&band, |col, _| col as f64);
        let inside = 180. - step / 4.;
        let samples = nearest(&band, &data, &[[180., 1.7], [-180., 1.7], [inside, 1.7]]);
        assert_eq!(samples.values, [0., 0., n as f64 - 1.].map(Some), "{n}");
    }
}

#[test]
fn nearest_sampling_of_one_column_or_row_stays_in_its_cell() {
    // These positions are one rounding error from the edge of the cell.
    let band = grid([0.1, 0., -0.09, 0., -1., 3.], "center", 1, 3);
    let samples = nearest(
        &band,
        &[10., 20., 30.],
        &[[-0.04, 3.], [-0.04, 1.], [-0.041, 3.]],
    );
    assert_eq!(samples.values, [10., 30., 10.].map(Some));
    let band = grid([-1., 0., 3., 0., 0.1, -0.09], "center", 3, 1);
    let samples = nearest(&band, &[10., 20., 30.], &[[3., -0.04], [1., -0.04]]);
    assert_eq!(samples.values, [10., 30.].map(Some));
}

#[test]
fn the_footprint_is_closed_up_to_a_pole() {
    for n in [1, 2, 4] {
        let step = 1. / n as f64;
        let band = grid(
            [step, 0., -180., 0., -step, 90.],
            "corner",
            360 * n,
            180 * n,
        );
        let data = field(&band, |_, row| row as f64);
        let at = [
            -90.,
            -89.99999999999999,
            -89.99999999999997,
            90.,
            89.99999999999999,
        ];
        let samples = nearest(&band, &data, &at.map(|lat| [0.5, lat]));
        let last = (180 * n - 1) as f64;
        assert_eq!(samples.values, [last, last, last, 0., 0.].map(Some));
    }
    // A single-precision step ends half a metre short of the south pole.
    let step = 0.45_f32 as f64;
    let band = grid([step, 0., 0., 0., -step, 90.], "corner", 800, 400);
    let data = field(&band, |_, row| row as f64);
    let samples = nearest(
        &band,
        &data,
        &[[1., -90.], [1., -89.999997], [1., -89.99999]],
    );
    assert_eq!(samples.values, [Some(399.); 3]);
    // A grid that stops short of a pole, or starts next to one, stays open.
    let band = grid([1., 0., 0., 0., -1., 90.], "corner", 10, 5);
    let data = vec![1.; 50];
    let samples = nearest(
        &band,
        &data,
        &[[1., 85.], [1., 84.999], [1., 85.001], [1., -90.]],
    );
    assert_eq!(samples.quality, [1, 1, 0, 1]);
}

#[test]
fn single_precision_steps_close_the_circle_up_to_160_000_columns() {
    let band = |width: u32, step: f64| {
        grid(
            [step, 0., -180., 0., -step, 90.],
            "corner",
            width,
            width / 2,
        )
    };
    for width in (2..=160_000).step_by(2) {
        let band = band(width, (360. / width as f64) as f32 as f64);
        band.validate().unwrap();
        assert!(band.full_circle(), "{width}");
    }
    // A three arc-second grid needs the step in double precision.
    let message = band(432_000, (1. / 1200_f64) as f32 as f64)
        .validate()
        .unwrap_err()
        .to_string();
    assert!(message.contains("360° / width"), "{message}");
    let exact = band(432_000, 1. / 1200.);
    exact.validate().unwrap();
    assert!(exact.full_circle());
}

#[test]
fn a_profile_passes_over_a_pole() {
    // Degrees of latitude per cell, so the line climbs to 90 and back.
    for (pixel, height) in [("center", 181), ("corner", 180)] {
        for west in [0., -180.] {
            let band = grid([1., 0., west, 0., -1., 90.], pixel, 360, height);
            let data = field(&band, |col, row| band.world(col as f64, row as f64).y);
            for sign in [1., -1.] {
                let lat = 85.25 * sign;
                // A pole has every longitude, so its vertex may have any.
                let q = json!({"frame": "WGS84",
                    "line": [[-60.5, lat], [30, 90. * sign], [119.5, lat]],
                    "stepM": 5000, "method": "bilinear"});
                let run =
                    now(open(&band, &data).profile(serde_json::from_value(q).unwrap())).unwrap();
                let length = run.length_m.unwrap();
                assert!((length / (2. * 4.75 * 111_690.) - 1.).abs() < 1e-3);
                assert_eq!((run.coverage, run.valid_metres[0]), (1., length));
                let mut highest: f64 = 0.;
                for i in 0..run.values.len() {
                    let (x, y) = (run.x[i].unwrap(), run.y[i].unwrap());
                    assert!((x + 60.5).abs() < 1e-6 || (x - 119.5).abs() < 1e-6 || y.abs() > 89.9);
                    // Half a cell next to the pole has no row beyond to blend with.
                    let limit = if pixel == "center" { 90. } else { 89.5 };
                    let value = run.values[i].unwrap() * sign;
                    assert!((value - (y * sign).min(limit)).abs() < 1e-9);
                    highest = highest.max(y * sign);
                }
                assert!(highest > 89.95);
            }
        }
    }
}

#[test]
fn stored_pole_rows_survive_rounding_of_the_step() {
    // The last row's centre falls a rounding error past the south pole.
    for step in [0.1_f32 as f64, 180. / 1690., 0.45_f32 as f64] {
        let height = (180. / step).round() as u32 + 1;
        let band = grid([1., 0., 0., 0., -step, 90.], "center", 360, height);
        let data = vec![1.; 360 * height as usize];
        let cap = format!(
            "POLYGON((-180 -90,-90 -90,0 -90,90 -90,180 -90,180 {0},90 {0},0 {0},-90 {0},-180 {0},-180 -90))",
            -90. + 1.5 * step
        );
        assert_eq!(
            counts(&zone(&band, &data, &[&cap], json!({}))),
            (720, 720, 0),
            "{step}"
        );
    }
}
