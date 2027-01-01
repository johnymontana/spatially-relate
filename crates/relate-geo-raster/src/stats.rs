//! Centre-in-polygon zonal statistics with an explicit denominator.
use super::{axes::Select, Band, Kind, Raster, Reader, EDGE_TOLERANCE};
use geo::{Contains, Coord, CoordsIter, Geometry, LinesIter, Point, Polygon, Validation};
use relate_geo::{overlay::validate_frame, wkt_io, Error, Result};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Zone {
    pub id: String,
    pub geometries: Vec<String>,
    #[serde(default)]
    pub exclude: Vec<String>,
}

/// What an included centre weighs in coverage and statistics.
#[derive(Debug, Default, Deserialize, Serialize, PartialEq, Eq, Clone, Copy)]
#[serde(rename_all = "camelCase")]
pub enum Weights {
    /// One per centre.
    #[default]
    Equal,
    /// The area of its cell, as summed in `valid_area_m2`.
    Area,
}

impl Weights {
    pub(crate) fn is_equal(&self) -> bool {
        *self == Self::Equal
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Zones {
    pub frame: String,
    pub zones: Vec<Zone>,
    #[serde(default)]
    pub min_coverage: f64,
    #[serde(default)]
    pub percentiles: Vec<f64>,
    #[serde(default)]
    pub weights: Weights,
    /// One slice per axis of a stacked band.
    #[serde(default)]
    pub select: Select,
}

/// The optional fields are present with area weights only.
#[derive(Debug, Serialize, PartialEq)]
#[serde(rename_all = "camelCase", rename_all_fields = "camelCase", untagged)]
pub enum Values {
    Class {
        histogram: BTreeMap<i64, u32>,
        /// Valid cell area per code.
        #[serde(skip_serializing_if = "Option::is_none")]
        area_m2: Option<BTreeMap<i64, f64>>,
    },
    Continuous {
        min: f64,
        max: f64,
        mean: f64,
        median: f64,
        percentiles: Vec<(f64, f64)>,
        /// Weighted population standard deviation.
        #[serde(skip_serializing_if = "Option::is_none")]
        std: Option<f64>,
        /// Sum of value × cell area. The mean is this over `valid_area_m2`.
        #[serde(skip_serializing_if = "Option::is_none")]
        integral_m2: Option<f64>,
    },
}

#[derive(Debug, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Summary {
    pub id: String,
    pub included: u32,
    pub valid: u32,
    pub outside: u32,
    pub coverage: f64,
    pub valid_area_m2: f64,
    /// The area of every included cell, the denominator of `coverage`
    /// with area weights.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub included_area_m2: Option<f64>,
    pub values: Option<Values>,
    pub method: &'static str,
    #[serde(skip_serializing_if = "Weights::is_equal")]
    pub weights: Weights,
    pub buffer_bytes: usize,
}

pub(crate) fn polygons(frame: &str, s: &str) -> Result<Geometry> {
    let g = wkt_io::parse(s)?;
    validate_frame(frame, &g)?;
    if !matches!(g, Geometry::Polygon(_) | Geometry::MultiPolygon(_)) || !g.is_valid() {
        return Err(Error::msg("expected a valid polygon or multipolygon"));
    }
    Ok(g)
}

fn parts(shape: &Geometry) -> &[Polygon] {
    match shape {
        Geometry::Polygon(p) => std::slice::from_ref(p),
        Geometry::MultiPolygon(m) => &m.0,
        _ => unreachable!(),
    }
}

/// Whether one polygon's ring edges along one edge of the chart cover the
/// points just before and just after `at`. `level` is a pole's latitude, or
/// the longitude of one side of the ±180° meridian.
fn covered(polygon: &Polygon, pole: bool, level: f64, at: f64) -> (bool, bool) {
    let mut sides = (false, false);
    for edge in polygon.lines_iter() {
        let (fixed, run) = if pole {
            ([edge.start.y, edge.end.y], [edge.start.x, edge.end.x])
        } else {
            ([edge.start.x, edge.end.x], [edge.start.y, edge.end.y])
        };
        if fixed == [level; 2] {
            let (low, high) = (run[0].min(run[1]), run[0].max(run[1]));
            sides.0 |= low < at && at <= high;
            sides.1 |= low <= at && at < high;
        }
    }
    sides
}

/// Whether a centre on the ±180° meridian or at a pole lies within a zone.
/// Both are edges of the chart: a zone that continues across the meridian
/// is split there, and a pole is drawn as a parallel. A centre on either
/// is on a ring, so no polygon contains it. It counts when ring edges along
/// the chart edge cover it, from both sides of the meridian or along the
/// pole, excluding the ends of that cover. One polygon has to cover both
/// directions: where two members meet end to end, the centre lies on their
/// common boundary, as its neighbours off the chart edge do.
fn on_chart_edge(shapes: &[Geometry], p: Coord) -> bool {
    let any = |pole, level, at, test: fn((bool, bool)) -> bool| {
        let mut polygons = shapes.iter().flat_map(parts);
        polygons.any(|polygon| test(covered(polygon, pole, level, at)))
    };
    if p.y.abs() != 90. {
        return [-180., 180.]
            .into_iter()
            .all(|lon| any(false, lon, p.y, |s| s.0 && s.1));
    }
    if p.x.abs() == 180. {
        return any(true, p.y, 180., |s| s.0) && any(true, p.y, -180., |s| s.1);
    }
    any(true, p.y, p.x, |s| s.0 && s.1)
}

fn percentile(sorted: &[f64], p: f64) -> f64 {
    let i = (p / 100.) * (sorted.len() - 1) as f64;
    let (a, b) = (sorted[i.floor() as usize], sorted[i.ceil() as usize]);
    a + (b - a) * i.fract()
}

/// Sort weighted samples by value, then weight.
fn order(samples: &mut [(f64, f64)]) {
    samples.sort_unstable_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
}

/// Replace each ordered sample's weight by its position for
/// `weighted_percentile`. The first is at zero. Each next one lies
/// further by the mean of its weight and the previous one's, so equal
/// weights space the samples evenly.
fn place(samples: &mut [(f64, f64)]) {
    let (mut at, mut previous) = (0., None);
    for (_, weight) in samples {
        if let Some(w) = previous {
            at += (w + *weight) / 2.;
        }
        previous = Some(*weight);
        *weight = at;
    }
}

/// Interpolate linearly at `p` percent of the last position. With equal
/// weights this is `percentile`.
fn weighted_percentile(placed: &[(f64, f64)], p: f64) -> f64 {
    let (highest, end) = placed[placed.len() - 1];
    let at = (p / 100.) * end;
    let i = placed.partition_point(|&(_, position)| position <= at);
    let Some(&(b, next)) = placed.get(i) else {
        return highest;
    };
    let (a, position) = placed[i - 1];
    a + (b - a) * ((at - position) / (next - position))
}

/// The parsed geometry of one zone and the boxes of cells to visit.
pub(crate) struct Footprint {
    shapes: Vec<Geometry>,
    exclude: Vec<Geometry>,
    /// Columns and rows from the first to the last, both included.
    pub boxes: Vec<(i32, i32, i32, i32)>,
    /// Rounding error of a column near ±180°, in columns.
    slack: f64,
}

impl Footprint {
    pub fn new(band: &Band, frame: &str, zone: &Zone) -> Result<Self> {
        let parse = |geoms: &[String]| {
            geoms
                .iter()
                .map(|g| polygons(frame, g))
                .collect::<Result<Vec<_>>>()
        };
        let shapes = parse(&zone.geometries)?;
        let exclude = parse(&zone.exclude)?;
        // One box per component avoids visiting the empty gap between
        // distant group members. Each centre is owned by its first box.
        let period = band.period();
        let cyclic = band.full_circle();
        let last = band.width as f64 - 1.;
        // Rounding error of a column near ±180°, in columns: a few units
        // of the last place of a full turn, which outgrows any fixed
        // fraction of a cell as the step shrinks.
        let slack = period.map_or(0., |p| (4. * f64::EPSILON * p).max(1e-9));
        let mut boxes = vec![];
        for shape in &shapes {
            for poly in parts(shape) {
                let (mut x0, mut y0, mut x1, mut y1) = (
                    f64::INFINITY,
                    f64::INFINITY,
                    f64::NEG_INFINITY,
                    f64::NEG_INFINITY,
                );
                // Rounding may put a row or column on the edge of the
                // chart just past a zone that ends there. Visit it too.
                let (mut rows, mut columns) = (0., 0.);
                for coord in poly.exterior().coords_iter() {
                    if period.is_some() && coord.y.abs() == 90. {
                        rows = EDGE_TOLERANCE;
                    }
                    if period.is_some() && coord.x.abs() == 180. {
                        columns = slack;
                    }
                    let Coord { x, y } = band.pixel_at(coord);
                    if !x.is_finite()
                        || !y.is_finite()
                        || x.abs() > i32::MAX as f64
                        || y.abs() > i32::MAX as f64
                    {
                        return Err(Error::msg("zone outside supported pixel index range"));
                    }
                    x0 = x0.min(x);
                    y0 = y0.min(y);
                    x1 = x1.max(x);
                    y1 = y1.max(y);
                }
                if x0 <= x1 {
                    let (y0, y1) = ((y0 - rows).ceil() as i32, (y1 + rows).floor() as i32);
                    let (mut c0, mut c1) = ((x0 - columns).ceil(), (x1 + columns).floor());
                    if cyclic {
                        // Every column beyond the seam is a real one.
                        (c0, c1) = (c0.max(0.), c1.min(last));
                    }
                    // Leave out columns beyond the grid that a turn
                    // puts on it. The boxes below visit the real ones.
                    for &p in period.iter().filter(|_| !cyclic) {
                        for turn in [-p, p] {
                            let a = (turn - 0.5 + slack).ceil().max(c0);
                            let b = (turn + last + 0.5 - slack).ceil() - 1.;
                            let b = b.min(c1);
                            if a <= b {
                                boxes.push((c0 as i32, y0, a as i32 - 1, y1));
                                c0 = b + 1.;
                            }
                        }
                    }
                    boxes.push((c0 as i32, y0, c1 as i32, y1));
                    // Zones use -180..180. Where the grid's own
                    // longitudes are a turn away, visit those columns.
                    for turn in period.iter().flat_map(|&p| [-p, p]) {
                        let c0 = (x0 + turn - slack).ceil().max(0.);
                        let c1 = (x1 + turn + slack).floor().min(last);
                        if c0 <= c1 {
                            boxes.push((c0 as i32, y0, c1 as i32, y1));
                        }
                    }
                }
            }
        }
        Ok(Self {
            shapes,
            exclude,
            boxes,
            slack,
        })
    }

    /// Whether the zone includes this centre and box `i` is the first one
    /// to visit it.
    pub fn includes(&self, band: &Band, i: usize, x: i32, y: i32) -> bool {
        if self.boxes[..i]
            .iter()
            .any(|&(a, b, c, d)| a <= x && x <= c && b <= y && y <= d)
        {
            return false;
        }
        let mut p = band.world(x as f64, y as f64);
        let mut edge = false;
        if band.period().is_some() {
            if 0 <= x && x < band.width as i32 {
                // A real column: its centre in the zones'
                // -180..180.
                if p.x.abs() > 180. {
                    p.x = (p.x + 180.).rem_euclid(360.) - 180.;
                }
            } else {
                // A turn of longitude may put a position
                // beyond the columns on a real one, which
                // another box visits.
                if band.wrap(x as f64) < band.width as f64 - 0.5 {
                    return false;
                }
                // Both sides of the meridian may have such
                // a column. Count the one at 180°.
                if (p.x.abs() - 180.).abs() <= self.slack * band.affine[0].abs() {
                    let east = band.pixel_at(Coord { x: 180., y: p.y }).x;
                    if p.x < 0. && (east - east.round()).abs() <= self.slack {
                        return false;
                    }
                    p.x = 180_f64.copysign(p.x);
                }
            }
            // No row lies beyond a pole. One on it, with or
            // without rounding, ends there.
            let row = 0 <= y && y < band.height as i32;
            let past = p.y.abs() - 90.;
            if !row && past > EDGE_TOLERANCE * band.affine[4].abs() {
                return false;
            }
            p.y = p.y.clamp(-90., 90.);
            edge = p.x.abs() == 180. || p.y.abs() == 90.;
        }
        let inside = |zone: &[Geometry]| {
            zone.iter().any(|g| g.contains(&Point(p))) || edge && on_chart_edge(zone, p)
        };
        inside(&self.shapes) && !inside(&self.exclude)
    }
}

/// One included cell of the grid.
pub(crate) struct Cell {
    pub col: u32,
    pub row: u32,
    /// Its area, or NaN until something needs it.
    pub area: f64,
}

/// What a zone includes, on the grid and beyond it.
pub(crate) struct Included {
    pub count: u32,
    pub outside: u32,
    /// The area of every included cell, with area weights only.
    pub area_m2: Option<f64>,
}

impl<R: Reader> Raster<R> {
    /// Append the cells of the grid that a zone includes to `cells`, in
    /// scan order: box by box, then row by row. Costs one cell of the
    /// budget per candidate centre and reads nothing. Area weights need the
    /// area of every cell. Otherwise `areas` says whether to work it out
    /// here, which takes a geodesic polygon per cell on a rotated grid.
    pub(crate) async fn include(
        &mut self,
        footprint: &Footprint,
        weights: Weights,
        areas: bool,
        cells: &mut Vec<Cell>,
    ) -> Result<Included> {
        let (width, height) = (self.band.width as i32, self.band.height as i32);
        let (mut count, mut outside) = (0, 0);
        let mut area_m2 = (weights == Weights::Area).then_some(0.);
        for (i, &(x0, y0, x1, y1)) in footprint.boxes.iter().enumerate() {
            if x0 > x1 {
                continue;
            }
            for y in y0..=y1 {
                for x in x0..=x1 {
                    self.tick().await?;
                    if !footprint.includes(&self.band, i, x, y) {
                        continue;
                    }
                    count += 1;
                    let on_grid = (0..width).contains(&x) && (0..height).contains(&y);
                    outside += u32::from(!on_grid);
                    // A centre beyond the grid only counts in the total.
                    if !on_grid && area_m2.is_none() {
                        continue;
                    }
                    let area = if areas || area_m2.is_some() {
                        self.band.area_m2(x as f64, y as f64)
                    } else {
                        f64::NAN
                    };
                    if let Some(total) = &mut area_m2 {
                        *total += area;
                    }
                    if on_grid {
                        cells.push(Cell {
                            col: x as u32,
                            row: y as u32,
                            area,
                        });
                    }
                }
            }
        }
        Ok(Included {
            count,
            outside,
            area_m2,
        })
    }

    /// Summarise the centres each zone includes. A zone reads each of its
    /// tiles once, whatever the cache holds. Costs one cell of the budget
    /// per candidate centre.
    pub async fn zones(&mut self, q: Zones) -> Result<Vec<Summary>> {
        self.band.check(&q.frame)?;
        if !(0.0..=1.).contains(&q.min_coverage)
            || q.percentiles.iter().any(|x| !(0.0..=100.).contains(x))
        {
            return Err(Error::msg(
                "expected coverage in [0,1], percentiles in [0,100]",
            ));
        }
        if self.band.kind == Kind::Class && !q.percentiles.is_empty() {
            return Err(Error::msg("class codes have a histogram, no percentiles"));
        }
        self.choose(&q.select, None)?;
        let by_area = q.weights == Weights::Area;
        let mut ids = HashSet::new();
        let mut out = vec![];
        for zone in q.zones {
            if zone.id.trim().is_empty() || !ids.insert(zone.id.clone()) {
                return Err(Error::msg("zone IDs must be unique and non-empty"));
            }
            let footprint = Footprint::new(&self.band, &q.frame, &zone)?;
            let mut cells = vec![];
            let included = self
                .include(&footprint, q.weights, false, &mut cells)
                .await?;
            let visits = self.by_tile(cells.iter().map(|c| (c.col, c.row)));
            // A valid cell is never NaN.
            let mut samples = vec![f64::NAN; cells.len()];
            for (n, &i) in visits.iter().enumerate() {
                // The cells are already charged, so only let the caller cancel.
                if (n + 1).is_multiple_of(2048) {
                    self.reader.checkpoint().await?;
                }
                let cell = &mut cells[i as usize];
                if let Some(value) = self.cell(cell.col, cell.row).await? {
                    samples[i as usize] = value;
                    if !by_area {
                        // Only valid cells need one, and a missing value is
                        // cheap. Here the caller can still cancel.
                        cell.area = self.band.area_m2(cell.col as f64, cell.row as f64);
                    }
                }
            }
            // Add up in scan order whatever order the tiles came in, because
            // rounding of a sum depends on its order.
            let (mut valid, mut valid_area_m2) = (0, 0.);
            // Each valid value with its cell area.
            let mut weighted = Vec::with_capacity(if by_area { cells.len() } else { 0 });
            for (cell, &value) in cells.iter().zip(&samples) {
                if value.is_nan() {
                    continue;
                }
                valid += 1;
                valid_area_m2 += cell.area;
                if by_area {
                    weighted.push((value, cell.area));
                }
            }
            samples.retain(|v| !by_area && !v.is_nan());
            let mut summary = Summary {
                id: zone.id,
                included: included.count,
                valid,
                outside: included.outside,
                coverage: 0.,
                valid_area_m2,
                included_area_m2: included.area_m2,
                values: None,
                method: "pixelCenter",
                weights: q.weights,
                buffer_bytes: cells.capacity() * size_of::<Cell>()
                    + visits.capacity() * size_of::<u32>()
                    + samples.capacity() * size_of::<f64>()
                    + weighted.capacity() * size_of::<(f64, f64)>(),
            };
            summary.coverage = match summary.included_area_m2 {
                // The same areas in the same order: full coverage is exactly 1.
                Some(total) if total > 0. => summary.valid_area_m2 / total,
                Some(_) => 0.,
                None => summary.valid as f64 / summary.included.max(1) as f64,
            };
            // Cells without area cannot weigh anything.
            let weighs = !by_area || summary.valid_area_m2 > 0.;
            if summary.valid > 0 && weighs && summary.coverage >= q.min_coverage {
                summary.values = Some(if self.band.kind == Kind::Class {
                    let mut histogram = BTreeMap::new();
                    let mut area_m2 = by_area.then(BTreeMap::new);
                    let codes = samples.into_iter().map(|v| (v, 0.)).chain(weighted);
                    for (v, area) in codes {
                        if v.abs() > 9_007_199_254_740_991. {
                            return Err(Error::msg("class code exceeds safe integer range"));
                        }
                        *histogram.entry(v as i64).or_default() += 1;
                        if let Some(areas) = &mut area_m2 {
                            *areas.entry(v as i64).or_default() += area;
                        }
                    }
                    Values::Class { histogram, area_m2 }
                } else if by_area {
                    order(&mut weighted);
                    let total = summary.valid_area_m2;
                    let integral: f64 = weighted.iter().map(|&(v, area)| v * area).sum();
                    let mean = integral / total;
                    let spread: f64 = weighted
                        .iter()
                        .map(|&(v, area)| area * (v - mean).powi(2))
                        .sum();
                    place(&mut weighted);
                    Values::Continuous {
                        min: weighted[0].0,
                        max: weighted[weighted.len() - 1].0,
                        mean,
                        median: weighted_percentile(&weighted, 50.),
                        percentiles: q
                            .percentiles
                            .iter()
                            .map(|&p| (p, weighted_percentile(&weighted, p)))
                            .collect(),
                        std: Some((spread / total).sqrt()),
                        integral_m2: Some(integral),
                    }
                } else {
                    samples.sort_unstable_by(f64::total_cmp);
                    Values::Continuous {
                        min: samples[0],
                        max: samples[samples.len() - 1],
                        mean: samples.iter().sum::<f64>() / samples.len() as f64,
                        median: percentile(&samples, 50.),
                        percentiles: q
                            .percentiles
                            .iter()
                            .map(|&p| (p, percentile(&samples, p)))
                            .collect(),
                        std: None,
                        integral_m2: None,
                    }
                });
            }
            out.push(summary);
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Limits, Window, AREAS};
    use serde_json::json;
    use std::{
        future::Future,
        task::{Context, Poll, Waker},
    };

    /// A field with a value in every tenth column only.
    struct Sparse;
    impl Reader for Sparse {
        async fn read(&mut self, w: Window) -> Result<Vec<f64>> {
            let cells = (0..w.height).flat_map(|_| w.x..w.x + w.width);
            Ok(cells
                .map(|x| if x % 10 == 0 { 1. } else { f64::NAN })
                .collect())
        }
    }

    #[test]
    fn equal_weights_work_out_the_area_of_valid_cells_only() {
        // On a rotated grid each area is a geodesic polygon.
        let band: Band = serde_json::from_value(json!({
            "source": "model", "layer": "field", "kind": "continuous", "frame": "WGS84",
            "datum": "unknown", "units": "K", "affine": [0.02, 0.005, -10., -0.005, 0.02, 0.],
            "pixel": "center", "width": 100, "height": 50,
        }))
        .unwrap();
        let zone = "POLYGON((-11 -2,-7 -2,-7 2,-11 2,-11 -2))";
        for (weights, areas) in [("equal", 500), ("area", 5_000)] {
            let mut grid = Raster::new(band.clone(), Sparse, Limits::default()).unwrap();
            let q = json!({"frame": "WGS84", "weights": weights,
                "zones": [{"id": "all", "geometries": [zone]}]});
            AREAS.set(0);
            let run = grid.zones(serde_json::from_value(q).unwrap());
            let Poll::Ready(out) =
                std::pin::pin!(run).poll(&mut Context::from_waker(Waker::noop()))
            else {
                panic!("unexpected asynchronous I/O");
            };
            let out = out.unwrap();
            // Centres beyond the grid count with area weights only.
            let beyond = if weights == "area" { out[0].outside } else { 0 };
            assert_eq!(
                (out[0].included - out[0].outside, out[0].valid),
                (5_000, 500)
            );
            assert_eq!(AREAS.get(), areas + beyond);
            assert!(out[0].valid_area_m2 > 0.);
        }
    }

    #[test]
    fn weighted_percentiles_interpolate_between_placed_samples() {
        // Values 10, 20 and 30 with weights 1, 1 and 2 lie at 0, 1 and 2.5.
        let mut samples = vec![(30., 2.), (10., 1.), (20., 1.)];
        order(&mut samples);
        place(&mut samples);
        assert_eq!(samples, [(10., 0.), (20., 1.), (30., 2.5)]);
        let at = |p| weighted_percentile(&samples, p);
        assert_eq!([at(0.), at(40.), at(100.)], [10., 20., 30.]);
        assert_eq!(at(25.), 16.25);
        // Half of 2.5 is a quarter of a 1.5 gap past 20.
        assert!((at(50.) - (20. + 10. / 6.)).abs() < 1e-12);
        assert!((at(90.) - (20. + 10. * 1.25 / 1.5)).abs() < 1e-12);
        // Among equal values the lighter comes first, whatever the input order.
        let mut ties = vec![(1., 3.), (2., 1.), (1., 1.)];
        order(&mut ties);
        place(&mut ties);
        assert_eq!(ties, [(1., 0.), (1., 2.), (2., 4.)]);
        assert_eq!(weighted_percentile(&ties, 75.), 1.5);
        // Equal weights give the unweighted rule, and one sample is itself.
        let values = [1., 2., 2., 4., 4., 5., 6.];
        let mut even: Vec<_> = values.iter().map(|&v| (v, 1.)).collect();
        place(&mut even);
        for p in [0., 12.5, 50., 90., 99., 100.] {
            assert_eq!(weighted_percentile(&even, p), percentile(&values, p));
        }
        assert_eq!(weighted_percentile(&[(7., 0.)], 50.), 7.);
    }
}
