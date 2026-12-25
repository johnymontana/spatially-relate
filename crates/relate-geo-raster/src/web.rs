//! Decode requests once and invoke caller JS only for tiles and checkpoints.
use super::{Band, Limits, Raster, Reader, Usage, Window};
use js_sys::{Float64Array, Function, Promise};
use relate_geo::{Error, Result};
use serde::Serialize;
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::JsFuture;

struct Windows(Function);

fn failure(reason: JsValue) -> Error {
    Error::msg(format!("raster reader failed: {reason:?}"))
}

impl Reader for Windows {
    async fn read(&mut self, w: Window) -> Result<Vec<f64>> {
        let value = self
            .0
            .call4(
                &JsValue::UNDEFINED,
                &w.x.into(),
                &w.y.into(),
                &w.width.into(),
                &w.height.into(),
            )
            .map_err(failure)?;
        let tile = JsFuture::from(Promise::resolve(&value))
            .await
            .map_err(failure)?;
        let values = tile.dyn_into::<Float64Array>().map_err(failure)?;
        if values.length() != w.width * w.height {
            return Err(Error::msg("incorrect decoded raster tile length"));
        }
        Ok(values.to_vec())
    }
    async fn checkpoint(&mut self) -> Result<()> {
        let value = self.0.call0(&JsValue::UNDEFINED).map_err(failure)?;
        JsFuture::from(Promise::resolve(&value))
            .await
            .map_err(failure)?;
        Ok(())
    }
}

#[wasm_bindgen(js_name = checkBand)]
pub fn check_band(input: &str, other: Option<String>) -> std::result::Result<String, JsError> {
    let band: Band = serde_json::from_str(input)?;
    band.validate()?;
    if let Some(next) = other {
        band.compatible(&serde_json::from_str(&next)?)?;
    }
    Ok(serde_json::to_string(&band)?)
}

// Stream each typed result into the return string once. Materializing
// a serde_json::Value per sample can exceed the grid's cache by orders
// of magnitude on long profiles.
#[derive(Serialize)]
struct Report<'a, T> {
    result: T,
    limits: Limits,
    usage: &'a Usage,
    resolution: [f64; 2],
}

fn report(result: impl Serialize, grid: &Raster<Windows>) -> std::result::Result<String, JsError> {
    Ok(serde_json::to_string(&Report {
        result,
        limits: grid.limits,
        usage: grid.usage(),
        resolution: grid.band().resolution(),
    })?)
}

#[wasm_bindgen(js_name = rasterQuery)]
pub async fn query(
    input: String,
    limits: String,
    operation: String,
    request: String,
    reader: Function,
) -> std::result::Result<String, JsError> {
    let band: Band = serde_json::from_str(&input)?;
    let limits: Limits = serde_json::from_str(&limits)?;
    let mut grid = Raster::new(band, Windows(reader), limits)?;
    match operation.as_str() {
        "points" => report(grid.points(serde_json::from_str(&request)?).await?, &grid),
        "profile" => report(grid.profile(serde_json::from_str(&request)?).await?, &grid),
        "zones" => report(grid.zones(serde_json::from_str(&request)?).await?, &grid),
        "visibility" => report(
            grid.visibility(serde_json::from_str(&request)?).await?,
            &grid,
        ),
        _ => Err(JsError::new("unknown raster operation")),
    }
}
