//! One browser source opener for geo-inspect and geo-import. GeoParquet
//! uses HTTP ranges and S3 listings. Self-contained document formats are
//! fetched whole and passed to their regular byte readers.

use crate::{envelope, js_err, remote, run_import, session::WebSession};
use relate_geo::crs::{Crs, Transformer};
use relate_geo_io::{remote as io_remote, FeatureSource, Format, ReadOptions, Schema};
use std::path::Path;
use std::sync::Arc;
use wasm_bindgen::prelude::*;

async fn source(
    traffic: Arc<remote::Traffic>,
    url: &str,
    read: &ReadOptions,
    bbox: Option<geo::Rect<f64>>,
    frame: bool,
    projection: impl Fn(&Schema) -> Option<Vec<String>>,
) -> Result<Box<dyn FeatureSource>, JsError> {
    let location = io_remote::parse_url(url)?;
    let shown = url.split(['?', '#']).next().unwrap_or_default();
    let format = Format::from_path(Path::new(shown));
    if let io_remote::Location::Http(_) = location {
        match format {
            Some(Format::GeoParquet) => {}
            Some(Format::Shapefile) | None => return Err(JsError::new(&format!(
                "{shown}: remote reads take GeoParquet, GeoJSON, CSV, FlatGeobuf, GeoPackage or GPX; upload shapefile sidecars with the .shp"
            ))),
            Some(format) => {
                traffic.tell("whole", serde_json::json!(shown)).map_err(js_err)?;
                let bytes = remote::fetch_all(url, &traffic).await.map_err(js_err)?;
                return Ok(relate_geo_io::open_bytes(format, bytes, Vec::new(), read)?);
            }
        }
    } else if format.is_some_and(|f| f != Format::GeoParquet) {
        return Err(JsError::new(
            "s3:// reads require GeoParquet objects or prefixes",
        ));
    }
    if read.layer.is_some() {
        return Err(JsError::new(
            "--layer does not apply: GeoParquet files have no layers",
        ));
    }
    let urls = remote::parquet_urls(url, &traffic).await.map_err(js_err)?;
    let dir = remote::Directory::open_with(
        urls,
        read.clone(),
        |schema, opts| {
            opts.columns = projection(schema);
            if let Some(bbox) = &bbox {
                let crs = if frame { &Crs::Wgs84 } else {
                    opts.assume_crs.as_ref().or(schema.crs.as_ref()).unwrap_or(&Crs::Wgs84)
                };
                let transformer = Transformer::new(crs).map_err(|e| e.to_string())?;
                opts.clip = transformer.rect_from_wgs84(bbox);
                if opts.clip.is_none() && !opts.allow_full_remote {
                    return Err("could not project --bbox into the source CRS; refusing an unbounded download".into());
                }
            }
            Ok(())
        },
        &mut remote::Budget::unbounded(),
        "features",
        traffic.clone()
    ).await.map_err(js_err)?;
    traffic.checkpoint().map_err(js_err)?;
    dir.fetch().await.map_err(js_err)?;
    Ok(relate_geo_io::with_types(
        Box::new(dir.planned_parts()),
        read,
    ))
}

/// Inspect a remote dataset. Like geo-inspect, this never touches a store.
#[wasm_bindgen(js_name = inspectUrl)]
pub async fn inspect_url(url: &str, opts_json: Option<String>) -> Result<String, JsError> {
    inspect_controlled(JsValue::UNDEFINED, url, opts_json).await
}

#[wasm_bindgen(js_name=inspectControlled)]
pub async fn inspect_controlled(
    db: JsValue,
    url: &str,
    opts_json: Option<String>,
) -> Result<String, JsError> {
    let args = envelope(opts_json, "FILE", url)?;
    let request: geo_inspect::Envelope = serde_json::from_value(args)?;
    let opts = request.opts().map_err(js_err)?;
    if opts.bbox.is_none() {
        return Err(JsError::new("a remote inspection needs --bbox"));
    }
    let data = source(
        Arc::new(remote::Traffic::for_db(&db)),
        url,
        &opts.read,
        opts.bbox,
        opts.frame.is_some(),
        |_| None,
    )
    .await?;
    let report = geo_inspect::analyse_source(&opts, data, Vec::new()).map_err(js_err)?;
    Ok(serde_json::to_string(&report)?)
}

/// Import a remote dataset. Reading without a bbox requires allow-full-remote.
#[wasm_bindgen(js_name = importUrl)]
pub async fn import_url(
    db: JsValue,
    url: &str,
    opts_json: Option<String>,
) -> Result<String, JsError> {
    let args = envelope(opts_json, "FILE", url)?;
    let request: geo_import::Envelope = serde_json::from_value(args.clone())?;
    let opts = request.opts().map_err(js_err)?;
    let data = source(
        Arc::new(remote::Traffic::for_db(&db)),
        url,
        &opts.read,
        opts.window.bbox,
        opts.frame.is_some(),
        |schema| geo_import::projection(&opts, schema),
    )
    .await?;
    let mut session = WebSession::new(db, "geo-import", args).map_err(js_err)?;
    run_import(&mut session, |s| geo_import::import_source(s, &opts, data))
}
