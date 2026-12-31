use relate_geo_raster::{
    sample::{Points, Profile, Samples},
    stats::{Summary, Values, Zones},
    visibility::{SightLines, State},
    Band, Kind, Limits, Raster, Reader, Window,
};
use serde::de::DeserializeOwned;
use serde_json::{json, Value};
use std::{
    future::Future,
    task::{Context, Poll, Waker},
};

// The array reader never suspends.
fn now<T>(f: impl Future<Output = T>) -> T {
    match std::pin::pin!(f).poll(&mut Context::from_waker(Waker::noop())) {
        Poll::Ready(result) => result,
        Poll::Pending => panic!("unexpected asynchronous I/O"),
    }
}
fn fixture<T: DeserializeOwned>(key: &str) -> T {
    let v: Value =
        serde_json::from_str(include_str!("../../../fixtures/terrain/raster.json")).unwrap();
    serde_json::from_value(v[key].clone()).unwrap()
}

#[test]
fn plane_bearings_and_masked_edges() {
    let data: Vec<f64> = fixture("data");
    let mut raster = Raster::from_array(
        fixture("band"),
        &data,
        None,
        Limits {
            tile_size: 2,
            ..Default::default()
        },
    )
    .unwrap();
    let samples = now(raster.profile(fixture("profile"))).unwrap();
    assert_eq!(samples.length_m, Some(4.));
    assert_eq!(samples.valid_metres, [4., 4., 4.]);
    assert_eq!(samples.coverage, 1.);
    assert_eq!(samples.values[..3], [Some(2.), Some(4.), Some(6.)]);
    let mut q: Profile = fixture("profile");
    q.line.reverse();
    let mut reverse = now(raster.profile(q)).unwrap();
    reverse.values.reverse();
    reverse.x.reverse();
    reverse.y.reverse();
    assert_eq!(samples.values, reverse.values);
    assert_eq!(samples.x, reverse.x);
    assert_eq!(samples.y, reverse.y);
    let mut q: Profile = fixture("profile");
    q.line = vec![[1., 0.], [1., 0.], [1., 4.]];
    let north = now(raster.profile(q)).unwrap();
    assert_eq!(north.values[..3], [Some(2.), Some(1.), Some(0.)]);
    let mut q: Profile = fixture("profile");
    q.line.push([0., 2.]);
    let hairpin = now(raster.profile(q)).unwrap();
    assert_eq!(hairpin.quality[12..15], [3, 0, 3]);
    let mut mask = [1; 25];
    mask[12] = 0;
    let mut raster =
        Raster::from_array(fixture("band"), &data, Some(&mask), Limits::default()).unwrap();
    let q: Points = serde_json::from_value(
        json!({"frame":"yard","points":[[0,0],[1.5,0.5],[2,2],[-1,2]],"method":"bilinear"}),
    )
    .unwrap();
    let samples = now(raster.points(q)).unwrap();
    assert_eq!(samples.values, [Some(0.), Some(2.5), None, None]);
    assert_eq!(samples.quality, [0, 0, 2, 1]);
}

#[test]
fn affine_scale_class_frame_and_budget_guards() {
    let mut spec: Band = fixture("band");
    spec.pixel = relate_geo_raster::Pixel::Corner;
    spec.affine = [1., 0., -0.5, 0., -1., 4.5];
    spec.scale = 0.5;
    spec.offset = 1.;
    let data: Vec<f64> = fixture("data");
    let mut grid = Raster::from_array(spec.clone(), &data, None, Limits::default()).unwrap();
    let q = || serde_json::from_value(json!({"frame":"yard","points":[[0,4],[4,0]]})).unwrap();
    assert_eq!(now(grid.points(q())).unwrap().values, [Some(1.), Some(7.)]);
    let mut other = spec.clone();
    other.datum = "other".into();
    assert!(spec.compatible(&other).is_err());
    other = spec.clone();
    other.frame = "other".into();
    assert!(spec.compatible(&other).is_err());
    other = spec.clone();
    other.affine[0] = 2.;
    assert!(spec.compatible(&other).is_err());
    spec.kind = Kind::Class;
    spec.scale = 1.;
    spec.offset = 0.;
    let mut grid = Raster::from_array(
        spec,
        &data,
        None,
        Limits {
            max_bytes: 1,
            ..Limits::default()
        },
    )
    .unwrap();
    assert!(now(grid.points(q()))
        .unwrap_err()
        .to_string()
        .contains("budget"));
    assert_eq!(grid.usage().reads, 0);
    assert!(now(grid.profile(fixture("profile")))
        .unwrap_err()
        .to_string()
        .contains("nearest"));
}

#[test]
fn masked_group_percentiles_and_histogram() {
    let data: Vec<f64> = fixture("data");
    let mut mask = [1; 25];
    mask[0] = 0;
    let mut previous = None;
    for tile_size in [1, 2, 5, 128] {
        let mut grid = Raster::from_array(
            fixture("band"),
            &data,
            Some(&mask),
            Limits {
                tile_size,
                ..Limits::default()
            },
        )
        .unwrap();
        let summaries = now(grid.zones(fixture("zones"))).unwrap();
        let roof = &summaries[0];
        assert_eq!(roof.included, 8);
        assert_eq!(roof.valid, 7);
        assert_eq!(roof.coverage, 0.875);
        assert_eq!(roof.valid_area_m2, 7.);
        let Some(Values::Continuous {
            median,
            percentiles,
            ..
        }) = &roof.values
        else {
            panic!()
        };
        // 1,2,2,4,4,5,6
        assert_eq!(*median, 4.);
        assert!((percentiles[1].1 - 5.4).abs() < 1e-9);
        assert_eq!(summaries[1].included, 0);
        assert!(summaries[1].values.is_none());
        assert_eq!(summaries[2].outside, 1);
        assert!(summaries[2].values.is_none());
        if let Some(ref prev) = previous {
            assert_eq!(&summaries, prev);
        }
        previous = Some(summaries);
    }
    let mut spec: Band = fixture("band");
    spec.kind = Kind::Class;
    let mut q: Zones = fixture("zones");
    q.percentiles.clear();
    q.zones[0]
        .exclude
        .push("POLYGON((-0.5 -0.5,0.5 -0.5,0.5 0.5,-0.5 0.5,-0.5 -0.5))".into());
    let mut grid = Raster::from_array(spec, &data, None, Limits::default()).unwrap();
    let result = now(grid.zones(q)).unwrap();
    let Some(Values::Class { histogram }) = &result[0].values else {
        panic!()
    };
    assert_eq!(histogram.get(&0), None);
    assert_eq!(histogram.get(&4), Some(&2));
}

#[test]
fn visibility_respects_ownership_ridges_gaps_and_ray_bounds() {
    let values = [0.; 25];
    let mut grid = Raster::from_array(fixture("band"), &values, None, Limits::default()).unwrap();
    let blocked = now(grid.visibility(fixture("sight"))).unwrap();
    assert_eq!(blocked.windows.len(), 3);
    assert_eq!(blocked.rows[0].view.blocker.as_deref(), Some("shed"));
    assert_eq!(blocked.rows[2].view.state, State::OutOfView);
    assert_eq!(blocked.rows[3].view.state, State::Visible);
    let mut q: SightLines = fixture("sight");
    q.obstacles[0].owner = Some("hut".into());
    q.max_rays = 2;
    let own = now(grid.visibility(q)).unwrap();
    assert_eq!(own.rows[0].view.state, State::Visible);
    assert_eq!(own.next_station, Some(2));
    assert_eq!(own.incomplete_m, Some([2., 9.]));
    for (z, state) in [
        (0., State::Visible),
        (4., State::Blocked),
        (f64::NAN, State::Unknown),
    ] {
        let mut data = values;
        data[12] = z;
        let mut grid = Raster::from_array(fixture("band"), &data, None, Limits::default()).unwrap();
        let mut q: SightLines = fixture("sight");
        q.obstacles.clear();
        assert_eq!(now(grid.visibility(q)).unwrap().rows[0].view.state, state);
    }
}

#[test]
fn co_registered_ground_and_object_height_share_valid_support() {
    use relate_geo_raster::sample::surface_from_height;
    let data: Vec<f64> = fixture("data");
    let mut ground = Raster::from_array(fixture("band"), &data, None, Limits::default()).unwrap();
    let mut band = ground.band().clone();
    band.kind = Kind::Height;
    let mut mask = [1; 25];
    mask[10] = 0;
    let mut height = Raster::from_array(band, &[8.; 25], Some(&mask), Limits::default()).unwrap();
    let a = now(ground.profile(fixture("profile"))).unwrap();
    let b = now(height.profile(fixture("profile"))).unwrap();
    let surface = surface_from_height((ground.band(), &a), (height.band(), &b)).unwrap();
    assert_eq!(surface[..3], [Some(10.), None, Some(14.)]);
}

// A global one-degree grid whose first column starts at `west`. Cell
// registration puts the outer cell edges on the poles. Otherwise the first
// and last rows of samples are on the poles themselves.
fn globe(west: f64, cells: bool) -> Band {
    serde_json::from_value(json!({
        "source": "model", "layer": "field", "kind": "continuous", "frame": "WGS84",
        "datum": "unknown", "units": "K", "affine": [1, 0, west, 0, -1, 90],
        "pixel": if cells { "corner" } else { "center" },
        "width": 360, "height": if cells { 180 } else { 181 },
    }))
    .unwrap()
}
fn field(band: &Band, f: impl Fn(f64, f64) -> f64) -> Vec<f64> {
    let mut data = vec![];
    for row in 0..band.height {
        for col in 0..band.width {
            let at = band.world(col as f64, row as f64);
            data.push(f(at.x, at.y));
        }
    }
    data
}
fn sample(grid: &mut Raster<impl Reader>, method: &str, at: &[[f64; 2]]) -> Samples {
    let q = json!({"frame": "WGS84", "points": at, "method": method});
    now(grid.points(serde_json::from_value(q).unwrap())).unwrap()
}
fn zones(grid: &mut Raster<impl Reader>, geometries: &[&str]) -> Summary {
    let q = json!({"frame": "WGS84", "zones": [{"id": "zone", "geometries": geometries}]});
    now(grid.zones(serde_json::from_value(q).unwrap()))
        .unwrap()
        .remove(0)
}
// One value per cell: degrees east of Greenwich and north of the south pole.
fn place(lon: f64, lat: f64) -> f64 {
    lon.rem_euclid(360.) + 1000. * (lat + 90.)
}
fn wave(lon: f64, lat: f64) -> f64 {
    lon.to_radians().cos() + 0.01 * lat
}

#[test]
fn global_grids_take_either_longitude_convention() {
    let at = [
        [-170.2, 10.3],
        [189.8, 10.3],
        [0.2, -45.6],
        [360., 0.3],
        [-0.4, 0.3],
    ];
    for west in [0., -180.] {
        for (cells, expected) in [
            (false, [100190., 100190., 44000., 90000., 90000.]),
            (true, [100689.5, 100689.5, 44500.5, 90500.5, 90859.5]),
        ] {
            let band = globe(west, cells);
            assert!(band.full_circle());
            let data = field(&band, place);
            let mut grid = Raster::from_array(band, &data, None, Limits::default()).unwrap();
            let samples = sample(&mut grid, "nearest", &at);
            assert_eq!(samples.quality, [0; 5]);
            assert_eq!(samples.values, expected.map(Some));
            // Positions come back as the caller wrote them.
            assert_eq!(samples.x[..2], [Some(-170.2), Some(189.8)]);
            for outside in [[360.5, 0.], [-180.5, 0.], [0., 90.5]] {
                let q = json!({"frame": "WGS84", "points": [outside]});
                assert!(now(grid.points(serde_json::from_value(q).unwrap()))
                    .unwrap_err()
                    .to_string()
                    .contains("invalid sample"));
            }
        }
    }
}

#[test]
fn bilinear_sampling_joins_the_last_column_to_the_first() {
    let at = [
        [359.5, 20.],
        [359.9, 20.],
        [-0.1, 20.],
        [-0.5, 20.],
        [179.9, -33.25],
        [180., -33.25],
        [-180., -33.25],
        [-179.6, -33.25],
        [12.25, 0.],
    ];
    let mut previous: Option<Samples> = None;
    for west in [0., -180.] {
        for cells in [false, true] {
            let band = globe(west, cells);
            let data = field(&band, wave);
            let mut grid = Raster::from_array(band, &data, None, Limits::default()).unwrap();
            let samples = sample(&mut grid, "bilinear", &at);
            assert_eq!(samples.quality, [0; 9]);
            for (value, [lon, lat]) in samples.values.iter().zip(at) {
                // One degree of cos(lon) is linear to within 4e-5.
                assert!((value.unwrap() - wave(lon, lat)).abs() < 4e-5);
            }
            // 180° and -180° are one place.
            assert_eq!(samples.values[5], samples.values[6]);
            if let Some(previous) = &previous {
                if !cells {
                    for (a, b) in samples.values.iter().zip(&previous.values) {
                        assert!((a.unwrap() - b.unwrap()).abs() < 1e-12);
                    }
                }
            }
            if !cells {
                // Halfway between the last centre and the first.
                let mean = (wave(359., 20.) + wave(0., 20.)) / 2.;
                assert!((samples.values[0].unwrap() - mean).abs() < 1e-12);
                assert!((samples.values[3].unwrap() - mean).abs() < 1e-12);
                previous = Some(samples);
            }
        }
    }
    // A missing neighbour across the seam still makes the sample missing.
    let band = globe(0., false);
    let data = field(&band, wave);
    let mut mask = vec![1; data.len()];
    mask[70 * 360] = 0;
    let mut grid = Raster::from_array(band, &data, Some(&mask), Limits::default()).unwrap();
    let samples = sample(&mut grid, "bilinear", &[[359.5, 20.], [359.5, 21.5]]);
    assert_eq!(samples.quality, [2, 0]);
}

#[test]
fn profiles_cross_the_seam_of_a_0_to_360_grid() {
    let mut runs = vec![];
    for west in [0., -180.] {
        let band = globe(west, false);
        let data = field(&band, wave);
        let mut grid = Raster::from_array(band, &data, None, Limits::default()).unwrap();
        let q = json!({"frame": "WGS84", "line": [[-1.5, 10.], [1.5, 10.]], "stepM": 20000,
            "offsetsM": [-30000, 0, 30000], "method": "bilinear"});
        let run = now(grid.profile(serde_json::from_value(q).unwrap())).unwrap();
        assert_eq!(run.coverage, 1.);
        assert!(run.valid_metres.iter().all(|&m| m == run.length_m.unwrap()));
        for ((value, x), y) in run.values.iter().zip(&run.x).zip(&run.y) {
            assert!((value.unwrap() - wave(x.unwrap(), y.unwrap())).abs() < 4e-5);
        }
        runs.push(run);
    }
    for (a, b) in runs[0].values.iter().zip(&runs[1].values) {
        assert!((a.unwrap() - b.unwrap()).abs() < 1e-12);
    }
    // A line ends at the antimeridian, where the -180° column continues it.
    let band = globe(0., false);
    let data = field(&band, wave);
    let mut grid = Raster::from_array(band, &data, None, Limits::default()).unwrap();
    let q = json!({"frame": "WGS84", "line": [[178.5, 0.], [180., 0.]], "stepM": 20000,
        "method": "bilinear"});
    let run = now(grid.profile(serde_json::from_value(q).unwrap())).unwrap();
    assert_eq!(run.coverage, 1.);
    assert!((run.values.last().unwrap().unwrap() + 1.).abs() < 1e-12);
}

#[test]
fn pole_rows_are_accepted_and_clamped() {
    // Cell edges on the poles: the pole itself belongs to the nearest row.
    let band = globe(0., true);
    let data = field(&band, place);
    let mut grid = Raster::from_array(band, &data, None, Limits::default()).unwrap();
    for method in ["nearest", "bilinear"] {
        let samples = sample(
            &mut grid,
            method,
            &[[10.5, 90.], [10.5, -90.], [-10.5, -90.]],
        );
        assert_eq!(samples.quality, [0; 3]);
        assert_eq!(samples.values, [179510.5, 510.5, 849.5].map(Some));
    }
    // Samples on the poles: half of each end cell would pass the pole.
    let band = globe(0., false);
    let data = field(&band, place);
    let mut grid = Raster::from_array(band, &data, None, Limits::default()).unwrap();
    let samples = sample(
        &mut grid,
        "bilinear",
        &[[10., 90.], [10., -90.], [10., 89.75]],
    );
    assert_eq!(samples.values, [180010., 10., 179760.].map(Some));
    // Every cell, including both polar caps, adds up to the ellipsoid.
    let world = "POLYGON((-180 -90,-90 -90,0 -90,90 -90,180 -90,180 0,180 90,\
        90 90,0 90,-90 90,-180 90,-180 0,-180 -90))";
    let all = zones(&mut grid, &[world]);
    assert_eq!((all.included, all.valid, all.outside), (65160, 65160, 0));
    assert!((all.valid_area_m2 / 510_065_621_724_089. - 1.).abs() < 1e-9);
    // A cap that stops short of some longitudes keeps only the rest.
    let cap = zones(
        &mut grid,
        &["POLYGON((0 89.5,90 89.5,90 90,45 90,0 90,0 89.5))"],
    );
    assert_eq!(cap.included, 89);
    let Some(Values::Continuous { min, max, .. }) = cap.values else {
        panic!()
    };
    assert_eq!((min, max), (180001., 180089.));

    let mut spec = globe(0., false);
    spec.height = 182;
    assert!(spec.validate().unwrap_err().to_string().contains("pole"));
    spec = globe(0., false);
    spec.width = 361;
    assert!(spec.validate().unwrap_err().to_string().contains("360"));
    spec.width = 360;
    spec.affine[2] = 200.;
    assert!(spec.validate().unwrap_err().to_string().contains("540"));
    // Single-precision metadata still closes the circle.
    spec = globe(0., true);
    (spec.width, spec.height) = (3600, 1800);
    (spec.affine[0], spec.affine[4]) = (0.1_f32 as f64, -(0.1_f32 as f64));
    spec.validate().unwrap();
    assert!(spec.full_circle());
    // A rotated grid has no single seam and keeps the old limits.
    spec = globe(0., true);
    spec.affine = [0., 1., 0., -1., 0., 90.];
    assert!(spec.validate().unwrap_err().to_string().contains("rotated"));
    (spec.width, spec.height) = (180, 180);
    spec.validate().unwrap();
    assert!(!spec.full_circle());
}

#[test]
fn regional_grids_do_not_wrap() {
    let mut band = globe(0., false);
    (band.width, band.height) = (11, 11);
    band.affine[5] = 5.;
    assert!(!band.full_circle());
    let data = field(&band, place);
    let mut grid = Raster::from_array(band.clone(), &data, None, Limits::default()).unwrap();
    let at = [
        [10.4, 0.],
        [-0.4, 0.],
        [10.6, 0.],
        [-0.6, 0.],
        [359.6, 0.],
        [370.4 - 360., 5.4],
    ];
    let samples = sample(&mut grid, "bilinear", &at);
    // The edge columns clamp to their own centres and never blend.
    assert_eq!(samples.values[..2], [Some(90010.), Some(90000.)]);
    assert_eq!(samples.quality, [0, 0, 1, 1, 0, 0]);
    assert_eq!(samples.values[4], Some(90000.));
    // 359 columns leave a one-degree gap that nothing fills.
    let mut band = globe(0., false);
    band.width = 359;
    assert!(!band.full_circle());
    let data = field(&band, place);
    let mut grid = Raster::from_array(band, &data, None, Limits::default()).unwrap();
    let samples = sample(
        &mut grid,
        "bilinear",
        &[[358.2, 0.], [358.7, 0.], [-0.8, 0.], [-0.2, 0.]],
    );
    assert_eq!(samples.quality, [0, 1, 1, 0]);
    assert_eq!(samples.values[0], Some(90358.));
    assert_eq!(samples.values[3], Some(90000.));
    // Rounding leaves this corner just west of the first column, as before.
    let mut band = globe(-166.95, false);
    (band.width, band.height) = (3, 3);
    (band.affine[0], band.affine[4], band.affine[5]) = (0.1, -0.1, 74.95);
    let data = field(&band, place);
    let mut grid = Raster::from_array(band, &data, None, Limits::default()).unwrap();
    assert_eq!(sample(&mut grid, "nearest", &[[-167., 75.]]).quality, [1]);
    // A regional grid written in 0–360° longitudes, east of Greenwich.
    let mut band = globe(350., true);
    (band.width, band.height) = (20, 10);
    band.affine[5] = 5.;
    let data = field(&band, place);
    let mut grid = Raster::from_array(band, &data, None, Limits::default()).unwrap();
    let samples = sample(&mut grid, "nearest", &[[5.2, 0.2], [-5.2, 0.2], [15., 0.2]]);
    assert_eq!(samples.values, [Some(90505.5), Some(90854.5), None]);
    let west = "POLYGON((-12.5 -1,-8 -1,-8 1,-12.5 1,-12.5 -1))";
    let across = "POLYGON((-2 -1,2 -1,2 1,-2 1,-2 -1))";
    let summary = zones(&mut grid, &[west, across]);
    // Two columns lie west of the grid. Two rows of six real ones follow.
    assert_eq!(
        (summary.included, summary.valid, summary.outside),
        (16, 12, 4)
    );
}

#[test]
fn zones_agree_across_longitude_conventions() {
    let greenwich = "POLYGON((-3.3 40.2,4.4 40.2,4.4 44.4,-3.3 44.4,-3.3 40.2))";
    let pacific = "MULTIPOLYGON(((170.5 -2,180 -2,180 2,170.5 2,170.5 -2)),\
        ((-180 -2,-170.5 -2,-170.5 2,-180 2,-180 -2)))";
    let americas = "POLYGON((-100.5 10.5,-80.5 10.5,-80.5 30.5,-100.5 30.5,-100.5 10.5))";
    let hole = "POLYGON((178.5 -1.5,180 -1.5,180 0.5,178.5 0.5,178.5 -1.5))";
    for cells in [false, true] {
        let mut all = vec![];
        for west in [0., -180.] {
            let band = globe(west, cells);
            let data = field(&band, place);
            let mut previous: Option<Vec<Summary>> = None;
            for tile_size in [7, 128] {
                let limits = Limits {
                    tile_size,
                    ..Limits::default()
                };
                let mut grid = Raster::from_array(band.clone(), &data, None, limits).unwrap();
                let q = json!({"frame": "WGS84", "percentiles": [10, 90], "zones": [
                    {"id": "greenwich", "geometries": [greenwich]},
                    {"id": "pacific", "geometries": [pacific]},
                    {"id": "americas", "geometries": [americas]},
                    {"id": "ring", "geometries": [pacific], "exclude": [hole]},
                ]});
                let summaries = now(grid.zones(serde_json::from_value(q).unwrap())).unwrap();
                if let Some(previous) = &previous {
                    assert_eq!(&summaries, previous);
                }
                previous = Some(summaries);
            }
            all.push(previous.unwrap());
        }
        let (east, west) = (&all[0], &all[1]);
        for (a, b) in east.iter().zip(west) {
            assert_eq!(
                (a.included, a.valid, a.outside),
                (b.included, b.valid, b.outside)
            );
            assert_eq!(a.values, b.values);
            assert!((a.valid_area_m2 / b.valid_area_m2 - 1.).abs() < 1e-12);
        }
        // Centres at whole degrees put a column on 180°, inside the split
        // zone and on the edge of the area taken out of it.
        let (counts, min, max) = if cells {
            (
                [7 * 4, 18 * 4, 19 * 19, 18 * 4 - 1],
                (0.5, 40.5),
                (-0.5, 43.5),
            )
        } else {
            ([8 * 4, 19 * 3, 20 * 20, 19 * 3 - 2], (0., 41.), (-1., 44.))
        };
        assert_eq!(east.iter().map(|s| s.included).collect::<Vec<_>>(), counts);
        // The lowest value is at Greenwich and the highest just west of it.
        let Some(Values::Continuous {
            min: low,
            max: high,
            ..
        }) = &east[0].values
        else {
            panic!()
        };
        assert_eq!((*low, *high), (place(min.0, min.1), place(max.0, max.1)));
    }
}

// Serve tiles and fail on any window that leaves the grid.
struct Bounded<'a> {
    band: &'a Band,
    data: &'a [f64],
    windows: Vec<Window>,
}
impl Reader for Bounded<'_> {
    async fn read(&mut self, w: Window) -> relate_geo::Result<Vec<f64>> {
        assert!(w.width > 0 && w.x + w.width <= self.band.width);
        assert!(w.height > 0 && w.y + w.height <= self.band.height);
        self.windows.push(w);
        let mut tile = vec![];
        for y in w.y..w.y + w.height {
            let start = (y * self.band.width + w.x) as usize;
            tile.extend(&self.data[start..start + w.width as usize]);
        }
        Ok(tile)
    }
}

#[test]
fn tile_reads_across_the_seam_stay_inside_the_grid() {
    let band = globe(0., false);
    let data = field(&band, wave);
    let reader = Bounded {
        band: &band,
        data: &data,
        windows: vec![],
    };
    let limits = Limits {
        tile_size: 64,
        ..Limits::default()
    };
    let mut grid = Raster::new(band.clone(), reader, limits).unwrap();
    let samples = sample(&mut grid, "bilinear", &[[-0.5, 20.]]);
    assert!((samples.values[0].unwrap() - (wave(359., 20.) + wave(0., 20.)) / 2.).abs() < 1e-12);
    // One sample at the seam reads the last tile of the row and the first.
    assert_eq!(grid.usage().reads, 2);
    let summary = zones(&mut grid, &["POLYGON((-70 15,70 15,70 25,-70 25,-70 15))"]);
    assert_eq!((summary.included, summary.valid), (139 * 9, 139 * 9));
}
