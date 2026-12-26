//! The `geo-import` import logic: open the source *after* the handshake
//! and apply ONE policy to every format, in this order, per feature:
//!
//! 1. reproject with the one [`Transformer`] built before the loop;
//! 2. exact `--bbox` clip, on the reprojected geometry (so a lon/lat box
//!    selects from a projected file);
//! 3. `--offset`/`--limit`, counted over the features that pass the clip;
//! 4. the key: [`Feature::resolve_key`] — `--key` names a property, else
//!    the format's own id, else a content hash — before any property is
//!    filtered away; identical content hashes within a run get `#2`, `#3`;
//! 5. `--props` (keep only the named properties), then nested values
//!    become JSON strings or, with `--flatten`, `parent_child` properties;
//! 6. simplify, vertex cap, encode the convention's property set.
//!
//! The readers hand over complete features in the source CRS and apply
//! none of this themselves; they only take two hints (the columns to
//! decode and the clip box in source coordinates) to skip work cheaply.
//!
//! Counts in the summary are the host's. A feature that cannot be read,
//! reprojected or encoded is skipped, counted and named (or fails the run
//! under `--strict`).

#![deny(unused_must_use)]

use geo::BoundingRect;
use relate_geo::crs::{Crs, Transformer};
use relate_geo::grid;
use relate_geo::model::{is_reserved_prop, Feature, StoredGeometry};
use relate_geo::rejections::{self, Page, Reason, Rejections};
use relate_geo::simplify::{enforce_vertex_cap_in, simplify_in};
use relate_geo::Space;
use relate_geo_child::{statements, Session};
use relate_geo_io::{
    is_record_error, parse_types, rects_intersect, FeatureIter, ReadOptions, Schema, Window,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::PathBuf;

/// The request envelope: resolved flag values keyed by the manifest's
/// flag names verbatim (kebab-case), the positional verbatim.
#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub struct Envelope {
    #[serde(rename = "FILE", default, skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    #[serde(default = "default_label")]
    pub label: String,
    #[serde(default)]
    pub layer: String,
    #[serde(default)]
    pub validate: bool,
    #[serde(default)]
    pub report_offset: i64,
    #[serde(default = "rejections::default_limit")]
    pub report_limit: i64,
    #[serde(default)]
    pub key: String,
    #[serde(default)]
    pub srid: i64,
    #[serde(default)]
    pub wkt_column: String,
    #[serde(default)]
    pub lon_column: String,
    #[serde(default)]
    pub lat_column: String,
    /// `column:type` pairs, comma-separated (`zip:string,pop:int`).
    #[serde(default)]
    pub types: String,
    #[serde(default)]
    pub simplify_m: i64,
    #[serde(default = "default_max_vertices")]
    pub max_vertices: i64,
    #[serde(default)]
    pub h3: Vec<String>,
    #[serde(default)]
    pub bbox: String,
    #[serde(default)]
    pub limit: i64,
    #[serde(default)]
    pub offset: i64,
    /// Skip the `POINT INDEX` on `loc` (it is created by default).
    #[serde(default)]
    pub no_point_index: bool,
    #[serde(default)]
    pub props: Vec<String>,
    /// Lift one level of nested values to `parent_child` properties
    /// instead of storing the parent as a JSON string.
    #[serde(default)]
    pub flatten: bool,
    /// Fail the run on the first feature that cannot be read or encoded
    /// instead of skipping it.
    #[serde(default)]
    pub strict: bool,
    /// Read a remote source (`s3://…`, `https://…`) without `--bbox`:
    /// all of it is downloaded.
    #[serde(default)]
    pub allow_full_remote: bool,
    /// Import into the local frame of this key (ADR 0019): the source's
    /// coordinates are the frame's metres and are stored as they are.
    #[serde(default)]
    pub frame: String,
    /// The storey every feature of this file is on (with `--frame`).
    #[serde(default)]
    pub floor: String,
    /// Where the frame's origin is on the globe, `lon,lat` (optional).
    #[serde(default)]
    pub frame_origin: String,
    /// The direction of the frame's +y axis, degrees clockwise from north.
    #[serde(default)]
    pub frame_bearing: String,
    /// Print the run summary as one JSON object (handled by the session).
    #[serde(default)]
    pub json: bool,
    #[serde(flatten)]
    pub upload: relate_geo_child::upload::Upload,
}

fn default_label() -> String {
    "Feature".into()
}
fn default_max_vertices() -> i64 {
    50_000
}

/// The validated, lowered options.
#[derive(Debug)]
pub struct Opts {
    pub validate: bool,
    pub page: Page,
    /// A file, a directory, a glob, or a remote URL (`s3://…`,
    /// `https://…`).
    pub file: PathBuf,
    pub label: String,
    /// The property that keys the features (`--key`).
    pub key: Option<String>,
    pub srid: Option<i64>,
    /// What the reader is told (layer, CSV columns, type overrides).
    pub read: ReadOptions,
    pub simplify_m: f64,
    pub max_vertices: usize,
    pub h3_res: Vec<h3o::Resolution>,
    pub window: Window,
    pub point_index: bool,
    /// The property allow-list (`--props`); empty keeps everything.
    pub props: Vec<String>,
    pub flatten: bool,
    pub strict: bool,
    /// The local frame the features go into (`--frame`), if any.
    pub frame: Option<Frame>,
}

/// A local frame an import writes into.
#[derive(Debug, Clone, PartialEq)]
pub struct Frame {
    pub key: String,
    /// The storey of every feature of the file (`--floor`).
    pub floor: Option<i64>,
    /// The frame's origin on the globe, `(lon, lat)`.
    pub origin: Option<(f64, f64)>,
    /// The direction of its +y axis, degrees clockwise from north.
    pub bearing_deg: Option<f64>,
}

impl Envelope {
    /// `--frame` and the flags that only mean something with it.
    fn frame(&self) -> Result<Option<Frame>, String> {
        let given = |v: &String| !v.trim().is_empty();
        if !given(&self.frame) {
            for (flag, v) in [
                ("floor", &self.floor),
                ("frame-origin", &self.frame_origin),
                ("frame-bearing", &self.frame_bearing),
            ] {
                if given(v) {
                    return Err(format!("--{flag} needs --frame <key>"));
                }
            }
            return Ok(None);
        }
        // A frame's coordinates are stored as they are: nothing to
        // reproject from, and the tools that work in degrees do not apply.
        if self.srid != 0 {
            return Err(
                "--frame and --srid do not go together: a frame's coordinates are stored as \
                 they are, in metres, and are not reprojected"
                    .into(),
            );
        }
        if !self.h3.is_empty() {
            return Err("--h3 does not apply in a local frame: H3 cells are on the globe".into());
        }
        let floor = given(&self.floor)
            .then(|| {
                self.floor
                    .trim()
                    .parse::<i64>()
                    .map_err(|_| format!("--floor '{}' is not a whole number", self.floor))
            })
            .transpose()?;
        let origin = given(&self.frame_origin)
            .then(|| {
                let parts: Vec<f64> = self
                    .frame_origin
                    .split(',')
                    .filter_map(|p| p.trim().parse().ok())
                    .collect();
                match parts[..] {
                    [lon, lat] if lon.abs() <= 180.0 && lat.abs() <= 90.0 => Ok((lon, lat)),
                    _ => Err(format!(
                        "--frame-origin expects lon,lat in degrees, got '{}'",
                        self.frame_origin
                    )),
                }
            })
            .transpose()?;
        let bearing_deg = given(&self.frame_bearing)
            .then(|| {
                self.frame_bearing
                    .trim()
                    .parse::<f64>()
                    .ok()
                    .filter(|b| b.is_finite())
                    .ok_or_else(|| {
                        format!("--frame-bearing '{}' is not a number", self.frame_bearing)
                    })
            })
            .transpose()?;
        Ok(Some(Frame {
            key: self.frame.trim().to_string(),
            floor,
            origin,
            bearing_deg,
        }))
    }

    pub fn opts(&self) -> Result<Opts, String> {
        let file = self
            .file
            .as_ref()
            .filter(|f| !f.is_empty())
            .ok_or_else(|| "the FILE positional is required".to_string())?;
        let frame = self.frame()?;
        let srid = match self.srid {
            0 => None,
            s if s > 0 => Some(s),
            s => return Err(format!("invalid --srid {s}")),
        };
        let mut h3_res = Vec::new();
        for r in &self.h3 {
            let n: i64 = r
                .parse()
                .map_err(|_| format!("invalid --h3 resolution '{r}' (0–15)"))?;
            h3_res.push(grid::resolution(n).map_err(|e| e.to_string())?);
        }
        let bbox = if self.bbox.is_empty() {
            None
        } else {
            Some(Window::parse_bbox(&self.bbox)?)
        };
        if self.limit < 0 || self.offset < 0 {
            return Err("--limit and --offset must be non-negative".into());
        }
        if self.simplify_m < 0 || self.max_vertices < 0 {
            return Err("--simplify-m and --max-vertices must be non-negative".into());
        }
        // A remote source is tens of gigabytes more often than not:
        // refuse to read one whole by accident, before any request.
        if relate_geo_io::is_remote(std::path::Path::new(file))
            && bbox.is_none()
            && !self.allow_full_remote
        {
            return Err(format!(
                "{file}: a remote read needs --bbox (only the row groups that touch the box \
                 are fetched); pass --allow-full-remote to download all of it"
            ));
        }
        let window = Window {
            bbox,
            offset: self.offset as usize,
            limit: (self.limit > 0).then_some(self.limit as usize),
        };
        let opt = |s: &String| (!s.is_empty()).then(|| s.clone());
        let read = ReadOptions {
            layer: opt(&self.layer),
            wkt_column: opt(&self.wkt_column),
            lon_column: opt(&self.lon_column),
            lat_column: opt(&self.lat_column),
            types: parse_types(&self.types)?,
            // `--srid` overrides whatever the file declares, so an
            // unreadable declaration must not stop the run.
            assume_crs: srid.map(|s| Crs::from_epsg(Some(s))),
            // The release index is consulted before schema discovery. Only
            // public Overture collections have a known WGS84 source frame.
            // Defer all other clips to the CRS-aware step in import_source.
            clip: if frame.is_none()
                && matches!(srid, None | Some(4326))
                && relate_geo_io::remote::stac::Collection::from_path(file).is_some()
            {
                bbox
            } else {
                None
            },
            allow_full_remote: self.allow_full_remote,
            ..ReadOptions::default()
        };
        Ok(Opts {
            validate: self.validate,
            page: Page::new(self.report_offset, self.report_limit)?,
            file: PathBuf::from(file),
            label: self.label.clone(),
            key: opt(&self.key),
            srid,
            read,
            simplify_m: self.simplify_m as f64,
            max_vertices: self.max_vertices as usize,
            h3_res,
            window,
            frame,
            point_index: !self.no_point_index,
            props: self
                .props
                .iter()
                .filter(|p| !p.is_empty())
                .cloned()
                .collect(),
            flatten: self.flatten,
            strict: self.strict,
        })
    }
}

/// A reader error as a message that names the file once.
fn source_err(opts: &Opts, e: std::io::Error) -> String {
    let (text, file) = (e.to_string(), opts.file.display().to_string());
    if text.contains(&file) {
        text
    } else {
        format!("cannot read {file}: {text}")
    }
}

/// The columns the reader must decode for `--key` and `--props`: `None`
/// (everything) when no allow-list was given, or when the source has no
/// declared schema to resolve a flattened name against.
pub fn projection(opts: &Opts, schema: &Schema) -> Option<Vec<String>> {
    if opts.props.is_empty() {
        return None;
    }
    let mut cols: Vec<String> = Vec::new();
    let mut add = |c: &str| {
        if !cols.iter().any(|x| x == c) {
            cols.push(c.to_string());
        }
    };
    for name in opts.props.iter().chain(opts.key.iter()) {
        add(name);
        if opts.flatten {
            // `--props names_primary` needs the `names` column.
            if schema.columns.is_empty() {
                return None;
            }
            for c in &schema.columns {
                if name
                    .strip_prefix(c.name.as_str())
                    .is_some_and(|rest| rest.starts_with('_'))
                {
                    add(&c.name);
                }
            }
        }
    }
    Some(cols)
}

/// A retained warning and its position relative to writes.
struct Skip {
    emitted_before: u64,
    reason: String,
}

/// Skip reasons kept verbatim (the run record keeps the first 20).
const KEPT_REASONS: usize = 24;

/// The per-feature policy as a row iterator the session pulls from.
struct Pipeline<'a> {
    features: FeatureIter<'a>,
    opts: &'a Opts,
    transformer: &'a Transformer,
    source_srid: Option<i64>,
    offset: u64,
    limit: Option<u64>,
    /// Items pulled from the reader (features and bad records).
    pulled: u64,
    /// Features that passed the clip, from the top of the source: the
    /// unit `--offset` and `--limit` count in.
    counted: u64,
    emitted: u64,
    outside_bbox: u64,
    skips: Vec<Skip>,
    rejections: Rejections,
    counted_skips: u64,
    pending: BTreeMap<(u64, Reason), u64>,
    fatal: Option<String>,
    renamed: BTreeSet<String>,
    json_props: BTreeSet<String>,
    /// Occurrences of each content-hash key (by its first 64 bits).
    hashes: HashMap<u64, u32>,
    duplicates: u64,
    first_duplicate: Option<String>,
    extent: Option<[f64; 4]>,
    done: bool,
}

impl Pipeline<'_> {
    fn skip(&mut self, code: Reason, reason: String) {
        if self.opts.strict {
            self.fatal = Some(format!("{reason} (--strict)"));
            self.done = true;
            return;
        }
        let counted = !matches!(code, Reason::Decode | Reason::Transform);
        self.counted_skips += u64::from(counted);
        self.rejections.record(self.pulled, code);
        *self.pending.entry((self.emitted, code)).or_default() += 1;
        if self.skips.len() < KEPT_REASONS {
            self.skips.push(Skip {
                emitted_before: self.emitted,
                reason,
            });
        }
    }

    /// Give a repeated content-hash key its ordinal (`#2`, `#3`, …).
    fn dedupe(&mut self, key: &mut String) {
        let Some(h) = key.get(..16).and_then(|p| u64::from_str_radix(p, 16).ok()) else {
            return;
        };
        let n = self.hashes.entry(h).or_insert(0);
        *n += 1;
        if *n > 1 {
            self.duplicates += 1;
            if self.first_duplicate.is_none() {
                self.first_duplicate = Some(key.clone());
            }
            key.push_str(&format!("#{n}"));
        }
    }

    /// The row for a feature in a local frame: planar measures, millimetre
    /// precision, the frame's key, and the storey when one was given. A
    /// source property called `frame` gives way to the convention's.
    fn framed_row(
        &mut self,
        key: &str,
        frame: &Frame,
        geom: &geo::Geometry<f64>,
        mut props: Map<String, Value>,
    ) -> Result<Value, String> {
        let stored = StoredGeometry::encode_in(geom, Space::Planar).map_err(|e| e.to_string())?;
        if let Some(theirs) = props.remove("frame") {
            props.insert("src_frame".into(), theirs);
            self.renamed.insert("frame".into());
        }
        if let Some(floor) = frame.floor {
            props.insert("floor".into(), json!(floor));
        }
        let mut row = stored.row(key, None, props, Map::new());
        row["frame"] = json!(frame.key);
        Ok(row)
    }

    fn row(&mut self, mut f: Feature, geom: geo::Geometry<f64>) -> Result<Value, String> {
        let opts = self.opts;
        let props = stored_props(
            std::mem::take(&mut f.props),
            &opts.props,
            opts.flatten,
            &mut self.json_props,
        );
        for name in props.keys().filter(|k| is_reserved_prop(k)) {
            self.renamed.insert(name.clone());
        }
        let named = |e: String| format!("feature '{}': {e}", f.key);
        // A frame's geometry is simplified on its own plane, where the
        // tolerance is the frame's metres.
        let space = match opts.frame {
            Some(_) => Space::Planar,
            None => Space::Geographic,
        };
        let geom = simplify_in(&geom, opts.simplify_m, space);
        let geom = enforce_vertex_cap_in(&geom, &f.key, opts.max_vertices, space)
            .map_err(|e| e.to_string())?;
        if let Some(frame) = &opts.frame {
            return self
                .framed_row(f.key.as_str(), frame, &geom, props)
                .map_err(named);
        }
        let stored = StoredGeometry::encode(&geom).map_err(|e| named(e.to_string()))?;
        let mut h3 = Map::new();
        for res in &opts.h3_res {
            let cell = grid::cell_of(
                geo::Coord {
                    x: stored.lon,
                    y: stored.lat,
                },
                *res,
            )
            .map_err(|e| named(e.to_string()))?;
            h3.insert(format!("h3r{}", u8::from(*res)), Value::String(cell));
        }
        let b = stored.bbox;
        self.extent = Some(match self.extent {
            None => b,
            Some(e) => [
                e[0].min(b[0]),
                e[1].min(b[1]),
                e[2].max(b[2]),
                e[3].max(b[3]),
            ],
        });
        Ok(stored.row(&f.key, self.source_srid, props, h3))
    }
}

impl Iterator for Pipeline<'_> {
    type Item = Value;

    fn next(&mut self) -> Option<Value> {
        loop {
            if self.done {
                return None;
            }
            // A full window stops pulling: what follows belongs to the
            // next window, bad records included.
            if self
                .limit
                .is_some_and(|l| self.counted.saturating_sub(self.offset) >= l)
            {
                self.done = true;
                return None;
            }
            let Some(item) = self.features.next() else {
                self.done = true;
                return None;
            };
            self.pulled += 1;
            // Before the offset nothing is reported: the window that
            // imported those features already did.
            let in_window = self.counted >= self.offset;
            let mut f = match item {
                Ok(f) => f,
                Err(e) if is_record_error(&e) => {
                    if in_window {
                        self.skip(Reason::Decode, e.to_string());
                    }
                    continue;
                }
                Err(e) => {
                    self.fatal = Some(e.to_string());
                    self.done = true;
                    return None;
                }
            };
            let label = |f: &Feature, pulled: u64| {
                if f.key.is_empty() {
                    format!("feature #{pulled}")
                } else {
                    format!("feature '{}'", f.key)
                }
            };
            let geom = match self.transformer.to_wgs84(&f.geometry) {
                Ok(g) => g,
                Err(e) => {
                    if in_window {
                        let reason = format!("{}: {e}", label(&f, self.pulled));
                        self.skip(Reason::Transform, reason);
                    }
                    continue;
                }
            };
            if let Some(clip) = &self.opts.window.bbox {
                let inside = geom
                    .bounding_rect()
                    .is_some_and(|r| rects_intersect(&r, clip));
                if !inside {
                    self.outside_bbox += 1;
                    continue;
                }
            }
            let ordinal = self.counted;
            self.counted += 1;
            // The key, before any property is filtered away. A content
            // hash is settled even ahead of the offset, so a repeated
            // feature gets the same ordinal in every window.
            let hashed = self.opts.key.is_none() && f.key.is_empty();
            if ordinal < self.offset && !hashed {
                continue;
            }
            let keyed = f.resolve_key(self.opts.key.as_deref());
            if hashed && keyed.is_ok() {
                self.dedupe(&mut f.key);
            }
            // A `--key` column that is itself a convention name (a file
            // exported with its `key` column, re-imported with
            // `--key key`) has become the node's key; storing it again as
            // `src_key` would only be a duplicate.
            if let Some(col) = self.opts.key.as_deref() {
                if keyed.is_ok() && is_reserved_prop(col) {
                    f.props.remove(col);
                }
            }
            if ordinal < self.offset {
                continue;
            }
            if let Err(e) = keyed {
                let reason = format!("{}: {e}", label(&f, self.pulled));
                self.skip(Reason::Key, reason);
                continue;
            }
            if self.opts.validate {
                let space = if self.opts.frame.is_some() {
                    Space::Planar
                } else {
                    Space::Geographic
                };
                if rejections::invalid(&geom, space) {
                    self.skip(
                        Reason::Topology,
                        format!("feature #{}: invalid geometry", self.pulled),
                    );
                    continue;
                }
            }
            match self.row(f, geom) {
                Ok(row) => {
                    self.emitted += 1;
                    return Some(row);
                }
                Err(e) => self.skip(Reason::Encode, e),
            }
        }
    }
}

/// What the pipeline learned, once the session has pulled what it wanted.
struct Outcome {
    counted: u64,
    outside_bbox: u64,
    rejections: Rejections,
    counted_skips: u64,
    skips: Vec<Skip>,
    fatal: Option<String>,
    renamed: BTreeSet<String>,
    json_props: BTreeSet<String>,
    duplicates: u64,
    first_duplicate: Option<String>,
    extent: Option<[f64; 4]>,
}

impl Pipeline<'_> {
    fn outcome(self) -> Outcome {
        Outcome {
            counted: self.counted,
            outside_bbox: self.outside_bbox,
            skips: self.skips,
            rejections: self.rejections,
            counted_skips: self.counted_skips,
            fatal: self.fatal,
            renamed: self.renamed,
            json_props: self.json_props,
            duplicates: self.duplicates,
            first_duplicate: self.first_duplicate,
            extent: self.extent,
        }
    }
}

pub use relate_geo::model::{storable, stored_props};

/// One import over the session: open the source, then [`import_source`].
pub fn import<S: Session>(session: &mut S, envelope: Envelope) -> Result<(), String> {
    session.run().read_only = envelope.upload.plan;
    let opts = envelope.opts()?;
    if envelope.upload.requested() {
        let files = if relate_geo_io::is_remote(&opts.file) {
            None
        } else {
            let mut paths =
                relate_geo_io::resolve_paths(&opts.file).map_err(|e| source_err(&opts, e))?;
            let mut sides = Vec::new();
            for path in &paths {
                if path
                    .extension()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("shp"))
                {
                    for ext in ["dbf", "prj", "shx"] {
                        let mut side = path.with_extension(ext);
                        if !side.exists() {
                            side = path.with_extension(ext.to_ascii_uppercase());
                        }
                        if side.is_file() {
                            sides.push(side);
                        }
                    }
                }
            }
            paths.extend(sides);
            Some(paths)
        };
        if envelope.upload.preflight(session, files)? {
            return Ok(());
        }
    }
    let source =
        relate_geo_io::open_bounded(&opts.file, &opts.read, envelope.upload.transfer_limit())
            .map_err(|e| source_err(&opts, e))?;
    import_source(session, &opts, source)
}

/// The import itself over an already-open source: a file from
/// [`relate_geo_io::open`], or a buffer from [`relate_geo_io::open_bytes`]
/// (the wasm bridge's upload).
pub fn import_source<S: Session>(
    session: &mut S,
    opts: &Opts,
    mut source: Box<dyn relate_geo_io::FeatureSource>,
) -> Result<(), String> {
    let schema = source.schema().map_err(|e| source_err(opts, e))?;
    if let Some(key) = &opts.key {
        if schema.has_column(key) == Some(false) {
            return Err(format!(
                "--key '{key}' is not a column of {} (columns: {})",
                opts.file.display(),
                schema.column_names().join(", ")
            ));
        }
    }

    // `--srid` overrides whatever the file declares; an undeclared CRS is
    // taken as WGS 84 (out-of-range coordinates then refuse per feature).
    let (crs, crs_source) = match (opts.srid, &schema.crs) {
        // A frame's coordinates are stored as they are, whatever the
        // file says about them (the identity transform).
        _ if opts.frame.is_some() => (Crs::Wgs84, "frame"),
        (Some(s), _) => (Crs::from_epsg(Some(s)), "flag"),
        (None, Some(c)) => (c.clone(), "file"),
        (None, None) => (Crs::Wgs84, "assumed"),
    };
    if let (Some(frame), Some(declared)) = (&opts.frame, &schema.crs) {
        if *declared != Crs::Wgs84 {
            session.run().warn(format!(
                "the source declares {}; --frame {} stores its coordinates as they are, \
                 without reprojecting",
                declared.label(),
                frame.key
            ));
        }
    }
    // A label is in one space throughout: WGS 84, or one frame.
    let theirs = session
        .read_rows(
            &statements::label_frame(&opts.label).map_err(|e| e.to_string())?,
            json!({}),
        )
        .map_err(String::from)?;
    if let Some(row) = theirs.first() {
        let stored = row.get("frame").and_then(Value::as_str);
        let ours = opts.frame.as_ref().map(|f| f.key.as_str());
        if stored != ours {
            let say = |f: Option<&str>| match f {
                Some(k) => format!("the local frame '{k}'"),
                None => "WGS 84".to_string(),
            };
            return Err(format!(
                ":{} already holds features in {}, and this import is in {}: a label is in one \
                 space throughout (use another --label)",
                opts.label,
                say(stored),
                say(ours)
            ));
        }
    }
    let transformer = Transformer::new(&crs).map_err(|e| e.to_string())?;
    source.set_columns(projection(opts, &schema));
    if let Some(bbox) = &opts.window.bbox {
        // The cheap pre-filter, in source coordinates; the exact test
        // runs on reprojected geometry in the pipeline.
        source.set_clip(transformer.rect_from_wgs84(bbox));
    }

    session.run().source = opts.file.display().to_string();
    session.run().window = window_label(opts);
    session.run().detail("label", opts.label.clone());
    session.run().detail("format", schema.format);
    match &opts.frame {
        Some(frame) => {
            session.run().detail("frame", frame.key.clone());
            session.run().detail("unit", "m");
        }
        None => session.run().detail("sourceCrs", crs.label()),
    }
    session.run().detail("crsSource", crs_source);
    if let Some(layer) = &schema.layer {
        session.run().detail("layer", layer.clone());
    }
    if let Some(e) = &schema.extent {
        session.run().detail(
            "sourceExtent",
            json!([e.min().x, e.min().y, e.max().x, e.max().y]),
        );
    }
    if let Some(n) = schema.feature_count {
        session.run().detail("sourceFeatures", n);
    }
    // A typo in --props or --types would otherwise pass silently.
    for name in opts.props.iter().chain(opts.read.types.keys()) {
        let lifted = opts.flatten
            && schema.columns.iter().any(|c| {
                name.strip_prefix(c.name.as_str())
                    .is_some_and(|rest| rest.starts_with('_'))
            });
        if schema.has_column(name) == Some(false) && !lifted {
            session.run().warn(format!(
                "'{name}' is not a column of the source (columns: {})",
                schema.column_names().join(", ")
            ));
        }
    }

    // Schema before the first write.
    let mut ddl = vec![statements::range_index(&opts.label).map_err(|e| e.to_string())?];
    if opts.point_index {
        ddl.push(statements::point_index(&opts.label).map_err(|e| e.to_string())?);
    }
    session.ensure_schema(&ddl).map_err(String::from)?;
    let statement = match &opts.frame {
        Some(frame) => {
            session
                .exec(
                    "frame",
                    statements::merge_frame(),
                    json!({
                        "key": frame.key,
                        "name": frame.key,
                        "originLon": frame.origin.map(|o| o.0),
                        "originLat": frame.origin.map(|o| o.1),
                        "bearingDeg": frame.bearing_deg,
                    }),
                )
                .map_err(String::from)?;
            statements::merge_framed_feature(&opts.label)
        }
        None => statements::merge_feature(&opts.label, !opts.h3_res.is_empty()),
    }
    .map_err(|e| e.to_string())?;

    let offset = opts.window.offset as u64;
    let limit = opts.window.limit.map(|l| l as u64);
    let (report, outcome) = {
        let mut pipeline = Pipeline {
            features: source.features().map_err(|e| source_err(opts, e))?,
            opts,
            transformer: &transformer,
            source_srid: crs.epsg(),
            offset,
            limit,
            pulled: 0,
            counted: 0,
            emitted: 0,
            outside_bbox: 0,
            skips: Vec::new(),
            pending: BTreeMap::new(),
            rejections: Rejections::new(opts.page, schema.layer.as_deref()),
            counted_skips: 0,
            fatal: None,
            renamed: BTreeSet::new(),
            json_props: BTreeSet::new(),
            hashes: HashMap::new(),
            duplicates: 0,
            first_duplicate: None,
            extent: None,
            done: false,
        };
        // Keep rollback counts for one bounded write at a time. An
        // all-bad input has one pending counter per reason, not per row.
        let mut report = relate_geo_child::WriteReport {
            rows_sent: 0,
            counts: Default::default(),
            status: relate_geo_child::WriteStatus::Done,
        };
        while !pipeline.done {
            let chunk = session
                .write("features", &statement, pipeline.by_ref().take(1000))
                .map_err(String::from)?;
            report.rows_sent += chunk.rows_sent;
            report.counts.add(&chunk.counts);
            report.status = chunk.status;
            if !chunk.complete() {
                for (&(before, code), &n) in &pipeline.pending {
                    if before >= report.rows_sent {
                        pipeline.rejections.rollback(code, n);
                        if !matches!(code, Reason::Decode | Reason::Transform) {
                            pipeline.counted_skips -= n;
                        }
                    }
                }
                break;
            }
            pipeline.pending.clear();
        }
        (report, pipeline.outcome())
    };
    let stats = source.stats();
    session.run().detail("reader", stats.to_json());
    if let Some(e) = outcome.fatal {
        return Err(source_err(opts, std::io::Error::other(e)));
    }

    // What the user should know, the general things first (the record
    // keeps the first 20 warnings verbatim).
    for name in &outcome.renamed {
        session.run().warn(format!(
            "the source property '{name}' is a convention name and was stored as 'src_{name}'"
        ));
    }
    if outcome.duplicates > 0 {
        session
            .run()
            .detail("duplicateFeatures", outcome.duplicates);
        session.run().warn(format!(
            "{} features are exact duplicates of an earlier one (same geometry and properties) \
             and were kept under keys suffixed #2, #3, … (first: {}); pass --key to key them \
             yourself",
            outcome.duplicates,
            outcome.first_duplicate.as_deref().unwrap_or("?")
        ));
    }
    if !outcome.json_props.is_empty() {
        session.run().detail(
            "jsonProps",
            json!(outcome.json_props.iter().collect::<Vec<_>>()),
        );
    }
    if opts.window.bbox.is_some() {
        session.run().detail("outsideBbox", outcome.outside_bbox);
        if outcome.counted == 0 && outcome.outside_bbox > 0 {
            session.run().warn(format!(
                "none of the {} features read intersects --bbox (the box is \
                 minLon,minLat,maxLon,maxLat in WGS 84; the source was read as {})",
                outcome.outside_bbox,
                crs.label()
            ));
        }
    }

    // Skips, and where the next window starts. A run the store cut short
    // reports only what lies before its last written row; the rest is the
    // continuation's to report.
    let complete = report.complete();
    let landed = |s: &Skip| complete || s.emitted_before < report.rows_sent;
    let mut kept = 0;
    for s in outcome.skips.iter().filter(|s| landed(s)) {
        session.run().skip(&s.reason);
        kept += 1;
    }
    session
        .run()
        .skip_unlisted(outcome.rejections.total() - kept);
    let counted_skips = outcome.counted_skips;
    session
        .run()
        .detail("rejections", outcome.rejections.report(complete));
    if !complete {
        let next = offset + report.rows_sent + counted_skips;
        session.continue_from("offset", next as i64);
    } else if limit.is_some_and(|l| outcome.counted.saturating_sub(offset) >= l) {
        session.continue_from("offset", outcome.counted as i64);
    }
    if let Some(e) = outcome.extent {
        session.run().detail("extent", json!(e));
    }

    let created = report.counts.nodes_created;
    let (summary, starters) = summarize(opts, report.rows_sent, created, outcome.extent);
    session.finish(&summary, &starters).map_err(String::from)
}

fn window_label(opts: &Opts) -> String {
    let mut s = format!("offset={}", opts.window.offset);
    if let Some(l) = opts.window.limit {
        s.push_str(&format!(" limit={l}"));
    }
    if let Some(b) = &opts.window.bbox {
        s.push_str(&format!(
            " bbox={},{},{},{}",
            b.min().x,
            b.min().y,
            b.max().x,
            b.max().y
        ));
    }
    s
}

/// Compose the headline and the three starter queries. `merged` is rows
/// the host accepted; `created` is how many of them were new nodes (a
/// re-run merges everything and creates nothing). Skips and warnings are
/// appended by the run record.
pub fn summarize(
    opts: &Opts,
    merged: u64,
    created: u64,
    extent: Option<[f64; 4]>,
) -> (String, Vec<String>) {
    let l = &opts.label;
    let text = format!(
        "merged {merged} features into :{l} ({created} created) from {}",
        opts.file.display()
    );
    let mut starters = vec![format!(
        "MATCH (n:`{l}`) RETURN n.geomType AS type, count(*) AS c ORDER BY c DESC"
    )];
    if let Some([minx, miny, maxx, maxy]) = extent {
        starters.push(format!(
            "MATCH (n:`{l}`) WHERE point.withinBBox(n.loc, point({{longitude: {minx}, latitude: {miny}}}), point({{longitude: {maxx}, latitude: {maxy}}})) RETURN n.key, n.geomType LIMIT 25"
        ));
        let (clon, clat) = ((minx + maxx) / 2.0, (miny + maxy) / 2.0);
        starters.push(format!(
            "MATCH (n:`{l}`) WITH n, point.distance(n.loc, point({{longitude: {clon}, latitude: {clat}}})) AS d ORDER BY d LIMIT 10 RETURN n.key, round(d) AS metres"
        ));
    }
    (text, starters)
}

#[cfg(test)]
mod tests {
    use super::*;
    use relate_geo::wkt_io::parse;
    use std::io;

    /// The envelope's keys are the manifest's flag names verbatim
    /// (kebab-case) and the positional rides under its declared name.
    #[test]
    fn the_envelope_decodes_kebab_case_flags() {
        let e: Envelope = serde_json::from_value(json!({
            "FILE": "fixtures/downtown-buildings.geojson",
            "label": "Building",
            "srid": 3857,
            "wkt-column": "geom",
            "types": "zip:string,pop:int",
            "simplify-m": 10,
            "max-vertices": 100,
            "h3": ["8", "9"],
            "bbox": "-123,45,-122,46",
            "limit": 10,
            "offset": 5,
            "no-point-index": true,
            "props": ["name"],
            "flatten": true,
            "strict": true,
            "allow-full-remote": true,
            "json": true
        }))
        .unwrap();
        assert_eq!(e.srid, 3857);
        let o = e.opts().unwrap();
        assert_eq!(o.read.wkt_column.as_deref(), Some("geom"));
        assert_eq!(o.read.types.len(), 2);
        assert_eq!(o.read.assume_crs, Some(Crs::Epsg(3857)));
        assert_eq!(o.max_vertices, 100);
        assert_eq!(o.window.offset, 5);
        assert_eq!(o.window.limit, Some(10));
        assert!(o.window.bbox.is_some());
        assert_eq!(o.h3_res.len(), 2);
        assert!(!o.point_index && o.flatten && o.strict);
        assert!(o.read.allow_full_remote);
    }

    /// A remote FILE is taken as given (no local file check), and is
    /// refused without `--bbox` before anything is requested.
    #[test]
    fn a_remote_file_needs_a_bbox_or_the_explicit_flag() {
        let envelope = |extra: Value| {
            let mut v = json!({
                "FILE": "s3://overturemaps-us-west-2/release/2026-11-18.0/theme=places/type=place/"
            });
            for (k, val) in extra.as_object().unwrap() {
                v[k] = val.clone();
            }
            serde_json::from_value::<Envelope>(v).unwrap()
        };
        let err = envelope(json!({})).opts().unwrap_err();
        assert!(err.contains("a remote read needs --bbox"), "{err}");
        assert!(err.contains("--allow-full-remote"), "{err}");
        let o = envelope(json!({"bbox": "-122.70,45.50,-122.64,45.54"}))
            .opts()
            .unwrap();
        assert_eq!(
            o.file.to_str(),
            Some("s3://overturemaps-us-west-2/release/2026-11-18.0/theme=places/type=place/"),
            "the URL reaches the reader as written"
        );
        assert!(!o.read.allow_full_remote);
        assert_eq!(
            o.read.clip, o.window.bbox,
            "the release index sees the box at open"
        );
        for extra in [
            json!({"srid":3857}),
            json!({"frame":"Lab"}),
            json!({"FILE":"https://example.org/projected.parquet"}),
            json!({"FILE":"local.parquet"}),
        ] {
            let mut input = extra;
            input["bbox"] = json!("-122.70,45.50,-122.64,45.54");
            let opts = envelope(input).opts().unwrap();
            assert!(opts.read.clip.is_none());
            assert!(opts.window.bbox.is_some());
        }
        let o = envelope(json!({"allow-full-remote": true})).opts().unwrap();
        assert!(o.read.allow_full_remote && o.window.bbox.is_none());
        // A local path is never asked for either.
        let local: Envelope = serde_json::from_value(json!({"FILE": "x.parquet"})).unwrap();
        assert!(local.opts().is_ok());
    }

    #[test]
    fn the_manifest_and_the_envelope_agree() {
        relate_geo_child::testing::assert_manifest_matches_envelope::<Envelope>(include_str!(
            "../package/extension.json"
        ));
    }

    #[test]
    fn defaults_and_refusals() {
        let e: Envelope = serde_json::from_value(json!({})).unwrap();
        assert_eq!(e.label, "Feature");
        assert!(!e.no_point_index, "the point index is on unless turned off");
        // FILE is required.
        assert!(e.opts().unwrap_err().contains("FILE"));
        let mut e = e;
        e.file = Some("some.geojson".into());
        assert!(e.opts().unwrap().point_index);
        e.bbox = "1,2,3".into();
        assert!(e.opts().unwrap_err().contains("--bbox"));
        e.bbox.clear();
        e.types = "zip".into();
        assert!(e.opts().unwrap_err().contains("--types"));
        e.types.clear();
        e.srid = -1;
        assert!(e.opts().unwrap_err().contains("--srid"));
    }

    fn opts(extra: Value) -> Opts {
        let mut v = json!({"FILE": "x.geojson"});
        for (k, val) in extra.as_object().unwrap() {
            v[k] = val.clone();
        }
        serde_json::from_value::<Envelope>(v)
            .unwrap()
            .opts()
            .unwrap()
    }

    fn feat(key: &str, wkt: &str, props: Value) -> io::Result<Feature> {
        Ok(Feature {
            key: key.into(),
            geometry: parse(wkt).unwrap(),
            props: props.as_object().cloned().unwrap_or_default(),
        })
    }

    fn pipeline<'a>(
        items: Vec<io::Result<Feature>>,
        opts: &'a Opts,
        transformer: &'a Transformer,
    ) -> Pipeline<'a> {
        Pipeline {
            features: Box::new(items.into_iter()),
            opts,
            transformer,
            source_srid: Some(4326),
            offset: opts.window.offset as u64,
            limit: opts.window.limit.map(|l| l as u64),
            pulled: 0,
            counted: 0,
            emitted: 0,
            outside_bbox: 0,
            pending: BTreeMap::new(),
            rejections: Rejections::new(opts.page, None),
            counted_skips: 0,
            skips: Vec::new(),
            fatal: None,
            renamed: BTreeSet::new(),
            json_props: BTreeSet::new(),
            hashes: HashMap::new(),
            duplicates: 0,
            first_duplicate: None,
            extent: None,
            done: false,
        }
    }

    fn wgs84() -> Transformer {
        Transformer::new(&Crs::Wgs84).unwrap()
    }

    /// Review F-20: the key is taken before `--props` filters, whatever
    /// the format, and the key column need not be among the props.
    #[test]
    fn the_key_is_resolved_before_the_property_filter() {
        let o = opts(json!({"key": "parcel", "props": ["name"]}));
        let t = wgs84();
        let mut p = pipeline(
            vec![
                feat(
                    "native-1",
                    "POINT(1 2)",
                    json!({"parcel": "02134", "name": "a", "junk": 1}),
                ),
                feat("native-2", "POINT(1 3)", json!({"name": "no parcel"})),
            ],
            &o,
            &t,
        );
        let rows: Vec<Value> = p.by_ref().collect();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0]["key"], "02134", "--key beats the native id");
        assert_eq!(
            rows[0]["props"],
            json!({"name": "a"}),
            "only --props are stored"
        );
        let out = p.outcome();
        assert_eq!(out.skips.len(), 1);
        assert_eq!(out.counted_skips, 1);
        let reason = &out.skips[0].reason;
        assert!(reason.contains("no 'parcel' property"), "{reason}");
    }

    #[test]
    fn native_ids_then_content_hashes_with_duplicate_ordinals() {
        let o = opts(json!({}));
        let t = wgs84();
        let same = || feat("", "POINT(1 2)", json!({"name": "twin"}));
        let mut p = pipeline(
            vec![
                feat("id-1", "POINT(0 0)", json!({})),
                same(),
                same(),
                feat("", "POINT(1 2)", json!({"name": "different"})),
                same(),
            ],
            &o,
            &t,
        );
        let keys: Vec<String> = p
            .by_ref()
            .map(|r| r["key"].as_str().unwrap().to_string())
            .collect();
        assert_eq!(keys[0], "id-1");
        assert_eq!(keys[1].len(), 64);
        assert_eq!(
            keys[2],
            format!("{}#2", keys[1]),
            "review F-21: no silent collapse"
        );
        assert_ne!(keys[3], keys[1], "properties tell stacked features apart");
        assert_eq!(keys[4], format!("{}#3", keys[1]));
        let out = p.outcome();
        assert_eq!(out.duplicates, 2);
        assert_eq!(out.first_duplicate.as_deref(), Some(keys[1].as_str()));
    }

    /// Review F-16: the clip is tested on reprojected coordinates.
    #[test]
    fn the_bbox_is_tested_after_reprojection() {
        let o = opts(json!({"bbox": "-122.70,45.50,-122.64,45.54", "srid": 32610}));
        let t = Transformer::new(&Crs::Epsg(32610)).unwrap();
        let mut p = pipeline(
            vec![
                // Downtown Portland, in UTM 10N metres.
                feat("in", "POINT(525260 5041100)", json!({})),
                // 100 km east.
                feat("out", "POINT(625260 5041100)", json!({})),
            ],
            &o,
            &t,
        );
        let rows: Vec<Value> = p.by_ref().collect();
        assert_eq!(rows.len(), 1, "a lon/lat box selects from a projected file");
        assert_eq!(rows[0]["key"], "in");
        assert!((rows[0]["lon"].as_f64().unwrap() + 122.6765).abs() < 0.01);
        assert_eq!(p.outcome().outside_bbox, 1);
    }

    #[test]
    fn windows_count_features_that_pass_the_clip() {
        let items = || {
            (0..10)
                .map(|i| {
                    // Odd ones fall outside the box.
                    let x = if i % 2 == 0 { 1.0 } else { 50.0 };
                    feat(&format!("f{i}"), &format!("POINT({x} {i})"), json!({}))
                })
                .collect::<Vec<_>>()
        };
        let t = wgs84();
        let keys = |extra: Value| {
            let mut base = json!({"bbox": "0,-1,2,20"});
            for (k, v) in extra.as_object().unwrap() {
                base[k] = v.clone();
            }
            let o = opts(base);
            let mut p = pipeline(items(), &o, &t);
            let k: Vec<String> = p
                .by_ref()
                .map(|r| r["key"].as_str().unwrap().to_string())
                .collect();
            (k, p.outcome().counted)
        };
        assert_eq!(keys(json!({})).0, ["f0", "f2", "f4", "f6", "f8"]);
        let (first, counted) = keys(json!({"limit": 2}));
        assert_eq!(first, ["f0", "f2"]);
        assert_eq!(counted, 2, "the next offset");
        assert_eq!(keys(json!({"limit": 2, "offset": 2})).0, ["f4", "f6"]);
        assert_eq!(keys(json!({"limit": 2, "offset": 4})).0, ["f8"]);
    }

    /// Review F-34: a bad record is skipped and counted once, in the
    /// window it falls in; `--strict` stops there instead.
    #[test]
    fn bad_records_are_skipped_once_or_fail_under_strict() {
        let items = || {
            vec![
                feat("a", "POINT(1 1)", json!({})),
                Err(relate_geo_io::bad_record("line 3: bad longitude 'east'")),
                feat("b", "POINT(1 2)", json!({})),
                // Web-mercator metres read as degrees: refused at encode.
                feat("c", "POINT(-13656274 5703157)", json!({})),
                feat("d", "POINT(1 3)", json!({})),
            ]
        };
        let t = wgs84();
        let run = |extra: Value| {
            let o = opts(extra);
            let mut p = pipeline(items(), &o, &t);
            let keys: Vec<String> = p
                .by_ref()
                .map(|r| r["key"].as_str().unwrap().to_string())
                .collect();
            (keys, p.outcome())
        };
        let (keys, out) = run(json!({}));
        assert_eq!(keys, ["a", "b", "d"]);
        assert_eq!(out.skips.len(), 2);
        assert_eq!(out.rejections.report(true)["counts"]["record_decode"], 1);
        assert_eq!(out.skips[0].emitted_before, 1);
        assert_eq!(out.counted_skips, 1, "a feature that passed the window");
        assert!(out.skips[1].reason.contains("--srid"));
        assert_eq!(out.counted, 4);

        // Windowed: the first window ends before the bad record; the
        // second reports it; neither reports it twice.
        let (keys, out) = run(json!({"limit": 1}));
        assert_eq!(keys, ["a"]);
        assert!(out.skips.is_empty());
        let (keys, out) = run(json!({"limit": 2, "offset": 1}));
        assert_eq!(keys, ["b"]);
        assert_eq!(out.skips.len(), 2);
        assert_eq!(out.counted, 3);
        let (keys, out) = run(json!({"offset": 3}));
        assert_eq!(keys, ["d"]);
        assert!(
            out.skips.is_empty(),
            "earlier windows already reported them"
        );

        let (keys, out) = run(json!({"strict": true}));
        assert_eq!(keys, ["a"]);
        assert!(out.fatal.unwrap().contains("--strict"));
    }

    #[test]
    fn a_source_failure_is_fatal_not_a_skip() {
        let o = opts(json!({}));
        let t = wgs84();
        let mut p = pipeline(
            vec![
                feat("a", "POINT(1 1)", json!({})),
                Err(relate_geo_io::fatal("the file ends inside 'features'")),
                feat("never", "POINT(1 2)", json!({})),
            ],
            &o,
            &t,
        );
        assert_eq!(p.by_ref().count(), 1);
        let out = p.outcome();
        assert!(out.fatal.unwrap().contains("ends inside"));
        assert!(out.skips.is_empty());
    }

    #[test]
    fn nested_values_become_json_strings_or_are_flattened() {
        let props = || {
            json!({
                "name": "Powell's",
                "tags": ["a", "b"],
                "mixed": [1, "x"],
                "empty": [],
                "nums": [1, 2.5],
                "names": {"primary": "Powell's", "common": {"es": "Libros"}, "rules": null},
                "gone": null
            })
            .as_object()
            .cloned()
            .unwrap()
        };
        let mut noted = BTreeSet::new();
        let stored = stored_props(props(), &[], false, &mut noted);
        assert_eq!(
            stored["tags"],
            json!(["a", "b"]),
            "a flat list stays a list"
        );
        assert_eq!(stored["nums"], json!([1, 2.5]));
        assert_eq!(stored["empty"], json!([]));
        assert_eq!(
            stored["mixed"], "[1,\"x\"]",
            "a mixed list cannot be stored as one"
        );
        assert!(stored["names"].is_string());
        let back: Value = serde_json::from_str(stored["names"].as_str().unwrap()).unwrap();
        assert_eq!(back["primary"], "Powell's");
        assert!(!stored.contains_key("gone"));
        assert_eq!(
            noted.iter().collect::<Vec<_>>(),
            ["mixed", "names"],
            "the JSON-string properties are reported"
        );

        let mut noted = BTreeSet::new();
        let flat = stored_props(props(), &[], true, &mut noted);
        assert_eq!(flat["names_primary"], "Powell's");
        assert_eq!(flat["names_common"], "{\"es\":\"Libros\"}");
        assert!(!flat.contains_key("names") && !flat.contains_key("names_rules"));

        // --props names a source property or a lifted one.
        let keep = vec!["names_primary".to_string(), "tags".to_string()];
        let picked = stored_props(props(), &keep, true, &mut BTreeSet::new());
        assert_eq!(picked.keys().collect::<Vec<_>>(), ["names_primary", "tags"]);
        let keep = vec!["names".to_string()];
        let picked = stored_props(props(), &keep, true, &mut BTreeSet::new());
        assert_eq!(
            picked.keys().collect::<Vec<_>>(),
            ["names_common", "names_primary"]
        );
        let picked = stored_props(props(), &keep, false, &mut BTreeSet::new());
        assert_eq!(picked.keys().collect::<Vec<_>>(), ["names"]);
    }

    #[test]
    fn the_projection_asks_for_the_key_and_flattened_parents() {
        let schema = Schema {
            columns: ["id", "names", "confidence", "basic_category"]
                .iter()
                .map(|n| relate_geo_io::Column {
                    name: n.to_string(),
                    ty: None,
                })
                .collect(),
            ..Schema::default()
        };
        assert_eq!(
            projection(&opts(json!({})), &schema),
            None,
            "no --props: all"
        );
        assert_eq!(
            projection(
                &opts(json!({"key": "basic_category", "props": ["confidence"]})),
                &schema
            ),
            Some(vec!["confidence".to_string(), "basic_category".to_string()]),
            "the key column is read even when --props omits it"
        );
        assert_eq!(
            projection(
                &opts(json!({"props": ["names_primary"], "flatten": true})),
                &schema
            ),
            Some(vec!["names_primary".to_string(), "names".to_string()])
        );
        // No declared schema (GeoJSON): nothing to resolve against.
        assert_eq!(
            projection(
                &opts(json!({"props": ["names_primary"], "flatten": true})),
                &Schema::default()
            ),
            None
        );
    }

    #[test]
    fn reserved_names_are_renamed_and_reported() {
        let o = opts(json!({}));
        let t = wgs84();
        let mut p = pipeline(
            vec![feat(
                "k1",
                "POINT(1 2)",
                json!({"key": "hijack", "name": "ok"}),
            )],
            &o,
            &t,
        );
        let rows: Vec<Value> = p.by_ref().collect();
        assert_eq!(rows[0]["key"], "k1");
        assert_eq!(rows[0]["props"]["src_key"], "hijack");
        assert_eq!(p.outcome().renamed.iter().collect::<Vec<_>>(), ["key"]);
    }
}
