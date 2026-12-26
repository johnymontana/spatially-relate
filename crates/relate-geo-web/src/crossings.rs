//! Read-only route encounters and optional crossing interpretation.
use relate_geo::{
    crossing::Crossing,
    overlay::{Cursor, Overlay},
};
use wasm_bindgen::prelude::*;

#[wasm_bindgen]
pub struct OverlayCursor(Cursor);

#[wasm_bindgen]
impl OverlayCursor {
    #[wasm_bindgen(constructor)]
    pub fn new(input: &str) -> Result<OverlayCursor, JsError> {
        Ok(Self(serde_json::from_str::<Overlay>(input)?.cursor()?))
    }

    pub fn advance(&mut self, segments: usize) -> Result<String, JsError> {
        Ok(serde_json::to_string(&self.0.advance(segments)?)?)
    }
}

#[wasm_bindgen(js_name = assessCrossing)]
pub fn assess_crossing(input: &str) -> Result<String, JsError> {
    Ok(serde_json::to_string(
        &serde_json::from_str::<Crossing>(input)?.assess()?,
    )?)
}

#[wasm_bindgen(js_name = deriveGeometry)]
pub fn derive_geometry(operation: &str, input: &str) -> Result<String, JsError> {
    if input.len() > 32 * 1024 * 1024 {
        return Err(JsError::new("geometry input exceeds 32 MiB"));
    }
    let result = relate_geo::derivatives::run(operation, serde_json::from_str(input)?)?;
    Ok(serde_json::to_string(&result)?)
}
