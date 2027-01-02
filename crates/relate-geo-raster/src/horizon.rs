//! Sample the apparent terrain horizon toward each absolute target.
//! This is a height diagnostic, independent of the visibility prism model.
use super::{axes::Select, sample::Method, visibility::State, Kind, Raster, Reader, SEMI_MAJOR_M};
use geo::Coord;
use relate_geo::{Error, Result, Space};
use serde::{Deserialize, Serialize};

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Station {
    /// Absolute coordinates in the grid frame and vertical datum.
    pub deck: [f64; 3],
    /// Applied to deck Z exactly once.
    pub eye_height_m: f64,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct HorizonQuery {
    pub frame: String,
    pub datum: String,
    pub observers: Vec<Station>,
    /// Absolute X, Y, Z, including the target height of interest.
    pub targets: Vec<[f64; 3]>,
    pub step_m: f64,
    #[serde(default)]
    pub curvature_coefficient: f64,
    /// Uniform height above terrain for sensitivity analysis.
    #[serde(default)]
    pub canopy_m: f64,
    /// Radius around each observer left free of that canopy.
    #[serde(default)]
    pub clearing_m: f64,
    #[serde(default)]
    pub complete_obstacles: bool,
    pub max_rays: usize,
    #[serde(default)]
    pub offset: usize,
    #[serde(default)]
    pub select: Select,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Crest {
    pub kind: &'static str,
    /// Absolute obstructing surface before curvature correction.
    pub point: [f64; 3],
    pub distance_m: f64,
    pub ground_m: f64,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Ray {
    pub observer_index: usize,
    pub target_index: usize,
    pub distance_m: f64,
    pub azimuth_deg: Option<f64>,
    pub state: State,
    pub reason: &'static str,
    pub ground_m: Option<f64>,
    pub minimum_height_m: Option<f64>,
    pub margin_m: Option<f64>,
    pub min_clearance_m: Option<f64>,
    pub horizon_deg: Option<f64>,
    pub crest: Option<Crest>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Horizon {
    pub offset: usize,
    pub next_station: Option<usize>,
    pub complete: bool,
    pub complete_obstacles: bool,
    pub rows: Vec<Ray>,
}

impl HorizonQuery {
    fn validate(&self) -> Result<()> {
        if self.observers.is_empty()
            || self.targets.is_empty()
            || self.offset > self.observers.len()
            || self.max_rays < self.targets.len()
        {
            return Err(Error::msg("supply observers, targets, a valid offset and a ray budget for at least one observer"));
        }
        if !self.step_m.is_finite()
            || self.step_m <= 0.
            || [self.curvature_coefficient, self.canopy_m, self.clearing_m]
                .iter()
                .any(|&x| !x.is_finite() || x < 0.)
            || self.targets.iter().flatten().any(|v| !v.is_finite())
            || self.observers.iter().any(|s| {
                s.deck.iter().any(|v| !v.is_finite())
                    || !s.eye_height_m.is_finite()
                    || s.eye_height_m < 0.
                    || !(s.deck[2] + s.eye_height_m).is_finite()
            })
        {
            return Err(Error::msg("expected finite coordinates, positive step and nonnegative curvature, eye height, canopy and clearing"));
        }
        Ok(())
    }

    fn cover(&self, distance: f64) -> f64 {
        if distance < self.clearing_m {
            0.
        } else {
            self.canopy_m
        }
    }
}

impl<R: Reader> Raster<R> {
    /// Each page contains complete observers. A failed read or exhausted cell
    /// budget fails the entire page so the caller can retry the same offset.
    pub async fn horizon(&mut self, q: HorizonQuery) -> Result<Horizon> {
        self.band.check(&q.frame)?;
        self.choose(&q.select, None)?;
        if self.band.space() != Space::Planar
            || self.band.kind != Kind::Ground
            || self.band.units != "m"
            || q.datum != self.band.datum
            || q.datum.trim().eq_ignore_ascii_case("unknown")
        {
            return Err(Error::msg(
                "horizon requires local ground in metres with a matching known vertical datum",
            ));
        }
        q.validate()?;
        let count = (q.observers.len() - q.offset).min(q.max_rays / q.targets.len());
        let end = q.offset + count;
        self.reserve((count * q.targets.len()) as u64)?;
        let mut rows = Vec::new();
        for i in q.offset..end {
            for j in 0..q.targets.len() {
                rows.push(self.horizon_ray(&q, i, j).await?);
            }
        }
        let complete = end == q.observers.len();
        Ok(Horizon {
            offset: q.offset,
            complete,
            next_station: (!complete).then_some(end),
            complete_obstacles: q.complete_obstacles,
            rows,
        })
    }

    async fn horizon_ray(&mut self, q: &HorizonQuery, i: usize, j: usize) -> Result<Ray> {
        self.tick().await?;
        let station = &q.observers[i];
        let [x, y, z] = station.deck;
        let eye = z + station.eye_height_m;
        let [u, v, target] = q.targets[j];
        let start = Coord { x, y };
        let finish = Coord { x: u, y: v };
        let delta = finish - start;
        let distance = delta.x.hypot(delta.y);
        let mut row = Ray {
            observer_index: i,
            target_index: j,
            distance_m: distance,
            azimuth_deg: None,
            state: State::Unknown,
            reason: "coincident",
            ground_m: None,
            minimum_height_m: None,
            margin_m: None,
            min_clearance_m: None,
            horizon_deg: None,
            crest: None,
        };
        if distance == 0. {
            return Ok(row);
        }
        if !distance.is_finite() {
            return Err(Error::msg("nonfinite horizon distance"));
        }
        row.azimuth_deg = Some(delta.x.atan2(delta.y).to_degrees().rem_euclid(360.));
        row.reason = "terrainGap";
        let Some(origin) = self.observe(start, Method::Bilinear).await?.split().0 else {
            return Ok(row);
        };
        if eye <= origin + q.cover(0.) {
            row.state = State::Blocked;
            row.reason = "blockedEye";
            return Ok(row);
        }
        if self.locate(finish).is_none() {
            return Ok(row);
        }

        // No step traverses more than half a grid interval on either axis.
        // Include at least one interior sample and the exact target.
        let pixels = self.band.pixel_at(finish) - self.band.pixel_at(start);
        let intervals = (distance / q.step_m)
            .max(2. * pixels.x.abs())
            .max(2. * pixels.y.abs())
            .max(2.)
            .ceil() as u64;
        self.reserve(intervals)?;
        let drop = q.curvature_coefficient / (2. * SEMI_MAJOR_M);
        let apparent_target = target - drop * distance * distance;
        let mut slope = f64::NEG_INFINITY;
        let mut least = f64::INFINITY;
        for k in 1..=intervals {
            self.tick().await?;
            let t = k as f64 / intervals as f64;
            let d = t * distance;
            let p = if k == intervals {
                finish
            } else {
                start + delta * t
            };
            let Some(ground) = self.observe(p, Method::Bilinear).await?.split().0 else {
                row.crest = None;
                return Ok(row);
            };
            let surface = ground + q.cover(d);
            let apparent = surface - drop * d * d;
            let tangent = (apparent - eye) / d;
            let clearance = eye + (apparent_target - eye) * t - apparent;
            if !tangent.is_finite() || !clearance.is_finite() {
                return Err(Error::msg("nonfinite horizon sample"));
            }
            if tangent > slope {
                slope = tangent;
                row.crest = Some(Crest {
                    kind: if surface > ground {
                        "canopy"
                    } else {
                        "terrain"
                    },
                    point: [p.x, p.y, surface],
                    distance_m: d,
                    ground_m: ground,
                });
            }
            if k == intervals {
                // Undo curvature at the target to recover height above ground.
                let threshold = if tangent == slope {
                    q.cover(d)
                } else {
                    (eye + slope * distance + drop * distance * distance - ground).max(q.cover(d))
                };
                let margin = target - ground - threshold;
                if !threshold.is_finite() || !margin.is_finite() {
                    return Err(Error::msg("nonfinite horizon result"));
                }
                row.ground_m = Some(ground);
                row.minimum_height_m = Some(threshold);
                row.margin_m = Some(margin);
                row.min_clearance_m = Some(least);
                row.horizon_deg = Some(slope.atan().to_degrees());
                (row.state, row.reason) = if margin < 0. {
                    (State::Blocked, row.crest.as_ref().unwrap().kind)
                } else if q.complete_obstacles {
                    (State::Visible, "modelClear")
                } else {
                    (State::Unknown, "partialModel")
                };
            } else {
                least = least.min(clearance);
            }
        }
        Ok(row)
    }
}
