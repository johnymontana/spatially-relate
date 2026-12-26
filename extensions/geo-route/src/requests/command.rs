//! Adapt one --request to a temporary router. The *outer* argument is the
//! only place a path is allowed. A track inside JSON is always literal.
use super::{AlternativeRequest, Closure, Routing, TrackRequest};
use crate::{Files, Opts, Outcome, Street};
use geo::{Coord, LineString};
use relate_geo_child::{request, Session};
use serde::Deserialize;
use serde_json::Value;
use std::future::Future;
use std::pin::pin;
use std::task::{Context, Poll, Waker};

#[derive(Clone, Debug, PartialEq)]
pub struct Query {
    job: Job,
    closed: Vec<[f64; 2]>,
    json: bool,
}

#[derive(Clone, Debug, PartialEq)]
enum Job {
    Waypoints(Vec<Value>),
    Alternatives(AlternativeRequest),
    MatchTrack(Box<TrackRequest>, Vec<LineString>),
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Waypoints {
    stops: Vec<Value>,
}

// Native requests have no asynchronous callbacks or I/O. Fail if that
// changes instead of busy-waiting or adding a runtime to the extension.
fn complete(work: impl Future<Output = Result<Value, String>>) -> Result<Value, String> {
    match pin!(work).poll(&mut Context::from_waker(Waker::noop())) {
        Poll::Ready(result) => result,
        Poll::Pending => Err("routing unexpectedly suspended".into()),
    }
}

impl Query {
    pub fn name(&self) -> &'static str {
        match self.job {
            Job::Waypoints(_) => "waypoints",
            Job::Alternatives(_) => "alternatives",
            Job::MatchTrack(..) => "match-track",
        }
    }

    pub(crate) fn parse(mode: &str, raw: &str, json: bool) -> Result<Self, String> {
        let raw = request::read(raw)?;
        let mut input: Value = if mode == "match-track" && raw.trim_start().starts_with('<') {
            Value::String(raw)
        } else {
            serde_json::from_str(&raw).map_err(|e| format!("invalid JSON in --request: {e}"))?
        };
        let direct_track = mode == "match-track"
            && (input.is_string()
                || input.get("type").is_some()
                || input.get("geometry").is_some());
        // A GeoJSON document may have foreign members. Never interpret
        // them as command options or closures.
        let mut closed = vec![];
        let job = if direct_track {
            track(input, TrackRequest::default())?
        } else {
            let obj = input
                .as_object_mut()
                .ok_or("--request must be a JSON object")?;
            if let Some(points) = obj.remove("closed") {
                closed = serde_json::from_value(points)
                    .map_err(|_| "expected closed to be a list of [x,y] positions")?;
            }
            match mode {
                "waypoints" => Job::Waypoints(
                    serde_json::from_value::<Waypoints>(input)
                        .map_err(|e| e.to_string())?
                        .stops,
                ),
                "alternatives" => {
                    Job::Alternatives(serde_json::from_value(input).map_err(|e| e.to_string())?)
                }
                "match-track" => {
                    let data = obj.remove("track").ok_or("match-track requires a track")?;
                    if obj.contains_key("frame") {
                        return Err("put frame on the GeoJSON track".into());
                    }
                    let opts = serde_json::from_value(input).map_err(|e| e.to_string())?;
                    track(data, opts)?
                }
                _ => return Err("unsupported routing request".into()),
            }
        };
        Ok(Self { job, closed, json })
    }

    pub(crate) fn run(
        &self,
        session: &mut impl Session,
        opts: &Opts,
        street: &mut Street,
    ) -> Result<Outcome, String> {
        // Resolve each closure on the network remaining after the previous
        // one, just as repeated router.close() calls do.
        for &[x, y] in &self.closed {
            let closure = Closure::at(street, opts, Coord { x, y })?;
            street.net = street.net.without_arcs(|arc| closure.matches(arc));
            street.comps = street.net.components();
        }
        let mut diagnostics = crate::diagnostics::street(opts, street, self.name());
        diagnostics["closures"] = serde_json::json!(self.closed.len());
        let outside = |x, y| crate::diagnostics::outside(street, x, y);
        let n = match &self.job {
            Job::Waypoints(stops) | Job::Alternatives(AlternativeRequest { stops, .. }) => stops
                .iter()
                .filter(|s| {
                    s[0].as_f64()
                        .zip(s[1].as_f64())
                        .is_some_and(|(x, y)| outside(x, y))
                })
                .count(),
            Job::MatchTrack(r, lines) => {
                diagnostics["snap"]["radiusM"] =
                    serde_json::json!(r.radius_m.unwrap_or(opts.max_snap_m.min(40.)));
                lines
                    .iter()
                    .flat_map(|l| &l.0)
                    .filter(|c| outside(c.x, c.y))
                    .count()
            }
        };
        diagnostics["outsideExtent"] = serde_json::json!(n);
        session.run().detail("diagnostics", diagnostics);
        let router = Routing { street, opts };
        let progress = |done, total| {
            std::future::ready(
                session
                    .checkpoint(self.name(), done, total)
                    .map_err(String::from),
            )
        };
        let result = match &self.job {
            Job::Waypoints(stops) => router.waypoints(stops)?,
            Job::Alternatives(r) => complete(router.alternatives(r, progress))?,
            Job::MatchTrack(r, parts) => complete(router.match_track(parts, r, progress))?,
        };
        let encoded = result.to_string();
        if encoded.len() > 768 * 1024 {
            return Err(
                "routing result exceeds 768 KiB, request fewer routes or split the input".into(),
            );
        }
        session.run().detail("result", result);
        let message = if self.json || matches!(opts.files, Files::Memory(_)) {
            format!("{} complete", self.name())
        } else {
            encoded
        };
        Ok((message, vec![]))
    }
}

impl TrackRequest {
    pub fn gpx(&self, text: &str) -> Result<Vec<LineString>, String> {
        if self.frame != "WGS84" {
            return Err("GPX requires WGS84".into());
        }
        relate_geo_io::gpx::track_parts(text.trim_start().as_bytes()).map_err(|e| e.to_string())
    }
}

// Like browser/routes.js, discard properties, timestamps and altitude.
// Keep each segment, including single samples, in its original position.
fn track(input: Value, mut opts: TrackRequest) -> Result<Job, String> {
    let data: Value = match input {
        Value::String(s) if s.trim_start().starts_with('<') => {
            let parts = opts.gpx(&s)?;
            return Ok(Job::MatchTrack(Box::new(opts), parts));
        }
        Value::String(s) => {
            serde_json::from_str(&s).map_err(|_| "expected inline GeoJSON or GPX in track")?
        }
        value => value,
    };
    if let Some(frame) = data.get("frame").filter(|v| !v.is_null()) {
        opts.frame = frame
            .as_str()
            .ok_or("expected a track frame name")?
            .to_owned();
    }
    let features = if data["type"] == "FeatureCollection" {
        data["features"]
            .as_array()
            .ok_or("expected a track feature list")?
            .as_slice()
    } else {
        std::slice::from_ref(&data)
    };
    let mut parts = vec![];
    for feature in features {
        if !feature["frame"].is_null() && feature["frame"] != opts.frame {
            return Err("track contains mixed frames".into());
        }
        let geom = feature.get("geometry").unwrap_or(feature);
        let coords = &geom["coordinates"];
        match geom["type"].as_str() {
            Some("LineString") => parts.push(line(coords)?),
            Some("MultiLineString") => {
                for coords in coords.as_array().ok_or("invalid track coordinates")? {
                    parts.push(line(coords)?);
                }
            }
            _ => return Err("expected a track of LineString or MultiLineString geometries".into()),
        }
    }
    Ok(Job::MatchTrack(Box::new(opts), parts))
}

fn line(points: &Value) -> Result<LineString, String> {
    let mut coords = vec![];
    for p in points.as_array().ok_or("invalid track coordinates")? {
        coords.push(Coord {
            x: p[0].as_f64().ok_or("invalid track position")?,
            y: p[1].as_f64().ok_or("invalid track position")?,
        });
    }
    Ok(LineString(coords))
}
