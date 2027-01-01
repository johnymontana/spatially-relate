//! Horizontal view cone followed by a 3-D prism and grid traversal.
//! Rays use local metres and absolute elevations in the band's datum.
use super::{axes::Select, stats::polygons, Kind, Raster, Reader};
use geo::line_intersection::{line_intersection, LineIntersection};
use geo::{BoundingRect, Contains, Coord, Geometry, Line, Point};
use relate_geo::{index::SpatialIndex, overlay::edges, Error, Result, Space};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Observer {
    pub station_m: f64,
    pub deck: [f64; 3],
    pub eye_height_m: f64,
    pub heading_deg: f64,
    pub fov_deg: f64,
    pub range_m: f64,
    #[serde(default)]
    pub break_before: bool,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Target {
    pub id: String,
    pub points: Vec<[f64; 3]>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Prism {
    pub id: String,
    pub owner: Option<String>,
    pub geom: String,
    pub base_m: f64,
    pub top_m: f64,
    pub certain: bool,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SightLines {
    pub frame: String,
    pub datum: String,
    pub observers: Vec<Observer>,
    pub targets: Vec<Target>,
    #[serde(default)]
    pub obstacles: Vec<Prism>,
    #[serde(default)]
    pub complete_obstacles: bool,
    pub tolerance_m: f64,
    pub max_gap_m: f64,
    pub max_rays: usize,
    #[serde(default)]
    pub offset: usize,
    /// One slice per axis of a stacked band.
    #[serde(default)]
    pub select: Select,
}

#[derive(Clone, Copy, Debug, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub enum State {
    Visible,
    Blocked,
    OutOfView,
    Unknown,
}

#[derive(Clone, Debug, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct View {
    pub state: State,
    pub reason: &'static str,
    pub blocker: Option<String>,
}

impl View {
    fn new(state: State, reason: &'static str) -> Self {
        Self {
            state,
            reason,
            blocker: None,
        }
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Observation {
    pub observer_index: usize,
    pub station_m: f64,
    pub target: String,
    #[serde(flatten)]
    pub view: View,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Approach {
    pub start_m: f64,
    pub end_m: f64,
    pub target: String,
    pub occurrence: usize,
    #[serde(flatten)]
    pub view: View,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Visibility {
    pub rows: Vec<Observation>,
    pub windows: Vec<Approach>,
    pub rays: usize,
    pub complete: bool,
    pub next_station: Option<usize>,
    pub incomplete_m: Option<[f64; 2]>,
    pub complete_obstacles: bool,
    pub resolution_m: [f64; 2],
}

struct Model {
    shapes: Vec<Geometry>,
    tree: SpatialIndex,
}

struct Ray {
    line: Line,
    z0: f64,
    dz: f64,
    trim: f64,
}

impl Ray {
    fn height(&self, t: f64) -> f64 {
        self.z0 + self.dz * t
    }

    /// Intersect open prism interiors. Holes and thin intervening
    /// footprints are retained even at coarse terrain resolution.
    fn hits(&self, g: &Geometry, p: &Prism, tol: f64) -> bool {
        let line = self.line;
        let mut cuts = vec![self.trim, 1. - self.trim];
        let mut add = |c: Coord| {
            let t = if line.dx().abs() > line.dy().abs() {
                (c.x - line.start.x) / line.dx()
            } else {
                (c.y - line.start.y) / line.dy()
            };
            if t > self.trim && t < 1. - self.trim {
                cuts.push(t);
            }
        };
        for edge in edges(g) {
            match line_intersection(line, edge) {
                Some(LineIntersection::SinglePoint { intersection, .. }) => add(intersection),
                Some(LineIntersection::Collinear { intersection }) => {
                    add(intersection.start);
                    add(intersection.end);
                }
                None => (),
            }
        }
        cuts.sort_by(f64::total_cmp);
        cuts.windows(2).any(|w| {
            let (a, b) = (self.height(w[0]), self.height(w[1]));
            w[0] < w[1]
                && a.min(b) < p.top_m - tol
                && a.max(b) > p.base_m + tol
                && g.contains(&Point(
                    line.start + (line.end - line.start) * ((w[0] + w[1]) * 0.5),
                ))
        })
    }
}

fn axis(start: f64, d: f64) -> (i64, i64, f64, f64) {
    let i = if d < 0. {
        start.ceil() as i64 - 1
    } else {
        start.floor() as i64
    };
    if d == 0. {
        return (i, 0, f64::INFINITY, f64::INFINITY);
    }
    let step = if d > 0. { 1 } else { -1 };
    let next = (i + step.max(0)) as f64;
    (i, step, (next - start) / d, 1. / d.abs())
}

impl<R: Reader> Raster<R> {
    /// Traverse every cell with positive ray length, even for skew grids.
    /// A decisive block survives a gap elsewhere on the same ray.
    async fn terrain(&mut self, ray: &Ray, tol: f64) -> Result<Option<View>> {
        let a = self.band.pixel_at(ray.line.start);
        let b = self.band.pixel_at(ray.line.end);
        let v = b - a;
        let origin = a + v * ray.trim;
        if [a.x, a.y, b.x, b.y]
            .iter()
            .any(|x| !x.is_finite() || x.abs() > i32::MAX as f64)
        {
            return Err(Error::msg("sight line outside supported grid indices"));
        }
        let (mut x, dx, mut tx, sx) = axis(origin.x + 0.5, v.x);
        let (mut y, dy, mut ty, sy) = axis(origin.y + 0.5, v.y);
        let mut t = 0.;
        let mut gap = false;
        let end = 1. - 2. * ray.trim;
        while t < end {
            self.tick().await?;
            let next = tx.min(ty).min(end);
            if x < 0 || y < 0 || x >= self.band.width as i64 || y >= self.band.height as i64 {
                gap = true;
            } else if let Some(z) = self.cell(x as u32, y as u32).await? {
                let lowest = ray.height(t + ray.trim).min(ray.height(next + ray.trim));
                if z > lowest + tol {
                    return Ok(Some(View {
                        state: State::Blocked,
                        reason: "terrain",
                        blocker: Some(self.band.layer.clone()),
                    }));
                }
            } else {
                gap = true;
            }
            t = next;
            if tx <= t {
                tx += sx;
                x += dx;
            }
            if ty <= t {
                ty += sy;
                y += dy;
            }
        }
        Ok(gap.then(|| View::new(State::Unknown, "terrainGap")))
    }

    async fn trace(
        &mut self,
        q: &SightLines,
        model: &Model,
        s: &Observer,
        target: &str,
        point: [f64; 3],
    ) -> Result<View> {
        self.tick().await?;
        let [x, y, z] = s.deck;
        let [u, v, h] = point;
        let (dx, dy) = (u - x, v - y);
        let distance = dx.hypot(dy);
        if distance > s.range_m {
            return Ok(View::new(State::OutOfView, "range"));
        }
        if distance <= 2. * q.tolerance_m {
            return Ok(View::new(State::Unknown, "coincident"));
        }
        let yaw = (dx.atan2(dy).to_degrees() - s.heading_deg + 180.).rem_euclid(360.) - 180.;
        if yaw.abs() > s.fov_deg * 0.5 {
            return Ok(View::new(State::OutOfView, "heading"));
        }
        let z0 = z + s.eye_height_m;
        let ray = Ray {
            line: Line::new([x, y], [u, v]),
            z0,
            dz: h - z0,
            trim: q.tolerance_m / distance,
        };
        let mut uncertain = None;
        let mut candidates: Vec<_> = model.tree.candidates(&ray.line.bounding_rect()).collect();
        candidates.sort_unstable();
        for i in candidates {
            let p = &q.obstacles[i];
            if p.id == target || p.owner.as_deref() == Some(target) {
                continue;
            }
            if ray.hits(&model.shapes[i], p, q.tolerance_m) {
                if p.certain {
                    return Ok(View {
                        state: State::Blocked,
                        reason: "obstacle",
                        blocker: Some(p.id.clone()),
                    });
                }
                uncertain = Some(View {
                    state: State::Unknown,
                    reason: "uncertainObstacle",
                    blocker: Some(p.id.clone()),
                });
            }
        }
        if let Some(v) = self.terrain(&ray, q.tolerance_m).await? {
            return Ok(v);
        }
        Ok(uncertain.unwrap_or_else(|| {
            View::new(
                State::Visible,
                if q.complete_obstacles {
                    "modelClear"
                } else {
                    "partialModel"
                },
            )
        }))
    }

    pub async fn visibility(&mut self, q: SightLines) -> Result<Visibility> {
        self.band.check(&q.frame)?;
        self.choose(&q.select, None)?;
        if self.band.space() != Space::Planar
            || self.band.kind != Kind::Ground
            || self.band.units != "m"
            || q.datum != self.band.datum
            || q.datum.eq_ignore_ascii_case("unknown")
        {
            return Err(Error::msg("visibility requires a local ground grid in metres and matching known vertical datum"));
        }
        if !q.tolerance_m.is_finite()
            || q.tolerance_m < 0.
            || !q.max_gap_m.is_finite()
            || q.max_gap_m <= 0.
            || q.targets.is_empty()
            || q.offset > q.observers.len()
        {
            return Err(Error::msg(
                "invalid sight-line tolerance, maximum gap, targets or offset",
            ));
        }
        let mut ids = HashSet::new();
        for t in &q.targets {
            if t.id.trim().is_empty()
                || !ids.insert(&t.id)
                || t.points.is_empty()
                || t.points.iter().flatten().any(|v| !v.is_finite())
            {
                return Err(Error::msg(
                    "expected distinct targets with finite 3D coordinates",
                ));
            }
        }
        for (i, s) in q.observers.iter().enumerate() {
            if s.deck.iter().any(|v| !v.is_finite())
                || [
                    s.station_m,
                    s.eye_height_m,
                    s.heading_deg,
                    s.fov_deg,
                    s.range_m,
                ]
                .iter()
                .any(|v| !v.is_finite())
                || s.station_m < 0.
                || s.eye_height_m < 0.
                || s.range_m <= 0.
                || s.fov_deg <= 0.
                || s.fov_deg > 360.
                || i > 0 && q.observers[i - 1].station_m >= s.station_m
            {
                return Err(Error::msg(
                    "expected increasing, finite observers with positive range and FOV up to 360°",
                ));
            }
        }
        ids.clear();
        let mut shapes = vec![];
        for p in &q.obstacles {
            if p.id.trim().is_empty()
                || !ids.insert(&p.id)
                || !p.top_m.is_finite()
                || !p.base_m.is_finite()
                || p.top_m <= p.base_m
            {
                return Err(Error::msg("invalid or duplicate obstacle prism"));
            }
            shapes.push(polygons(&q.frame, &p.geom)?);
        }
        let model = Model {
            tree: SpatialIndex::bulk_load(&shapes),
            shapes,
        };
        let mut result = Visibility {
            rows: vec![],
            windows: vec![],
            rays: 0,
            complete: true,
            next_station: None,
            incomplete_m: None,
            complete_obstacles: q.complete_obstacles,
            resolution_m: self.band.resolution(),
        };
        let mut last = vec![None; q.targets.len()];
        let per_station = q.targets.iter().map(|t| t.points.len()).sum::<usize>();
        for (i, s) in q.observers.iter().enumerate().skip(q.offset) {
            if per_station > q.max_rays - result.rays {
                result.complete = false;
                result.next_station = Some(i);
                result.incomplete_m = Some([s.station_m, q.observers.last().unwrap().station_m]);
                break;
            }
            let gap = i == q.offset
                || s.break_before
                || s.station_m - q.observers[i - 1].station_m > q.max_gap_m
                || ((s.heading_deg - q.observers[i - 1].heading_deg + 180.).rem_euclid(360.)
                    - 180.)
                    .abs()
                    >= 90.;
            for (j, t) in q.targets.iter().enumerate() {
                let mut best = View::new(State::OutOfView, "heading");
                let rank = |v: &View| match v.state {
                    State::Visible => 3,
                    State::Unknown => 2,
                    State::Blocked => 1,
                    State::OutOfView => 0,
                };
                for (k, &point) in t.points.iter().enumerate() {
                    let v = self.trace(&q, &model, s, &t.id, point).await?;
                    result.rays += 1;
                    if k == 0 || rank(&v) > rank(&best) {
                        best = v;
                    }
                }
                result.rows.push(Observation {
                    observer_index: i,
                    station_m: s.station_m,
                    target: t.id.clone(),
                    view: best.clone(),
                });
                if let Some(w) = last[j]
                    .and_then(|ix: usize| result.windows.get_mut(ix))
                    .filter(|w| !gap && w.view == best)
                {
                    w.end_m = s.station_m;
                } else {
                    last[j] = Some(result.windows.len());
                    result.windows.push(Approach {
                        start_m: s.station_m,
                        end_m: s.station_m,
                        target: t.id.clone(),
                        occurrence: i,
                        view: best,
                    });
                }
            }
        }
        Ok(result)
    }
}
