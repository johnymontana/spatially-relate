//! A private, read-only boundary shared with the router's GPX decoder.
use geo::{Coord, LineString};
use relate_geo::{linear::LineIndex, Space};
use serde::Deserialize;
use serde_json::{json, Value};
use wasm_bindgen::prelude::*;
use xml::reader::{ParserConfig, XmlEvent};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Limits {
    max_tracks: usize,
    max_parts: usize,
    max_points: usize,
    part: Option<usize>,
    start_m: Option<f64>,
    end_m: Option<f64>,
}

// The GPX crate stops after the first document element. Validate the
// entire stream first, including trailing syntax and the count ceilings.
fn gpx(text: &str, limits: &Limits) -> Option<Vec<LineString>> {
    let mut tracks = 0;
    let mut parts = 0;
    let mut points = 0;
    if text.contains("<!DOCTYPE") {
        return None;
    }
    for event in ParserConfig::new()
        .allow_multiple_root_elements(false)
        .create_reader(text.as_bytes())
    {
        if let XmlEvent::StartElement { name, .. } = event.ok()? {
            match name.local_name.as_str() {
                "trk" => tracks += 1,
                "rte" => {
                    tracks += 1;
                    parts += 1;
                }
                "trkseg" => parts += 1,
                "trkpt" | "rtept" => points += 1,
                _ => {}
            }
            if tracks > limits.max_tracks || parts > limits.max_parts || points > limits.max_points
            {
                return None;
            }
        }
    }
    relate_geo_io::gpx::track_parts(text.as_bytes()).ok()
}

fn read(text: &str, options: &str) -> Option<Value> {
    let limits: Limits = serde_json::from_str(options).ok()?;
    let lines = if text.starts_with('<') {
        gpx(text, &limits)?
    } else {
        let positions: Vec<Vec<[f64; 2]>> = serde_json::from_str(text).ok()?;
        positions
            .into_iter()
            .map(|line| {
                LineString::from(
                    line.into_iter()
                        .map(|[x, y]| Coord { x, y })
                        .collect::<Vec<_>>(),
                )
            })
            .collect()
    };
    if lines.is_empty()
        || lines.len() > limits.max_parts
        || lines.iter().map(|line| line.0.len()).sum::<usize>() > limits.max_points
    {
        return None;
    }
    let mut parts = Vec::new();
    for (i, line) in lines.iter().enumerate() {
        let index = LineIndex::new(line, Space::Geographic).ok()?;
        if limits.part.is_some_and(|part| part != i) {
            continue;
        }
        let start = limits.start_m.unwrap_or(0.);
        let end = limits.end_m.unwrap_or(index.length_m());
        if start >= end {
            return None;
        }
        let selected = if start == 0. && end == index.length_m() {
            line.clone()
        } else {
            index.substring(start, end).ok()?
        };
        let offsets = LineIndex::new(&selected, Space::Geographic).ok()?;
        let coordinates = selected.0.iter().map(|p| [p.x, p.y]).collect::<Vec<_>>();
        parts.push(
            json!({"part":i, "startM":start, "endM":end, "lengthM":end-start,
            "offsetsM":offsets.measures(), "type":"LineString", "coordinates":coordinates}),
        );
    }
    (!parts.is_empty()).then(|| Value::Array(parts))
}

#[wasm_bindgen(js_name=privateTrack)]
pub fn private_track(text: &str, options: &str) -> Result<String, JsError> {
    read(text, options)
        .map(|v| v.to_string())
        .ok_or_else(|| JsError::new("Invalid track or limit"))
}
