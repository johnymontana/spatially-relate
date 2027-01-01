//! `zones` reads a zone tile by tile and adds it up in scan order: each tile
//! once, and the same numbers whatever the tiles and the cache.
use relate_geo::{Error, Result};
use relate_geo_raster::{
    stats::{Summary, Values},
    Band, Limits, Raster, Reader, Window,
};
use serde_json::{json, Value};
use std::{
    collections::HashSet,
    future::Future,
    task::{Context, Poll, Waker},
};

fn now<T>(f: impl Future<Output = T>) -> T {
    match std::pin::pin!(f).poll(&mut Context::from_waker(Waker::noop())) {
        Poll::Ready(result) => result,
        Poll::Pending => panic!("unexpected asynchronous I/O"),
    }
}

/// A field with gaps that logs what the kernel asks for.
#[derive(Default)]
struct Field {
    class: bool,
    reads: Vec<(u32, u32)>,
    /// Checkpoints since the last read, and how many of them to allow.
    checkpoints: u32,
    allow: Option<u32>,
}

impl Reader for &mut Field {
    async fn read(&mut self, w: Window) -> Result<Vec<f64>> {
        self.reads.push((w.x, w.y));
        self.checkpoints = 0;
        let cells = (w.y..w.y + w.height).flat_map(|y| (w.x..w.x + w.width).map(move |x| (x, y)));
        Ok(cells
            .map(|(x, y)| match x * 7 + y * 13 {
                n if n % 11 == 0 => f64::NAN,
                n if self.class => f64::from(n % 5),
                // Sums of these depend on their order.
                n => 280. + 0.1 * f64::from(n % 97) + 1e-7 * f64::from(x * y),
            })
            .collect())
    }
    async fn checkpoint(&mut self) -> Result<()> {
        self.checkpoints += 1;
        if !self.reads.is_empty() && self.allow.is_some_and(|n| self.checkpoints > n) {
            return Err(Error::msg("cancelled"));
        }
        Ok(())
    }
}

fn band(frame: &str, affine: [f64; 6], width: u32, height: u32) -> Band {
    serde_json::from_value(json!({
        "source": "model", "layer": "field", "kind": "continuous", "frame": frame,
        "datum": "unknown", "units": "K", "affine": affine,
        "pixel": "center", "width": width, "height": height,
    }))
    .unwrap()
}
fn quarter_degree() -> Band {
    band("WGS84", [0.25, 0., -180., 0., -0.25, 90.], 1440, 721)
}
fn belt(south: f64, north: f64) -> String {
    format!(
        "POLYGON((-180 {south},-90 {south},0 {south},90 {south},180 {south},\
         180 {north},90 {north},0 {north},-90 {north},-180 {north},-180 {south}))"
    )
}
fn run(
    band: &Band,
    field: &mut Field,
    limits: Limits,
    zones: &Value,
    weights: &str,
) -> Result<(Vec<Summary>, u32)> {
    let mut grid = Raster::new(band.clone(), field, limits).unwrap();
    let q = json!({"frame": band.frame, "zones": zones, "weights": weights});
    let out = now(grid.zones(serde_json::from_value(q).unwrap()))?;
    Ok((out, grid.usage().cells))
}

#[test]
fn a_zone_wider_than_the_cache_reads_each_tile_once() {
    let band = quarter_degree();
    let zones = json!([{"id": "north", "geometries": [belt(0., 80.)]}]);
    let mut expected = None;
    for cache_tiles in [8, 1, 12] {
        let limits = Limits {
            cache_tiles,
            ..Limits::default()
        };
        let mut field = Field::default();
        let (out, cells) = run(&band, &mut field, limits, &zones, "area").unwrap();
        // Three rows of twelve tiles.
        assert_eq!(field.reads.len(), 36);
        assert_eq!(field.reads.iter().collect::<HashSet<_>>().len(), 36);
        // Rows from 80°N to the equator and columns from -180° to 180°,
        // where the last is the first again. Each costs one unit.
        assert_eq!((cells, out[0].included), (1441 * 321, 1440 * 319));
        let text = format!("{out:?}");
        assert_eq!(expected.get_or_insert_with(|| text.clone()), &text);
    }
}

#[test]
fn a_zone_over_the_whole_grid_needs_only_more_cells() {
    let zones = json!([{"id": "world", "geometries": [belt(-90., 90.)]}]);
    let band = quarter_degree();
    let refused = run(
        &band,
        &mut Field::default(),
        Limits::default(),
        &zones,
        "equal",
    );
    assert!(refused.unwrap_err().to_string().contains("cell budget"));
    let limits = Limits {
        max_cells: 1_038_961,
        ..Limits::default()
    };
    let mut field = Field::default();
    let (out, _) = run(&band, &mut field, limits, &zones, "equal").unwrap();
    assert_eq!((out[0].included, field.reads.len()), (1440 * 721, 72));
}

#[test]
fn results_do_not_depend_on_tiles_or_cache() {
    let global = json!([
        {"id": "belt", "geometries": [belt(-35.5, 62.5)], "exclude": [
            "POLYGON((20 -20,70 -25,60 40,25 30,20 -20))"]},
        {"id": "pair", "geometries": [
            "MULTIPOLYGON(((-170 -60,-100 -50,-120 20,-170 -60)),((100 10,179 5,150 80,100 10)))",
            "POLYGON((-130 -40,-20 -45,-40 50,-130 -40),(-90 -20,-70 10,-60 -20,-90 -20))"]},
        {"id": "cap", "geometries": [belt(70., 90.)]},
    ]);
    let local = json!([
        {"id": "star", "geometries": ["POLYGON((-20 10,15 15,25 50,35 15,70 10,30 0,-20 10))"]},
        {"id": "all", "geometries": ["POLYGON((-100 -100,200 -100,200 200,-100 200,-100 -100))"],
            "exclude": ["POLYGON((0 0,30 5,20 40,0 0))"]},
    ]);
    let grids = [
        (
            band("WGS84", [5., 0., -180., 0., -5., 90.], 72, 37),
            &global,
        ),
        (band("WGS84", [5., 0., 0., 0., 5., -90.], 72, 37), &global),
        (
            band("WGS84", [2., 0., -150., 0., -2., 70.], 90, 50),
            &global,
        ),
        (band("yard", [0.8, -0.6, 3., 0.6, 0.8, -4.], 61, 47), &local),
    ];
    for (mut band, zones) in grids {
        for class in [false, true] {
            if class {
                band.kind = relate_geo_raster::Kind::Class;
            }
            for weights in ["equal", "area"] {
                let scan = |tile_size, cache_tiles| {
                    let limits = Limits {
                        tile_size,
                        cache_tiles,
                        ..Limits::default()
                    };
                    let mut field = Field {
                        class,
                        ..Field::default()
                    };
                    let out = run(&band, &mut field, limits, zones, weights).unwrap();
                    (format!("{out:?}"), field.reads)
                };
                // One tile for the grid leaves the cells in scan order.
                let (expected, reads) = scan(128, 1);
                assert_eq!(reads.len(), 1);
                for tile_size in [1, 7, 16] {
                    for cache_tiles in [1, 3, 256] {
                        let (out, reads) = scan(tile_size, cache_tiles);
                        assert_eq!(out, expected, "{} {tile_size} {weights}", band.frame);
                        // At most once for each zone.
                        let tiles: HashSet<_> = reads.iter().collect();
                        assert!(reads.len() <= tiles.len() * zones.as_array().unwrap().len());
                    }
                }
            }
        }
    }
}

#[test]
fn a_zone_starts_with_the_tiles_in_the_cache() {
    // Two tiles side by side and a cache of one. The first zone leaves the
    // right one, which the second zone uses before it reads the left.
    let band = band("yard", [1., 0., 0., 0., 1., 0.], 16, 8);
    let all = "POLYGON((-1 -1,16 -1,16 8,-1 8,-1 -1))";
    let zones = json!([{"id": "a", "geometries": [all]}, {"id": "b", "geometries": [all]}]);
    let limits = Limits {
        tile_size: 8,
        cache_tiles: 1,
        ..Limits::default()
    };
    let mut field = Field::default();
    run(&band, &mut field, limits, &zones, "equal").unwrap();
    assert_eq!(field.reads, [(0, 0), (8, 0), (0, 0)]);
}

#[test]
fn a_later_zone_can_exceed_the_byte_budget_by_rereading_a_tile() {
    let band = band("yard", [1., 0., 0., 0., 1., 0.], 8, 16);
    // The higher rows come first in the geometry but last in tile order.
    // With room for just one tile, the lower rows must be read again.
    let high = "(-0.5 7.6,7.5 7.6,7.5 15.5,-0.5 15.5,-0.5 7.6)";
    let low = "(-0.5 -0.5,7.5 -0.5,7.5 7.4,-0.5 7.4,-0.5 -0.5)";
    let zones = json!([
        {"id": "both", "geometries": [format!("MULTIPOLYGON(({high}),({low}))")]},
        {"id": "low", "geometries": [format!("POLYGON({low})")]},
    ]);
    let limits = Limits {
        tile_size: 8,
        cache_tiles: 1,
        ..Limits::default()
    };
    let mut field = Field::default();
    let (out, _) = run(&band, &mut field, limits, &zones, "equal").unwrap();
    assert_eq!((out[0].included, out[1].included), (128, 64));
    assert_eq!(field.reads, [(0, 0), (0, 8), (0, 0)]);

    // Two 8 × 8 tiles at eight bytes per sample use the entire budget.
    let tight = Limits {
        max_bytes: 1_024,
        ..limits
    };
    let mut field = Field::default();
    let error = run(&band, &mut field, tight, &zones, "equal").unwrap_err();
    assert_eq!(
        error.to_string(),
        "decoded raster byte budget exceeded before window read"
    );
    assert_eq!(field.reads, [(0, 0), (0, 8)]);
}

#[test]
fn cached_cells_still_let_the_caller_cancel() {
    // All 10,000 cells are in one tile, so nothing is read after the first.
    let band = band("yard", [1., 0., 0., 0., 1., 0.], 100, 100);
    let zones = json!([{"id": "all", "geometries": [
        "POLYGON((-1 -1,100 -1,100 100,-1 100,-1 -1))"]}]);
    let mut field = Field::default();
    run(&band, &mut field, Limits::default(), &zones, "equal").unwrap();
    assert_eq!((field.reads.len(), field.checkpoints), (1, 4));
    let mut field = Field {
        allow: Some(2),
        ..Field::default()
    };
    let stopped = run(&band, &mut field, Limits::default(), &zones, "equal");
    assert_eq!(stopped.unwrap_err().to_string(), "cancelled");
}

#[test]
fn the_buffer_counts_the_listed_cells() {
    // 256 cells, a length that growth by doubling meets exactly. They hold
    // a place and area, an index and a value, and with area weights a pair.
    let band = band("yard", [1., 0., 0., 0., 1., 0.], 16, 16);
    let zones = json!([{"id": "all", "geometries": [
        "POLYGON((-1 -1,16 -1,16 16,-1 16,-1 -1))"]}]);
    for (weights, bytes) in [("equal", 28), ("area", 44)] {
        let (out, _) = run(
            &band,
            &mut Field::default(),
            Limits::default(),
            &zones,
            weights,
        )
        .unwrap();
        assert_eq!(out[0].included, 256);
        assert!(matches!(out[0].values, Some(Values::Continuous { .. })));
        assert_eq!(out[0].buffer_bytes, 256 * bytes);
    }
}
