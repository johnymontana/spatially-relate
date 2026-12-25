//! Owned JS arrays, independent of WASM linear memory and the database.
use crate::{js_err, WebSession};
use geo::{Coord, Geometry, LineString, Polygon};
use js_sys::{Array, Float64Array, Object, Reflect, Uint32Array, Uint8Array};
use relate_geo_child::{statements::columns, Session};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use wasm_bindgen::prelude::*;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Options {
    label: String,
    #[serde(default)]
    properties: Vec<String>,
    #[serde(default)]
    after: String,
    limit: Option<usize>,
    join: Option<Join>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Join {
    from: String,
    #[serde(rename = "type")]
    rel: String,
}

struct GeometryPage {
    xy: Vec<f64>,
    rings: Vec<u32>,
    parts: Vec<u32>,
    features: Vec<u32>,
    kinds: Vec<u8>,
}
impl GeometryPage {
    fn new() -> Self {
        Self {
            xy: vec![],
            rings: vec![0],
            parts: vec![0],
            features: vec![0],
            kinds: vec![],
        }
    }
    fn ring(&mut self, coords: &[Coord]) {
        for c in coords {
            self.xy.extend([c.x, c.y]);
        }
        self.rings.push((self.xy.len() / 2) as u32);
    }
    fn line(&mut self, line: &LineString) {
        self.ring(&line.0);
        self.parts.push((self.rings.len() - 1) as u32)
    }
    fn polygon(&mut self, p: &Polygon) {
        self.ring(&p.exterior().0);
        for hole in p.interiors() {
            self.ring(&hole.0)
        }
        self.parts.push((self.rings.len() - 1) as u32)
    }
    fn push(&mut self, g: Geometry) -> Result<(), JsError> {
        let kind = match g {
            Geometry::Point(p) => {
                self.ring(&[p.0]);
                self.parts.push((self.rings.len() - 1) as u32);
                1
            }
            Geometry::LineString(l) => {
                self.line(&l);
                2
            }
            Geometry::Polygon(p) => {
                self.polygon(&p);
                3
            }
            Geometry::MultiPoint(v) => {
                for p in v {
                    self.ring(&[p.0]);
                    self.parts.push((self.rings.len() - 1) as u32)
                }
                4
            }
            Geometry::MultiLineString(v) => {
                for l in v {
                    self.line(&l)
                }
                5
            }
            Geometry::MultiPolygon(v) => {
                for p in v {
                    self.polygon(&p)
                }
                6
            }
            _ => {
                return Err(JsError::new(
                    "unsupported geometry collection in column page",
                ))
            }
        };
        if self.xy.len() > 2_000_000 {
            return Err(JsError::new(
                "page exceeds one million coordinates, lower limit",
            ));
        }
        self.features.push((self.parts.len() - 1) as u32);
        self.kinds.push(kind);
        Ok(())
    }
}

fn set(object: &Object, key: &str, v: impl Into<JsValue>) -> Result<(), JsError> {
    Reflect::set(object, &key.into(), &v.into())
        .map_err(|_| JsError::new("cannot set page column"))?;
    Ok(())
}
fn scalar(v: &Value) -> Result<JsValue, JsError> {
    Ok(match v {
        Value::Null => JsValue::NULL,
        Value::Bool(b) => (*b).into(),
        Value::String(s) => s.into(),
        Value::Number(n)
            if n.as_u64().is_some_and(|i| i > 9_007_199_254_740_991)
                || n.as_i64().is_some_and(|i| i < -9_007_199_254_740_991) =>
        {
            n.to_string().into()
        }
        Value::Number(n) => n.as_f64().unwrap().into(),
        _ => return Err(JsError::new("columns accept only scalar properties")),
    })
}

#[wasm_bindgen(js_name=featurePage)]
pub fn feature_page(db: JsValue, options: &str) -> Result<JsValue, JsError> {
    let o: Options = serde_json::from_str(options)?;
    let limit = o.limit.unwrap_or(256);
    if !(1..=2048).contains(&limit)
        || o.properties.len() > 64
        || o.properties.iter().any(|k| k == "__proto__")
    {
        return Err(JsError::new(
            "expected limit 1–2048 and up to 64 scalar property names",
        ));
    }
    let mut session = WebSession::new(db, "geo-export", json!({})).map_err(js_err)?;
    let stmt = columns::features(
        &o.label,
        &o.properties,
        o.join.as_ref().map(|j| (j.from.as_str(), j.rel.as_str())),
    )?;
    let mut rows = session
        .read_rows(&stmt, json!({"after":o.after,"limit":limit+1}))
        .map_err(|e| js_err(e.to_string()))?;
    let more = rows.len() > limit;
    rows.truncate(limit);
    let mut geometry = GeometryPage::new();
    let out = Object::new();
    let keys = Array::new();
    let mut positions = BTreeMap::new();
    let frame = rows.first().and_then(|r| r["frame"].as_str());
    for (i, row) in rows.iter().enumerate() {
        if row["frame"].as_str() != frame {
            return Err(JsError::new("mixed frames in feature page"));
        }
        let key = row["key"]
            .as_str()
            .ok_or_else(|| JsError::new("missing feature key"))?;
        keys.push(&key.into());
        positions.insert(key, i as u32);
        let text = row["geom"]
            .as_str()
            .ok_or_else(|| JsError::new("missing WKT geometry"))?;
        geometry.push(relate_geo::wkt_io::parse(text)?)?;
    }
    set(
        &out,
        "next",
        if more {
            keys.get(limit as u32 - 1)
        } else {
            JsValue::NULL
        },
    )?;
    set(&out, "keys", keys)?;
    set(&out, "frame", frame.unwrap_or("WGS84"))?;
    set(&out, "units", if frame.is_some() { "m" } else { "degrees" })?;
    set(
        &out,
        "coordinates",
        Float64Array::from(geometry.xy.as_slice()),
    )?;
    set(
        &out,
        "ringOffsets",
        Uint32Array::from(geometry.rings.as_slice()),
    )?;
    set(
        &out,
        "partOffsets",
        Uint32Array::from(geometry.parts.as_slice()),
    )?;
    set(
        &out,
        "featureOffsets",
        Uint32Array::from(geometry.features.as_slice()),
    )?;
    set(&out, "types", Uint8Array::from(geometry.kinds.as_slice()))?;
    let attributes = Object::new();
    for (i, key) in o.properties.iter().enumerate() {
        let column = Object::new();
        let name = format!("attr{i}");
        let values = Array::new();
        let mut valid = vec![];
        for row in &rows {
            let value = &row[&name];
            valid.push(u8::from(!value.is_null()));
            values.push(&scalar(value)?);
        }
        set(&column, "valid", Uint8Array::from(valid.as_slice()))?;
        set(&column, "values", values)?;
        set(&attributes, key, column)?;
    }
    set(&out, "attributes", attributes)?;
    if let Some(j) = o.join {
        let stmt = columns::associations(&o.label, &j.from, &j.rel)?;
        let links = session
            .read_rows(&stmt, json!({"keys":positions.keys().collect::<Vec<_>>()}))
            .map_err(|e| js_err(e.to_string()))?;
        if links.len() > 65536 {
            return Err(JsError::new("more than 65536 associations, lower limit"));
        }
        let sources = Array::new();
        let mut targets = vec![];
        let mut distances = vec![];
        for row in links {
            sources.push(&scalar(&row["source"])?);
            let Some(&target) = row["target"].as_str().and_then(|s| positions.get(s)) else {
                return Err(JsError::new("join changed during read"));
            };
            targets.push(target);
            distances.push(row["distanceM"].as_f64().unwrap_or(f64::NAN));
        }
        set(&out, "sources", sources)?;
        set(&out, "targets", Uint32Array::from(targets.as_slice()))?;
        set(&out, "distanceM", Float64Array::from(distances.as_slice()))?;
    }
    Ok(out.into())
}
