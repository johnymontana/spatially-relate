//! Host-independent column extraction. Native users serialize the vectors as JSON.
//! The WASM adapter moves their contents to owned, transferable typed arrays.
use crate::{statements::columns, Session};
use geo::{Coord, Geometry, LineString, Polygon};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;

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

#[derive(Serialize)]
pub struct GeometryPage {
    #[serde(rename = "coordinates")]
    pub xy: Vec<f64>,
    #[serde(rename = "ringOffsets")]
    pub rings: Vec<u32>,
    #[serde(rename = "partOffsets")]
    pub parts: Vec<u32>,
    #[serde(rename = "featureOffsets")]
    pub features: Vec<u32>,
    #[serde(rename = "types")]
    pub kinds: Vec<u8>,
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
    fn push(&mut self, g: Geometry) -> Result<(), String> {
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
            _ => return Err("unsupported geometry collection in column page".into()),
        };
        if self.xy.len() > 2_000_000 {
            return Err("page exceeds one million coordinates, lower limit".into());
        }
        self.features.push((self.parts.len() - 1) as u32);
        self.kinds.push(kind);
        Ok(())
    }
}

#[derive(Serialize)]
pub struct Attribute {
    pub values: Vec<Value>,
    pub valid: Vec<u8>,
}

#[derive(Default, Serialize)]
pub struct Links {
    pub sources: Vec<Value>,
    pub targets: Vec<u32>,
    #[serde(rename = "distanceM")]
    pub distances: Vec<Option<f64>>,
}

#[derive(Serialize)]
pub struct Page {
    pub next: Option<String>,
    pub keys: Vec<String>,
    pub frame: String,
    pub units: &'static str,
    #[serde(flatten)]
    pub geometry: GeometryPage,
    pub attributes: BTreeMap<String, Attribute>,
    #[serde(flatten)]
    pub links: Option<Links>,
}

fn scalar(v: &Value) -> Result<Value, String> {
    match v {
        Value::Number(n)
            if n.as_u64().is_some_and(|i| i > 9_007_199_254_740_991)
                || n.as_i64().is_some_and(|i| i < -9_007_199_254_740_991) =>
        {
            Ok(Value::String(n.to_string()))
        }
        Value::Object(_) | Value::Array(_) => Err("columns accept only scalar properties".into()),
        _ => Ok(v.clone()),
    }
}

pub fn read(session: &mut impl Session, options: Value) -> Result<Page, String> {
    let o: Options = serde_json::from_value(options).map_err(|e| e.to_string())?;
    let limit = o.limit.unwrap_or(256);
    if !(1..=2048).contains(&limit)
        || o.properties.len() > 64
        || o.properties.iter().any(|k| k == "__proto__")
    {
        return Err("expected limit 1–2048 and up to 64 scalar property names".into());
    }
    let stmt = columns::features(
        &o.label,
        &o.properties,
        o.join.as_ref().map(|j| (j.from.as_str(), j.rel.as_str())),
    )
    .map_err(|e| e.to_string())?;
    let mut rows = session
        .read_rows(&stmt, json!({"after":o.after,"limit":limit+1}))
        .map_err(|e| e.to_string())?;
    let more = rows.len() > limit;
    rows.truncate(limit);
    let mut geometry = GeometryPage::new();
    let mut keys = Vec::with_capacity(rows.len());
    let mut positions = BTreeMap::new();
    let frame = rows.first().and_then(|r| r["frame"].as_str());
    for (i, row) in rows.iter().enumerate() {
        if row["frame"].as_str() != frame {
            return Err("mixed frames in feature page".into());
        }
        let key = row["key"].as_str().ok_or("missing feature key")?;
        keys.push(key.to_owned());
        if positions.insert(key, i as u32).is_some() {
            return Err("duplicate feature key".into());
        }
        let text = row["geom"].as_str().ok_or("missing WKT geometry")?;
        geometry.push(relate_geo::wkt_io::parse(text).map_err(|e| e.to_string())?)?;
    }
    let mut attributes = BTreeMap::new();
    for (i, key) in o.properties.into_iter().enumerate() {
        let name = format!("attr{i}");
        let mut values = rows
            .iter()
            .map(|row| scalar(&row[&name]))
            .collect::<Result<Vec<_>, _>>()?;
        let valid = values.iter().map(|v| u8::from(!v.is_null())).collect();
        // A missing numeric slot has a zero placeholder and a cleared validity bit.
        if values.iter().all(|v| v.is_null() || v.is_number()) {
            for v in &mut values {
                if v.is_null() {
                    *v = json!(0);
                }
            }
        }
        attributes.insert(key, Attribute { values, valid });
    }
    let links = if let Some(j) = o.join {
        let stmt = columns::associations(&o.label, &j.from, &j.rel).map_err(|e| e.to_string())?;
        let links = session
            .read_rows(&stmt, json!({"keys":keys}))
            .map_err(|e| e.to_string())?;
        if links.len() > 65536 {
            return Err("more than 65536 associations, lower limit".into());
        }
        let mut out = Links::default();
        for row in links {
            out.sources.push(scalar(&row["source"])?);
            let Some(&target) = row["target"].as_str().and_then(|s| positions.get(s)) else {
                return Err("join changed during read".into());
            };
            out.targets.push(target);
            out.distances.push(row["distanceM"].as_f64());
        }
        Some(out)
    } else {
        None
    };
    Ok(Page {
        next: if more { keys.last().cloned() } else { None },
        keys,
        frame: frame.unwrap_or("WGS84").to_owned(),
        units: if frame.is_some() { "m" } else { "degrees" },
        geometry,
        attributes,
        links,
    })
}
