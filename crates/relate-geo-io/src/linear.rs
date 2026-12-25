//! JSON adapter for read-only line operations on one or more components.
use geo::{Coord, Geometry, MultiLineString};
use relate_geo::{
    linear::{corridor, LineIndex},
    Space,
};
use serde::Deserialize;
use serde_json::{json, Value};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Line {
    frame: String,
    geometry: geojson::Geometry,
    #[serde(default)]
    segment_ids: Vec<Option<String>>,
    #[serde(default)]
    levels: Vec<Option<i32>>,
}

#[derive(Deserialize)]
pub struct Query {
    at: [f64; 2],
    level: Option<i32>,
}

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "camelCase", deny_unknown_fields)]
pub enum Operation {
    Corridor {
        #[serde(rename = "radiusM", alias = "radius")]
        radius: f64,
    },
    Substring {
        start: f64,
        end: f64,
        #[serde(default = "metres")]
        unit: String,
    },
    Project {
        points: Vec<Query>,
        #[serde(rename = "radiusM", alias = "radius")]
        radius: f64,
    },
}

fn metres() -> String {
    "m".into()
}

/// Evaluate the same ordered-line input and options in native and browser sessions.
pub fn execute(input: Line, op: Operation) -> relate_geo::Result<Value> {
    use relate_geo::Error;
    let frame = input.frame;
    if frame.trim().is_empty() {
        return Err(Error::msg("frame must name WGS84 or a local frame"));
    }
    let space = if frame == "WGS84" {
        Space::Geographic
    } else {
        Space::Planar
    };
    // The geo-types conversion indexes both ordinates even for malformed
    // GeoJSON positions. Check all components before invoking it.
    let components = match &input.geometry.value {
        geojson::GeometryValue::LineString { coordinates } => std::slice::from_ref(coordinates),
        geojson::GeometryValue::MultiLineString { coordinates } => coordinates.as_slice(),
        _ => return Err(Error::msg("expected a LineString or MultiLineString")),
    };
    if components.iter().flatten().any(|p| p.len() < 2) {
        return Err(Error::msg("expected at least two ordinates per position"));
    }
    let lines =
        match Geometry::try_from(input.geometry).map_err(|_| Error::msg("invalid geometry"))? {
            Geometry::LineString(line) => MultiLineString(vec![line]),
            Geometry::MultiLineString(lines) => lines,
            _ => unreachable!(),
        };
    if let Operation::Corridor { radius } = op {
        let polygon = corridor(&lines, space, radius)?;
        let mut value = json!(geojson::Geometry::new(geojson::GeometryValue::from(
            &polygon
        )));
        value["frame"] = json!(frame);
        return Ok(value);
    }
    let mut parts = vec![];
    let (mut total, mut edges) = (0., 0);
    for line in &lines.0 {
        let index = LineIndex::new(line, space)?;
        let length = index.length_m();
        parts.push((index, total, edges));
        edges += line.0.len() - 1;
        total += length;
    }
    if parts.is_empty() {
        return Err(Error::msg("expected at least one line"));
    }
    for n in [input.segment_ids.len(), input.levels.len()] {
        if n != 0 && n != edges {
            return Err(Error::msg(
                "segmentIds and levels must each have one entry per original edge",
            ));
        }
    }
    let key = |id: usize| input.segment_ids.get(id).and_then(Option::as_deref);
    match op {
        Operation::Corridor { .. } => unreachable!(),
        Operation::Substring {
            mut start,
            mut end,
            unit,
        } => {
            match unit.as_str() {
                "fraction" => {
                    start *= total;
                    end *= total;
                }
                "m" => {}
                _ => return Err(Error::msg("unit must be m or fraction")),
            }
            if !(0.0..=total).contains(&start) || !(0.0..=total).contains(&end) || start == end {
                return Err(Error::msg("expected two distinct measures within the line"));
            }
            let rev = start > end;
            let mut cuts = vec![];
            for (component, (index, base, first)) in parts.iter().enumerate() {
                let lo = (start.min(end) - base).max(0.);
                let hi = (start.max(end) - base).min(index.length_m());
                if lo >= hi {
                    continue;
                }
                let (a, b) = if rev { (hi, lo) } else { (lo, hi) };
                let cut = index.substring(a, b)?;
                let mut spans = vec![];
                for (edge, pair) in index.measures().windows(2).enumerate() {
                    let (x, y) = (pair[0].max(lo), pair[1].min(hi));
                    if x >= y {
                        continue;
                    }
                    let (x, y) = if rev { (y, x) } else { (x, y) };
                    let fraction = |v: f64| (v - pair[0]) / (pair[1] - pair[0]);
                    spans.push(json!({"edge":edge,"segmentId":key(first+edge),
                        "startM":x+base,"endM":y+base,"startFraction":fraction(x),"endFraction":fraction(y)}));
                }
                if rev {
                    spans.reverse();
                }
                cuts.push(json!({"component":component,"startM":base+a,"endM":base+b,
                    "geometry":geojson::Geometry::new(geojson::GeometryValue::from(&cut)), "spans":spans}));
            }
            if rev {
                cuts.reverse();
            }
            Ok(
                json!({"frame":frame,"sourceLengthM":total,"lengthM":(end-start).abs(),
                "startFraction":start/total,"endFraction":end/total,"direction":if rev {-1} else {1},"parts":cuts}),
            )
        }
        Operation::Project { points, radius } => {
            let trees = parts
                .iter()
                .map(|(index, _, _)| index.segments())
                .collect::<Vec<_>>();
            let mut results = vec![];
            for Query { at: [x, y], level } in points {
                let mut hits = vec![];
                for (component, tree) in trees.iter().enumerate() {
                    let (_, base, first) = &parts[component];
                    let mut seen = std::collections::HashSet::new();
                    for p in tree.project(Coord { x, y }, radius)? {
                        let id = first + p.edge;
                        let z = input.levels.get(id).copied().flatten();
                        if level.is_some() && z != level {
                            continue;
                        }
                        if !seen.insert((p.distance_m.to_bits(), z)) {
                            continue;
                        }
                        let distance = base + p.distance_m;
                        let hit = json!({"component":component,"edge":p.edge,"segmentId":key(id),
                            "level":z,"at":[p.at.x,p.at.y],"distanceM":distance,"fraction":distance/total,
                            "edgeFraction":p.edge_fraction,"offsetM":p.signed_m,"residualM":p.residual_m,
                            "headingDeg":p.heading_deg});
                        hits.push((p.residual_m, hit));
                    }
                }
                hits.sort_by(|a, b| a.0.total_cmp(&b.0));
                let status = match hits.len() {
                    0 => "unmatched",
                    1 => "unique",
                    _ => "ambiguous",
                };
                results.push(json!({"status":status,"candidates":hits.into_iter().map(|(_,h)|h).collect::<Vec<_>>()}));
            }
            Ok(Value::Array(results))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gaps_keep_parts_and_source_edges_when_reversed() {
        let line=serde_json::from_value(json!({"frame":"floor","segmentIds":["a","b"],"geometry":{"type":"MultiLineString","coordinates":[[[0,0],[100,0]],[[500,0],[600,0]]]}})).unwrap();
        let cut = execute(
            line,
            Operation::Substring {
                start: 0.75,
                end: 0.25,
                unit: "fraction".into(),
            },
        )
        .unwrap();
        assert_eq!(cut["lengthM"], 100.);
        assert_eq!(cut["parts"][0]["spans"][0]["segmentId"], "b");
        assert_eq!(cut["parts"][1]["component"], 0);
    }

    #[test]
    fn reversed_spans_retain_components_and_skip_recording_gaps() {
        let request = |start: f64, end: f64| {
            let line = serde_json::from_value(json!({
                "frame":"Lab", "segmentIds":["in","out"],
                "geometry":{"type":"MultiLineString","coordinates":[
                    [[0,0],[10,0]], [[70,0],[80,0]]
                ]}
            }))
            .unwrap();
            execute(
                line,
                Operation::Substring {
                    start,
                    end,
                    unit: "m".into(),
                },
            )
        };
        let cut = request(12., 8.).unwrap();
        assert_eq!(cut["direction"], -1);
        assert_eq!(cut["lengthM"], 4.);
        let parts = &cut["parts"];
        assert_eq!(parts[0]["component"], 1);
        assert_eq!(
            parts[0]["geometry"]["coordinates"],
            json!([[72., 0.], [70., 0.]])
        );
        assert_eq!(parts[0]["spans"][0]["segmentId"], "out");
        assert_eq!(parts[1]["component"], 0);
        assert_eq!(
            parts[1]["geometry"]["coordinates"],
            json!([[10., 0.], [8., 0.]])
        );
        assert_eq!(parts[1]["spans"][0]["segmentId"], "in");
        assert!(request(10., 10.).is_err());
        assert!(request(0., 21.).is_err());
    }
}
