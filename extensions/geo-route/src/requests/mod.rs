//! Non-writing street requests. Resolve mandatory waypoints once, including
//! for the alternative search. No command session or run log holds a track.
//!
//! Shared between the command session and the persistent browser router.
//! The callback is the only suspension point. In the browser it yields to
//! the worker and propagates aborts. Command execution is synchronous.
mod command;
use crate::{Opts, Street};
pub use command::Query;
use geo::{Coord, LineString};
use relate_geo::network::{
    matching::{Fix, MatchOptions, Matcher},
    positions::{self, Alternatives, Candidate, Journey, Leg, Pin, Position},
    Arc, Network, Snapper,
};
use serde::Deserialize;
use serde_json::{json, Value};

pub struct Routing<'a> {
    pub street: &'a Street,
    pub opts: &'a Opts,
}

/// One closure on a router snapshot. Edge mode discriminates parallel
/// pieces by key where possible. Junction mode closes the whole pair.
pub struct Closure {
    pub a: usize,
    pub b: usize,
    pub line: Vec<Coord<f64>>,
    directions: Vec<String>,
}

impl Closure {
    pub fn at(street: &Street, opts: &Opts, at: Coord) -> Result<Self, String> {
        let net = &street.net;
        if !relate_geo::linear::valid_point(at, net.space()) {
            return Err("invalid closure position".into());
        }
        let snap = street.snapper(opts).snap(at).ok_or_else(|| {
            format!(
                "closure is farther than {} m from the network",
                crate::fmt_num(opts.max_snap_m)
            )
        })?;
        let arc = net.arc(snap.arc);
        Ok(Self {
            a: arc.from,
            b: arc.to,
            line: net.arc_line(snap.arc),
            directions: if opts.edge_snap {
                std::iter::once(snap.arc)
                    .chain(net.opposite(snap.arc))
                    .map(|id| net.arc(id).key.as_deref().map(str::to_owned))
                    .collect::<Option<Vec<_>>>()
                    .unwrap_or_default()
            } else {
                vec![]
            },
        })
    }

    pub fn matches(&self, arc: &Arc) -> bool {
        if self.directions.is_empty() {
            (arc.from == self.a && arc.to == self.b) || (arc.from == self.b && arc.to == self.a)
        } else {
            arc.key
                .as_deref()
                .is_some_and(|k| self.directions.iter().any(|s| s == k))
        }
    }
}

fn pin_json(net: &Network, p: &Pin) -> Value {
    let (key, segment, fraction) = match p.position {
        Position::Junction(n) => (Some(net.key(n)), None, None),
        Position::Interior(id, f) => (None, net.arc(id).key.as_deref(), Some(f)),
    };
    json!({"key":key,"segmentKey":segment,"fraction":fraction,"approachM":p.approach_m,"at":[p.at.x,p.at.y]})
}

fn spans(net: &Network, leg: &Leg) -> Vec<Value> {
    leg.spans
        .iter()
        .map(|s| {
            json!({"key":net.arc(s.arc).key.as_deref(),"startFraction":s.start,
        "endFraction":s.end,"lengthM":s.length_m(net),"cost":s.cost(net)})
        })
        .collect()
}

fn geometry(line: &LineString) -> Value {
    if let [p] = line.0.as_slice() {
        json!({"type":"Point", "coordinates":[p.x,p.y]})
    } else {
        json!({"type":"LineString", "coordinates":line.0.iter().map(|p|[p.x,p.y]).collect::<Vec<_>>()})
    }
}

fn failure(reason: &str, leg: usize, stop: Option<usize>) -> Value {
    json!({"ok":false,"reason":reason,"leg":leg,"stop":stop})
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Stop {
    Key(String),
    Point([f64; 2]),
}

impl Routing<'_> {
    fn pins(&self, stops: &[Value]) -> Result<Vec<Pin>, Value> {
        if stops.len() < 2 {
            return Err(failure("too-few-stops", 0, None));
        }
        let net = &self.street.net;
        let snapper = self.street.snapper(self.opts);
        stops
            .iter()
            .enumerate()
            .map(|(i, s)| {
                let err = |reason| failure(reason, i.saturating_sub(1), Some(i));
                match serde_json::from_value(s.clone()).map_err(|_| err("invalid-stop"))? {
                    Stop::Key(key) => net
                        .node(&key)
                        .map(|n| net.junction_pin(n))
                        .ok_or_else(|| err("unknown-junction")),
                    Stop::Point([x, y]) => {
                        let c = Coord { x, y };
                        if !relate_geo::linear::valid_point(c, net.space())
                            || self.street.check_position(&snapper, c).is_err()
                        {
                            return Err(err("invalid-stop"));
                        }
                        snapper
                            .pin(c, self.opts.edge_snap)
                            .ok_or_else(|| err("unsnapped"))
                    }
                }
            })
            .collect()
    }

    fn describe_journey(&self, pins: &[Pin], path: &Journey) -> Result<Value, String> {
        let net = &self.street.net;
        let mut line = LineString(vec![pins[0].at]);
        let mut legs = vec![];
        let mut arrival = None;
        let (mut cost, mut length) = (0., 0.);
        for (i, leg) in path.iter().enumerate() {
            let part = net
                .leg_line(leg, &pins[i], &pins[i + 1])
                .map_err(|e| e.to_string())?;
            legs.push(
                json!({"index":i,"geometry":geometry(&part),"segments":spans(net,leg),
                "from":pin_json(net,&pins[i]),"to":pin_json(net,&pins[i+1]),
                "offsetM":length,"endM":length+leg.length_m,"lengthM":leg.length_m,
                "cost":leg.cost,"unit":self.opts.costing.unit(),
                "junctions":leg.nodes.iter().map(|&n|net.key(n)).collect::<Vec<_>>()}),
            );
            if self.opts.turns {
                let mut steps =
                    crate::turns::maneuvers(net, leg, &mut arrival, self.opts.costing.unit());
                if let Some(first) = steps.first_mut() {
                    first["at"] = json!([pins[i].at.x, pins[i].at.y]);
                }
                let travel = leg.spans.iter().map(|s| s.cost(net)).sum::<f64>();
                legs[i]["travelCost"] = json!(travel);
                legs[i]["turnCost"] = json!(steps
                    .iter()
                    .map(|m| m["turnCost"].as_f64().unwrap())
                    .sum::<f64>());
                legs[i]["maneuvers"] = json!(steps);
            }
            line.0.extend(part.0.into_iter().skip(1));
            cost += leg.cost;
            length += leg.length_m;
        }
        Ok(
            json!({"ok":true,"cost":cost,"lengthM":length,"unit":self.opts.costing.unit(),
            "profile":self.opts.costing.profile.as_str(),"weight":self.opts.costing.weight_name(),
            "frame":self.street.frame.as_deref().unwrap_or("WGS84"),"geometry":geometry(&line),"legs":legs}),
        )
    }

    pub fn edge_path(&self, x: f64, y: f64, u: f64, v: f64) -> Result<String, String> {
        let net = &self.street.net;
        let pins = self
            .pins(&[json!([x, y]), json!([u, v])])
            .map_err(|e| e.to_string())?;
        let h = self
            .opts
            .costing
            .metres_per_unit()
            .map(|m| net.heuristic(m));
        let Ok(path) = positions::route(net, &pins, h.as_ref(), &[]) else {
            return Ok("null".into());
        };
        let mut props = self.describe_journey(&pins, &path)?;
        let geom = props["geometry"].take();
        props.as_object_mut().unwrap().remove("geometry");
        props["junctions"] = json!(path[0].nodes.len());
        props["fromKey"] = json!(crate::pairs::position_key(net, &pins[0]));
        props["toKey"] = json!(crate::pairs::position_key(net, &pins[1]));
        Ok(json!({"type":"Feature","geometry":geom,"properties":props}).to_string())
    }
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields, default)]
pub struct AlternativeRequest {
    stops: Vec<Value>,
    count: usize,
    max_overlap: f64,
    budget: usize,
}

impl Default for AlternativeRequest {
    fn default() -> Self {
        Self {
            stops: vec![],
            count: 3,
            max_overlap: 0.8,
            budget: 32,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields, default)]
pub struct TrackRequest {
    frame: String,
    candidates: usize,
    max_jump_m: f64,
    ambiguity_m: f64,
    radius_m: Option<f64>,
    headings: Option<Vec<Vec<Option<f64>>>>,
    times_s: Option<Vec<Vec<f64>>>,
    accuracy_m: Option<Vec<Vec<Option<f64>>>>,
    max_gap_s: Option<f64>,
    max_speed_mps: Option<f64>,
    levels: Option<Vec<Vec<Option<i32>>>>,
    segment_levels: Option<std::collections::HashMap<String, i32>>,
}

impl Default for TrackRequest {
    fn default() -> Self {
        let opts = MatchOptions::default();
        Self {
            frame: "WGS84".into(),
            candidates: opts.candidates,
            max_jump_m: opts.max_jump_m,
            ambiguity_m: opts.ambiguity_m,
            radius_m: None,
            headings: None,
            times_s: None,
            accuracy_m: None,
            max_gap_s: None,
            max_speed_mps: None,
            levels: None,
            segment_levels: None,
        }
    }
}

impl TrackRequest {
    fn validate_signals(&self, parts: &[LineString]) -> Result<(), String> {
        fn aligned<T>(rows: &Option<Vec<Vec<T>>>, parts: &[LineString]) -> bool {
            rows.as_ref().is_none_or(|r| {
                r.len() == parts.len()
                    && r.iter()
                        .zip(parts)
                        .all(|(values, line)| values.len() == line.0.len())
            })
        }
        if !aligned(&self.headings, parts)
            || !aligned(&self.times_s, parts)
            || !aligned(&self.accuracy_m, parts)
            || !aligned(&self.levels, parts)
        {
            return Err("expected one value per sample in each part for headings, timesS, accuracyM and levels".into());
        }
        if self.segment_levels.is_some() != self.levels.is_some() {
            return Err("levels and segmentLevels must be supplied together".into());
        }
        if self.times_s.is_none() && (self.max_gap_s.is_some() || self.max_speed_mps.is_some()) {
            return Err("maxGapS and maxSpeedMps require timesS".into());
        }
        if [self.max_gap_s, self.max_speed_mps]
            .into_iter()
            .flatten()
            .any(|v| !v.is_finite() || v <= 0.)
        {
            return Err("maxGapS and maxSpeedMps must be finite and positive".into());
        }
        if self.times_s.iter().flatten().any(|part| {
            part.windows(2)
                .any(|p| p[0] >= p[1] || !(p[1] - p[0]).is_finite())
        }) {
            return Err("timesS must increase strictly within each part".into());
        }
        if self
            .accuracy_m
            .iter()
            .flatten()
            .flatten()
            .flatten()
            .any(|v| !v.is_finite() || *v <= 0.)
        {
            return Err("accuracyM must be finite and positive or null".into());
        }
        Ok(())
    }

    fn fix(&self, part: usize, i: usize) -> Fix<'_> {
        let dt = self
            .times_s
            .as_ref()
            .and_then(|t| i.checked_sub(1).map(|j| t[part][i] - t[part][j]));
        let time_gap = dt.is_some_and(|seconds| seconds > self.max_gap_s.unwrap_or(60.));
        Fix {
            heading: self.headings.as_ref().and_then(|h| h[part][i]),
            accuracy_m: self.accuracy_m.as_ref().and_then(|a| a[part][i]),
            level: self
                .levels
                .as_ref()
                .and_then(|a| a[part][i])
                .zip(self.segment_levels.as_ref()),
            time_gap,
            travel_limit_m: dt
                .filter(|_| !time_gap)
                .map(|d| d * self.max_speed_mps.unwrap_or(60.)),
        }
    }
}

fn candidate_json(net: &Network, c: Candidate) -> Value {
    json!({"segmentKey":net.arc(c.arc).key.as_deref(),"fraction":c.fraction,"residualM":c.pin.approach_m,
        "at":[c.pin.at.x,c.pin.at.y]})
}

impl Routing<'_> {
    fn no_path(&self, pins: &[Pin], i: usize) -> Value {
        // Only call a failure prohibited when an unrestricted journey exists.
        let net = &self.street.net;
        let reason = if self.opts.turns
            && pins
                .windows(2)
                .all(|p| net.leg(p[0].position, p[1].position, None, &[]).is_some())
        {
            "prohibited"
        } else {
            "unreachable"
        };
        failure(reason, i, None)
    }

    pub fn waypoints(&self, stops: &[Value]) -> Result<Value, String> {
        let pins = match self.pins(stops) {
            Ok(p) => p,
            Err(v) => return Ok(v),
        };
        let net = &self.street.net;
        let h = self
            .opts
            .costing
            .metres_per_unit()
            .map(|m| net.heuristic(m));
        match positions::route(net, &pins, h.as_ref(), &[]) {
            Ok(path) => self.describe_journey(&pins, &path),
            Err(i) => Ok(self.no_path(&pins, i)),
        }
    }

    pub async fn alternatives<E: From<String>>(
        &self,
        r: &AlternativeRequest,
        mut progress: impl AsyncFnMut(usize, usize) -> Result<(), E>,
    ) -> Result<Value, E> {
        if !(1..=32).contains(&r.count)
            || !(1..=1024).contains(&r.budget)
            || !(0.0..=1.).contains(&r.max_overlap)
        {
            return Err(
                String::from("expected count 1..32, budget 1..1024 and maxOverlap 0..1").into(),
            );
        }
        let pins = match self.pins(&r.stops) {
            Ok(p) => p,
            Err(v) => return Ok(v),
        };
        let net = &self.street.net;
        let h = self
            .opts
            .costing
            .metres_per_unit()
            .map(|m| net.heuristic(m));
        let mut search = Alternatives::new(r.budget, r.max_overlap);
        let mut routes = vec![];
        while !search.exhausted() && routes.len() < r.count {
            progress(search.attempted, r.budget).await?;
            match search.step(net, &pins, h.as_ref()) {
                Ok(Some((path, shared))) => {
                    let mut item = self.describe_journey(&pins, &path)?;
                    item["overlap"] = json!(shared);
                    routes.push(item);
                }
                Ok(None) => {}
                Err(i) => return Ok(self.no_path(&pins, i)),
            }
        }
        let reason = if routes.len() == r.count {
            "requested-count"
        } else if search.attempted >= r.budget {
            "budget"
        } else {
            "search-exhausted"
        };
        Ok(
            json!({"ok":true,"routes":routes,"attempted":search.attempted,
            "rejectedOverlap":search.rejected,"reason":reason}),
        )
    }

    pub async fn match_track<E: From<String>>(
        &self,
        parts: &[LineString],
        r: &TrackRequest,
        mut progress: impl AsyncFnMut(usize, usize) -> Result<(), E>,
    ) -> Result<Value, E> {
        if self.opts.turns {
            return Err(String::from("match-track does not support --turns").into());
        }
        if r.frame != self.street.frame.as_deref().unwrap_or("WGS84") {
            return Err(String::from("track and network must be in the same frame").into());
        }
        let total = parts.iter().map(|l| l.0.len()).sum::<usize>();
        if total == 0 {
            return Err(String::from("no track samples").into());
        }
        r.validate_signals(parts)?;
        let evidence = r.levels.is_some() || r.times_s.is_some() || r.accuracy_m.is_some();
        let opts = MatchOptions {
            candidates: r.candidates,
            max_jump_m: r.max_jump_m,
            ambiguity_m: r.ambiguity_m,
        };
        let radius = r.radius_m.unwrap_or(self.opts.max_snap_m.min(40.));
        if radius <= 0. || radius > self.opts.max_snap_m {
            return Err(String::from("radiusM must be positive and within max-snap-m").into());
        }
        let net = self.street.net.for_matching();
        let main = |n| self.opts.any_component || self.street.comps.in_largest(n);
        let mut output = vec![];
        let (mut done, mut length) = (0usize, 0.);
        let mut matcher = Matcher::new(Snapper::for_positions(&net, Some(&main), radius), opts)
            .map_err(|e| e.to_string())?;
        for (part, line) in parts.iter().enumerate() {
            for (i, &point) in line.0.iter().enumerate() {
                if done.is_multiple_of(16) {
                    progress(done, total).await?;
                }
                matcher
                    .push_fix(point, r.fix(part, i))
                    .map_err(|e| e.to_string())?;
                done += 1;
            }
            let result = matcher.finish();
            let mut samples = vec![];
            let mut intervals = vec![];
            for (index, obs) in result.observations.iter().enumerate() {
                let mut detail = candidate_json(&net, obs.selected);
                detail["index"] = json!(obs.sample);
                detail["ambiguous"] = json!(obs.ambiguous);
                if evidence {
                    detail["prefixMarginM"] = json!(obs.prefix_margin_m);
                    detail["reviewReason"] = if obs.ambiguous {
                        json!("competing-candidates")
                    } else {
                        Value::Null
                    };
                }
                detail["alternatives"] = json!(obs
                    .alternatives
                    .iter()
                    .map(|&c| candidate_json(&net, c))
                    .collect::<Vec<_>>());
                samples.push(detail);
                if let Some(leg) = &obs.incoming {
                    let prev = &result.observations[index - 1];
                    let line = net
                        .leg_line(leg, &prev.selected.pin, &obs.selected.pin)
                        .map_err(|e| e.to_string())?;
                    length += leg.length_m;
                    intervals.push(json!({"start":prev.sample,"end":obs.sample,
                        "reason":if obs.ambiguous||prev.ambiguous {Some("competing-candidates")}else{None},
                        "lengthM":leg.length_m,"geometry":geometry(&line),"segments":spans(&net,leg)}));
                }
            }
            let gaps = result
                .gaps
                .iter()
                .map(|g| json!({"index":g.sample,"reason":g.reason}))
                .collect::<Vec<_>>();
            output.push(
                json!({"component":part,"samples":samples,"intervals":intervals,"gaps":gaps}),
            );
        }
        progress(done, total).await?;
        let mut result = json!({"frame":r.frame,"lengthM":length,"parts":output});
        if evidence {
            result["scoring"] = json!({"calibrated":false, "score":"prefix-margin-metres",
                "maxGapS":r.times_s.as_ref().map(|_|r.max_gap_s.unwrap_or(60.)),
                "maxSpeedMps":r.times_s.as_ref().map(|_|r.max_speed_mps.unwrap_or(60.)),
                "accuracy":r.accuracy_m.is_some(),"levels":r.levels.is_some()});
        }
        Ok(result)
    }
}
