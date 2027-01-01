//! `geo-describe`: what is in this store, and how did it get there?
//!
//! An agent (or a person) arriving at a store needs to know which labels
//! follow the geometry convention, what they cover, which relationships
//! have been materialised, and whether any import stopped short. This
//! package answers from the store itself: counts by label, geometry types
//! and extents, relationship types with their endpoint labels, and the
//! `GeoImportRun` records. It writes nothing and stores no run record.

#![deny(unused_must_use)]

mod coverage;

use relate_geo_child::{statements::admin, Session};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

/// The request envelope (flag names verbatim, kebab-case).
#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub struct Envelope {
    /// Describe only this label (properties included); empty = all.
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub rel_type: String,
    #[serde(default)]
    pub field: Vec<String>,
    #[serde(default)]
    pub inferred_field: String,
    #[serde(default)]
    pub length_weighted: bool,
    /// How many recent run records to list.
    #[serde(default = "default_runs")]
    pub runs: i64,
    #[serde(default)]
    pub json: bool,
}

fn default_runs() -> i64 {
    10
}

fn num(v: &Value) -> i64 {
    v.as_i64().unwrap_or(0)
}

fn round5(v: &Value) -> Value {
    match v.as_f64() {
        Some(f) => json!((f * 1e5).round() / 1e5),
        None => Value::Null,
    }
}

/// One description run.
pub fn describe(session: &mut impl Session, envelope: Envelope) -> Result<(), String> {
    session.run().read_only = true;
    if envelope.runs < 0 {
        return Err("--runs must be non-negative".into());
    }
    session.run().source = "store".into();
    let only = (!envelope.label.is_empty()).then(|| envelope.label.clone());

    let mut lines: Vec<String> = Vec::new();
    if !envelope.field.is_empty()
        || !envelope.rel_type.is_empty()
        || envelope.length_weighted
        || !envelope.inferred_field.is_empty()
    {
        let report = coverage::scan(session, &envelope)?;
        for field in &envelope.field {
            let item = &report["fields"][field];
            let mut line = format!(
                "{field}: {} of {} reported, {} inferred, {} absent",
                item["known"], item["total"], item["inferred"], item["absent"]
            );
            if envelope.length_weighted {
                line.push_str(&format!(
                    ", {} of {} physical metres reported",
                    item["knownM"], item["totalM"]
                ));
            }
            lines.push(line);
        }
        session.run().detail("coverage", report);
    }
    let mut labels_out: Vec<Value> = Vec::new();
    let labels = session
        .read_rows(admin::label_summary(), json!({}))
        .map_err(String::from)?;
    let mut convention_labels = 0;
    for row in &labels {
        let Some(label) = row.get("label").and_then(Value::as_str) else {
            continue;
        };
        if label == "GeoImportRun" || only.as_deref().is_some_and(|o| o != label) {
            continue;
        }
        let (nodes, with_key, with_loc, with_geom) = (
            num(&row["nodes"]),
            num(&row["withKey"]),
            num(&row["withLoc"]),
            num(&row["withGeom"]),
        );
        // A label follows the convention when every node has a key and a
        // location; `geom` is optional for point-only layers.
        let follows = nodes > 0 && with_key == nodes && with_loc == nodes;
        let mut entry = Map::new();
        entry.insert("label".into(), json!(label));
        entry.insert("nodes".into(), json!(nodes));
        entry.insert("withKey".into(), json!(with_key));
        entry.insert("withLoc".into(), json!(with_loc));
        entry.insert("withGeom".into(), json!(with_geom));
        entry.insert("followsConvention".into(), json!(follows));
        let mut line = format!("label {label}: {nodes} nodes");
        if with_loc > 0 {
            let stmt = admin::label_geometry(label).map_err(|e| e.to_string())?;
            let geoms = session.read_rows(&stmt, json!({})).map_err(String::from)?;
            let mut types = Vec::new();
            let mut extent: Option<[f64; 4]> = None;
            for g in &geoms {
                types.push(json!({"geomType": g["geomType"], "nodes": g["nodes"]}));
                let (Some(south), Some(north)) = (g["south"].as_f64(), g["north"].as_f64()) else {
                    continue;
                };
                let mut add = |b| {
                    extent = Some(extent.map_or(b, |e| relate_geo::longitude::join_bboxes(e, b)));
                };
                if let (Some(w), Some(e)) = (g["west"].as_f64(), g["east"].as_f64()) {
                    add([w, south, e, north]);
                }
                if let (Some(w), Some(e)) = (g["crossWest"].as_f64(), g["crossEast"].as_f64()) {
                    // Crossing boxes that meet on the far side leave no gap.
                    let (w, e) = if w > e { (w, e) } else { (-180., 180.) };
                    add([w, south, e, north]);
                }
            }
            let kinds: Vec<String> = geoms
                .iter()
                .map(|g| {
                    format!(
                        "{} {}",
                        num(&g["nodes"]),
                        g["geomType"].as_str().unwrap_or("?")
                    )
                })
                .collect();
            line.push_str(&format!(" ({})", kinds.join(", ")));
            entry.insert("geometryTypes".into(), Value::Array(types));
            // A label is in one space: WGS 84, or one local frame, whose
            // extent is then in metres.
            let frame = geoms.iter().find_map(|g| g["frame"].as_str());
            if let Some(frame) = frame {
                entry.insert("frame".into(), json!(frame));
                line.push_str(&format!(", in the local frame '{frame}'"));
            }
            if let Some([w, s, e, n]) = extent {
                let extent = json!([
                    round5(&json!(w)),
                    round5(&json!(s)),
                    round5(&json!(e)),
                    round5(&json!(n))
                ]);
                line.push_str(&format!(
                    ", extent {extent}{}",
                    if frame.is_some() { " m" } else { "" }
                ));
                entry.insert("extent".into(), extent);
            }
        }
        if follows {
            convention_labels += 1;
        } else if with_loc > 0 || with_key > 0 {
            line.push_str(&format!(
                " — partial convention: {with_key} with key, {with_loc} with loc"
            ));
        } else {
            line.push_str(" — no geometry");
        }
        if only.is_some() {
            let stmt = admin::label_properties(label).map_err(|e| e.to_string())?;
            let props = session.read_rows(&stmt, json!({})).map_err(String::from)?;
            let names: Vec<String> = props
                .iter()
                .filter_map(|p| p["property"].as_str().map(String::from))
                .collect();
            line.push_str(&format!("; properties: {}", names.join(", ")));
            entry.insert("properties".into(), json!(names));
        }
        lines.push(line);
        labels_out.push(Value::Object(entry));
    }
    if let Some(o) = &only {
        if labels_out.is_empty() && envelope.field.is_empty() {
            return Err(format!("no nodes with label '{o}' in this store"));
        }
    }

    let mut rels_out: Vec<Value> = Vec::new();
    let mut rel_total = 0i64;
    if only.is_none() {
        let rels = session
            .read_rows(admin::relationship_summary(), json!({}))
            .map_err(String::from)?;
        for r in &rels {
            let n = num(&r["relationships"]);
            rel_total += n;
            lines.push(format!(
                "relationship (:{})-[:{}]->(:{}): {n}",
                r["fromLabel"].as_str().unwrap_or("?"),
                r["type"].as_str().unwrap_or("?"),
                r["toLabel"].as_str().unwrap_or("?"),
            ));
            rels_out.push(r.clone());
        }
    }

    let statuses = session
        .read_rows(admin::run_statuses(), json!({}))
        .map_err(String::from)?;
    let runs = session
        .read_rows(admin::recent_runs(), json!({"limit": envelope.runs}))
        .map_err(String::from)?;
    let mut unfinished = 0i64;
    let mut total_runs = 0i64;
    for st in &statuses {
        total_runs += num(&st["runs"]);
        if st["status"] != "complete" {
            unfinished += num(&st["runs"]);
        }
    }
    for r in &runs {
        let status = r["status"].as_str().unwrap_or("pre-0.2");
        let mut line = format!(
            "run {} {} [{}] {}",
            r["run"].as_str().unwrap_or("?"),
            r["tool"].as_str().unwrap_or("?"),
            status,
            r["message"].as_str().or(r["source"].as_str()).unwrap_or(""),
        );
        if let Some(c) = r["continuation"].as_str() {
            line.push_str(&format!(" — continue with: {c}"));
        }
        lines.push(line);
    }

    // The local frames the store records, and where each sits on the
    // globe when it says.
    let mut frames_out: Vec<Value> = Vec::new();
    if only.is_none() {
        for f in session
            .read_rows(admin::frames(), json!({}))
            .map_err(String::from)?
        {
            let key = f["key"].as_str().unwrap_or("?");
            let origin = relate_geo::wire::decode_point(&f["origin"]);
            let mut line = format!("frame {key}: unit {}", f["unit"].as_str().unwrap_or("m"));
            match origin {
                Some(o) => line.push_str(&format!(
                    ", origin at {}, {}{}",
                    o.x,
                    o.y,
                    f["bearingDeg"]
                        .as_f64()
                        .map(|b| format!(", +y bearing {b}°"))
                        .unwrap_or_default()
                )),
                None => line.push_str(", not georeferenced"),
            }
            lines.push(line);
            frames_out.push(json!({
                "key": key,
                "name": f["name"],
                "unit": f["unit"],
                "origin": origin.map(|o| json!([o.x, o.y])),
                "bearingDeg": f["bearingDeg"],
            }));
        }
    }
    session.run().detail("frames", Value::Array(frames_out));
    session
        .run()
        .detail("labels", Value::Array(labels_out.clone()));
    session
        .run()
        .detail("relationships", Value::Array(rels_out));
    session.run().detail("runStatuses", Value::Array(statuses));
    session.run().detail("runs", Value::Array(runs));

    let headline = match &only {
        Some(o) => format!(
            "label {o}: {} nodes",
            labels_out.first().map(|l| num(&l["nodes"])).unwrap_or(0)
        ),
        None => format!(
            "{} labels ({convention_labels} in the geometry convention), {rel_total} relationships, {total_runs} recorded runs{}",
            labels_out.len(),
            if unfinished > 0 {
                format!(" ({unfinished} not complete)")
            } else {
                String::new()
            }
        ),
    };
    // The host prints the headline on one line and each "starter" on its
    // own, so the description rides there.
    session.finish(&headline, &lines).map_err(String::from)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_manifest_and_the_envelope_agree() {
        relate_geo_child::testing::assert_manifest_matches_envelope::<Envelope>(include_str!(
            "../package/extension.json"
        ));
    }

    #[test]
    fn defaults() {
        let e: Envelope = serde_json::from_value(json!({})).unwrap();
        assert_eq!(e.runs, 10);
        assert!(e.label.is_empty());
    }
}
