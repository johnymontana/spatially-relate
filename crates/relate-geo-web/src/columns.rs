//! Owned JS arrays, independent of WASM linear memory and the database.
use crate::{js_err, WebSession};
use js_sys::{Array, Float64Array, Object, Reflect, Uint32Array, Uint8Array};
use serde_json::{json, Value};
use wasm_bindgen::prelude::*;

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
        Value::Number(n) => n.as_f64().unwrap().into(),
        _ => return Err(JsError::new("columns accept only scalar properties")),
    })
}

#[wasm_bindgen(js_name=featurePage)]
pub fn feature_page(db: JsValue, options: &str) -> Result<JsValue, JsError> {
    let mut session = WebSession::new(db, "geo-export", json!({})).map_err(js_err)?;
    let page = relate_geo_child::columns::read(&mut session, serde_json::from_str(options)?)
        .map_err(js_err)?;
    let out = Object::new();
    let geometry = page.geometry;
    let keys = Array::new();
    for key in page.keys {
        keys.push(&key.into());
    }
    set(
        &out,
        "next",
        page.next.map(JsValue::from).unwrap_or(JsValue::NULL),
    )?;
    set(&out, "keys", keys)?;
    set(&out, "frame", page.frame)?;
    set(&out, "units", page.units)?;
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
    for (key, attr) in page.attributes {
        let column = Object::new();
        let values = Array::new();
        for value in &attr.values {
            values.push(&scalar(value)?);
        }
        set(&column, "valid", Uint8Array::from(attr.valid.as_slice()))?;
        set(&column, "values", values)?;
        set(&attributes, &key, column)?;
    }
    set(&out, "attributes", attributes)?;
    if let Some(links) = page.links {
        let sources = Array::new();
        for source in &links.sources {
            sources.push(&scalar(source)?);
        }
        let distances: Vec<_> = links
            .distances
            .into_iter()
            .map(|d| d.unwrap_or(f64::NAN))
            .collect();
        set(&out, "sources", sources)?;
        set(&out, "targets", Uint32Array::from(links.targets.as_slice()))?;
        set(&out, "distanceM", Float64Array::from(distances.as_slice()))?;
    }
    Ok(out.into())
}
