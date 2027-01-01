//! Stacks with known answers: every cell is a function of place plus a
//! function of the axis coordinate, so slices, means and trends have
//! closed forms.
use relate_geo_raster::{
    sample::{surface_from_height, Points},
    series::{
        PointColumns, PointSeries, Reduced, Threshold, ZoneColumns, ZoneSeries, MAX_THRESHOLDS,
    },
    stats::{Summary, Values},
    Band, Kind, Limits, Raster, Reader, Window,
};
use serde::de::DeserializeOwned;
use serde_json::{json, Value};
use std::{
    future::Future,
    task::{Context, Poll, Waker},
};

fn now<T>(f: impl Future<Output = T>) -> T {
    match std::pin::pin!(f).poll(&mut Context::from_waker(Waker::noop())) {
        Poll::Ready(result) => result,
        Poll::Pending => panic!("unexpected asynchronous I/O"),
    }
}
fn from<T: DeserializeOwned>(v: Value) -> T {
    serde_json::from_value(v).unwrap()
}

// Uneven days since 1850, which is where a naive slope loses its digits.
const DAYS: [f64; 6] = [54786.5, 54816., 54845.5, 54876., 54906.5, 54998.];
// Pressure decreases with height.
const LEVELS: [f64; 3] = [1000., 850., 500.];

/// A 10° global grid of cells with time and level axes.
fn stack() -> Band {
    from(json!({
        "source": "model", "layer": "ta", "kind": "continuous", "frame": "WGS84",
        "datum": "unknown", "units": "K", "affine": [10, 0, 0, 0, -10, 90],
        "pixel": "corner", "width": 36, "height": 18,
        "axes": [
            {"name": "time", "values": DAYS, "units": "days since 1850-01-01", "calendar": "noleap"},
            {"name": "level", "values": LEVELS, "units": "hPa"},
        ],
    }))
}
fn place(lon: f64, lat: f64) -> f64 {
    280. + 30. * lat.to_radians().cos() + lon / 100.
}
const SLOPE: f64 = 0.031;
fn at_time(day: f64) -> f64 {
    SLOPE * (day - DAYS[0])
}
fn field(band: &Band) -> Vec<f64> {
    let mut data = vec![];
    for day in DAYS {
        for level in LEVELS {
            for row in 0..band.height {
                for col in 0..band.width {
                    let p = band.world(col as f64, row as f64);
                    data.push(place(p.x, p.y) + at_time(day) - (1000. - level) / 10.);
                }
            }
        }
    }
    data
}
fn cell(band: &Band, t: usize, level: usize, row: usize, col: usize) -> usize {
    let (w, h) = (band.width as usize, band.height as usize);
    ((t * LEVELS.len() + level) * h + row) * w + col
}
fn small() -> Limits {
    Limits {
        tile_size: 7,
        cache_tiles: 1,
        ..Limits::default()
    }
}

const NORTH: &str = "POLYGON((0 0,90 0,180 0,180 90,90 90,0 90,0 0))";
const BOX: &str = "POLYGON((11 11,69 11,69 49,11 49,11 11))";
// 340° to 20° on this grid, across its seam.
const SEAM: &str = "POLYGON((-21 -31,21 -31,21 31,-21 31,-21 -31))";

fn zone_list() -> Value {
    json!([
        {"id": "north", "geometries": [NORTH]},
        {"id": "box", "geometries": [BOX], "exclude": ["POLYGON((20 20,40 20,40 40,20 40,20 20))"]},
        {"id": "seam", "geometries": [SEAM]},
        {"id": "tiny", "geometries": ["POLYGON((1 1,2 1,2 2,1 2,1 1))"]},
    ])
}
fn text(v: &impl serde::Serialize) -> String {
    serde_json::to_string(v).unwrap()
}
fn close(a: f64, b: f64) -> bool {
    (a - b).abs() <= 1e-9 * b.abs().max(1.)
}
fn points(r: &mut Raster<impl Reader>, q: Value) -> relate_geo::Result<PointColumns> {
    now(r.point_series(from::<PointSeries>(q)))
}
fn zones(r: &mut Raster<impl Reader>, q: Value) -> relate_geo::Result<ZoneColumns> {
    now(r.zone_series(from::<ZoneSeries>(q)))
}
fn error<T: std::fmt::Debug>(r: relate_geo::Result<T>) -> String {
    r.unwrap_err().to_string()
}

#[test]
fn a_point_series_has_the_closed_form_mean_and_trend() {
    let band = stack();
    let data = field(&band);
    let at = [[15., 45.], [-175., -85.], [123., 7.]];
    for method in ["nearest", "bilinear"] {
        let mut grid = Raster::from_array(band.clone(), &data, None, small()).unwrap();
        let out = points(
            &mut grid,
            json!({"frame": "WGS84", "points": at, "method": method,
                "select": {"level": {"value": 850}}, "along": {"axis": "time"},
                "reduce": {"statistics": ["mean", "min", "max", "sum", "trend"]}}),
        )
        .unwrap();
        assert_eq!((out.axis.as_str(), out.first_index), ("time", 0));
        assert_eq!(out.coordinates, DAYS);
        assert_eq!(out.coverage, [1.; 6]);
        assert_eq!(out.quality, [0; 18]);
        let selected = serde_json::to_value(grid.selection()).unwrap();
        assert_eq!(
            selected,
            json!([{"axis": "level", "index": 1, "value": 850.}])
        );

        // Each slice equals the same request for that slice alone.
        for t in 0..DAYS.len() {
            let mut one = Raster::from_array(band.clone(), &data, None, small()).unwrap();
            let q: Points = from(json!({"frame": "WGS84", "points": at, "method": method,
                "select": {"level": {"index": 1}, "time": {"index": t}}}));
            let single = now(one.points(q)).unwrap();
            for p in 0..at.len() {
                assert_eq!(single.values[p], Some(out.values[p * DAYS.len() + t]));
            }
        }
        if method == "nearest" {
            // [15, 45] is a cell centre.
            for (t, day) in DAYS.into_iter().enumerate() {
                assert!(close(out.values[t], place(15., 45.) + at_time(day) - 15.));
            }
        }
        let reduced = out.reduced.unwrap();
        assert_eq!((reduced.min_count, &reduced.count), (6, &vec![6; 3]));
        let warming = DAYS.map(at_time).iter().sum::<f64>() / 6.;
        for p in 0..at.len() {
            let first = out.values[p * DAYS.len()];
            let mean = reduced.mean.as_ref().unwrap()[p];
            assert!(close(mean, first + warming));
            assert!(close(reduced.sum.as_ref().unwrap()[p], 6. * mean));
            assert_eq!(reduced.min.as_ref().unwrap()[p], first);
            assert!(close(
                reduced.max.as_ref().unwrap()[p],
                first + at_time(DAYS[5])
            ));
            assert!((reduced.trend.as_ref().unwrap()[p] - SLOPE).abs() < 1e-12);
        }
    }
}

#[test]
fn a_zone_series_matches_one_zones_call_per_slice() {
    let band = stack();
    let data = field(&band);
    // Scattered gaps, a slice without data and a slice mostly without.
    let mut mask = vec![1_u8; data.len()];
    for (i, m) in mask.iter_mut().enumerate() {
        *m = u8::from(i % 11 != 3);
    }
    mask[cell(&band, 2, 0, 0, 0)..cell(&band, 3, 0, 0, 0)].fill(0);
    mask[cell(&band, 4, 0, 0, 0)..cell(&band, 4, 2, 15, 0)].fill(0);
    for weights in ["equal", "area"] {
        let q = json!({"frame": "WGS84", "zones": zone_list(), "weights": weights,
            "minCoverage": 0.5, "select": {"level": {"index": 2}}});
        let mut series = q.clone();
        series["along"] = json!({"axis": "time"});
        let mut previous: Option<Value> = None;
        for limits in [small(), Limits::default()] {
            let mut grid = Raster::from_array(band.clone(), &data, Some(&mask), limits).unwrap();
            let out = zones(&mut grid, series.clone()).unwrap();
            for t in 0..DAYS.len() {
                let mut single = q.clone();
                single["select"]["time"] = json!({"index": t});
                let mut one =
                    Raster::from_array(band.clone(), &data, Some(&mask), Limits::default())
                        .unwrap();
                let all: Vec<Summary> = now(one.zones(from(single))).unwrap();
                for (z, summary) in all.iter().enumerate() {
                    let i = z * DAYS.len() + t;
                    assert_eq!(out.zones[z].id, summary.id);
                    assert_eq!(out.zones[z].included, summary.included);
                    assert_eq!(out.zones[z].included_area_m2, summary.included_area_m2);
                    assert_eq!(out.valid[i], summary.valid);
                    assert_eq!(out.coverage[i], summary.coverage);
                    assert_eq!(out.valid_area_m2[i], summary.valid_area_m2);
                    match &summary.values {
                        None => assert!(out.mean[i].is_nan() && out.min[i].is_nan()),
                        Some(Values::Continuous { min, max, mean, .. }) => {
                            assert_eq!((out.min[i], out.max[i]), (*min, *max));
                            assert!((out.mean[i] / mean - 1.).abs() < 1e-13);
                        }
                        _ => panic!(),
                    }
                }
            }
            // The empty slice, and nothing at all in a subpixel zone.
            assert!(out.mean[2].is_nan() && out.valid[2] == 0);
            assert!(out.valid[18..].iter().all(|&v| v == 0));
            // Tiles and cache change the cost, never a bit of the result.
            let text = serde_json::to_value(&out).unwrap();
            if let Some(previous) = &previous {
                assert_eq!(&text, previous);
            }
            previous = Some(text);
        }
    }
}

#[test]
fn zone_reductions_have_closed_forms_and_use_area_weights() {
    let band = stack();
    let data = field(&band);
    let mut grid = Raster::from_array(band, &data, None, Limits::default()).unwrap();
    let out = zones(
        &mut grid,
        json!({"frame": "WGS84", "zones": zone_list(), "weights": "area",
            "select": {"level": {"value": 1000}}, "along": {"axis": "time"},
            "reduce": {"statistics": ["mean", "min", "max", "sum", "trend"]}}),
    )
    .unwrap();
    let reduced = out.reduced.unwrap();
    let warming = DAYS.map(at_time).iter().sum::<f64>() / 6.;
    assert_eq!(reduced.count, [6, 6, 6, 0]);
    for z in 0..3 {
        // The mean over the zone of the part that depends on place.
        let still = out.mean[z * 6];
        assert_eq!(out.coverage[z * 6], 1.);
        for (t, day) in DAYS.into_iter().enumerate() {
            assert!(close(out.mean[z * 6 + t], still + at_time(day)));
        }
        let of = |column: &Option<Vec<f64>>| column.as_ref().unwrap()[z];
        assert!(close(of(&reduced.mean), still + warming));
        assert!(close(of(&reduced.sum), 6. * (still + warming)));
        assert!((of(&reduced.trend) - SLOPE).abs() < 1e-12);
        assert_eq!(of(&reduced.min), out.mean[z * 6]);
        assert_eq!(of(&reduced.max), out.mean[z * 6 + 5]);
    }
    assert!(reduced.trend.unwrap()[3].is_nan());
    // Area weights pull the mean of a zone that reaches the pole to the
    // equator, where this field is warmer.
    let plain = zones(
        &mut grid,
        json!({"frame": "WGS84", "zones": zone_list(),
            "select": {"level": {"value": 1000}}, "along": {"axis": "time"}}),
    )
    .unwrap();
    assert!(out.mean[0] > plain.mean[0] + 1.);
    assert!(plain.reduced.is_none());
}

// Two cells in a local frame and three slices.
fn pair(values: [f64; 6]) -> (Band, Vec<f64>) {
    let band = from(json!({
        "source": "s", "layer": "l", "kind": "continuous", "frame": "yard",
        "datum": "unknown", "units": "mm", "affine": [1, 0, 0, 0, 1, 0],
        "pixel": "center", "width": 2, "height": 1,
        "axes": [{"name": "time", "values": [0, 1, 2], "units": "1"}],
    }));
    (band, values.to_vec())
}

#[test]
fn a_zone_reduction_averages_space_first() {
    let all = json!({"frame": "yard", "along": {"axis": "time"},
        "zones": [{"id": "both", "geometries": ["POLYGON((-1 -1,1.5 -1,1.5 1,-1 1,-1 -1))"]}],
        "reduce": {"statistics": ["mean", "min", "max"]}});
    let cells = json!({"frame": "yard", "along": {"axis": "time"}, "points": [[0, 0], [1, 0]],
        "reduce": {"statistics": ["mean", "min", "max"], "minCount": 1}});
    let average = |column: &Option<Vec<f64>>| {
        let v = column.as_ref().unwrap();
        v.iter().sum::<f64>() / v.len() as f64
    };

    // Without gaps the two orders of a mean agree. Those of a minimum do
    // not: the two cells are lowest at different times.
    let (band, data) = pair([0., 10., 4., 8., 8., 6.]);
    let mut grid = Raster::from_array(band, &data, None, Limits::default()).unwrap();
    let space = zones(&mut grid, all.clone()).unwrap().reduced.unwrap();
    let time = points(&mut grid, cells.clone()).unwrap().reduced.unwrap();
    assert_eq!(space.mean, Some(vec![6.]));
    assert_eq!(average(&time.mean), 6.);
    assert_eq!((space.min, average(&time.min)), (Some(vec![5.]), 3.));
    assert_eq!((space.max, average(&time.max)), (Some(vec![7.]), 9.));

    // The second cell has data once. Space first: slice means 0, 4 and 7.
    // Time first would average cell means 4 and 6.
    let (band, data) = pair([0., f64::NAN, 4., f64::NAN, 8., 6.]);
    let mut grid = Raster::from_array(band, &data, None, Limits::default()).unwrap();
    let out = zones(&mut grid, all.clone()).unwrap();
    assert_eq!(out.mean, [0., 4., 7.]);
    assert_eq!(out.coverage, [0.5, 0.5, 1.]);
    assert_eq!(out.reduced.unwrap().mean, Some(vec![11. / 3.]));
    let time = points(&mut grid, cells).unwrap().reduced.unwrap();
    assert_eq!(average(&time.mean), 5.);

    // A slice below minCoverage is missing from the reduction too.
    let mut strict = all;
    strict["minCoverage"] = json!(0.6);
    let out = zones(&mut grid, strict.clone()).unwrap();
    assert!(out.mean[0].is_nan() && out.mean[1].is_nan() && out.mean[2] == 7.);
    let reduced = out.reduced.unwrap();
    assert_eq!(reduced.count, [1]);
    assert!(reduced.mean.unwrap()[0].is_nan());
    strict["reduce"]["minCount"] = json!(1);
    let reduced = zones(&mut grid, strict).unwrap().reduced.unwrap();
    assert_eq!(reduced.mean, Some(vec![7.]));
}

#[test]
fn missing_slices_count_against_a_minimum() {
    let band = stack();
    let data = field(&band);
    let mut mask = vec![1_u8; data.len()];
    // The cell at 15°E 45°N has no data at 2 of 6 times, the one at 25°E
    // has data once.
    for t in [1, 4] {
        mask[cell(&band, t, 0, 4, 1)] = 0;
    }
    for t in 1..6 {
        mask[cell(&band, t, 0, 4, 2)] = 0;
    }
    let mut grid = Raster::from_array(band, &data, Some(&mask), small()).unwrap();
    let mut q = json!({"frame": "WGS84", "points": [[15, 45], [25, 45], [35, 45]],
        "select": {"level": {"index": 0}}, "along": {"axis": "time"},
        "reduce": {"statistics": ["mean", "sum", "trend"]}});
    let out = points(&mut grid, q.clone()).unwrap();
    assert_eq!(out.quality[..6], [0, 2, 0, 0, 2, 0]);
    assert!(out.values[1].is_nan());
    let share = |n: f64| n / 3.;
    assert_eq!(
        out.coverage,
        [1., share(1.), share(2.), share(2.), share(1.), share(2.)]
    );
    // By default one missing slice makes the result missing.
    let reduced = out.reduced.unwrap();
    assert_eq!(reduced.count, [4, 1, 6]);
    for column in [&reduced.mean, &reduced.sum, &reduced.trend] {
        let v = column.as_ref().unwrap();
        assert!(v[0].is_nan() && v[1].is_nan() && v[2].is_finite());
    }

    q["reduce"]["minCount"] = json!(1);
    let out = points(&mut grid, q.clone()).unwrap();
    let reduced = out.reduced.unwrap();
    let valid: Vec<_> = (0..6).filter(|t| ![1, 4].contains(t)).collect();
    let sum: f64 = valid.iter().map(|&t| out.values[t]).sum();
    // The sum adds the valid slices and does not fill the gaps.
    assert!(close(reduced.sum.unwrap()[0], sum));
    assert!(close(reduced.mean.unwrap()[0], sum / 4.));
    let trend = reduced.trend.unwrap();
    assert!((trend[0] - SLOPE).abs() < 1e-12);
    // One slice has a mean and no slope.
    assert!(trend[1].is_nan());

    for bad in [json!(0), json!(7)] {
        q["reduce"]["minCount"] = bad;
        assert!(error(points(&mut grid, q.clone())).contains("minCount"));
    }
    q["reduce"] = json!({"statistics": []});
    assert!(error(points(&mut grid, q)).contains("statistics"));
}

#[test]
fn trends_equal_the_textbook_slope_and_a_position_outside_stays_missing() {
    let band = stack();
    // No linear part: a slope only least squares gives.
    let mut data = field(&band);
    for (i, v) in data.iter_mut().enumerate() {
        *v += ((i * 7919) % 101) as f64 / 10.;
    }
    let mut half = band.clone();
    half.width = 18;
    let cut: Vec<f64> = data.chunks(36).flat_map(|row| row[..18].to_vec()).collect();
    let mut grid = Raster::from_array(half, &cut, None, small()).unwrap();
    let out = points(
        &mut grid,
        json!({"frame": "WGS84", "points": [[95, 5], [-95, 5]], "select": {"level": {"index": 2}},
            "along": {"axis": "time", "indices": [1, 4]},
            "reduce": {"statistics": ["trend"], "minCount": 2}}),
    )
    .unwrap();
    assert_eq!((out.first_index, out.coordinates.len()), (1, 4));
    assert_eq!(out.quality, [0, 0, 0, 0, 1, 1, 1, 1]);
    assert_eq!(out.coverage, [0.5; 4]);
    let (x, y) = (&DAYS[1..5], &out.values[..4]);
    let mean = |v: &[f64]| v.iter().sum::<f64>() / 4.;
    let (mx, my) = (mean(x), mean(y));
    let xy: f64 = x.iter().zip(y).map(|(x, y)| (x - mx) * (y - my)).sum();
    let xx: f64 = x.iter().map(|x| (x - mx).powi(2)).sum();
    let trend = out.reduced.unwrap().trend.unwrap();
    assert!((trend[0] - xy / xx).abs() < 1e-12);
    assert!(trend[1].is_nan());
}

#[test]
fn slices_are_selected_by_index_or_coordinate() {
    let band = stack();
    let data = field(&band);
    let mut grid = Raster::from_array(band, &data, None, Limits::default()).unwrap();
    let mut pick = |time: Value, level: Value| {
        let q: Points = from(json!({"frame": "WGS84", "points": [[15, 45]],
            "select": {"time": time, "level": level}}));
        now(grid.points(q)).map(|_| {
            let s = grid.selection();
            [s[0].index, s[1].index]
        })
    };
    let first = json!({"index": 0});
    let near = |v: f64| json!({"value": v, "match": "nearest"});
    assert_eq!(pick(json!({"index": 5}), first.clone()).unwrap(), [5, 0]);
    assert_eq!(pick(json!({"value": 54816}), near(600.)).unwrap(), [1, 2]);
    // Halfway between two coordinates the higher index wins, in either
    // direction of the axis.
    assert_eq!(
        pick(near((DAYS[0] + DAYS[1]) / 2.), near(925.)).unwrap(),
        [1, 1]
    );
    assert_eq!(pick(near(DAYS[5]), near(1000.)).unwrap(), [5, 0]);
    // Exact is the default, and nearest does not reach past the ends.
    for (bad, message) in [
        (json!({"value": 54816.25}), "match nearest"),
        (near(DAYS[5] + 0.25), "out of range"),
        (near(0.), "out of range"),
        (json!({"index": 6}), "out of range"),
        (json!({}), "by index, or by value"),
        (json!({"index": 1, "value": 54816}), "by index, or by value"),
        (
            json!({"index": 1, "match": "nearest"}),
            "by index, or by value",
        ),
    ] {
        let why = error(pick(bad, first.clone()));
        assert!(why.contains(message) && why.contains("time"), "{why}");
    }

    let mut ask = |select: Value, along: Value| {
        points(
            &mut grid,
            json!({"frame": "WGS84", "points": [[15, 45]], "select": select, "along": along}),
        )
        .map(|out| (out.first_index, out.coordinates))
    };
    let level = json!({"level": {"index": 0}});
    let time = |along: Value| {
        let mut all = json!({"axis": "time"});
        all.as_object_mut()
            .unwrap()
            .extend(along.as_object().unwrap().clone());
        all
    };
    // A range is a closed interval of coordinates and may pass the ends.
    assert_eq!(
        ask(level.clone(), time(json!({"range": [54816, 54876]}))).unwrap(),
        (1, DAYS[1..4].to_vec())
    );
    assert_eq!(
        ask(level.clone(), time(json!({"range": [54900, 1e9]}))).unwrap(),
        (4, DAYS[4..].to_vec())
    );
    // On a decreasing axis the slices keep the order of the axis.
    assert_eq!(
        ask(
            json!({"time": {"index": 0}}),
            json!({"axis": "level", "range": [800, 1000]})
        )
        .unwrap(),
        (0, vec![1000., 850.])
    );
    for (select, along, message) in [
        (
            level.clone(),
            time(json!({"range": [54817, 54818]})),
            "no slice",
        ),
        (level.clone(), time(json!({"range": [2, 1]})), "low, high"),
        (level.clone(), time(json!({"indices": [3, 2]})), "low, high"),
        (level.clone(), time(json!({"indices": [0, 6]})), "low, high"),
        (
            level.clone(),
            time(json!({"indices": [0, 1], "range": [0, 1e9]})),
            "low, high",
        ),
        (json!({}), time(json!({})), "along axis level"),
        (
            json!({"level": {"index": 0}, "time": {"index": 0}}),
            time(json!({})),
            "both",
        ),
        (
            level.clone(),
            json!({"axis": "scenario"}),
            "no axis scenario",
        ),
        (
            json!({"depth": {"index": 0}}),
            time(json!({})),
            "no axis depth",
        ),
    ] {
        let why = error(ask(select, along));
        assert!(why.contains(message), "{why}");
    }
}

struct Counted<'a> {
    band: &'a Band,
    data: &'a [f64],
    windows: Vec<Window>,
}
impl Reader for Counted<'_> {
    async fn read(&mut self, w: Window) -> relate_geo::Result<Vec<f64>> {
        self.windows.push(w);
        let [t, level, rest @ ..] = w.index.map(|i| i as usize);
        assert_eq!(rest, [0, 0]);
        let row = |y: u32| cell(self.band, t, level, y as usize, w.x as usize);
        Ok((w.y..w.y + w.height)
            .flat_map(|y| &self.data[row(y)..row(y) + w.width as usize])
            .copied()
            .collect())
    }
}

#[test]
fn budgets_count_every_slice_and_a_tile_is_read_once_per_slice() {
    let band = stack();
    let data = field(&band);
    let open = |limits| {
        let reader = Counted {
            band: &band,
            data: &data,
            windows: vec![],
        };
        Raster::new(band.clone(), reader, limits).unwrap()
    };
    // The whole grid is 6 by 3 tiles of 7, and one tile is resident.
    let world = "POLYGON((-180 -90,-90 -90,0 -90,90 -90,180 -90,180 90,90 90,0 90,-90 90,-180 90,-180 -90))";
    let q = json!({"frame": "WGS84", "zones": [{"id": "all", "geometries": [world]},
            {"id": "none", "geometries": ["POLYGON((1 1,2 1,2 2,1 2,1 1))"]}],
        "select": {"level": {"index": 1}}, "along": {"axis": "time", "indices": [2, 4]}});
    let mut grid = open(small());
    let out = zones(&mut grid, q.clone()).unwrap();
    assert_eq!(out.valid, [648, 648, 648, 0, 0, 0]);
    let usage = grid.usage().clone();
    assert_eq!(usage.reads, 18 * 3);
    assert_eq!(usage.decoded_bytes, 648 * 8 * 3);
    assert_eq!(usage.peak_cache_bytes, 49 * 8);
    // Candidates once, included cells per slice, one per empty zone slice.
    let candidates = usage.cells - 3 * 649;
    assert!((648..1400).contains(&candidates), "{candidates}");

    // One cell short: refused before the first read.
    let mut grid = open(Limits {
        max_cells: usage.cells - 1,
        ..small()
    });
    assert!(error(zones(&mut grid, q.clone())).contains("cell budget"));
    assert_eq!(grid.usage().reads, 0);
    // One byte short: the read that would pass the budget never happens.
    let mut grid = open(Limits {
        max_bytes: usage.decoded_bytes - 1,
        ..small()
    });
    assert!(error(zones(&mut grid, q)).contains("byte budget"));
    assert_eq!(grid.usage().reads, 18 * 3 - 1);

    // Points far apart, in an order that hops between tiles.
    let hops: Vec<_> = (0..40)
        .map(|i| {
            [
                ((i * 97) % 360) as f64 - 180.,
                ((i * 53) % 170) as f64 - 85.,
            ]
        })
        .collect();
    let q = json!({"frame": "WGS84", "points": hops, "select": {"level": {"index": 1}},
        "along": {"axis": "time"}});
    let mut grid = open(small());
    points(&mut grid, q.clone()).unwrap();
    assert_eq!(grid.usage().cells, 40 * 6);
    assert!(grid.usage().reads <= 18 * 6);
    let mut grid = open(Limits {
        max_cells: 239,
        ..small()
    });
    assert!(error(points(&mut grid, q)).contains("cell budget"));
    assert_eq!(grid.usage().reads, 0);
}

#[test]
fn points_on_a_pole_share_the_tiles_of_the_last_row() {
    // The height is a multiple of the tile size, so the row that a pole's
    // edge nominally falls in would start another row of tiles.
    let north_up = stack();
    let mut south_up = stack();
    south_up.affine = [10., 0., 0., 0., 10., -90.];
    for band in [north_up, south_up] {
        let data = field(&band);
        for pole in [90_f64, -90.] {
            // The pole and the centre of its row, on every meridian.
            let at: Vec<_> = (0..36)
                .flat_map(|i| [5., 0.].map(|d| [i as f64 * 10. - 175., pole - pole.signum() * d]))
                .collect();
            for method in ["nearest", "bilinear"] {
                let reader = Counted {
                    band: &band,
                    data: &data,
                    windows: vec![],
                };
                // The budget holds each tile of the row once per slice.
                let limits = Limits {
                    tile_size: 6,
                    cache_tiles: 1,
                    max_bytes: 6 * 6 * (36 * 8),
                    ..Limits::default()
                };
                let mut grid = Raster::new(band.clone(), reader, limits).unwrap();
                let q = json!({"frame": "WGS84", "points": at, "method": method,
                    "select": {"level": {"index": 0}}, "along": {"axis": "time"}});
                let out = points(&mut grid, q).unwrap();
                assert_eq!(grid.usage().reads, 6 * 6, "{method} at {pole}");
                assert_eq!(out.coverage, [1.; 6]);
                // The pole takes the value of the row's centre.
                for pair in out.values.chunks(2 * DAYS.len()) {
                    assert_eq!(pair[..DAYS.len()], pair[DAYS.len()..]);
                }
            }
        }
    }
}

#[test]
fn a_cached_tile_belongs_to_its_slice() {
    let band = stack();
    let data = field(&band);
    let reader = Counted {
        band: &band,
        data: &data,
        windows: vec![],
    };
    let mut grid = Raster::new(band.clone(), reader, Limits::default()).unwrap();
    let mut read = |t: usize| {
        let q: Points = from(json!({"frame": "WGS84", "points": [[15, 45]],
            "select": {"time": {"index": t}, "level": {"index": 0}}}));
        let value = now(grid.points(q)).unwrap().values[0].unwrap();
        (value, grid.usage().reads)
    };
    let of = |t| data[cell(&band, t, 0, 4, 1)];
    assert_eq!(read(0), (of(0), 1));
    assert_eq!(read(3), (of(3), 2));
    assert_eq!(read(0), (of(0), 2));
}

#[test]
fn a_reduction_can_leave_out_the_series() {
    let band = stack();
    let data = field(&band);
    let mut grid = Raster::from_array(band, &data, None, Limits::default()).unwrap();
    let mut q = json!({"frame": "WGS84", "points": [[15, 45], [95, 5]],
        "select": {"level": {"index": 0}}, "along": {"axis": "time"},
        "reduce": {"statistics": ["mean", "trend"]}});
    let full = points(&mut grid, q.clone()).unwrap();
    q["series"] = json!(false);
    let short = points(&mut grid, q.clone()).unwrap();
    assert!(short.values.is_empty() && short.quality.is_empty());
    assert_eq!(short.coverage, full.coverage);
    let (a, b) = (full.reduced.unwrap(), short.reduced.unwrap());
    assert_eq!((a.count, a.mean, a.trend), (b.count, b.mean, b.trend));
    assert!(a.min.is_none() && a.max.is_none() && a.sum.is_none());
    q.as_object_mut().unwrap().remove("reduce");
    assert!(error(points(&mut grid, q)).contains("reduce"));
}

#[test]
fn axes_are_validated_and_absent_from_a_plain_band() {
    let text = serde_json::to_value(stack()).unwrap();
    assert_eq!(text["axes"][0]["calendar"], "noleap");
    assert!(text["axes"][1].get("calendar").is_none());
    let axis = |v: Value| json!({"name": "time", "values": v, "units": "1"});
    for axes in [
        json!([axis(json!([]))]),
        json!([axis(json!([1, 1]))]),
        json!([axis(json!([1, 3, 2]))]),
        json!([axis(json!([1])), axis(json!([1]))]),
        json!([{"name": " ", "values": [1], "units": "1"}]),
        json!([{"name": "time", "values": [1], "units": ""}]),
        json!([{"name": "time", "values": [1], "units": "d", "calendar": ""}]),
        (0..5)
            .map(|i| json!({"name": i.to_string(), "values": [1], "units": "1"}))
            .collect(),
    ] {
        let mut band = stack();
        band.axes = from(axes.clone());
        assert!(band.validate().is_err(), "{axes}");
    }
    let mut band = stack();
    let data = field(&band);
    assert!(Raster::from_array(band.clone(), &data[1..], None, Limits::default()).is_err());

    // An axis of one slice needs no selector.
    band.axes.remove(0);
    band.axes[0].values.truncate(1);
    let cells = &data[..648];
    let mut one = Raster::from_array(band.clone(), cells, None, Limits::default()).unwrap();
    let plain: Value = json!({"frame": "WGS84", "points": [[15, 45]]});
    let value = now(one.points(from(plain.clone()))).unwrap().values;
    assert_eq!(value, [Some(data[cell(&stack(), 0, 0, 4, 1)])]);
    assert_eq!(one.selection()[0].value, 1000.);

    // Without axes nothing new appears, and there is nothing to run along.
    band.axes.clear();
    let text = serde_json::to_value(&band).unwrap();
    assert!(text.get("axes").is_none());
    let mut flat = Raster::from_array(band, cells, None, Limits::default()).unwrap();
    assert_eq!(now(flat.points(from(plain.clone()))).unwrap().values, value);
    assert!(flat.selection().is_empty());
    let mut q = plain;
    q["along"] = json!({"axis": "time"});
    assert!(error(points(&mut flat, q)).contains("no axis time"));
}

#[test]
fn class_codes_have_a_point_series_and_no_reduction() {
    let (mut band, data) = pair([1., 2., 1., 3., 4., 3.]);
    band.kind = Kind::Class;
    let mut grid = Raster::from_array(band, &data, None, Limits::default()).unwrap();
    let mut q = json!({"frame": "yard", "points": [[1, 0], [0, 0]], "along": {"axis": "time"}});
    let out = points(&mut grid, q.clone()).unwrap();
    assert_eq!(out.values, [2., 3., 3., 1., 1., 4.]);
    q["reduce"] = json!({"statistics": ["max"]});
    assert!(error(points(&mut grid, q)).contains("class codes"));
    let q = json!({"frame": "yard", "along": {"axis": "time"}, "zones": []});
    assert!(error(zones(&mut grid, q)).contains("class codes"));
}

#[test]
fn an_overflow_is_an_error_and_not_a_missing_value() {
    let (band, data) = pair([1e308, 1e308, 1e308, 0., 0., 0.]);
    let mut grid = Raster::from_array(band, &data, None, Limits::default()).unwrap();
    let q = json!({"frame": "yard", "points": [[0, 0]], "along": {"axis": "time"},
        "reduce": {"statistics": ["sum"]}});
    assert!(error(points(&mut grid, q)).contains("numeric range"));
    let zone = json!([{"id": "both", "geometries": ["POLYGON((-1 -1,1.5 -1,1.5 1,-1 1,-1 -1))"]}]);
    let q = json!({"frame": "yard", "zones": zone, "along": {"axis": "time"}});
    assert!(error(zones(&mut grid, q)).contains("numeric range"));
}

#[test]
fn profiles_sight_lines_and_surfaces_read_one_slice() {
    let fixture: Value =
        serde_json::from_str(include_str!("../../../fixtures/terrain/raster.json")).unwrap();
    let ground: Vec<f64> = from(fixture["data"].clone());
    let plain: Band = from(fixture["band"].clone());
    let mut band = plain.clone();
    band.axes = from(json!([{"name": "time", "values": [1990, 2020], "units": "year"}]));
    // The second survey is the fixture. The first is far above it.
    let data: Vec<f64> = vec![1000.; 25].into_iter().chain(ground.clone()).collect();
    let mut grid = Raster::from_array(band.clone(), &data, None, Limits::default()).unwrap();
    let mut flat = Raster::from_array(plain, &ground, None, Limits::default()).unwrap();
    let with = |key: &str| {
        let mut q = fixture[key].clone();
        q["select"] = json!({"time": {"value": 2020}});
        q
    };
    assert_eq!(
        text(&now(grid.profile(from(with("profile")))).unwrap()),
        text(&now(flat.profile(from(fixture["profile"].clone()))).unwrap())
    );
    assert_eq!(
        text(&now(grid.visibility(from(with("sight")))).unwrap()),
        text(&now(flat.visibility(from(fixture["sight"].clone()))).unwrap())
    );
    assert_eq!(
        text(&now(grid.zones(from(with("zones")))).unwrap()),
        text(&now(flat.zones(from(fixture["zones"].clone()))).unwrap())
    );

    // Adding a height needs the same survey.
    let mut height = band.clone();
    height.kind = Kind::Height;
    let mut sample = |year: i32| {
        let q = json!({"frame": "yard", "points": [[0, 0]], "select": {"time": {"value": year}}});
        now(grid.points(from(q))).unwrap()
    };
    let (old, new) = (sample(1990), sample(2020));
    assert!(surface_from_height((&band, &new), (&height, &new)).is_ok());
    assert!(error(surface_from_height((&band, &old), (&height, &new))).contains("same time"));
    height.axes[0].units = "a".into();
    assert!(error(surface_from_height((&band, &new), (&height, &new))).contains("axes"));
}

/// The passing slices of one threshold, with missing results as -1.
fn passed(reduced: &Reduced, threshold: usize) -> Vec<i64> {
    let column = &reduced.thresholds[threshold].passed;
    assert_eq!(column.len(), reduced.count.len());
    let whole = |v: &f64| if v.is_nan() { -1 } else { *v as i64 };
    column.iter().map(whole).collect()
}

/// One cell of a local frame with a value per slice.
fn steps(values: &[f64]) -> (Band, Vec<f64>) {
    let (mut band, _) = pair([0.; 6]);
    band.width = 1;
    band.axes[0].values = (0..values.len()).map(|i| i as f64).collect();
    (band, values.to_vec())
}
fn count_steps(band: &Band, data: &[f64], reduce: Value) -> Reduced {
    let mut grid = Raster::from_array(band.clone(), data, None, Limits::default()).unwrap();
    let q = json!({"frame": "yard", "points": [[0, 0]], "along": {"axis": "time"},
        "reduce": reduce});
    points(&mut grid, q).unwrap().reduced.unwrap()
}

#[test]
fn threshold_counts_have_a_closed_form() {
    // Over 101 slices a cell takes each of 0..=100 once, in an order of its
    // own, because 101 is prime.
    let mut band = stack();
    band.axes.truncate(1);
    band.axes[0].values = (0..101).map(f64::from).collect();
    let data: Vec<f64> = (0..101 * 648)
        .map(|i| ((i / 648 * (1 + i % 648 % 100) + i % 648) % 101) as f64)
        .collect();
    let mut grid = Raster::from_array(band, &data, None, small()).unwrap();
    for limit in [-1, 0, 37, 100, 101] {
        let out = points(
            &mut grid,
            json!({"frame": "WGS84", "points": [[15, 45], [-175, -85], [123, 7]],
            "along": {"axis": "time"}, "series": false, "reduce": {"thresholds": [
                {"greaterThan": limit}, {"atLeast": limit}, {"lessThan": limit}, {"atMost": limit},
            ]}}),
        )
        .unwrap();
        assert!(out.values.is_empty());
        let reduced = out.reduced.unwrap();
        assert_eq!(reduced.count, [101; 3]);
        assert!(reduced.mean.is_none());
        // How many of 0..=100 are below the limit, and how many equal it.
        let below = i64::from(limit.clamp(0, 101));
        let equal = i64::from((0..=100).contains(&limit));
        for (i, n) in [101 - below - equal, 101 - below, below, below + equal]
            .into_iter()
            .enumerate()
        {
            assert_eq!(passed(&reduced, i), [n; 3], "{limit} {i}");
        }
    }
}

#[test]
fn a_seeded_stack_has_the_counts_of_an_independent_script() {
    // The expected numbers come from a separate Python program with the same
    // generator. It picks cells by row and column, and for area weights it
    // integrates the ellipsoid numerically. About one cell in eleven is
    // missing.
    let mut band = stack();
    (band.width, band.height) = (12, 6);
    band.affine = [30., 0., -180., 0., -30., 90.];
    (band.scale, band.offset) = (0.5, -10.);
    band.axes.truncate(1);
    band.axes[0].values = (0..25).map(f64::from).collect();
    let mut seed = 20270101_u64;
    let data: Vec<f64> = (0..12 * 6 * 25)
        .map(|_| {
            seed = (seed * 1103515245 + 12345) % (1 << 31);
            match (seed >> 16) % 110 {
                raw @ 0..100 => raw as f64,
                _ => f64::NAN,
            }
        })
        .collect();
    let mut grid = Raster::from_array(band, &data, None, small()).unwrap();
    let out = points(
        &mut grid,
        json!({"frame": "WGS84", "points": [[15, 45], [-165, -75], [105, 15]],
        "along": {"axis": "time"}, "reduce": {"minCount": 23, "thresholds": [
            {"greaterThan": 15}, {"atLeast": 15}, {"lessThan": 15}, {"atMost": 15},
            {"greaterThan": 30},
        ]}}),
    )
    .unwrap();
    let reduced = out.reduced.unwrap();
    assert_eq!(reduced.count, [24, 25, 23]);
    // The last point is exactly 15 once.
    for (i, n) in [
        [15, 15, 9],
        [15, 15, 10],
        [9, 10, 13],
        [9, 10, 14],
        [8, 4, 4],
    ]
    .iter()
    .enumerate()
    {
        assert_eq!(passed(&reduced, i), n, "{i}");
    }

    for (weights, count, expected) in [
        ("equal", [16, 22], [[-1, 15], [-1, 7], [-1, 8]]),
        ("area", [19, 20], [[13, 14], [6, 6], [8, 9]]),
    ] {
        let out = zones(
            &mut grid,
            json!({"frame": "WGS84", "weights": weights, "minCoverage": 0.85,
                "zones": [
                    {"id": "north", "geometries": ["POLYGON((1 1,119 1,119 89,1 89,1 1))"]},
                    {"id": "south", "geometries": ["POLYGON((-179 -89,-1 -89,-1 -1,-179 -1,-179 -89))"]},
                ],
                "along": {"axis": "time"}, "reduce": {"minCount": 18, "thresholds": [
                    {"greaterThan": 14}, {"atMost": 14}, {"atLeast": 16},
                ]}}),
        )
        .unwrap();
        let reduced = out.reduced.unwrap();
        assert_eq!(reduced.count, count);
        for (i, n) in expected.iter().enumerate() {
            assert_eq!(passed(&reduced, i), n, "{weights} {i}");
        }
    }
}

#[test]
fn a_threshold_compares_decoded_floats_exactly() {
    let all = |t: f64| {
        json!({"minCount": 1, "thresholds": [
            {"greaterThan": t}, {"atLeast": t}, {"lessThan": t}, {"atMost": t},
        ]})
    };
    let counts = |band: &Band, data: &[f64], t: f64| {
        let reduced = count_steps(band, data, all(t));
        let n: Vec<i64> = (0..4).flat_map(|i| passed(&reduced, i)).collect();
        (reduced.count[0], n)
    };
    // NaN and infinities are missing, and pass nothing.
    let (band, data) = steps(&[34.5, 35., 35.5, f64::NAN, f64::INFINITY, f64::NEG_INFINITY]);
    assert_eq!(counts(&band, &data, 35.), (3, vec![1, 2, 1, 2]));
    // One unit in the last place is enough.
    let (band, data) = steps(&[35_f64.next_down(), 35., 35_f64.next_up()]);
    assert_eq!(counts(&band, &data, 35.), (3, vec![1, 2, 1, 2]));
    // Zero has no sign.
    let (band, data) = steps(&[-0., 0.]);
    assert_eq!(counts(&band, &data, 0.), (2, vec![0, 2, 0, 2]));
    assert_eq!(counts(&band, &data, -0.), (2, vec![0, 2, 0, 2]));

    // Packed integers are compared after scale and offset, and noData
    // before. The raw value 350 is 35 exactly.
    let (mut band, data) = steps(&[349., 350., 351., -999., 750.]);
    (band.scale, band.offset, band.no_data) = (0.1, 0., Some(-999.));
    assert_eq!(counts(&band, &data, 35.), (4, vec![2, 3, 1, 2]));
    band.offset = -40.;
    assert_eq!(counts(&band, &data, 35.), (4, vec![0, 1, 3, 4]));
    // Scale is a binary fraction too: 3 * 0.1 is above 0.3.
    let (mut band, data) = steps(&[2., 3., 4.]);
    band.scale = 0.1;
    assert_eq!(counts(&band, &data, 0.3), (3, vec![2, 2, 1, 1]));
    assert_eq!(counts(&band, &data, 0.35), (3, vec![1, 1, 2, 2]));
    // A 32-bit grid holds 308.15 a little below the 64-bit number.
    let (band, data) = steps(&[308.15_f32 as f64]);
    assert_eq!(counts(&band, &data, 308.15), (1, vec![0, 0, 1, 1]));
    assert_eq!(
        counts(&band, &data, 308.15_f32 as f64),
        (1, vec![0, 1, 0, 1])
    );
}

#[test]
fn a_zone_count_compares_slice_means_and_not_area() {
    // The first cell is above 35 on every day and the second never is. Half
    // of the area is above 35 each day, and the mean is on the last day.
    let (band, data) = pair([36., 30., 36., 32., 38., 34.]);
    let mut grid = Raster::from_array(band, &data, None, Limits::default()).unwrap();
    let hot = json!({"thresholds": [{"greaterThan": 35}]});
    let out = zones(
        &mut grid,
        json!({"frame": "yard", "along": {"axis": "time"}, "reduce": hot,
            "zones": [{"id": "both", "geometries": ["POLYGON((-1 -1,1.5 -1,1.5 1,-1 1,-1 -1))"]}]}),
    )
    .unwrap();
    assert_eq!(out.mean, [33., 34., 36.]);
    let reduced = out.reduced.unwrap();
    assert_eq!((&reduced.count, passed(&reduced, 0)), (&vec![3], vec![1]));
    let cells = json!({"frame": "yard", "points": [[0, 0], [1, 0]],
        "along": {"axis": "time"}, "reduce": hot});
    let reduced = points(&mut grid, cells).unwrap().reduced.unwrap();
    assert_eq!(passed(&reduced, 0), [3, 0]);
}

#[test]
fn threshold_counts_are_out_of_the_valid_slices() {
    let (band, data) = steps(&[36., f64::NAN, 20., 37., f64::NAN]);
    let hot = json!([{"greaterThan": 35}, {"atMost": 35}]);
    let ask = |reduce| text(&count_steps(&band, &data, reduce));
    // Every slice is needed by default, as for the other reductions. The
    // threshold is repeated with its counts.
    assert_eq!(
        ask(json!({"thresholds": hot})),
        r#"{"minCount":5,"count":[3],"thresholds":[{"greaterThan":35.0,"passed":[null]},{"atMost":35.0,"passed":[null]}]}"#
    );
    assert_eq!(
        ask(json!({"thresholds": hot, "minCount": 3, "statistics": ["max"]})),
        r#"{"minCount":3,"count":[3],"max":[37.0],"thresholds":[{"greaterThan":35.0,"passed":[2.0]},{"atMost":35.0,"passed":[1.0]}]}"#
    );
    // Nothing new appears without thresholds.
    for plain in [
        json!({"statistics": ["max"], "minCount": 3}),
        json!({"statistics": ["max"], "minCount": 3, "thresholds": []}),
    ] {
        assert_eq!(ask(plain), r#"{"minCount":3,"count":[3],"max":[37.0]}"#);
    }
}

#[test]
fn thresholds_are_validated_and_cost_no_budget() {
    let (band, data) = pair([1., 2., 1., 3., 4., 3.]);
    let q = |reduce: Value| {
        json!({"frame": "yard", "points": [[1, 0], [0, 0]], "along": {"axis": "time"},
            "reduce": reduce})
    };
    let many = |n: usize| json!({"thresholds": vec![json!({"atLeast": 1}); n]});
    let mut usage = vec![];
    for reduce in [json!({"statistics": ["sum"]}), many(MAX_THRESHOLDS)] {
        let mut grid = Raster::from_array(band.clone(), &data, None, Limits::default()).unwrap();
        points(&mut grid, q(reduce)).unwrap();
        usage.push(text(grid.usage()));
    }
    assert_eq!(usage[0], usage[1]);

    let mut grid = Raster::from_array(band.clone(), &data, None, Limits::default()).unwrap();
    for (bad, message) in [
        (json!({}), "statistics or thresholds"),
        (json!({"thresholds": []}), "statistics or thresholds"),
        (many(MAX_THRESHOLDS + 1), "at most 16 thresholds"),
        (
            json!({"thresholds": [{"atMost": 1}], "minCount": 4}),
            "minCount",
        ),
    ] {
        assert!(error(points(&mut grid, q(bad))).contains(message));
    }
    for limit in [f64::NAN, f64::INFINITY] {
        let mut bad: PointSeries = from(q(many(1)));
        bad.reduce.as_mut().unwrap().thresholds = vec![Threshold::LessThan(limit)];
        assert!(error(now(grid.point_series(bad))).contains("finite"));
    }
    assert_eq!(grid.usage().reads, 0);
    // JSON has no NaN. JavaScript writes null, which is not a number.
    for bad in [
        json!({"atLeast": null}),
        json!({"atLeast": "1"}),
        json!({"above": 1}),
        json!({"atLeast": 1, "atMost": 2}),
        json!({}),
        json!(35),
    ] {
        let q = q(json!({"thresholds": [bad]}));
        assert!(
            serde_json::from_value::<PointSeries>(q.clone()).is_err(),
            "{q}"
        );
    }

    // Class codes have no order.
    let mut classes = band;
    classes.kind = Kind::Class;
    let mut grid = Raster::from_array(classes, &data, None, Limits::default()).unwrap();
    assert!(error(points(&mut grid, q(many(1)))).contains("class codes"));
}
