//! Centre-in-polygon zonal statistics with an explicit denominator.
use super::{Kind, Raster, Reader};
use geo::{Contains, Coord, CoordsIter, Geometry, Point, Validation};
use relate_geo::{
    overlay::{edges, validate_frame},
    wkt_io, Error, Result,
};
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

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Zones {
    pub frame: String,
    pub zones: Vec<Zone>,
    #[serde(default)]
    pub min_coverage: f64,
    #[serde(default)]
    pub percentiles: Vec<f64>,
}

#[derive(Debug, Serialize, PartialEq)]
#[serde(rename_all = "camelCase", untagged)]
pub enum Values {
    Class {
        histogram: BTreeMap<i64, u32>,
    },
    Continuous {
        min: f64,
        max: f64,
        mean: f64,
        median: f64,
        percentiles: Vec<(f64, f64)>,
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
    pub values: Option<Values>,
    pub method: &'static str,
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

/// Whether ring edges along one edge of the chart cover the points just
/// before and just after `at`. `level` is a pole's latitude, or the
/// longitude of one side of the ±180° meridian.
fn covered(shapes: &[Geometry], pole: bool, level: f64, at: f64) -> (bool, bool) {
    let mut sides = (false, false);
    for edge in shapes.iter().flat_map(edges) {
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
/// pole, excluding the ends of that cover.
fn on_chart_edge(shapes: &[Geometry], p: Coord) -> bool {
    if p.y.abs() != 90. {
        return [-180., 180.]
            .into_iter()
            .all(|lon| covered(shapes, false, lon, p.y) == (true, true));
    }
    if p.x.abs() == 180. {
        return covered(shapes, true, p.y, 180.).0 && covered(shapes, true, p.y, -180.).1;
    }
    covered(shapes, true, p.y, p.x) == (true, true)
}

fn percentile(sorted: &[f64], p: f64) -> f64 {
    let i = (p / 100.) * (sorted.len() - 1) as f64;
    let (a, b) = (sorted[i.floor() as usize], sorted[i.ceil() as usize]);
    a + (b - a) * i.fract()
}

impl<R: Reader> Raster<R> {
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
        let mut ids = HashSet::new();
        let mut out = vec![];
        for zone in q.zones {
            if zone.id.trim().is_empty() || !ids.insert(zone.id.clone()) {
                return Err(Error::msg("zone IDs must be unique and non-empty"));
            }
            let parse = |geoms: &[String]| {
                geoms
                    .iter()
                    .map(|g| polygons(&q.frame, g))
                    .collect::<Result<Vec<_>>>()
            };
            let shapes = parse(&zone.geometries)?;
            let exclude = parse(&zone.exclude)?;
            // One box per component avoids visiting the empty gap between
            // distant group members. Each centre is owned by its first box.
            let period = self.band.period();
            let cyclic = self.band.full_circle();
            let last = self.band.width as f64 - 1.;
            let mut boxes = vec![];
            for shape in &shapes {
                let parts = match shape {
                    Geometry::Polygon(p) => std::slice::from_ref(p),
                    Geometry::MultiPolygon(m) => &m.0,
                    _ => unreachable!(),
                };
                for poly in parts {
                    let (mut x0, mut y0, mut x1, mut y1) = (
                        f64::INFINITY,
                        f64::INFINITY,
                        f64::NEG_INFINITY,
                        f64::NEG_INFINITY,
                    );
                    for coord in poly.exterior().coords_iter() {
                        let Coord { x, y } = self.band.pixel_at(coord);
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
                        let (y0, y1) = (y0.ceil() as i32, y1.floor() as i32);
                        let (mut c0, mut c1) = (x0.ceil(), x1.floor());
                        if cyclic {
                            // Every column beyond the seam is a real one.
                            (c0, c1) = (c0.max(0.), c1.min(last));
                        }
                        boxes.push((c0 as i32, y0, c1 as i32, y1));
                        // Zones use -180..180. Where the grid's own
                        // longitudes are a turn away, visit those columns.
                        for turn in period.iter().flat_map(|&p| [-p, p]) {
                            let c0 = (x0 + turn - 1e-9).ceil().max(0.);
                            let c1 = (x1 + turn + 1e-9).floor().min(last);
                            if c0 <= c1 {
                                boxes.push((c0 as i32, y0, c1 as i32, y1));
                            }
                        }
                    }
                }
            }
            let mut summary = Summary {
                id: zone.id,
                included: 0,
                valid: 0,
                outside: 0,
                coverage: 0.,
                valid_area_m2: 0.,
                values: None,
                method: "pixelCenter",
                buffer_bytes: 0,
            };
            let mut samples = Vec::new();
            for (i, &(x0, y0, x1, y1)) in boxes.iter().enumerate() {
                if x0 > x1 || y0 > y1 {
                    continue;
                }
                for y in y0..=y1 {
                    for x in x0..=x1 {
                        self.tick().await?;
                        if boxes[..i]
                            .iter()
                            .any(|&(a, b, c, d)| a <= x && x <= c && b <= y && y <= d)
                        {
                            continue;
                        }
                        let mut p = self.band.world(x as f64, y as f64);
                        // A real column: its centre in the zones' -180..180,
                        // and no further than a pole.
                        let mut turned = false;
                        if period.is_some() {
                            turned = 0 <= x && x < self.band.width as i32;
                            if !turned {
                                // A turn of longitude may put a position
                                // beyond the columns on a real one, which
                                // another box visits.
                                if self.band.wrap(x as f64) < last + 0.5 {
                                    continue;
                                }
                            } else {
                                if p.x.abs() > 180. {
                                    p.x = (p.x + 180.).rem_euclid(360.) - 180.;
                                }
                                p.y = p.y.clamp(-90., 90.);
                            }
                        }
                        let row = 0 <= y && y < self.band.height as i32;
                        let edge = turned && (p.x.abs() == 180. || row && p.y.abs() == 90.);
                        let inside = |zone: &[Geometry]| {
                            zone.iter().any(|g| g.contains(&Point(p)))
                                || edge && on_chart_edge(zone, p)
                        };
                        if !inside(&shapes) || inside(&exclude) {
                            continue;
                        }
                        summary.included += 1;
                        if x < 0
                            || y < 0
                            || x >= self.band.width as i32
                            || y >= self.band.height as i32
                        {
                            summary.outside += 1;
                        } else if let Some(value) = self.cell(x as u32, y as u32).await? {
                            summary.valid += 1;
                            summary.valid_area_m2 += self.band.area_m2(x as f64, y as f64);
                            samples.push(value);
                        }
                    }
                }
            }
            summary.buffer_bytes = samples.capacity() * size_of::<f64>();
            summary.coverage = summary.valid as f64 / summary.included.max(1) as f64;
            if summary.valid > 0 && summary.coverage >= q.min_coverage {
                summary.values = Some(if self.band.kind == Kind::Class {
                    let mut histogram = BTreeMap::new();
                    for v in samples {
                        if v.abs() > 9_007_199_254_740_991. {
                            return Err(Error::msg("class code exceeds safe integer range"));
                        }
                        *histogram.entry(v as i64).or_default() += 1;
                    }
                    Values::Class { histogram }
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
                    }
                });
            }
            out.push(summary);
        }
        Ok(out)
    }
}
