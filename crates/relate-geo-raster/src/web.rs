//! Decode requests once and invoke caller JS only for tiles and checkpoints.
use super::{
    axes::Slice,
    sample::Samples,
    series::{PointColumns, Reduced, ZoneColumns},
    Band, Limits, Raster, Reader, Usage, Window,
};
use js_sys::{Array, Float64Array, Function, Object, Promise, Reflect, Uint32Array, Uint8Array};
use relate_geo::{Error, Result};
use serde::Serialize;
use std::mem::take;
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::JsFuture;

/// The reader and the number of extra axes its windows name.
struct Windows(Function, usize);

fn failure(reason: JsValue) -> Error {
    Error::msg(format!("raster reader failed: {reason:?}"))
}

impl Reader for Windows {
    async fn read(&mut self, w: Window) -> Result<Vec<f64>> {
        let input: Array = [w.x, w.y, w.width, w.height]
            .into_iter()
            .map(JsValue::from)
            .collect();
        if self.1 > 0 {
            let index: Array = w.index[..self.1]
                .iter()
                .map(|&i| JsValue::from(i))
                .collect();
            input.push(&index);
        }
        let value = self.0.apply(&JsValue::UNDEFINED, &input).map_err(failure)?;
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
    #[serde(skip_serializing_if = "<[Slice]>::is_empty")]
    selection: &'a [Slice],
}

fn report(result: impl Serialize, grid: &Raster<Windows>) -> std::result::Result<JsValue, JsError> {
    Ok(serde_json::to_string(&Report {
        result,
        limits: grid.limits,
        usage: grid.usage(),
        resolution: grid.band().resolution(),
        selection: grid.selection(),
    })?
    .into())
}

// One number per sample would make up most of a long result's text,
// which is written here and parsed again by the caller. Copy each column
// out once as a typed array instead, with NaN for a missing number, and
// leave the rest as `text`.
struct Columns(Object);

impl Columns {
    fn set(&self, key: &str, value: impl Into<JsValue>) -> std::result::Result<(), JsError> {
        Reflect::set(&self.0, &key.into(), &value.into())
            .map(drop)
            .map_err(|e| JsError::new(&format!("{e:?}")))
    }
    fn numbers(&self, key: &str, column: &mut Vec<f64>) -> std::result::Result<(), JsError> {
        self.set(key, Float64Array::from(&take(column)[..]))
    }
    fn optional(
        &self,
        key: &str,
        column: &mut Vec<Option<f64>>,
    ) -> std::result::Result<(), JsError> {
        let mut column = take(column)
            .into_iter()
            .map(|v| v.unwrap_or(f64::NAN))
            .collect();
        self.numbers(key, &mut column)
    }
    fn counts(&self, key: &str, column: &mut Vec<u32>) -> std::result::Result<(), JsError> {
        self.set(key, Uint32Array::from(&take(column)[..]))
    }
    fn bytes(&self, key: &str, column: &mut Vec<u8>) -> std::result::Result<(), JsError> {
        self.set(key, Uint8Array::from(&take(column)[..]))
    }
    fn reduced(&self, reduced: &mut Option<Reduced>) -> std::result::Result<(), JsError> {
        let Some(mut r) = reduced.take() else {
            return Ok(());
        };
        let columns = Columns(Object::new());
        columns.set("minCount", r.min_count)?;
        columns.counts("count", &mut r.count)?;
        for (key, column) in [
            ("mean", &mut r.mean),
            ("min", &mut r.min),
            ("max", &mut r.max),
            ("sum", &mut r.sum),
            ("trend", &mut r.trend),
        ] {
            if let Some(column) = column {
                columns.numbers(key, column)?;
            }
        }
        if !r.thresholds.is_empty() {
            let list = Array::new();
            for t in &mut r.thresholds {
                let entry = Columns(Object::new());
                let (key, limit) = t.threshold.parts();
                entry.set(key, limit)?;
                entry.numbers("passed", &mut t.passed)?;
                list.push(&entry.0);
            }
            columns.set("thresholds", list)?;
        }
        self.set("reduced", columns.0)
    }
    fn finish(
        self,
        rest: impl Serialize,
        grid: &Raster<Windows>,
    ) -> std::result::Result<JsValue, JsError> {
        self.set("text", report(rest, grid)?)?;
        Ok(self.0.into())
    }
}

fn samples(mut result: Samples, grid: &Raster<Windows>) -> std::result::Result<JsValue, JsError> {
    let reply = Columns(Object::new());
    reply.numbers("stationM", &mut result.station_m)?;
    reply.numbers("offsetM", &mut result.offset_m)?;
    reply.optional("x", &mut result.x)?;
    reply.optional("y", &mut result.y)?;
    reply.optional("values", &mut result.values)?;
    reply.bytes("valid", &mut result.valid)?;
    reply.bytes("quality", &mut result.quality)?;
    reply.finish(result, grid)
}

fn point_series(
    mut result: PointColumns,
    grid: &Raster<Windows>,
) -> std::result::Result<JsValue, JsError> {
    let reply = Columns(Object::new());
    reply.numbers("coordinates", &mut result.coordinates)?;
    reply.numbers("x", &mut result.x)?;
    reply.numbers("y", &mut result.y)?;
    reply.numbers("values", &mut result.values)?;
    reply.bytes("quality", &mut result.quality)?;
    reply.numbers("coverage", &mut result.coverage)?;
    reply.reduced(&mut result.reduced)?;
    reply.finish(result, grid)
}

fn zone_series(
    mut result: ZoneColumns,
    grid: &Raster<Windows>,
) -> std::result::Result<JsValue, JsError> {
    let reply = Columns(Object::new());
    reply.numbers("coordinates", &mut result.coordinates)?;
    reply.counts("valid", &mut result.valid)?;
    reply.numbers("coverage", &mut result.coverage)?;
    reply.numbers("validAreaM2", &mut result.valid_area_m2)?;
    reply.numbers("mean", &mut result.mean)?;
    reply.numbers("min", &mut result.min)?;
    reply.numbers("max", &mut result.max)?;
    reply.reduced(&mut result.reduced)?;
    reply.finish(result, grid)
}

#[wasm_bindgen(js_name = rasterQuery)]
pub async fn query(
    input: String,
    limits: String,
    operation: String,
    request: String,
    reader: Function,
) -> std::result::Result<JsValue, JsError> {
    let band: Band = serde_json::from_str(&input)?;
    let limits: Limits = serde_json::from_str(&limits)?;
    let axes = band.axes.len();
    let mut grid = Raster::new(band, Windows(reader, axes), limits)?;
    match operation.as_str() {
        "points" => samples(grid.points(serde_json::from_str(&request)?).await?, &grid),
        "profile" => samples(grid.profile(serde_json::from_str(&request)?).await?, &grid),
        "zones" => report(grid.zones(serde_json::from_str(&request)?).await?, &grid),
        "horizon" => report(grid.horizon(serde_json::from_str(&request)?).await?, &grid),
        "pointSeries" => point_series(
            grid.point_series(serde_json::from_str(&request)?).await?,
            &grid,
        ),
        "zoneSeries" => zone_series(
            grid.zone_series(serde_json::from_str(&request)?).await?,
            &grid,
        ),
        "visibility" => report(
            grid.visibility(serde_json::from_str(&request)?).await?,
            &grid,
        ),
        _ => Err(JsError::new("unknown raster operation")),
    }
}
