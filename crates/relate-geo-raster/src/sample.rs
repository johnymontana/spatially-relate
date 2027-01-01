//! Point, longitudinal and signed transverse sampling.
use super::{
    axes::{Select, Slice},
    Band, Kind, Raster, Reader, EDGE_TOLERANCE,
};
use geo::{Coord, Geometry, LineString};
use relate_geo::{
    linear::{valid_point, LineIndex},
    overlay::validate_frame,
    Error, Georeference, Result, Space,
};
use serde::{Deserialize, Serialize};

#[derive(Debug, Default, Deserialize, Serialize, PartialEq, Clone, Copy)]
#[serde(rename_all = "camelCase")]
pub enum Method {
    #[default]
    Nearest,
    Bilinear,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Points {
    pub frame: String,
    pub points: Vec<[f64; 2]>,
    #[serde(default)]
    pub method: Method,
    /// One slice per axis of a stacked band.
    #[serde(default)]
    pub select: Select,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Profile {
    pub frame: String,
    pub line: Vec<[f64; 2]>,
    pub step_m: Option<f64>,
    pub stations_m: Option<Vec<f64>>,
    pub offsets_m: Option<Vec<f64>>,
    /// Physical (east,north) or (+x,+y) direction per station.
    pub tangents: Option<Vec<Option<[f64; 2]>>>,
    #[serde(default)]
    pub method: Method,
    /// One slice per axis of a stacked band.
    #[serde(default)]
    pub select: Select,
}

#[derive(Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Samples {
    pub station_m: Vec<f64>,
    pub offset_m: Vec<f64>,
    pub x: Vec<Option<f64>>,
    pub y: Vec<Option<f64>>,
    pub values: Vec<Option<f64>>,
    pub valid: Vec<u8>,
    /// 0 valid, 1 outside, 2 missing, 3 ambiguous tangent.
    pub quality: Vec<u8>,
    pub coverage: f64,
    pub length_m: Option<f64>,
    pub step_m: Option<f64>,
    pub valid_metres: Vec<f64>,
    pub method: Method,
    /// The slice read, which `Raster::selection` also reports.
    #[serde(skip)]
    pub selection: Vec<Slice>,
}

pub(crate) enum Observation {
    Valid(f64),
    Outside,
    Missing,
    Cusp,
}

impl Observation {
    /// The value and its quality code.
    pub(crate) fn split(self) -> (Option<f64>, u8) {
        match self {
            Observation::Valid(v) => (Some(v), 0),
            Observation::Outside => (None, 1),
            Observation::Missing => (None, 2),
            Observation::Cusp => (None, 3),
        }
    }
}

impl Samples {
    fn push(&mut self, xy: Option<Coord>, obs: Observation) {
        let (v, q) = obs.split();
        self.x.push(xy.map(|p| p.x));
        self.y.push(xy.map(|p| p.y));
        self.values.push(v);
        self.valid.push(u8::from(q == 0));
        self.quality.push(q);
    }
    fn finish(mut self) -> Self {
        self.coverage =
            self.valid.iter().filter(|&&v| v != 0).count() as f64 / self.valid.len().max(1) as f64;
        self
    }
}

fn unit(v: Coord) -> Option<Coord> {
    let r = v.x.hypot(v.y);
    (r > 1e-10 && r.is_finite()).then(|| v * (1. / r))
}

// Bisect incoming and outgoing unit directions. At a 180° turn the sum
// vanishes. Do not choose one leg based on input order.
fn tangent(index: &LineIndex, space: Space, m: f64, at: Coord) -> Result<Option<Coord>> {
    let measures = index.measures();
    let i = measures.partition_point(|&d| d < m - 1e-8);
    let j = measures.partition_point(|&d| d <= m + 1e-8);
    let local = |p| {
        if space == Space::Planar {
            p - at
        } else {
            Georeference::new(at, 0.).from_wgs84(p)
        }
    };
    let mut v = Coord { x: 0., y: 0. };
    if i > 0 {
        let before = index.at((m - 1.).max(measures[i - 1]))?;
        if let Some(t) = unit(local(before)) {
            v = v - t;
        }
    }
    if j < measures.len() {
        let after = index.at((m + 1.).min(measures[j]))?;
        if let Some(t) = unit(local(after)) {
            v = v + t;
        }
    }
    if v.x.hypot(v.y) < 1e-6 {
        return Ok(None);
    }
    Ok(unit(v))
}

impl<R: Reader> Raster<R> {
    pub(crate) fn check_method(&self, method: Method) -> Result<()> {
        if self.band.kind == Kind::Class && method != Method::Nearest {
            return Err(Error::msg("use nearest for categorical grids"));
        }
        Ok(())
    }

    /// The pixel position that a sample reads, or `None` off the grid.
    pub(crate) fn locate(&self, p: Coord) -> Option<Coord> {
        let Coord { x, mut y } = self.band.pixel_at(p);
        let (w, h) = (self.band.width as f64, self.band.height as f64);
        // Longitude is periodic: take the turn that falls on the grid.
        let x = self.band.wrap(x);
        // No row lies beyond a pole, so an edge that meets one is closed,
        // for the pole itself and for a position between the two.
        if self.band.period().is_some() && !(-0.5..h - 0.5).contains(&y) {
            let edge = if y < 0. { -0.5 } else { h - 0.5 };
            let pole = Coord {
                x: p.x,
                y: 90_f64.copysign(p.y),
            };
            if (self.band.pixel_at(pole).y - edge).abs() <= EDGE_TOLERANCE {
                y = y.clamp(0., h - 1.);
            }
        }
        let on_grid = (-0.5..w - 0.5).contains(&x) && (-0.5..h - 0.5).contains(&y);
        on_grid.then_some(Coord { x, y })
    }

    pub(crate) async fn observe(&mut self, p: Coord, method: Method) -> Result<Observation> {
        let Some(Coord { x, y }) = self.locate(p) else {
            return Ok(Observation::Outside);
        };
        let (w, h) = (self.band.width as f64, self.band.height as f64);
        let cyclic = self.band.full_circle();
        if method == Method::Nearest {
            // Just below half a cell the sum can round up to the next one.
            let index = |v: f64, dim: f64| (v + 0.5).floor().min(dim - 1.) as u32;
            let cell = self.cell(index(x, w), index(y, h)).await?;
            return Ok(cell.map_or(Observation::Missing, Observation::Valid));
        }
        // Clamp to edge centres inside the physical footprint only. The
        // columns of a full circle have no edge: the last meets the first.
        let axis = |v: f64, dim: f64, cyclic: bool| {
            let v = if cyclic { v } else { v.clamp(0., dim - 1.) };
            let v = if (v - v.round()).abs() < 1e-10 {
                v.round()
            } else {
                v
            };
            let base = v.floor();
            let index = |i: f64| if cyclic { i.rem_euclid(dim) } else { i } as u32;
            [(index(base), 1. - (v - base)), (index(base + 1.), v - base)]
        };
        let mut value = 0.;
        for (row, wy) in axis(y, h, false) {
            for (col, wx) in axis(x, w, cyclic) {
                if wx * wy == 0. {
                    continue;
                }
                let Some(v) = self.cell(col, row).await? else {
                    return Ok(Observation::Missing);
                };
                value += v * wx * wy;
            }
        }
        Ok(Observation::Valid(value))
    }

    /// Accept a position in the band's coordinates.
    pub(crate) fn position(&self, p: [f64; 2]) -> Result<Coord> {
        let p = Coord::from(p);
        // A grid with periodic longitude also takes 0–360° positions.
        let turned = self.band.period().is_some() && (180.0..=360.).contains(&p.x);
        if !valid_point(p, self.band.space()) && !(turned && p.y.abs() <= 90.) {
            return Err(Error::msg("invalid sample position"));
        }
        Ok(p)
    }

    pub async fn points(&mut self, q: Points) -> Result<Samples> {
        self.band.check(&q.frame)?;
        self.check_method(q.method)?;
        self.choose(&q.select, None)?;
        let mut result = Samples {
            method: q.method,
            selection: self.selection.clone(),
            ..Samples::default()
        };
        for p in q.points {
            self.tick().await?;
            let p = self.position(p)?;
            result.push(Some(p), self.observe(p, q.method).await?);
        }
        Ok(result.finish())
    }

    pub async fn profile(&mut self, q: Profile) -> Result<Samples> {
        self.band.check(&q.frame)?;
        self.check_method(q.method)?;
        self.choose(&q.select, None)?;
        let line = LineString::from(q.line);
        let space = validate_frame(&q.frame, &Geometry::LineString(line.clone()))?;
        let index = LineIndex::new(&line, space)?;
        let length = index.length_m();
        let stations = match (q.step_m, q.stations_m) {
            (Some(step), None) if step.is_finite() && step > 0. => {
                let n = (length / step).ceil();
                if n >= self.limits.max_cells as f64 {
                    return Err(Error::msg("profile exceeds cell budget"));
                }
                (0..n as usize)
                    .map(|i| i as f64 * step)
                    .filter(|&m| m < length)
                    .chain([length])
                    .collect()
            }
            (None, Some(stations))
                if !stations.is_empty() && !stations.windows(2).any(|s| s[0] >= s[1]) =>
            {
                stations
            }
            _ => return Err(Error::msg("supply positive stepM or increasing stationsM")),
        };
        let offsets = q.offsets_m.unwrap_or_else(|| vec![0.]);
        if offsets.is_empty()
            || offsets.iter().any(|x| !x.is_finite())
            || q.tangents
                .as_ref()
                .is_some_and(|ts| ts.len() != stations.len())
        {
            return Err(Error::msg(
                "supply offsets and at most one tangent per station",
            ));
        }
        if stations.len().saturating_mul(offsets.len()) > self.limits.max_cells as usize {
            return Err(Error::msg("profile exceeds cell budget"));
        }
        let mut result = Samples {
            length_m: Some(length),
            step_m: q.step_m,
            method: q.method,
            selection: self.selection.clone(),
            valid_metres: vec![0.; offsets.len()],
            ..Samples::default()
        };
        for (i, &m) in stations.iter().enumerate() {
            let at = index.at(m)?;
            let t = match q.tangents.as_ref().and_then(|ts| ts[i]) {
                Some(t) => unit(t.into()),
                None => tangent(&index, space, m, at)?,
            };
            for (j, &offset) in offsets.iter().enumerate() {
                self.tick().await?;
                let xy = if offset == 0. {
                    Some(at)
                } else {
                    t.map(|v| {
                        let shift = Coord {
                            x: -v.y * offset,
                            y: v.x * offset,
                        };
                        if space == Space::Planar {
                            at + shift
                        } else {
                            Georeference::new(at, 0.).to_wgs84(shift)
                        }
                    })
                };
                let obs = match xy {
                    Some(p) => self.observe(p, q.method).await?,
                    None => Observation::Cusp,
                };
                if i > 0
                    && matches!(obs, Observation::Valid(_))
                    && result.valid[(i - 1) * offsets.len() + j] != 0
                {
                    result.valid_metres[j] += m - stations[i - 1];
                }
                result.station_m.push(m);
                result.offset_m.push(offset);
                result.push(xy, obs);
            }
        }
        Ok(result.finish())
    }
}

/// Checked addition of co-registered ground and object height samples.
/// Elevations are physical values after scaling. Missing support on either
/// band stays missing in the result.
pub fn surface_from_height(
    ground: (&Band, &Samples),
    height: (&Band, &Samples),
) -> Result<Vec<Option<f64>>> {
    let ((ground_band, a), (height_band, b)) = (ground, height);
    if ground_band.kind != Kind::Ground || height_band.kind != Kind::Height {
        return Err(Error::msg("expected ground and object height"));
    }
    ground_band.compatible(height_band)?;
    if a.selection != b.selection {
        return Err(Error::msg("select the same time, level or other slice"));
    }
    if a.method != b.method || a.x != b.x || a.y != b.y || a.values.len() != b.values.len() {
        return Err(Error::msg("use the same sampling positions and method"));
    }
    Ok(a.values
        .iter()
        .zip(&b.values)
        .map(|(&x, &y)| x.zip(y).map(|(x, y)| x + y))
        .collect())
}
