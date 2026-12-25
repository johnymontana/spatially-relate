use relate_geo_raster::{
    sample::{Points, Profile},
    stats::{Values, Zones},
    visibility::{SightLines, State},
    Band, Kind, Limits, Raster,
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
