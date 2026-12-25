//! Browser bindings for the same street requests as native geo-route.
use super::{js_err, Router};
use geo::LineString;
use geo_route::requests::{Routing, TrackRequest};
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::JsFuture;

impl Router {
    fn routing(&self) -> Routing<'_> {
        Routing {
            street: &self.street,
            opts: &self.opts,
        }
    }

    pub(super) fn edge_path(&self, x: f64, y: f64, u: f64, v: f64) -> Result<String, JsError> {
        self.routing().edge_path(x, y, u, v).map_err(js_err)
    }
}

// Keep a worker's rejected promise (especially AbortError) intact.
struct Error(JsValue);

impl From<String> for Error {
    fn from(s: String) -> Self {
        Self(js_err(s).into())
    }
}

async fn checkpoint(callback: &js_sys::Function, done: usize, total: usize) -> Result<(), Error> {
    let value = callback
        .call2(
            &JsValue::NULL,
            &JsValue::from_f64(done as f64),
            &JsValue::from_f64(total as f64),
        )
        .map_err(Error)?;
    JsFuture::from(js_sys::Promise::resolve(&value))
        .await
        .map_err(Error)?;
    Ok(())
}

#[wasm_bindgen]
impl Router {
    #[wasm_bindgen(js_name=waypointsJson)]
    pub fn waypoints_json(&self, request: &str) -> Result<String, JsError> {
        let stops = serde_json::from_str::<Vec<_>>(request)?;
        self.routing()
            .waypoints(&stops)
            .map(|v| v.to_string())
            .map_err(js_err)
    }

    #[wasm_bindgen(js_name=alternativesJson)]
    pub async fn alternatives_json(
        &self,
        request: String,
        progress: js_sys::Function,
    ) -> Result<String, JsValue> {
        let r = serde_json::from_str(&request).map_err(js_err)?;
        self.routing()
            .alternatives(&r, |done, total| checkpoint(&progress, done, total))
            .await
            .map(|v| v.to_string())
            .map_err(|e| e.0)
    }

    #[wasm_bindgen(js_name=matchTrackJson)]
    pub async fn match_track_json(
        &self,
        track: String,
        request: String,
        progress: js_sys::Function,
    ) -> Result<String, JsValue> {
        let r: TrackRequest = serde_json::from_str(&request).map_err(js_err)?;
        let parts = if track.trim_start().starts_with('<') {
            r.gpx(&track).map_err(js_err)?
        } else {
            serde_json::from_str::<Vec<Vec<[f64; 2]>>>(&track)
                .map_err(|_| js_err("invalid track positions"))?
                .into_iter()
                .map(LineString::from)
                .collect()
        };
        self.routing()
            .match_track(&parts, &r, |done, total| checkpoint(&progress, done, total))
            .await
            .map(|v| v.to_string())
            .map_err(|e| e.0)
    }
}
