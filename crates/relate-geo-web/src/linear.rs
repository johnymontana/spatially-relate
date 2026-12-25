//! WebAssembly binding for the shared ordered-line JSON adapter.
use relate_geo_io::linear::execute;
use wasm_bindgen::prelude::*;

#[wasm_bindgen(js_name=lineOperation)]
pub fn line_operation(input: &str, op: &str) -> Result<String, JsError> {
    execute(serde_json::from_str(input)?, serde_json::from_str(op)?)
        .map(|v| v.to_string())
        .map_err(|e| JsError::new(&e.to_string()))
}
