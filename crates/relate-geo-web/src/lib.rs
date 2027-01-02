//! `relate-geo-web` — the spatially-relate pipelines compiled to
//! WebAssembly for the browser: inspect, import and export over uploads
//! held in memory, with every statement executed through a JS-supplied
//! `@relate/relate-wasm` `RelateDb` handle (its
//! `execute(query, paramsJson)`). All Cypher comes from
//! `relate-geo-child::statements` through the packages themselves
//! (`geo-import`, `geo-inspect`, `geo-export`, `osm-to-graph`,
//! `gtfs-to-graph`, `parcel-to-graph`); every count in a summary is the engine's own
//! envelope stats; every import stores the `GeoImportRun` record of
//! `docs/conventions.md`.
//!
//! The JS API (see README.md):
//!
//! ```js
//! const report = JSON.parse(inspect("geojson", bytes, undefined, "buildings.geojson"));
//! const summary = JSON.parse(importFile(db, "geojson", bytes, undefined, "buildings.geojson"));
//! const text = exportStore(db, '{"label": "Feature", "format": "geojson"}');
//! ```

#![deny(unused_must_use)]

mod columns;
mod crossings;
mod linear;
mod overture;
mod parcels;
mod private_track;
mod remote;
mod router;
mod session;
mod stac;
mod uploads;
mod urls;
pub use parcels::*;
pub use uploads::*;
pub use urls::*;

pub use router::Router;

use geo::BoundingRect;
use overture_to_graph::theme::features;
use overture_to_graph::{Envelope, Opts, Theme};
use relate_geo_child::Session;
use relate_geo_io::Format;
use serde_json::{json, Value};
use session::WebSession;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use wasm_bindgen::prelude::*;

/// The local input kinds: the seven feature formats, an OSM PBF
/// extract and a GTFS feed zip.
enum Kind {
    Feature(Format),
    Osm,
    Gtfs,
}

fn kind(format: &str) -> Result<Kind, JsError> {
    Ok(match format.to_ascii_lowercase().as_str() {
        "geojson" | "json" => Kind::Feature(Format::GeoJson),
        "csv" => Kind::Feature(Format::Csv),
        "shapefile" | "shp" => Kind::Feature(Format::Shapefile),
        "flatgeobuf" | "fgb" => Kind::Feature(Format::FlatGeobuf),
        "geoparquet" | "parquet" => Kind::Feature(Format::GeoParquet),
        "geopackage" | "gpkg" => Kind::Feature(Format::GeoPackage),
        "gpx" => Kind::Feature(Format::Gpx),
        "osm" | "osm.pbf" | "pbf" => Kind::Osm,
        "gtfs" => Kind::Gtfs,
        other => {
            return Err(JsError::new(&format!(
                "unknown format '{other}': expected geojson, csv, shapefile, flatgeobuf, \
                 geoparquet, geopackage, gpx, osm or gtfs"
            )))
        }
    })
}

/// A package's `String` error as a JS exception.
fn js_err(e: String) -> JsError {
    JsError::new(&e)
}

/// The sidecars argument: an array of `[name, Uint8Array]` pairs (a
/// shapefile's `.shx`/`.dbf`/`.prj`); undefined or null is none.
fn decode_sidecars(value: JsValue) -> Result<Vec<(String, Vec<u8>)>, JsError> {
    if value.is_null() || value.is_undefined() {
        return Ok(Vec::new());
    }
    if !js_sys::Array::is_array(&value) {
        return Err(JsError::new(
            "sidecars must be an array of [name, bytes] pairs",
        ));
    }
    let list = js_sys::Array::from(&value);
    let mut out = Vec::with_capacity(list.length() as usize);
    for entry in list.iter() {
        let pair = js_sys::Array::from(&entry);
        let name = pair
            .get(0)
            .as_string()
            .ok_or_else(|| JsError::new("a sidecar is [name, bytes]: the name is missing"))?;
        let data = js_sys::Uint8Array::new(&pair.get(1)).to_vec();
        out.push((name, data));
    }
    Ok(out)
}

/// The package envelope: the opts JSON object with the positional
/// (`FILE`/`FEED`) set to the upload's name. The keys are the CLI
/// package's flag names verbatim (kebab-case, `default` applies where
/// omitted), exactly as `relate run <package>` would resolve them.
fn envelope(opts_json: Option<String>, positional: &str, name: &str) -> Result<Value, JsError> {
    let mut v: Value = match opts_json.as_deref().map(str::trim) {
        None | Some("") => json!({}),
        Some(text) => serde_json::from_str(text)
            .map_err(|e| JsError::new(&format!("opts is not a JSON object: {e}")))?,
    };
    let obj = v
        .as_object_mut()
        .ok_or_else(|| JsError::new("opts must be a JSON object"))?;
    obj.insert(positional.to_string(), Value::String(name.to_string()));
    Ok(v)
}

/// A GeoPackage's feature layers and the inspect command's suggested
/// label for each. Only the SQLite catalog is read, so an unsupported
/// projection in one layer cannot prevent selecting a different one.
#[wasm_bindgen(js_name = geoPackageLayers)]
pub fn geo_package_layers(bytes: &[u8]) -> Result<String, JsError> {
    let source = relate_geo_io::geopackage::GpkgSource::from_bytes(bytes, &Default::default())
        .map_err(|e| JsError::new(&e.to_string()))?;
    let names = source
        .layer_names()
        .map_err(|e| JsError::new(&e.to_string()))?;
    let layers: Vec<_> = names
        .iter()
        .map(|name| json!({"name": name, "label": geo_inspect::camel(name)}))
        .collect();
    Ok(Value::Array(layers).to_string())
}

/// What is in these bytes, and what would `importFile` do with them:
/// the source's declared schema plus a scan of its first features
/// (`geo-inspect` over the byte sources; OSM PBF and GTFS answer from
/// their own readers). Returns the report as a JSON string.
#[wasm_bindgen(js_name = inspect)]
pub fn inspect(
    format: &str,
    bytes: Vec<u8>,
    sidecars: JsValue,
    name: &str,
    opts_json: Option<String>,
) -> Result<String, JsError> {
    match kind(format)? {
        Kind::Feature(f) => {
            let v = envelope(opts_json, "FILE", name)?;
            let envelope: geo_inspect::Envelope =
                serde_json::from_value(v).map_err(|e| JsError::new(&format!("opts: {e}")))?;
            let opts = envelope.opts().map_err(js_err)?;
            let source =
                relate_geo_io::open_bytes(f, bytes, decode_sidecars(sidecars)?, &opts.read)
                    .map_err(|e| JsError::new(&format!("cannot read {name}: {e}")))?;
            let report = geo_inspect::analyse_source(&opts, source, Vec::new()).map_err(js_err)?;
            serde_json::to_string(&report).map_err(|e| JsError::new(&e.to_string()))
        }
        Kind::Osm => inspect_osm(bytes),
        Kind::Gtfs => inspect_gtfs(bytes),
    }
}

/// Import an upload into the store behind `db`: the same pipeline the
/// CLI package runs, ended by the `GeoImportRun` record of
/// docs/conventions.md. Returns the run summary as one JSON object
/// (with `starters`, the package's suggested first queries).
#[wasm_bindgen(js_name = importFile)]
pub fn import_file(
    db: JsValue,
    format: &str,
    bytes: Vec<u8>,
    sidecars: JsValue,
    name: &str,
    opts_json: Option<String>,
) -> Result<String, JsError> {
    match kind(format)? {
        Kind::Feature(f) => {
            let v = envelope(opts_json, "FILE", name)?;
            let envelope: geo_import::Envelope = serde_json::from_value(v.clone())
                .map_err(|e| JsError::new(&format!("opts: {e}")))?;
            let opts = envelope.opts().map_err(js_err)?;
            let source =
                relate_geo_io::open_bytes(f, bytes, decode_sidecars(sidecars)?, &opts.read)
                    .map_err(|e| JsError::new(&format!("cannot read {name}: {e}")))?;
            let mut session = WebSession::new(db, "geo-import", v).map_err(js_err)?;
            run_import(&mut session, |s| {
                geo_import::import_source(s, &opts, source)
            })
        }
        Kind::Osm => {
            let v = envelope(opts_json, "FILE", name)?;
            let envelope: osm_to_graph::Envelope = serde_json::from_value(v.clone())
                .map_err(|e| JsError::new(&format!("opts: {e}")))?;
            let plan = envelope
                .plan_with(osm_to_graph::pbf::Input::Bytes(bytes))
                .map_err(js_err)?;
            let window = envelope.window_label();
            let network = envelope.network.clone();
            let mut session = WebSession::new(db, "osm-to-graph", v).map_err(js_err)?;
            run_import(&mut session, |s| {
                osm_to_graph::import_plan(s, &plan, &network, &window)
            })
        }
        Kind::Gtfs => {
            let v = envelope(opts_json, "FEED", name)?;
            let envelope: gtfs_to_graph::Envelope = serde_json::from_value(v.clone())
                .map_err(|e| JsError::new(&format!("opts: {e}")))?;
            let opts = envelope
                .lowered(std::path::PathBuf::from(name))
                .map_err(js_err)?;
            let feed = gtfs_to_graph::feed::Feed::from_bytes(bytes).map_err(js_err)?;
            let mut session = WebSession::new(db, "gtfs-to-graph", v).map_err(js_err)?;
            run_import(&mut session, |s| gtfs_to_graph::import_feed(s, &opts, feed))
        }
    }
}

/// The import area: a `minLon,minLat,maxLon,maxLat` bbox, or a GeoJSON
/// Polygon/MultiPolygon geometry (whose bounding box stands in for the
/// remote read and the window, the polygon itself for the exact test).
/// One of the two is required — the rule the CLI's Overture and
/// `geo-import` envelopes state in one sentence.
fn area(
    bbox: Option<String>,
    polygon: Option<String>,
) -> Result<(Option<String>, Option<geo::Geometry<f64>>), JsError> {
    let polygon = match polygon.as_deref().map(str::trim).filter(|p| !p.is_empty()) {
        None => None,
        Some(text) => {
            let geom: geojson::Geometry = serde_json::from_str(text)
                .map_err(|e| JsError::new(&format!("polygon is not a GeoJSON geometry: {e}")))?;
            if geom
                .foreign_members
                .as_ref()
                .and_then(|m| m.get("frame"))
                .is_some_and(|f| f != "WGS84")
            {
                return Err(JsError::new(
                    "a local polygon must be georeferenced before a remote read",
                ));
            }
            let geom = geo::Geometry::try_from(geom)
                .map_err(|e| JsError::new(&format!("polygon is not a GeoJSON geometry: {e}")))?;
            match geom {
                geo::Geometry::Polygon(_) | geo::Geometry::MultiPolygon(_) => Some(geom),
                _ => {
                    return Err(JsError::new(
                        "polygon must be a GeoJSON Polygon or MultiPolygon geometry",
                    ))
                }
            }
        }
    };
    let bbox = bbox
        .as_deref()
        .map(str::trim)
        .filter(|b| !b.is_empty())
        .map(str::to_string)
        .or_else(|| {
            polygon.as_ref().map(|p| {
                let r = p.bounding_rect().unwrap_or_else(|| {
                    geo::Rect::new(geo::Coord { x: 0.0, y: 0.0 }, geo::Coord { x: 0.0, y: 0.0 })
                });
                format!(
                    "{:.7},{:.7},{:.7},{:.7}",
                    r.min().x,
                    r.min().y,
                    r.max().x,
                    r.max().y
                )
            })
        });
    Ok((bbox, polygon))
}

/// Import an Overture theme from the public bucket into the store behind
/// `db`: the theme's part files listed against the bucket's REST
/// interface, then read over HTTP range requests through the browser's
/// `fetch` API — the footers, then only the column chunks of the row
/// groups the bbox clip leaves. The pipeline, the rows and the statements
/// are `overture-to-graph`'s own.
///
/// `theme` is `places`, `buildings`, `transportation` (connectors and
/// segments as the street network: `(:Junction:Connector)` nodes and one
/// `SEGMENT` per direction of travel) or `divisions` (divisions, their
/// areas, and `PART_OF` up the hierarchy); `release` is a release id
/// (`2026-11-18.0`) or `latest`; `bbox` is `minLon,minLat,maxLon,maxLat`;
/// `polygon` is a GeoJSON Polygon or MultiPolygon geometry (its bounding
/// box stands in for the bbox, the polygon for the exact test). One of
/// `bbox` and `polygon` is required — a remote read without an area is
/// refused with one sentence, the same rule as the CLI — and for
/// `transportation` and `divisions` the area must be small: one whose
/// row groups come to more than 192 MiB is refused before any of them is
/// fetched. `optsJson` holds the package's other flags (`max-rows`,
/// `offset`, `raw-props`, `subtypes`, `segment-nodes`, `simplify-m`,
/// `max-vertices`). The summary is the run record as one JSON object, its
/// `reader` detail carrying the requests made and the bytes fetched.
#[wasm_bindgen(js_name = importOverture)]
pub async fn import_overture(
    db: JsValue,
    theme: String,
    release: String,
    bbox: Option<String>,
    polygon: Option<String>,
    opts_json: Option<String>,
) -> Result<String, JsError> {
    let (bbox, clip) = area(bbox, polygon)?;

    let mut v: Value = match opts_json.as_deref().map(str::trim) {
        None | Some("") => json!({}),
        Some(text) => serde_json::from_str(text)
            .map_err(|e| JsError::new(&format!("opts is not a JSON object: {e}")))?,
    };
    let obj = v
        .as_object_mut()
        .ok_or_else(|| JsError::new("opts must be a JSON object"))?;
    obj.insert("theme".into(), json!(theme.trim()));
    obj.insert("release".into(), json!(release.trim()));
    if let Some(bbox) = &bbox {
        obj.insert("bbox".into(), json!(bbox));
    }

    overture_source(db, v, clip).await
}

/// Read a GeoParquet object or public S3 prefix via PATH_OR_URL. For
/// transportation, segments and connectors can instead name two objects.
#[wasm_bindgen(js_name = importOvertureUrl)]
pub async fn import_overture_url(db: JsValue, opts_json: &str) -> Result<String, JsError> {
    overture_source(db, opts_object(opts_json)?, None).await
}

async fn overture_source(
    db: JsValue,
    mut v: Value,
    clip: Option<geo::Geometry<f64>>,
) -> Result<String, JsError> {
    let mut envelope: Envelope = serde_json::from_value(v.clone())?;
    // Refuse an unbounded or invalid request before listing the bucket.
    let mut opts: Opts = envelope.opts().map_err(js_err)?;
    if opts.bbox.is_none() {
        return Err(JsError::new("a remote Overture read needs --bbox"));
    }
    let traffic = Arc::new(remote::Traffic::for_db(&db));
    if envelope.release.trim() == "latest" {
        envelope.release = remote::overture_latest_release(&traffic)
            .await
            .map_err(js_err)?;
        v["release"] = json!(envelope.release);
        opts = envelope.opts().map_err(js_err)?;
    }
    let resolved = envelope.release.trim();
    traffic.tell("release", json!(resolved)).map_err(js_err)?;
    let window = envelope.window_label();
    match opts.theme {
        Theme::Transportation => {
            return overture::transportation(db, v, &opts, window, resolved, clip, traffic).await
        }
        Theme::Divisions => {
            return overture::divisions(db, v, &opts, window, resolved, clip, traffic).await
        }
        Theme::Places | Theme::Addresses | Theme::Buildings | Theme::Base => {}
    }
    // Plan all selected directories together before fetching any data ranges.
    let mut budget = remote::Budget::unbounded();
    let mut directories = Vec::new();
    for kind in features::kinds(&opts) {
        let prefix = kind.path(&opts).map_err(js_err)?;
        let urls = stac::urls(&prefix.to_string_lossy(), opts.bbox, &traffic)
            .await
            .map_err(js_err)?;
        let label = if resolved.is_empty() {
            prefix.display().to_string()
        } else {
            format!(
                "theme={} type={} ({} part files)",
                kind.theme.name(),
                kind.type_name,
                urls.len()
            )
        };
        let dir = remote::Directory::open(
            urls,
            opts.bbox,
            |schema| kind.projection_for(schema, &opts),
            &mut budget,
            kind.phase,
            traffic.clone(),
        )
        .await
        .map_err(js_err)?;
        overture_to_graph::theme::check_wgs84(dir.schema(), &label).map_err(js_err)?;
        directories.push((kind, label, dir));
    }
    let mut sources = Vec::new();
    let mut outside_polygon = Vec::new();
    traffic.checkpoint().map_err(js_err)?;
    for (kind, label, dir) in directories {
        dir.fetch().await.map_err(js_err)?;
        let schema = dir.schema().clone();
        let mut source: Box<dyn relate_geo_io::FeatureSource> =
            Box::new(dir.parts(opts.bbox, kind.projection_for(&schema, &opts)));
        if let Some(polygon) = &clip {
            let clipped = remote::PolygonClip::new(source, polygon.clone());
            outside_polygon.push(clipped.dropped_handle());
            source = Box::new(clipped);
        }
        sources.push(features::Layer {
            kind,
            label,
            source,
            schema,
        });
    }

    let mut session = WebSession::new(db, "overture-to-graph", v).map_err(js_err)?;
    session.run().window = window;
    if !resolved.is_empty() {
        session.run().detail("release", resolved);
    }
    session.run().detail("theme", opts.theme.name());
    run_import(&mut session, |s| {
        let (headline, starters) = features::run_sources(s, &opts, sources)?;
        if !outside_polygon.is_empty() {
            s.run().detail(
                "outsidePolygon",
                outside_polygon
                    .iter()
                    .map(|n| n.load(std::sync::atomic::Ordering::Relaxed))
                    .sum::<u64>(),
            );
        }
        s.finish(&headline, &starters).map_err(|e| e.to_string())
    })
}

/// Export the store behind `db`: the nodes of `label` or the
/// relationships of `rel-type`, as a GeoJSON FeatureCollection
/// (`format: "geojson"`), newline-delimited GeoJSON (`"geojsonl"`) or
/// CSV with a WKT `geom` column (`"csv"`). Accepts the `geo-export`
/// flags as a JSON object (`where`, `bbox`, `limit`, `props`,
/// `no-props`, `rels-as-lines`); `out`/`overwrite` do not apply — the
/// document is returned as a string, not written to a file.
#[wasm_bindgen(js_name = exportStore)]
pub fn export_store(db: JsValue, opts_json: &str) -> Result<String, JsError> {
    Ok(export_document(db, opts_json)?.1)
}

/// Return the CLI export summary, including warnings and skips, plus
/// the UTF-8 document in `out`. The low-level exportStore stays text-only.
#[wasm_bindgen(js_name = exportReport)]
pub fn export_report(db: JsValue, opts_json: &str) -> Result<String, JsError> {
    let (text, document) = export_document(db, opts_json)?;
    let mut summary: Value = serde_json::from_str(&text)?;
    summary["out"] = Value::String(document);
    Ok(summary.to_string())
}

fn export_document(db: JsValue, opts_json: &str) -> Result<(String, String), JsError> {
    let mut v = opts_object(opts_json)?;
    let obj = v.as_object_mut().expect("opts_object checked the type");
    // `out` only resolves the format by extension and names errors here;
    // give it a name so a bare `label`+`format` opts object is complete.
    if obj
        .get("out")
        .and_then(Value::as_str)
        .unwrap_or("")
        .is_empty()
    {
        let format = obj
            .get("format")
            .and_then(Value::as_str)
            .filter(|f| !f.is_empty())
            .unwrap_or("geojson");
        obj.insert("out".into(), json!(format!("export.{format}")));
    }
    let envelope: geo_export::Envelope =
        serde_json::from_value(v.clone()).map_err(|e| JsError::new(&format!("opts: {e}")))?;
    let mut session = WebSession::new(db, "geo-export", v).map_err(js_err)?;
    let mut buf = Vec::new();
    let summary = run_import(&mut session, |s| {
        geo_export::export_memory(s, envelope, &mut buf)
    })?;
    Ok((summary, String::from_utf8(buf)?))
}

/// A package's opts argument: one JSON object of its flags (kebab-case
/// keys, each optional); blank is the empty object.
pub(crate) fn opts_object(opts_json: &str) -> Result<Value, JsError> {
    let text = opts_json.trim();
    let v: Value = if text.is_empty() {
        json!({})
    } else {
        serde_json::from_str(text)
            .map_err(|e| JsError::new(&format!("opts is not a JSON object: {e}")))?
    };
    if !v.is_object() {
        return Err(JsError::new("opts must be a JSON object"));
    }
    Ok(v)
}

/// Compute spatial relationships between two labelled sets of the store
/// behind `db` and write them back as graph relationships: `geo-enrich`'s
/// own pipeline, statements and counts. `optsJson` is the package's flags
/// (`from`, `to`, `predicate`, `type`, `distance-m`, `k`, `res`, `props`,
/// `from-where`, `to-where`, `bbox`, `from-cursor`, `from-limit`,
/// `dry-run`, ...). Returns the run summary as one JSON object.
#[wasm_bindgen(js_name = enrich)]
pub fn enrich(db: JsValue, opts_json: &str) -> Result<String, JsError> {
    let v = opts_object(opts_json)?;
    let envelope: geo_enrich::Envelope =
        serde_json::from_value(v.clone()).map_err(|e| JsError::new(&format!("opts: {e}")))?;
    let mut session = WebSession::new(db, "geo-enrich", v).map_err(js_err)?;
    run_import(&mut session, |s| geo_enrich::enrich(s, envelope))
}

/// Route over the street network (or the timetable) stored behind `db`:
/// `geo-route`'s own pipeline. `optsJson` is the package's flags (`mode`,
/// `origin`, `bands`, `profile`, `weight`, `reachable`, `snap-label`,
/// `from-stop`, `to-stop`, `depart`, `no-write`, ...).
///
/// There is no file system here, so the two file flags work in memory:
/// `pairsCsv` is the `--pairs` CSV text (`pairs` in the opts is then only
/// its name), and the `--out` document comes back as the summary's `out`
/// member, a GeoJSON FeatureCollection. `no-write` alone is enough to ask
/// for it: the run computes, writes nothing to the store and stores no
/// run record, exactly as the CLI's dry run.
#[wasm_bindgen(js_name = route)]
pub fn route(db: JsValue, opts_json: &str, pairs_csv: Option<String>) -> Result<String, JsError> {
    let mut v = opts_object(opts_json)?;
    let empty =
        |v: &Value, name: &str| v.get(name).and_then(Value::as_str).unwrap_or("").is_empty();
    if pairs_csv.is_some() && empty(&v, "pairs") {
        v["pairs"] = json!("pairs.csv");
    }
    let no_write = v.get("no-write").and_then(Value::as_bool).unwrap_or(false);
    if no_write && empty(&v, "out") {
        v["out"] = json!("route.geojson");
    }
    let envelope: geo_route::Envelope =
        serde_json::from_value(v.clone()).map_err(|e| JsError::new(&format!("opts: {e}")))?;
    let mut opts = envelope.opts().map_err(js_err)?;
    let files = Rc::new(RefCell::new(geo_route::MemoryFiles {
        pairs: pairs_csv,
        out: None,
    }));
    opts.files = geo_route::Files::Memory(files.clone());
    let mut session = WebSession::new(db, "geo-route", v).map_err(js_err)?;
    let text = run_import(&mut session, |s| geo_route::run_opts(s, opts))?;
    let Some(out) = files.borrow_mut().out.take() else {
        return Ok(text);
    };
    let mut summary: Value =
        serde_json::from_str(&text).map_err(|e| JsError::new(&e.to_string()))?;
    summary["out"] = serde_json::from_slice(&out)
        .map_err(|e| JsError::new(&format!("the route output is not JSON: {e}")))?;
    Ok(summary.to_string())
}

/// What is in the store behind `db`: labels with their counts, geometry
/// types and extents, relationship types with their endpoint labels, and
/// the recorded runs (`geo-describe`; `optsJson` its flags, `label` and
/// `runs`). Read-only: it writes nothing and stores no run record. The
/// description is the returned summary's `details`; its `starters` are
/// the same description as prose lines.
#[wasm_bindgen(js_name = describe)]
pub fn describe(db: JsValue, opts_json: &str) -> Result<String, JsError> {
    let v = opts_object(opts_json)?;
    let envelope: geo_describe::Envelope =
        serde_json::from_value(v.clone()).map_err(|e| JsError::new(&format!("opts: {e}")))?;
    let mut session = WebSession::new(db, "geo-describe", v).map_err(js_err)?;
    run_import(&mut session, |s| geo_describe::describe(s, envelope))
}

/// Drive one import to its summary JSON; a failure still leaves its
/// `GeoImportRun` (status `failed`) before it is returned as the error.
fn run_import(
    session: &mut WebSession,
    import: impl FnOnce(&mut WebSession) -> Result<(), String>,
) -> Result<String, JsError> {
    if let Err(e) = import(session) {
        session.fail(&e);
        return Err(JsError::new(&e));
    }
    summary(session)
}

/// A finished run as its JSON object.
fn summary(session: &WebSession) -> Result<String, JsError> {
    let Some((summary, starters)) = session.summary() else {
        return Err(JsError::new("the import ended without finishing its run"));
    };
    let mut v = serde_json::to_value(summary).map_err(|e| JsError::new(&e.to_string()))?;
    if let Some(obj) = v.as_object_mut() {
        obj.insert("starters".into(), json!(starters));
    }
    Ok(v.to_string())
}

/// An OSM PBF extract's headline numbers: elements by kind, from one
/// scan (no `geo-inspect` covers PBF; this is the pass the importer's
/// first pass runs).
fn inspect_osm(bytes: Vec<u8>) -> Result<String, JsError> {
    use osm_to_graph::pbf::{Flow, Pbf, NODES, RELATIONS, WAYS};
    let mut pbf = Pbf::from_bytes(osm_to_graph::xml::normalize(bytes).map_err(js_err)?);
    let (mut nodes, mut ways, mut relations) = (0u64, 0u64, 0u64);
    pbf.scan(NODES | WAYS | RELATIONS, |block| {
        for group in block.groups() {
            nodes += group.nodes().count() as u64 + group.dense_nodes().count() as u64;
            ways += group.ways().count() as u64;
            relations += group.relations().count() as u64;
        }
        Ok(Flow::Continue)
    })
    .map_err(js_err)?;
    Ok(json!({
        "format": "OSM PBF",
        "nodes": nodes,
        "ways": ways,
        "relations": relations,
    })
    .to_string())
}

/// A GTFS feed's headline numbers, from its small tables.
fn inspect_gtfs(bytes: Vec<u8>) -> Result<String, JsError> {
    let feed = gtfs_to_graph::feed::Feed::from_bytes(bytes).map_err(js_err)?;
    Ok(gtfs_report(feed))
}

fn gtfs_report(feed: gtfs_to_graph::feed::Feed) -> String {
    let span = gtfs_to_graph::feed::calendar_span(&feed);
    json!({
        "format": "GTFS",
        "stops": feed.stops.len(),
        "routes": feed.routes.len(),
        "trips": feed.trips.len(),
        "calendarStart": span.map(|(lo, _)| lo),
        "calendarEnd": span.map(|(_, hi)| hi),
        "skippedRecords": feed.notes.skipped,
    })
    .to_string()
}
