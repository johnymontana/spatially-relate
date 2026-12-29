//! Named uploads form a virtual directory. Sort once before applying a
//! window. No path here is opened on the host or used as a URL.

use crate::{decode_sidecars, envelope, js_err, opts_object, run_import, session::WebSession};
use bytes::Bytes;
use geo::Rect;
use overture_to_graph::theme::{self, divisions, features, transportation, Input};
use overture_to_graph::{Envelope, Opts, Theme};
use relate_geo_child::Session;
use relate_geo_io::{
    concatenate, geoparquet::GeoparquetSource, FeatureSource, Format, ReadOptions, Schema,
};
use serde_json::json;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use wasm_bindgen::prelude::*;

type Files = BTreeMap<PathBuf, Vec<u8>>;

fn uploads(files: JsValue) -> Result<Files, JsError> {
    let mut data = BTreeMap::new();
    for (name, bytes) in decode_sidecars(files)? {
        if name.is_empty() || data.insert(PathBuf::from(&name), bytes).is_some() {
            return Err(JsError::new(&format!(
                "empty or duplicate upload name '{name}'"
            )));
        }
    }
    if data.is_empty() {
        return Err(JsError::new("no files were supplied"));
    }
    Ok(data)
}

/// Match a file, a directory, or a component-wise glob (including a
/// directory matched by a glob) as the native path expander does.
fn matches_path(path: &Path, pattern: &Path) -> bool {
    let mut parts = path.iter();
    pattern.iter().all(|part| {
        parts.next().is_some_and(|name| {
            relate_geo_io::wildcard_match(&part.to_string_lossy(), &name.to_string_lossy())
        })
    })
}

fn feature_files(
    mut files: Files,
    name: &str,
    opts: &ReadOptions,
) -> Result<(Box<dyn FeatureSource>, Vec<PathBuf>), JsError> {
    let pattern = Path::new(name);
    let names: Vec<_> = files
        .keys()
        .filter(|p| Format::from_path(p).is_some())
        .filter(|p| !name.contains(['*', '?']) || matches_path(p, pattern))
        .cloned()
        .collect();
    let format = names
        .first()
        .and_then(|p| Format::from_path(p))
        .ok_or_else(|| JsError::new("no supported feature files in the upload"))?;
    let mut parts = Vec::with_capacity(names.len());
    for path in &names {
        if Format::from_path(path) != Some(format) {
            return Err(JsError::new(
                "the upload holds more than one feature format; select one format per run",
            ));
        }
        let mut sidecars = Vec::new();
        if format == Format::Shapefile {
            let siblings: Vec<_> = files
                .keys()
                .filter(|p| {
                    p.with_extension("") == path.with_extension("")
                        && p.extension().is_some_and(|ext| {
                            matches!(
                                ext.to_string_lossy().to_ascii_lowercase().as_str(),
                                "shx" | "dbf" | "prj"
                            )
                        })
                })
                .cloned()
                .collect();
            for key in siblings {
                sidecars.push((key.display().to_string(), files.remove(&key).unwrap()));
            }
        }
        let part = relate_geo_io::open_bytes(format, files.remove(path).unwrap(), sidecars, opts)
            .map_err(|e| js_err(format!("cannot read {}: {e}", path.display())))?;
        parts.push((path.display().to_string(), part));
    }
    Ok((concatenate(parts)?, names))
}

/// Inspect a list of [relative path, Uint8Array] pairs as one dataset.
#[wasm_bindgen(js_name = inspectFiles)]
pub fn inspect_files(
    files: JsValue,
    name: &str,
    opts_json: Option<String>,
) -> Result<String, JsError> {
    let args = envelope(opts_json, "FILE", name)?;
    let request: geo_inspect::Envelope = serde_json::from_value(args)?;
    let opts = request.opts().map_err(js_err)?;
    let (source, paths) = feature_files(uploads(files)?, name, &opts.read)?;
    let report = geo_inspect::analyse_source(&opts, source, paths).map_err(js_err)?;
    Ok(serde_json::to_string(&report)?)
}

/// Import one sorted dataset in one session. Limits, offsets, duplicate
/// identifiers, skip counts and the run record span all files together.
#[wasm_bindgen(js_name = importFiles)]
pub fn import_files(
    db: JsValue,
    files: JsValue,
    name: &str,
    opts_json: Option<String>,
) -> Result<String, JsError> {
    let args = envelope(opts_json, "FILE", name)?;
    let request: geo_import::Envelope = serde_json::from_value(args.clone())?;
    let opts = request.opts().map_err(js_err)?;
    let (source, _) = feature_files(uploads(files)?, name, &opts.read)?;
    let mut session = WebSession::new(db, "geo-import", args).map_err(js_err)?;
    run_import(&mut session, |s| {
        geo_import::import_source(s, &opts, source)
    })
}

fn tables(files: JsValue) -> Result<gtfs_to_graph::feed::Feed, JsError> {
    gtfs_to_graph::feed::Feed::from_tables(decode_sidecars(files)?).map_err(js_err)
}

/// Inspect the unzipped tables of one GTFS feed.
#[wasm_bindgen(js_name = inspectGtfsFiles)]
pub fn inspect_gtfs_files(files: JsValue) -> Result<String, JsError> {
    Ok(crate::gtfs_report(tables(files)?))
}

/// Import a directory of GTFS tables with the ZIP reader's service-day policy.
#[wasm_bindgen(js_name = importGtfsFiles)]
pub fn import_gtfs_files(
    db: JsValue,
    files: JsValue,
    name: &str,
    opts_json: Option<String>,
) -> Result<String, JsError> {
    let args = envelope(opts_json, "FEED", name)?;
    let request: gtfs_to_graph::Envelope = serde_json::from_value(args.clone())?;
    let opts = request.lowered(PathBuf::from(name)).map_err(js_err)?;
    let feed = tables(files)?;
    let mut session = WebSession::new(db, "gtfs-to-graph", args).map_err(js_err)?;
    run_import(&mut session, |s| gtfs_to_graph::import_feed(s, &opts, feed))
}

/// A directory or subset of an uploaded Overture release. Cloning a
/// Bytes handle for a new pass does not copy the underlying Parquet.
struct Extract {
    label: String,
    files: Vec<(String, Bytes)>,
}

impl Input for Extract {
    fn label(&self) -> String {
        self.label.clone()
    }

    fn open(
        &mut self,
        clip: Option<Rect<f64>>,
        columns: Option<Vec<String>>,
    ) -> Result<(Box<dyn FeatureSource>, Schema), String> {
        let options = ReadOptions {
            clip,
            columns,
            ..Default::default()
        };
        let parts = self
            .files
            .iter()
            .map(|(name, bytes)| {
                let handle = bytes.clone();
                let source = GeoparquetSource::from_opener(
                    name.clone(),
                    move || Ok(handle.clone()),
                    &options,
                );
                (name.clone(), Box::new(source) as Box<dyn FeatureSource>)
            })
            .collect();
        let mut source = concatenate(parts).map_err(|e| e.to_string())?;
        let schema = source.schema().map_err(|e| e.to_string())?;
        theme::check_wgs84(&schema, &self.label)?;
        Ok((source, schema))
    }
}

struct Release {
    label: String,
    files: Vec<(PathBuf, Bytes)>,
}

impl Release {
    fn new(files: Files, name: &str) -> Result<Self, String> {
        let files: Vec<_> = files
            .into_iter()
            .filter(|(p, _)| Format::from_path(p) == Some(Format::GeoParquet))
            .filter(|(p, _)| !name.contains(['*', '?']) || matches_path(p, Path::new(name)))
            .map(|(p, b)| (p, Bytes::from(b)))
            .collect();
        if files.is_empty() {
            return Err("Overture uploads need at least one .parquet file".into());
        }
        Ok(Self {
            label: name.into(),
            files,
        })
    }

    /// A type path is optional for a flat single-theme extract. In a
    /// release layout only the requested type's files participate.
    fn select(&self, kind: &str, selector: Option<&Path>) -> Option<Extract> {
        let typed = format!("type={kind}");
        let typed_upload = self
            .files
            .iter()
            .any(|(p, _)| p.iter().any(|c| c.to_string_lossy().starts_with("type=")));
        let mut files = Vec::new();
        for (path, bytes) in &self.files {
            let chosen = match selector {
                Some(pattern) => matches_path(path, pattern),
                None if typed_upload => path.iter().any(|part| part == typed.as_str()),
                None => !matches!(kind, "segment" | "connector"),
            };
            if chosen {
                files.push((path.display().to_string(), bytes.clone()));
            }
        }
        let label = match selector {
            Some(pattern) => pattern.display().to_string(),
            None if typed_upload => format!("{}/{}", self.label.trim_end_matches('/'), typed),
            None => self.label.clone(),
        };
        (!files.is_empty()).then_some(Extract { label, files })
    }
}

fn run<S: Session>(session: &mut S, release: &Release, opts: &Opts) -> Result<(), String> {
    session.run().detail("theme", opts.theme.name());
    let (headline, starters) = match opts.theme {
        Theme::Places | Theme::Addresses | Theme::Buildings | Theme::Base => {
            let mut layers = Vec::new();
            let mut selected = std::collections::BTreeSet::new();
            for kind in features::kinds(opts) {
                let parts = opts.selection.parts.as_deref();
                let selector = (kind.type_name == "building_part")
                    .then_some(parts)
                    .flatten();
                let mut input = release
                    .select(kind.type_name, selector)
                    .ok_or_else(|| format!("no type={} files in this upload", kind.type_name))?;
                if kind.type_name == "building" {
                    if let Some(pattern) = parts {
                        input
                            .files
                            .retain(|(name, _)| !matches_path(Path::new(name), pattern));
                    }
                }
                if input.files.is_empty()
                    || input
                        .files
                        .iter()
                        .any(|(name, _)| !selected.insert(name.clone()))
                {
                    return Err("select separate files for each layer using type=... directories or --parts".into());
                }
                let (source, schema) = input.open(opts.bbox, None)?;
                layers.push(features::Layer {
                    kind,
                    label: input.label,
                    source,
                    schema,
                });
            }
            features::run_sources(session, opts, layers)?
        }
        Theme::Transportation => {
            let mut segments = release
                .select("segment", opts.segments.as_deref())
                .ok_or("missing type=segment/ files: name the uploaded files with --segments")?;
            let mut connectors = release
                .select("connector", opts.connectors.as_deref())
                .ok_or(
                    "missing type=connector/ files: name the uploaded files with --connectors",
                )?;
            if segments
                .files
                .iter()
                .any(|(name, _)| connectors.files.iter().any(|(other, _)| name == other))
            {
                return Err("segments and connectors must name separate files".into());
            }
            transportation::run_inputs(session, opts, &mut segments, &mut connectors)?
        }
        Theme::Divisions => {
            let mut areas = release.select("division_area", None);
            let mut rows = release.select("division", None);
            if areas.is_none() && rows.is_none() {
                return Err("missing division_area or division data".into());
            }
            if let (Some(a), Some(d)) = (&mut areas, &rows) {
                if a.label == d.label {
                    // No type folders. The CLI also distinguishes a single
                    // input by its column names, never by guessing its name.
                    let (_, schema) = a.open(opts.bbox, None)?;
                    let found = divisions::classify(Path::new(&release.label), &schema)?;
                    if found.areas.is_none() {
                        areas = None;
                    }
                    if found.divisions.is_none() {
                        rows = None;
                    }
                }
            }
            divisions::run_inputs(
                session,
                opts,
                areas.as_mut().map(|a| a as &mut dyn Input),
                rows.as_mut().map(|r| r as &mut dyn Input),
                &release.label,
            )?
        }
    };
    session.finish(&headline, &starters).map_err(String::from)
}

/// Import a local Overture extract. Paths distinguish the type=... folders
/// of a release. Explicit segments/connectors may instead name uploaded files.
#[wasm_bindgen(js_name = importOvertureFiles)]
pub fn import_overture_files(
    db: JsValue,
    files: JsValue,
    opts_json: &str,
) -> Result<String, JsError> {
    let mut args = opts_object(opts_json)?;
    let files = uploads(files)?;
    if args.get("PATH_OR_URL").is_none() {
        let label = if files.len() == 1 {
            files.keys().next().unwrap().display().to_string()
        } else {
            "overture".into()
        };
        args["PATH_OR_URL"] = json!(label);
    }
    let env: Envelope = serde_json::from_value(args.clone())?;
    let opts = env.opts().map_err(js_err)?;
    let release =
        Release::new(files, env.path_or_url.as_deref().unwrap_or("overture")).map_err(js_err)?;
    let mut session = WebSession::new(db, "overture-to-graph", args).map_err(js_err)?;
    session.run().window = env.window_label();
    run_import(&mut session, |s| run(s, &release, &opts))
}

/// Exercise the in-memory input adapters in native parity tests, where
/// both the CLI reader and a recording session are available.
#[cfg(test)]
pub(super) fn run_upload(
    session: &mut impl Session,
    files: Files,
    opts: &Opts,
) -> Result<(), String> {
    let label = opts.path.as_ref().unwrap().to_string_lossy();
    run(session, &Release::new(files, &label)?, opts)
}
