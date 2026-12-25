//! Non-writing street requests. Resolve mandatory waypoints once, including
//! for the alternative search. No command session or run log holds a track.
use super::{js_err, Router};
use geo::{Coord, LineString};
use relate_geo::network::{
    matching::{MatchOptions, Matcher},
    positions::{self, Alternatives, Candidate, Journey, Leg, Pin, Position},
    Network, Snapper,
};
use serde::Deserialize;
use serde_json::{json, Value};
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::JsFuture;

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

fn geometry(line: &LineString) -> geojson::Geometry {
    let value = if line.0.len() == 1 {
        geojson::GeometryValue::from(&geo::Point(line.0[0]))
    } else {
        geojson::GeometryValue::from(line)
    };
    geojson::Geometry::new(value)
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

impl Router {
    fn pins(&self, stops: &[Value]) -> Result<Vec<Pin>, Value> {
        if stops.len() < 2 {
            return Err(failure("too-few-stops", 0, None));
        }
        let net = &self.street.net;
        let snapper = self.street.snapper(&self.opts);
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

    fn describe_journey(&self, pins: &[Pin], path: &Journey) -> Result<Value, JsError> {
        let net = &self.street.net;
        let mut line = LineString(vec![pins[0].at]);
        let mut legs = vec![];
        let (mut cost, mut length) = (0., 0.);
        for (i, leg) in path.iter().enumerate() {
            let part = net.leg_line(leg, &pins[i], &pins[i + 1]).map_err(js_err)?;
            legs.push(
                json!({"index":i,"geometry":geometry(&part),"segments":spans(net,leg),
                "from":pin_json(net,&pins[i]),"to":pin_json(net,&pins[i+1]),
                "offsetM":length,"endM":length+leg.length_m,"lengthM":leg.length_m,
                "cost":leg.cost,"unit":self.opts.costing.unit(),
                "junctions":leg.nodes.iter().map(|&n|net.key(n)).collect::<Vec<_>>()}),
            );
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

    pub(super) fn edge_path(&self, x: f64, y: f64, u: f64, v: f64) -> Result<String, JsError> {
        let net = &self.street.net;
        let pins = self
            .pins(&[json!([x, y]), json!([u, v])])
            .map_err(|e| js_err(e.to_string()))?;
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
        props["fromKey"] = json!(geo_route::pairs::position_key(net, &pins[0]));
        props["toKey"] = json!(geo_route::pairs::position_key(net, &pins[1]));
        Ok(json!({"type":"Feature","geometry":geom,"properties":props}).to_string())
    }
}

async fn checkpoint(callback: &js_sys::Function, done: usize, total: usize) -> Result<(), JsValue> {
    let value = callback.call2(
        &JsValue::NULL,
        &JsValue::from_f64(done as f64),
        &JsValue::from_f64(total as f64),
    )?;
    JsFuture::from(js_sys::Promise::resolve(&value)).await?;
    Ok(())
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct AlternativeRequest {
    stops: Vec<Value>,
    count: usize,
    max_overlap: f64,
    budget: usize,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct TrackRequest {
    frame: String,
    candidates: usize,
    max_jump_m: f64,
    ambiguity_m: f64,
    radius_m: Option<f64>,
    headings: Option<Vec<Vec<Option<f64>>>>,
}

fn candidate_json(net: &Network, c: Candidate) -> Value {
    json!({"segmentKey":net.arc(c.arc).key.as_deref(),"fraction":c.fraction,"residualM":c.pin.approach_m,
        "at":[c.pin.at.x,c.pin.at.y]})
}

#[wasm_bindgen]
impl Router {
    #[wasm_bindgen(js_name=waypointsJson)]
    pub fn waypoints_json(&self, request: &str) -> Result<String, JsError> {
        let stops: Vec<Value> = serde_json::from_str(request)?;
        let pins = match self.pins(&stops) {
            Ok(p) => p,
            Err(v) => return Ok(v.to_string()),
        };
        let net = &self.street.net;
        let h = self
            .opts
            .costing
            .metres_per_unit()
            .map(|m| net.heuristic(m));
        match positions::route(net, &pins, h.as_ref(), &[]) {
            Ok(path) => self.describe_journey(&pins, &path).map(|v| v.to_string()),
            Err(i) => Ok(failure("unreachable", i, None).to_string()),
        }
    }

    #[wasm_bindgen(js_name=alternativesJson)]
    pub async fn alternatives_json(
        &self,
        request: String,
        progress: js_sys::Function,
    ) -> Result<String, JsValue> {
        let r: AlternativeRequest = serde_json::from_str(&request).map_err(js_err)?;
        if !(1..=32).contains(&r.count)
            || !(1..=1024).contains(&r.budget)
            || !(0.0..=1.).contains(&r.max_overlap)
        {
            return Err(js_err("expected count 1..32, budget 1..1024 and maxOverlap 0..1").into());
        }
        let pins = match self.pins(&r.stops) {
            Ok(p) => p,
            Err(v) => return Ok(v.to_string()),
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
            checkpoint(&progress, search.attempted, r.budget).await?;
            match search.step(net, &pins, h.as_ref()) {
                Ok(Some((path, shared))) => {
                    let mut item = self.describe_journey(&pins, &path)?;
                    item["overlap"] = json!(shared);
                    routes.push(item);
                }
                Ok(None) => {}
                Err(i) => return Ok(failure("unreachable", i, None).to_string()),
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
            "rejectedOverlap":search.rejected,"reason":reason})
            .to_string(),
        )
    }

    #[wasm_bindgen(js_name=matchTrackJson)]
    pub async fn match_track_json(
        &self,
        track: String,
        request: String,
        progress: js_sys::Function,
    ) -> Result<String, JsValue> {
        let r: TrackRequest = serde_json::from_str(&request).map_err(js_err)?;
        let parts = if track.trim_start().starts_with('<') {
            if r.frame != "WGS84" {
                return Err(js_err("GPX requires WGS84").into());
            }
            relate_geo_io::gpx::track_parts(track.as_bytes()).map_err(js_err)?
        } else {
            serde_json::from_str::<Vec<Vec<[f64; 2]>>>(&track)
                .map_err(|_| js_err("invalid track positions"))?
                .into_iter()
                .map(LineString::from)
                .collect()
        };
        if r.frame != self.street.frame.as_deref().unwrap_or("WGS84") {
            return Err(js_err("track and network must be in the same frame").into());
        }
        let total = parts.iter().map(|l| l.0.len()).sum::<usize>();
        if total == 0 {
            return Err(js_err("no track samples").into());
        }
        if let Some(headings) = &r.headings {
            if headings.len() != parts.len()
                || headings
                    .iter()
                    .zip(&parts)
                    .any(|(h, l)| h.len() != l.0.len())
            {
                return Err(js_err("expected one heading or null per sample in each part").into());
            }
        }
        let opts = MatchOptions {
            candidates: r.candidates,
            max_jump_m: r.max_jump_m,
            ambiguity_m: r.ambiguity_m,
        };
        let radius = r.radius_m.unwrap_or(self.opts.max_snap_m.min(40.));
        if radius <= 0. || radius > self.opts.max_snap_m {
            return Err(js_err("radiusM must be positive and within max-snap-m").into());
        }
        let net = self.street.net.for_matching();
        let main = |n| self.opts.any_component || self.street.comps.in_largest(n);
        let mut output = vec![];
        let (mut done, mut length) = (0usize, 0.);
        let mut matcher = Matcher::new(Snapper::for_positions(&net, Some(&main), radius), opts)
            .map_err(js_err)?;
        for (part, line) in parts.iter().enumerate() {
            for (i, &point) in line.0.iter().enumerate() {
                if done.is_multiple_of(16) {
                    checkpoint(&progress, done, total).await?;
                }
                matcher
                    .push(point, r.headings.as_ref().and_then(|h| h[part][i]))
                    .map_err(js_err)?;
                done += 1;
            }
            let result = matcher.finish();
            let mut samples = vec![];
            let mut intervals = vec![];
            for (index, obs) in result.observations.iter().enumerate() {
                let mut detail = candidate_json(&net, obs.selected);
                detail["index"] = json!(obs.sample);
                detail["ambiguous"] = json!(obs.ambiguous);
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
                        .map_err(js_err)?;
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
        checkpoint(&progress, done, total).await?;
        Ok(json!({"frame":r.frame,"lengthM":length,"parts":output}).to_string())
    }
}
