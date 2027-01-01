//! Points and zones evaluated along one axis of a stacked band in one
//! call, with optional reductions over the slices.
use super::{
    axes::{Along, Run, Select},
    sample::Method,
    stats::{Footprint, Weights, Zone},
    Kind, Raster, Reader,
};
use relate_geo::{Error, Result};
use serde::{Deserialize, Serialize};
use std::{collections::HashSet, mem::size_of};

#[derive(Debug, Deserialize, Serialize, PartialEq, Eq, Clone, Copy)]
#[serde(rename_all = "camelCase")]
pub enum Statistic {
    Mean,
    Min,
    Max,
    Sum,
    /// Least squares slope per unit of the axis coordinate.
    Trend,
}

/// Thresholds one reduction can take. Each adds a column per place.
pub const MAX_THRESHOLDS: usize = 16;

/// A comparison of a slice's decoded value with a number, in the units of
/// the band. It is the plain comparison of 64-bit floats, without a
/// tolerance. Written as an object with one key, `{"greaterThan": 35}`.
#[derive(Debug, Deserialize, Serialize, PartialEq, Clone, Copy)]
#[serde(rename_all = "camelCase")]
pub enum Threshold {
    GreaterThan(f64),
    AtLeast(f64),
    LessThan(f64),
    AtMost(f64),
}

impl Threshold {
    fn passes(self, value: f64) -> bool {
        match self {
            Self::GreaterThan(t) => value > t,
            Self::AtLeast(t) => value >= t,
            Self::LessThan(t) => value < t,
            Self::AtMost(t) => value <= t,
        }
    }
    /// The key and number of its JSON form.
    pub(crate) fn parts(self) -> (&'static str, f64) {
        match self {
            Self::GreaterThan(t) => ("greaterThan", t),
            Self::AtLeast(t) => ("atLeast", t),
            Self::LessThan(t) => ("lessThan", t),
            Self::AtMost(t) => ("atMost", t),
        }
    }
}

/// Statistics, thresholds or both.
#[derive(Debug, Deserialize, Clone)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Reduce {
    #[serde(default)]
    pub statistics: Vec<Statistic>,
    /// Count the valid slices that pass each of these.
    #[serde(default)]
    pub thresholds: Vec<Threshold>,
    /// Valid slices needed for a result. Every slice by default.
    pub min_count: Option<u32>,
}

fn keep() -> bool {
    true
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PointSeries {
    pub frame: String,
    pub points: Vec<[f64; 2]>,
    #[serde(default)]
    pub method: Method,
    #[serde(default)]
    pub select: Select,
    pub along: Along,
    pub reduce: Option<Reduce>,
    /// Return a value per point and slice. Only a reduction can do without.
    #[serde(default = "keep")]
    pub series: bool,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ZoneSeries {
    pub frame: String,
    pub zones: Vec<Zone>,
    #[serde(default)]
    pub min_coverage: f64,
    #[serde(default)]
    pub weights: Weights,
    #[serde(default)]
    pub select: Select,
    pub along: Along,
    pub reduce: Option<Reduce>,
}

/// One entry per point or zone. Statistics that were not asked for are
/// absent, and a missing result is NaN, which JSON writes as null.
#[derive(Debug, Default, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct Reduced {
    pub min_count: u32,
    /// Slices with a value.
    pub count: Vec<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mean: Option<Vec<f64>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub min: Option<Vec<f64>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max: Option<Vec<f64>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sum: Option<Vec<f64>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub trend: Option<Vec<f64>>,
    /// One per threshold, in the order of the request.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub thresholds: Vec<Passed>,
}

/// The threshold and, per point or zone, how many of the `count` valid
/// slices pass it. NaN marks a missing result, as in the other columns.
#[derive(Debug, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct Passed {
    #[serde(flatten)]
    pub threshold: Threshold,
    pub passed: Vec<f64>,
}

/// Columns hold point `p` and slice `s` at `p * coordinates.len() + s`.
#[derive(Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PointColumns {
    pub axis: String,
    /// Index on the axis of the first slice.
    pub first_index: u32,
    pub coordinates: Vec<f64>,
    pub x: Vec<f64>,
    pub y: Vec<f64>,
    /// NaN where `quality` is not 0.
    pub values: Vec<f64>,
    /// 0 valid, 1 outside, 2 missing.
    pub quality: Vec<u8>,
    /// Share of the points with a value, per slice.
    pub coverage: Vec<f64>,
    pub method: Method,
    pub reduced: Option<Reduced>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ZoneHead {
    pub id: String,
    pub included: u32,
    pub outside: u32,
    /// Present with area weights only.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub included_area_m2: Option<f64>,
}

/// Columns hold zone `z` and slice `s` at `z * coordinates.len() + s`.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ZoneColumns {
    pub axis: String,
    /// Index on the axis of the first slice.
    pub first_index: u32,
    pub coordinates: Vec<f64>,
    pub zones: Vec<ZoneHead>,
    pub valid: Vec<u32>,
    pub coverage: Vec<f64>,
    pub valid_area_m2: Vec<f64>,
    /// NaN, like `min` and `max`, without data or below `minCoverage`.
    pub mean: Vec<f64>,
    pub min: Vec<f64>,
    pub max: Vec<f64>,
    pub method: &'static str,
    #[serde(skip_serializing_if = "Weights::is_equal")]
    pub weights: Weights,
    /// Cells of all zones held between slices.
    pub buffer_bytes: usize,
    pub reduced: Option<Reduced>,
}

/// Running statistics of the valid slices at one place.
#[derive(Clone, Default)]
struct Fold {
    count: u32,
    sum: f64,
    min: f64,
    max: f64,
    // Means and centred products, updated per slice. Coordinates are
    // relative to the first slice, because the spacing of large ones such
    // as days since 1850 would otherwise lose digits.
    x: f64,
    y: f64,
    xx: f64,
    xy: f64,
}

impl Fold {
    fn add(&mut self, x: f64, y: f64) {
        if self.count == 0 {
            (self.min, self.max) = (y, y);
        }
        self.count += 1;
        self.sum += y;
        self.min = self.min.min(y);
        self.max = self.max.max(y);
        let n = self.count as f64;
        let dx = x - self.x;
        self.x += dx / n;
        self.y += (y - self.y) / n;
        self.xx += dx * (x - self.x);
        self.xy += dx * (y - self.y);
    }
    fn value(&self, statistic: Statistic) -> f64 {
        match statistic {
            Statistic::Mean => self.sum / self.count as f64,
            Statistic::Min => self.min,
            Statistic::Max => self.max,
            Statistic::Sum => self.sum,
            Statistic::Trend => self.xy / self.xx,
        }
    }
}

struct Folds {
    statistics: Vec<Statistic>,
    min_count: u32,
    folds: Vec<Fold>,
    /// Each threshold with its passing slices per place.
    thresholds: Vec<(Threshold, Vec<u32>)>,
}

impl Folds {
    fn new(
        reduce: Option<Reduce>,
        kind: Kind,
        slices: usize,
        places: usize,
    ) -> Result<Option<Self>> {
        let Some(reduce) = reduce else {
            return Ok(None);
        };
        if kind == Kind::Class {
            return Err(Error::msg("class codes cannot be reduced over an axis"));
        }
        let min_count = reduce.min_count.unwrap_or(slices as u32);
        let idle = reduce.statistics.is_empty() && reduce.thresholds.is_empty();
        if idle || !(1..=slices as u32).contains(&min_count) {
            return Err(Error::msg(
                "reduce needs statistics or thresholds, and minCount from 1 to the number of slices",
            ));
        }
        if reduce.thresholds.len() > MAX_THRESHOLDS
            || reduce.thresholds.iter().any(|t| !t.parts().1.is_finite())
        {
            return Err(Error::msg(format!(
                "reduce takes at most {MAX_THRESHOLDS} thresholds, each a finite number"
            )));
        }
        Ok(Some(Self {
            statistics: reduce.statistics,
            min_count,
            folds: vec![Fold::default(); places],
            thresholds: reduce
                .thresholds
                .into_iter()
                .map(|t| (t, vec![0; places]))
                .collect(),
        }))
    }

    /// Enter the value of one valid slice.
    fn add(&mut self, place: usize, x: f64, y: f64) {
        self.folds[place].add(x, y);
        for (threshold, passed) in &mut self.thresholds {
            passed[place] += u32::from(threshold.passes(y));
        }
    }

    fn finish(self) -> Result<Reduced> {
        let mut reduced = Reduced {
            min_count: self.min_count,
            count: self.folds.iter().map(|f| f.count).collect(),
            ..Reduced::default()
        };
        for statistic in self.statistics {
            // A slope takes two slices whatever the minimum.
            let need = match statistic {
                Statistic::Trend => self.min_count.max(2),
                _ => self.min_count,
            };
            let mut column = Vec::with_capacity(self.folds.len());
            for fold in &self.folds {
                column.push(if fold.count < need {
                    f64::NAN
                } else {
                    finite(fold.value(statistic))?
                });
            }
            *match statistic {
                Statistic::Mean => &mut reduced.mean,
                Statistic::Min => &mut reduced.min,
                Statistic::Max => &mut reduced.max,
                Statistic::Sum => &mut reduced.sum,
                Statistic::Trend => &mut reduced.trend,
            } = Some(column);
        }
        for (threshold, passed) in self.thresholds {
            let passed = passed.into_iter().zip(&self.folds).map(|(n, fold)| {
                if fold.count < self.min_count {
                    f64::NAN
                } else {
                    f64::from(n)
                }
            });
            reduced.thresholds.push(Passed {
                threshold,
                passed: passed.collect(),
            });
        }
        Ok(reduced)
    }
}

/// NaN means missing, so an overflow must not pass for a result.
fn finite(v: f64) -> Result<f64> {
    if !v.is_finite() {
        return Err(Error::msg("series exceeds the supported numeric range"));
    }
    Ok(v)
}

/// One included cell of the grid with its area.
struct Cell {
    col: u32,
    row: u32,
    area: f64,
}

impl<R: Reader> Raster<R> {
    fn run(&mut self, select: &Select, along: &Along) -> Result<Run> {
        self.choose(select, Some(along))?
            .ok_or_else(|| Error::msg("supply the axis of the series"))
    }

    /// The order that visits places tile by tile, so that one slice reads
    /// a tile once even when the cache holds a single tile. Only bilinear
    /// samples between two tiles can read one again. Results are stored by
    /// place and do not depend on the order.
    fn by_tile(&self, places: impl Iterator<Item = (u32, u32)>) -> Vec<u32> {
        let n = self.limits.tile_size;
        let keys: Vec<_> = places.map(|(col, row)| (row / n, col / n)).collect();
        let mut order: Vec<u32> = (0..keys.len() as u32).collect();
        order.sort_by_key(|&i| keys[i as usize]);
        order
    }

    /// Sample positions in every slice of a run. Costs one cell of the
    /// budget per position and slice, checked before the first read.
    pub async fn point_series(&mut self, q: PointSeries) -> Result<PointColumns> {
        self.band.check(&q.frame)?;
        self.check_method(q.method)?;
        let run = self.run(&q.select, &q.along)?;
        let slices = run.coordinates.len();
        if !q.series && q.reduce.is_none() {
            return Err(Error::msg("series false needs reduce"));
        }
        self.reserve((q.points.len() as u64).saturating_mul(slices as u64))?;
        let mut folds = Folds::new(q.reduce, self.band.kind, slices, q.points.len())?;
        let points = q
            .points
            .iter()
            .map(|&p| self.position(p))
            .collect::<Result<Vec<_>>>()?;
        let order = self.by_tile(points.iter().map(|&p| {
            // A position off the grid reads nothing, so its place is free.
            self.locate(p)
                .map_or((0, 0), |at| ((at.x + 0.5) as u32, (at.y + 0.5) as u32))
        }));
        let held = if q.series { points.len() * slices } else { 0 };
        let mut values = vec![f64::NAN; held];
        let mut quality = vec![0; held];
        let mut coverage = Vec::with_capacity(slices);
        for (s, &coordinate) in run.coordinates.iter().enumerate() {
            self.index[run.axis] = run.first + s as u32;
            let elapsed = coordinate - run.coordinates[0];
            let mut valid = 0;
            for &i in &order {
                let i = i as usize;
                self.tick().await?;
                let (value, code) = self.observe(points[i], q.method).await?.split();
                if q.series {
                    quality[i * slices + s] = code;
                }
                let Some(value) = value else { continue };
                valid += 1;
                if q.series {
                    values[i * slices + s] = value;
                }
                if let Some(folds) = &mut folds {
                    folds.add(i, elapsed, value);
                }
            }
            coverage.push(valid as f64 / points.len().max(1) as f64);
        }
        Ok(PointColumns {
            axis: q.along.axis,
            first_index: run.first,
            coordinates: run.coordinates,
            x: points.iter().map(|p| p.x).collect(),
            y: points.iter().map(|p| p.y).collect(),
            values,
            quality,
            coverage,
            method: q.method,
            reduced: folds.map(Folds::finish).transpose()?,
        })
    }

    /// Summarise zones in every slice of a run. A reduction runs over the
    /// slice means: space first, then the axis. A threshold is compared
    /// with those means too, which does not give the share of a zone's area
    /// that passes. Costs the candidate centres
    /// once, then every included cell per slice, and at least one per zone
    /// and slice, checked before the first read.
    pub async fn zone_series(&mut self, q: ZoneSeries) -> Result<ZoneColumns> {
        self.band.check(&q.frame)?;
        if !(0.0..=1.).contains(&q.min_coverage) {
            return Err(Error::msg("expected coverage in [0,1]"));
        }
        if self.band.kind == Kind::Class {
            return Err(Error::msg(
                "class codes have no mean, select one slice for a histogram",
            ));
        }
        let run = self.run(&q.select, &q.along)?;
        let slices = run.coordinates.len();
        let mut folds = Folds::new(q.reduce, self.band.kind, slices, q.zones.len())?;
        let by_area = q.weights == Weights::Area;
        let (width, height) = (self.band.width as i32, self.band.height as i32);
        // Test geometry once. The cells of zone `z` are `ends[z - 1]..ends[z]`.
        let mut ids = HashSet::new();
        let mut heads = vec![];
        let mut cells: Vec<Cell> = vec![];
        let mut ends = vec![];
        for zone in q.zones {
            if zone.id.trim().is_empty() || !ids.insert(zone.id.clone()) {
                return Err(Error::msg("zone IDs must be unique and non-empty"));
            }
            let footprint = Footprint::new(&self.band, &q.frame, &zone)?;
            let (mut included, mut outside, mut total) = (0, 0, 0.);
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
                        included += 1;
                        let area = self.band.area_m2(x as f64, y as f64);
                        total += area;
                        if x < 0 || y < 0 || x >= width || y >= height {
                            outside += 1;
                        } else {
                            cells.push(Cell {
                                col: x as u32,
                                row: y as u32,
                                area,
                            });
                        }
                    }
                }
            }
            ends.push(cells.len());
            heads.push(ZoneHead {
                id: zone.id,
                included,
                outside,
                included_area_m2: by_area.then_some(total),
            });
        }
        let empty = {
            let starts = std::iter::once(&0).chain(&ends);
            starts.zip(&ends).filter(|(a, b)| a == b).count()
        };
        self.reserve(((cells.len() + empty) as u64).saturating_mul(slices as u64))?;
        let order = self.by_tile(cells.iter().map(|c| (c.col, c.row)));
        let mut values = vec![f64::NAN; cells.len()];
        let held = heads.len() * slices;
        let mut out = ZoneColumns {
            axis: q.along.axis,
            first_index: run.first,
            coordinates: vec![],
            zones: vec![],
            valid: vec![0; held],
            coverage: vec![0.; held],
            valid_area_m2: vec![0.; held],
            mean: vec![f64::NAN; held],
            min: vec![f64::NAN; held],
            max: vec![f64::NAN; held],
            method: "pixelCenter",
            weights: q.weights,
            buffer_bytes: cells.capacity() * size_of::<Cell>()
                + order.capacity() * size_of::<u32>()
                + values.capacity() * size_of::<f64>(),
            reduced: None,
        };
        for (s, &coordinate) in run.coordinates.iter().enumerate() {
            self.index[run.axis] = run.first + s as u32;
            let elapsed = coordinate - run.coordinates[0];
            for &i in &order {
                self.tick().await?;
                let cell = &cells[i as usize];
                // A valid cell is never NaN.
                values[i as usize] = self.cell(cell.col, cell.row).await?.unwrap_or(f64::NAN);
            }
            let mut start = 0;
            for (z, (&end, head)) in ends.iter().zip(&heads).enumerate() {
                if start == end {
                    self.tick().await?;
                }
                // Add up in scan order whatever order the tiles came in.
                let (mut valid, mut area, mut sum) = (0_u32, 0., 0.);
                let (mut min, mut max) = (f64::INFINITY, f64::NEG_INFINITY);
                for (cell, &v) in cells[start..end].iter().zip(&values[start..end]) {
                    if v.is_nan() {
                        continue;
                    }
                    valid += 1;
                    area += cell.area;
                    sum += if by_area { v * cell.area } else { v };
                    min = min.min(v);
                    max = max.max(v);
                }
                start = end;
                let coverage = match head.included_area_m2 {
                    // The same areas in the same order: full coverage is 1.
                    Some(total) if total > 0. => area / total,
                    Some(_) => 0.,
                    None => valid as f64 / head.included.max(1) as f64,
                };
                let at = z * slices + s;
                out.valid[at] = valid;
                out.coverage[at] = coverage;
                out.valid_area_m2[at] = area;
                // Cells without area cannot weigh anything.
                let weighs = !by_area || area > 0.;
                if valid == 0 || !weighs || coverage < q.min_coverage {
                    continue;
                }
                let mean = finite(sum / if by_area { area } else { valid as f64 })?;
                (out.mean[at], out.min[at], out.max[at]) = (mean, min, max);
                if let Some(folds) = &mut folds {
                    folds.add(z, elapsed, mean);
                }
            }
        }
        out.coordinates = run.coordinates;
        out.zones = heads;
        out.reduced = folds.map(Folds::finish).transpose()?;
        Ok(out)
    }
}
