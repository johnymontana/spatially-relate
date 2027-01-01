//! `geo-inspect`: what is in this file, and what would `geo-import` do
//! with it?
//!
//! An agent (or a person) about to import a file needs to know its
//! format and layers, its CRS and whether the coordinates agree with it,
//! how many features it holds and where, which columns it has and of
//! what type, which column can key the features, and how much the import
//! will send. This package answers from the file alone, through the same
//! reader `geo-import` uses (`relate_geo_io::open`) with the same reader
//! flags, so the inspection matches the import. It never reads or writes
//! the store and records no run.
//!
//! Two sources of truth, kept apart in the output:
//!
//! - what the file **declares** without a scan (`Schema`: columns and
//!   their types, CRS, feature count, extent);
//! - what a **scan** of its first features shows (`--sample`, default
//!   10,000; `--full` scans everything): geometry types, null rates,
//!   example values, uniqueness, vertex counts, and the size of the rows
//!   `geo-import` would send, measured by encoding them the way it does.
//!
//! [`analyse`] does all of it and returns a [`Report`]; [`inspect`] is
//! the session wrapper.

#![deny(unused_must_use)]

use geo::{BoundingRect, Coord, Geometry, Rect};
use relate_geo::budget::row_bytes;
use relate_geo::crs::{Crs, Transformer};
use relate_geo::model::{
    is_reserved_prop, sorted_json, storable, stored_props, Feature, StoredGeometry,
};
use relate_geo::rejections::{self, Page, Reason, Rejections};
use relate_geo::wkt_io;
use relate_geo::Space;
use relate_geo_child::run::shell_quote;
use relate_geo_child::Session;
use relate_geo_io::{
    is_record_error, is_remote, parse_types, rects_intersect, resolve_paths, ColumnType,
    ReadOptions, ReadStats, Schema, Window,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::collections::hash_map::DefaultHasher;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::path::Path;

/// `geo-import`'s default `--max-vertices` (pinned to its manifest by a
/// test): a geometry above it is simplified to fit, or skipped.
pub const IMPORT_MAX_VERTICES: u64 = 50_000;

/// The most distinct values tracked per column when testing uniqueness.
const UNIQUE_CAP: usize = 2_000_000;
/// Example values are cut to about this many characters.
const EXAMPLE_CHARS: usize = 60;
/// File names listed for a directory or glob.
const FILES_SHOWN: usize = 5;
/// Column lines in the prose; `--json` always carries every column.
const COLUMN_LINES: usize = 60;
/// The length of the content-hash key `geo-import` gives a feature that
/// has no id (64 hex characters), for the row-size measurement.
const HASH_KEY: &str = "0000000000000000000000000000000000000000000000000000000000000000";

/// The request envelope (flag names verbatim, kebab-case).
#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub struct Envelope {
    #[serde(rename = "FILE", default, skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    #[serde(default)]
    pub layer: String,
    #[serde(default)]
    pub key: String,
    #[serde(default)]
    pub validate: bool,
    #[serde(default)]
    pub report_offset: i64,
    #[serde(default = "rejections::default_limit")]
    pub report_limit: i64,
    /// Read the coordinates as this EPSG code, as `geo-import --srid`
    /// would.
    #[serde(default)]
    pub srid: i64,
    /// Read the coordinates as metres in the local frame of this key, as
    /// `geo-import --frame` would: no reprojection, no range check.
    #[serde(default)]
    pub frame: String,
    /// How many features to scan.
    #[serde(default = "default_sample")]
    pub sample: i64,
    /// Scan every feature.
    #[serde(default)]
    pub full: bool,
    #[serde(default)]
    pub bbox: String,
    #[serde(default)]
    pub wkt_column: String,
    #[serde(default)]
    pub lon_column: String,
    #[serde(default)]
    pub lat_column: String,
    #[serde(default)]
    pub types: String,
    #[serde(default)]
    pub json: bool,
}

fn default_sample() -> i64 {
    10_000
}

/// The validated options.
#[derive(Debug, Clone)]
pub struct Opts {
    pub key: Option<String>,
    pub validate: bool,
    pub page: Page,
    /// The path as it was given (a file, a directory, a glob, a URL).
    pub file: String,
    pub srid: Option<i64>,
    /// The local frame the file is read into (`--frame`), if any.
    pub frame: Option<String>,
    /// What the reader is told: exactly what `geo-import` would tell it.
    pub read: ReadOptions,
    pub sample: u64,
    pub full: bool,
    pub bbox: Option<Rect<f64>>,
    /// `--bbox` and `--types` as given, for the suggested command.
    pub bbox_text: String,
    pub types_text: String,
}

impl Envelope {
    pub fn opts(&self) -> Result<Opts, String> {
        let file = self
            .file
            .as_ref()
            .filter(|f| !f.is_empty())
            .ok_or_else(|| "the FILE positional is required".to_string())?;
        let srid = match self.srid {
            0 => None,
            s if s > 0 => Some(s),
            s => return Err(format!("invalid --srid {s}")),
        };
        let frame = (!self.frame.trim().is_empty()).then(|| self.frame.trim().to_string());
        if frame.is_some() && srid.is_some() {
            return Err(
                "--frame and --srid do not go together: a frame's coordinates are stored as \
                 they are, so there is no CRS to read them in"
                    .into(),
            );
        }
        if self.sample < 1 {
            return Err("--sample must be at least 1".into());
        }
        let bbox = if self.bbox.is_empty() {
            None
        } else {
            Some(Window::parse_bbox(&self.bbox)?)
        };
        let opt = |s: &String| (!s.is_empty()).then(|| s.clone());
        let read = ReadOptions {
            layer: opt(&self.layer),
            wkt_column: opt(&self.wkt_column),
            lon_column: opt(&self.lon_column),
            lat_column: opt(&self.lat_column),
            types: parse_types(&self.types)?,
            assume_crs: srid.map(|s| Crs::from_epsg(Some(s))),
            ..ReadOptions::default()
        };
        Ok(Opts {
            key: opt(&self.key),
            validate: self.validate,
            page: Page::new(self.report_offset, self.report_limit)?,
            file: file.clone(),
            srid,
            frame,
            read,
            sample: self.sample as u64,
            full: self.full,
            bbox,
            bbox_text: self.bbox.clone(),
            types_text: self.types.clone(),
        })
    }
}

/// How many values of each kind a column showed.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Kinds {
    pub string: u64,
    pub int: u64,
    pub float: u64,
    pub bool: u64,
    /// A flat list of scalars of one kind: stored as a list.
    pub list: u64,
    /// An object: stored as a JSON string, or lifted by `--flatten`.
    pub object: u64,
    /// A list of objects, a mixed or a nested list: a JSON string.
    pub nested_list: u64,
}

impl Kinds {
    /// Count one value (nulls are not values).
    pub fn observe(&mut self, v: &Value) {
        match v {
            Value::Null => {}
            Value::String(_) => self.string += 1,
            Value::Bool(_) => self.bool += 1,
            Value::Number(n) if n.is_i64() || n.is_u64() => self.int += 1,
            Value::Number(_) => self.float += 1,
            Value::Array(_) if storable(v) => self.list += 1,
            Value::Array(_) => self.nested_list += 1,
            Value::Object(_) => self.object += 1,
        }
    }

    /// Values `geo-import` would store as a JSON string.
    pub fn nested(&self) -> u64 {
        self.object + self.nested_list
    }

    /// Text and numbers in one column and nothing else: what a CSV column
    /// of codes looks like when some codes have leading zeros.
    pub fn text_and_numbers(&self) -> bool {
        self.string > 0 && self.int + self.float > 0 && self.bool + self.list + self.nested() == 0
    }

    /// The type the values add up to. `csv`: the format types each cell
    /// from its text, so text beside numbers is a text column.
    pub fn type_name(&self, csv: bool) -> &'static str {
        let scalar = [self.string, self.int, self.float, self.bool, self.list];
        let scalars = scalar.iter().filter(|n| **n > 0).count();
        match (scalars, self.nested() > 0) {
            (0, false) => "unknown",
            (0, true) => "nested",
            (1, false) if self.string > 0 => "string",
            (1, false) if self.int > 0 => "int",
            (1, false) if self.float > 0 => "float",
            (1, false) if self.bool > 0 => "bool",
            (1, false) => "list",
            (2, false) if self.int > 0 && self.float > 0 => "float",
            (_, false) if csv && self.text_and_numbers() => "string",
            _ => "mixed",
        }
    }
}

/// Whether every value seen so far is distinct.
#[derive(Debug, Default)]
struct Uniq {
    seen: HashSet<u64>,
    duplicate: bool,
    capped: bool,
}

impl Uniq {
    fn observe(&mut self, text: &str) {
        if self.duplicate || self.capped {
            return;
        }
        if self.seen.len() >= UNIQUE_CAP {
            self.capped = true;
            self.seen = HashSet::new();
            return;
        }
        let mut h = DefaultHasher::new();
        text.hash(&mut h);
        if !self.seen.insert(h.finish()) {
            self.duplicate = true;
            self.seen = HashSet::new();
        }
    }

    fn unique(&self) -> bool {
        !self.duplicate
    }
}

/// A value as an example: a string as it is, anything else as JSON, cut
/// to about [`EXAMPLE_CHARS`].
pub fn example_text(v: &Value) -> String {
    let text = match v {
        Value::String(s) => s.clone(),
        other => sorted_json(other.clone()),
    };
    if text.chars().count() <= EXAMPLE_CHARS {
        text
    } else {
        let cut: String = text.chars().take(EXAMPLE_CHARS).collect();
        format!("{cut}…")
    }
}

/// Whether a value reads like an identifier: an integer, or a short text
/// without spaces that carries a digit (`02134`, `A-17`, a UUID).
fn id_shaped(v: &Value) -> bool {
    match v {
        Value::Number(n) => n.is_i64() || n.is_u64(),
        Value::String(s) => {
            s.len() <= 64
                && !s.chars().any(char::is_whitespace)
                && s.chars().any(|c| c.is_ascii_digit())
        }
        _ => false,
    }
}

/// What the scan learned about one column.
#[derive(Debug)]
pub struct ColumnStats {
    pub name: String,
    /// The type the format declares (or `--types` forces).
    pub declared: Option<ColumnType>,
    /// Scanned features that carry a non-null value.
    pub present: u64,
    pub kinds: Kinds,
    pub example: Option<String>,
    /// Every value so far could be a key (a non-empty text or an integer).
    keyable: bool,
    /// Every value so far reads like an identifier.
    id_shaped: bool,
    uniq: Uniq,
}

impl ColumnStats {
    fn new(name: &str, declared: Option<ColumnType>) -> Self {
        Self {
            name: name.to_string(),
            declared,
            present: 0,
            kinds: Kinds::default(),
            example: None,
            keyable: true,
            id_shaped: true,
            uniq: Uniq::default(),
        }
    }

    fn observe(&mut self, v: &Value) {
        if v.is_null() {
            return;
        }
        self.present += 1;
        self.kinds.observe(v);
        if self.example.is_none() {
            self.example = Some(example_text(v));
        }
        // The key `geo-import --key` would make of it.
        match v {
            Value::String(s) if !s.is_empty() => self.uniq.observe(s),
            Value::Number(n) if n.is_i64() || n.is_u64() => self.uniq.observe(&n.to_string()),
            _ => self.keyable = false,
        }
        if !id_shaped(v) {
            self.id_shaped = false;
        }
    }

    /// Unique and never missing across `scanned` features: a `--key`
    /// candidate.
    pub fn key_candidate(&self, scanned: u64) -> bool {
        scanned > 0 && self.keyable && self.present == scanned && self.uniq.unique()
    }

    /// The column's type as reported: the declared scalar type when the
    /// format has one, else what the values show.
    pub fn type_name(&self, csv: bool) -> &'static str {
        match self.declared {
            Some(ColumnType::Nested) | None => {
                let seen = self.kinds.type_name(csv);
                if seen == "unknown" && self.declared.is_some() {
                    "nested"
                } else {
                    seen
                }
            }
            Some(t) => t.name(),
        }
    }
}

/// Whether a column name reads like an identifier column.
pub fn id_like_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    matches!(
        lower.as_str(),
        "id" | "gid" | "fid" | "key" | "objectid" | "uuid" | "guid" | "geoid" | "code"
    ) || lower.ends_with("_id")
        || lower.ends_with("_code")
        // camelCase: siteId, parcelID.
        || (name.len() > 2
            && (name.ends_with("Id") || name.ends_with("ID"))
            && name[..name.len() - 2]
                .chars()
                .last()
                .is_some_and(|c| c.is_ascii_lowercase()))
}

/// Which key `geo-import` should use.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeyAdvice {
    /// The format's own feature id: no `--key` needed.
    Native,
    /// `--key <column>`.
    Column(String),
    /// Nothing better than the content hash.
    Hash,
}

/// The key guidance.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyReport {
    /// Every scanned feature came with an id of the format's own.
    pub native_id: bool,
    /// Those ids were all distinct.
    pub native_unique: bool,
    /// Columns that are unique and never missing in the scan.
    pub candidates: Vec<String>,
    pub advice: KeyAdvice,
    pub reason: String,
}

/// Choose the key: the native id when every feature has a distinct one;
/// else a unique column with an id-like name (`id` first); else a unique
/// column whose values read like identifiers; else the content hash.
pub fn key_report(scan: &Scan) -> KeyReport {
    let n = scan.scanned;
    let native_id = n > 0 && scan.native_ids == n;
    let native_unique = native_id && scan.native_uniq.unique();
    let candidates: Vec<&ColumnStats> =
        scan.columns.iter().filter(|c| c.key_candidate(n)).collect();
    let names: Vec<String> = candidates.iter().map(|c| c.name.clone()).collect();
    let by_name = candidates
        .iter()
        .find(|c| c.name.eq_ignore_ascii_case("id"))
        .or_else(|| candidates.iter().find(|c| id_like_name(&c.name)));
    let by_shape = candidates
        .iter()
        .find(|c| c.id_shaped && c.kinds.string > 0);
    let (advice, reason) = if native_unique {
        (
            KeyAdvice::Native,
            "the format's own feature id is present on every feature and unique".to_string(),
        )
    } else if let Some(c) = by_name {
        (
            KeyAdvice::Column(c.name.clone()),
            format!("'{}' is named like an id, unique and never empty", c.name),
        )
    } else if let Some(c) = by_shape {
        (
            KeyAdvice::Column(c.name.clone()),
            format!(
                "the values of '{}' read like identifiers, and are unique and never empty",
                c.name
            ),
        )
    } else {
        (
            KeyAdvice::Hash,
            "no native id and no unique id-like column: each feature is keyed by a hash of its \
             geometry and properties"
                .to_string(),
        )
    };
    KeyReport {
        native_id,
        native_unique,
        candidates: names,
        advice,
        reason,
    }
}

/// Everything the scan accumulated.
#[derive(Debug, Default)]
pub struct Scan {
    /// Features looked at (read, reprojected, inside `--bbox`).
    pub scanned: u64,
    /// The scan reached the end of the source.
    pub complete: bool,
    /// Records the reader could not decode.
    pub bad_records: u64,
    pub first_bad: Option<String>,
    /// Features whose coordinates the CRS could not transform.
    pub reproject_failures: u64,
    pub first_reproject_failure: Option<String>,
    pub outside_bbox: u64,
    /// Features that came with an id of the format's own.
    pub native_ids: u64,
    native_uniq: Uniq,
    /// `[minX, minY, maxX, maxY]` of the reprojected coordinates, as they
    /// came out (not range-checked: that is the CRS sanity check).
    pub extent: Option<[f64; 4]>,
    pub geometry_types: BTreeMap<&'static str, u64>,
    pub vertices_total: u64,
    pub vertices_max: u64,
    pub over_vertex_cap: u64,
    pub columns: Vec<ColumnStats>,
    index: HashMap<String, usize>,
    /// Rows encoded the way `geo-import` sends them, and their bytes.
    pub measured: u64,
    pub measured_bytes: u64,
    /// Features the convention refuses (coordinates out of range, an
    /// empty geometry): `geo-import` would skip them.
    pub unencodable: u64,
    pub first_unencodable: Option<String>,
    /// Columns whose values `geo-import` would store as JSON strings.
    json_props: BTreeSet<String>,
    /// The space the features are read into: WGS 84, or (with `--frame`)
    /// a local frame's metres.
    pub space: Space,
}

impl Scan {
    /// A scan seeded with the columns the source declares, in its order.
    pub fn new(schema: &Schema) -> Self {
        let mut scan = Self::default();
        for c in &schema.columns {
            scan.column(&c.name).declared = c.ty;
        }
        scan
    }

    fn column(&mut self, name: &str) -> &mut ColumnStats {
        let i = match self.index.get(name) {
            Some(i) => *i,
            None => {
                self.columns.push(ColumnStats::new(name, None));
                self.index.insert(name.to_string(), self.columns.len() - 1);
                self.columns.len() - 1
            }
        };
        &mut self.columns[i]
    }

    fn bad_record(&mut self, reason: String) {
        self.bad_records += 1;
        self.first_bad.get_or_insert(reason);
    }

    fn reproject_failure(&mut self, reason: String) {
        self.reproject_failures += 1;
        self.first_reproject_failure.get_or_insert(reason);
    }

    /// Take one feature: `geometry` is its geometry in WGS 84 (or, in a
    /// local frame, in the frame's metres as the file has them). With
    /// `measure`, the row `geo-import` would send is built and sized.
    pub fn observe(
        &mut self,
        mut feature: Feature,
        geometry: &Geometry<f64>,
        measure: bool,
        source_srid: Option<i64>,
    ) {
        self.scanned += 1;
        if !feature.key.is_empty() {
            self.native_ids += 1;
            self.native_uniq.observe(&feature.key);
        }
        if let Some(r) = geometry.bounding_rect() {
            let b = [r.min().x, r.min().y, r.max().x, r.max().y];
            self.extent = Some(match self.extent {
                None => b,
                Some(e) => [
                    e[0].min(b[0]),
                    e[1].min(b[1]),
                    e[2].max(b[2]),
                    e[3].max(b[3]),
                ],
            });
        }
        *self
            .geometry_types
            .entry(wkt_io::geom_type_name(geometry))
            .or_default() += 1;
        let vertices = wkt_io::vertex_count(geometry) as u64;
        self.vertices_total += vertices;
        self.vertices_max = self.vertices_max.max(vertices);
        if vertices > IMPORT_MAX_VERTICES {
            self.over_vertex_cap += 1;
        }
        // Preserve declared column order. Discover additional columns in
        // key order for a stable tie-break between candidate identifiers.
        feature.props.sort_keys();
        for (name, value) in &feature.props {
            self.column(name).observe(value);
        }
        if !measure {
            return;
        }
        match StoredGeometry::encode_in(geometry, self.space) {
            Ok(stored) => {
                let key = if feature.key.is_empty() {
                    HASH_KEY
                } else {
                    &feature.key
                };
                let props = stored_props(feature.props, &[], false, &mut self.json_props);
                let row = stored.row(key, source_srid, props, Map::new());
                self.measured += 1;
                self.measured_bytes += row_bytes(&row);
            }
            Err(e) => {
                self.unencodable += 1;
                self.first_unencodable.get_or_insert(e.to_string());
            }
        }
    }
}

/// How the source's CRS would be handled.
#[derive(Debug, Clone, PartialEq)]
pub struct CrsReport {
    /// What the file declares (`None`: nothing, or not consulted because
    /// `--srid` was given).
    pub declared: Option<String>,
    /// The CRS the coordinates are read in.
    pub used: Crs,
    /// `flag`, `file` or `assumed` (as `geo-import` reports it).
    pub source: &'static str,
    /// One sentence: the CRS and what happens to the coordinates.
    pub handling: String,
}

fn crs_name(crs: &Crs) -> String {
    match crs {
        Crs::Proj(p) => format!("a projection without an EPSG code ({p})"),
        other => other.label(),
    }
}

/// The CRS in a few words (a proj string is not repeated).
fn crs_short(crs: &Crs) -> String {
    match crs {
        Crs::Proj(_) => "the file's projection".into(),
        other => other.label(),
    }
}

fn plural(n: u64, one: &str, many: &str) -> String {
    format!("{} {}", thousands(n), if n == 1 { one } else { many })
}

/// The CRS policy of `geo-import`, in words: `--srid` wins, else what
/// the file declares, else WGS 84 is assumed.
pub fn crs_report(declared: &Option<Crs>, srid: Option<i64>) -> CrsReport {
    let action = |crs: &Crs| {
        if *crs == Crs::Wgs84 {
            "no reprojection"
        } else {
            "reprojected to WGS 84"
        }
    };
    match (srid, declared) {
        (Some(s), _) => {
            let used = Crs::from_epsg(Some(s));
            CrsReport {
                declared: None,
                handling: format!(
                    "{} (from --srid; the file's own declaration is not consulted) — {}",
                    used.label(),
                    action(&used)
                ),
                used,
                source: "flag",
            }
        }
        (None, Some(c)) => CrsReport {
            declared: Some(c.label()),
            handling: format!("{} — {}", crs_name(c), action(c)),
            used: c.clone(),
            source: "file",
        },
        (None, None) => CrsReport {
            declared: None,
            handling: "undeclared — assumed WGS 84; pass --srid if it is not".to_string(),
            used: Crs::Wgs84,
            source: "assumed",
        },
    }
}

/// How a file read into a local frame is handled: its coordinates are
/// the frame's metres and are stored as they are, whatever it declares.
pub fn frame_report(declared: &Option<Crs>, frame: &str) -> CrsReport {
    CrsReport {
        declared: declared.as_ref().map(Crs::label),
        handling: format!(
            "none — the local frame '{frame}' (from --frame): coordinates are metres from the \
             frame's origin, stored as they are"
        ),
        // Read as they are: the identity transform.
        used: Crs::Wgs84,
        source: "frame",
    }
}

/// Whether an extent lies inside lon ±180 / lat ±90.
pub fn in_wgs84_range(e: &[f64; 4]) -> bool {
    const SLACK: f64 = 1e-9;
    e.iter().all(|v| v.is_finite())
        && e[0] >= -180.0 - SLACK
        && e[2] <= 180.0 + SLACK
        && e[1] >= -90.0 - SLACK
        && e[3] <= 90.0 + SLACK
}

/// A source-CRS box in WGS 84 (its edges densified, since a projected
/// box's extremes are not at its corners). `None` when a point fails.
fn rect_to_wgs84(t: &Transformer, r: &Rect<f64>) -> Option<[f64; 4]> {
    const STEPS: usize = 8;
    let (min, max) = (r.min(), r.max());
    let mut out = [
        f64::INFINITY,
        f64::INFINITY,
        f64::NEG_INFINITY,
        f64::NEG_INFINITY,
    ];
    for i in 0..=STEPS {
        let f = i as f64 / STEPS as f64;
        let x = min.x + (max.x - min.x) * f;
        let y = min.y + (max.y - min.y) * f;
        for (px, py) in [(x, min.y), (x, max.y), (min.x, y), (max.x, y)] {
            let c = t.coord(Coord { x: px, y: py }).ok()?;
            if !c.x.is_finite() || !c.y.is_finite() {
                return None;
            }
            out = [
                out[0].min(c.x),
                out[1].min(c.y),
                out[2].max(c.x),
                out[3].max(c.y),
            ];
        }
    }
    Some(out)
}

/// How many features, and how sure.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FeatureCount {
    pub count: u64,
    pub exact: bool,
    /// `scan` (every feature was read), `metadata` (the file says so) or
    /// `sample` (the scan stopped early: at least this many).
    pub basis: &'static str,
}

/// The count: what a complete scan read; else what the file declares
/// (not under `--bbox`, which the declaration knows nothing of); else at
/// least what the sample read.
pub fn feature_count(scan: &Scan, declared: Option<u64>, clipped: bool) -> FeatureCount {
    if scan.complete {
        FeatureCount {
            count: scan.scanned,
            exact: true,
            basis: "scan",
        }
    } else if let (Some(n), false) = (declared, clipped) {
        FeatureCount {
            count: n,
            exact: true,
            basis: "metadata",
        }
    } else {
        FeatureCount {
            count: scan.scanned,
            exact: false,
            basis: "sample",
        }
    }
}

/// A label from a file or layer name, in UpperCamelCase: the words are
/// its runs of ASCII letters and digits. `Feature` when nothing is left.
pub fn camel(name: &str) -> String {
    let mut out = String::new();
    for word in name
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|w| !w.is_empty())
    {
        let mut chars = word.chars();
        if let Some(first) = chars.next() {
            out.push(first.to_ascii_uppercase());
            out.push_str(chars.as_str());
        }
    }
    if out.is_empty() {
        return "Feature".into();
    }
    if out.starts_with(|c: char| c.is_ascii_digit()) {
        out.insert_str(0, "Layer");
    }
    out
}

/// Guess a label: from the layer when the source has several, else from
/// the file stem (or the directory's name for a directory or a glob
/// whose file part is all wildcard).
pub fn guess_label(file: &str, layer: Option<&str>) -> String {
    if let Some(l) = layer {
        return camel(l);
    }
    let trimmed = file.trim_end_matches(['/', '\\']);
    let path = Path::new(trimmed);
    let stem = |p: &Path| {
        p.file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default()
    };
    let own = stem(path);
    if own.chars().any(|c| c.is_ascii_alphanumeric()) {
        return camel(&own);
    }
    camel(&path.parent().map(stem).unwrap_or_default())
}

/// The `geo-import` invocation that imports what was inspected: the
/// same reader flags, the guessed label, the advised key.
pub fn suggested_command(
    opts: &Opts,
    label: &str,
    layer: Option<&str>,
    key: Option<&str>,
    types: &str,
) -> String {
    let mut cmd = format!(
        "relate run geo-import {} --label {}",
        shell_quote(&opts.file),
        shell_quote(label)
    );
    let mut flag = |name: &str, value: Option<&str>| {
        if let Some(v) = value.filter(|v| !v.is_empty()) {
            cmd.push_str(&format!(" --{name} {}", shell_quote(v)));
        }
    };
    flag("layer", layer);
    flag("key", key);
    flag("srid", opts.srid.map(|s| s.to_string()).as_deref());
    flag("frame", opts.frame.as_deref());
    flag("wkt-column", opts.read.wkt_column.as_deref());
    flag("lon-column", opts.read.lon_column.as_deref());
    flag("lat-column", opts.read.lat_column.as_deref());
    flag("types", Some(types));
    flag("bbox", Some(&opts.bbox_text));
    cmd.push_str(" -d <store>");
    cmd
}

/// `12345678` as `12,345,678`.
pub fn thousands(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// A byte count for people.
pub fn human_bytes(n: u64) -> String {
    const UNITS: [&str; 4] = ["KiB", "MiB", "GiB", "TiB"];
    if n < 1024 {
        return format!("{n} bytes");
    }
    let mut v = n as f64 / 1024.0;
    let mut unit = 0;
    while v >= 1024.0 && unit < UNITS.len() - 1 {
        v /= 1024.0;
        unit += 1;
    }
    format!("{v:.1} {}", UNITS[unit])
}

fn round5(v: f64) -> f64 {
    (v * 1e5).round() / 1e5
}

fn extent_json(e: &[f64; 4]) -> Value {
    json!([round5(e[0]), round5(e[1]), round5(e[2]), round5(e[3])])
}

fn percent(part: u64, whole: u64) -> String {
    if whole == 0 || part == 0 {
        return "0%".into();
    }
    let p = part as f64 * 100.0 / whole as f64;
    if p < 1.0 {
        "<1%".into()
    } else if p > 99.0 && part < whole {
        ">99%".into()
    } else {
        format!("{p:.0}%")
    }
}

/// The inspection, ready to print.
#[derive(Debug, Clone, Serialize)]
pub struct Report {
    /// The one-line summary.
    pub headline: String,
    /// One fact per line.
    pub lines: Vec<String>,
    /// What the user must not miss.
    pub warnings: Vec<String>,
    /// The full structure (`details.*` in the JSON summary).
    pub details: Map<String, Value>,
}

/// A reader error as a message that names the file once.
fn source_err(file: &str, e: impl std::fmt::Display) -> String {
    let text = e.to_string();
    if text.contains(file) {
        text
    } else {
        format!("cannot read {file}: {text}")
    }
}

/// Inspect a source: open it, read what it declares, scan its first
/// features, and compose the report. Touches nothing but the file.
pub fn analyse(opts: &Opts) -> Result<Report, String> {
    let path = Path::new(&opts.file);
    let source = relate_geo_io::open(path, &opts.read).map_err(|e| source_err(&opts.file, e))?;
    let files = if is_remote(path) {
        Vec::new()
    } else {
        resolve_paths(path).unwrap_or_default()
    };
    analyse_source(opts, source, files)
}

/// The inspection itself over an already-open source: a file from
/// [`relate_geo_io::open`], or a buffer from [`relate_geo_io::open_bytes`]
/// (the wasm bridge's upload). `files` names the files the report lists
/// (empty for a buffer).
pub fn analyse_source(
    opts: &Opts,
    mut source: Box<dyn relate_geo_io::FeatureSource>,
    files: Vec<std::path::PathBuf>,
) -> Result<Report, String> {
    let schema = source.schema().map_err(|e| source_err(&opts.file, e))?;
    let crs = match &opts.frame {
        Some(frame) => frame_report(&schema.crs, frame),
        None => crs_report(&schema.crs, opts.srid),
    };
    let transformer = Transformer::new(&crs.used).map_err(|e| {
        format!(
            "{e}: geo-import cannot reproject {}; convert it to WGS 84 first, or pass --srid \
             with the EPSG code of its CRS",
            opts.file
        )
    })?;
    if let Some(bbox) = &opts.bbox {
        // The cheap pre-filter, in source coordinates; the exact test
        // runs on reprojected geometry below (as in geo-import).
        source.set_clip(transformer.rect_from_wgs84(bbox));
    }

    let mut scan = Scan::new(&schema);
    let mut rejections = Rejections::new(opts.page, schema.layer.as_deref());
    let mut row = 0u64;
    if opts.frame.is_some() {
        scan.space = Space::Planar;
    }
    {
        let mut features = source.features().map_err(|e| source_err(&opts.file, e))?;
        loop {
            let Some(item) = features.next() else {
                scan.complete = true;
                break;
            };
            if !opts.full && scan.scanned >= opts.sample {
                // There is more than the sample: the count is a floor.
                break;
            }
            row += 1;
            let mut feature = match item {
                Ok(f) => f,
                Err(e) if is_record_error(&e) => {
                    rejections.record(row, Reason::Decode);
                    scan.bad_record(e.to_string());
                    continue;
                }
                Err(e) => return Err(source_err(&opts.file, e)),
            };
            let geometry = match transformer.to_wgs84(&feature.geometry) {
                Ok(g) => g,
                Err(e) => {
                    rejections.record(row, Reason::Transform);
                    scan.reproject_failure(e.to_string());
                    continue;
                }
            };
            if let Some(clip) = &opts.bbox {
                let inside = geometry
                    .bounding_rect()
                    .is_some_and(|r| rects_intersect(&r, clip));
                if !inside {
                    scan.outside_bbox += 1;
                    continue;
                }
            }
            let measure = scan.measured + scan.unencodable < opts.sample;
            // A framed feature carries no source SRID: it was never in a CRS.
            let source_srid = match opts.frame {
                Some(_) => None,
                None => crs.used.epsg(),
            };
            // Do not replace the input or change native-id statistics.
            let key_error = opts.key.as_deref().is_some_and(|key| {
                let original = std::mem::take(&mut feature.key);
                let failed = feature.resolve_key(Some(key)).is_err();
                feature.key = original;
                failed
            });
            let fault = (opts.validate && !key_error)
                .then(|| rejections::fault(&geometry, scan.space))
                .flatten();
            let rejection = if key_error {
                Some(Reason::Key)
            } else if fault.is_some() {
                Some(Reason::Topology)
            } else if !measure
                && opts.validate
                && StoredGeometry::encode_in(&geometry, scan.space).is_err()
            {
                Some(Reason::Encode)
            } else {
                None
            };
            let previous = scan.unencodable;
            scan.observe(feature, &geometry, measure, source_srid);
            if let Some(fault) = fault {
                rejections.record_fault(row, fault);
            } else if let Some(reason) = rejection {
                rejections.record(row, reason);
            } else if scan.unencodable > previous {
                rejections.record(row, Reason::Encode);
            }
        }
    }
    let stats = source.stats();
    let declared_extent = match (&schema.extent, opts.bbox.is_some()) {
        (Some(r), false) => rect_to_wgs84(&transformer, r),
        _ => None,
    };
    let mut report = compose(opts, &schema, &files, &crs, &scan, declared_extent, &stats);
    let complete = scan.complete && (opts.validate || scan.scanned <= opts.sample);
    report
        .details
        .insert("rejections".into(), rejections.report(complete));
    if rejections.total() > 0 {
        report.lines.push(format!(
            "{} rejections in the scan. See details.rejections with --json.",
            rejections.total()
        ));
    }
    Ok(report)
}

/// Where the format keeps its CRS, for the prose.
fn crs_origin(format: &str) -> &'static str {
    match format {
        "Shapefile" => "the .prj sidecar",
        "GeoParquet" => "the file's geo metadata",
        "GeoPackage" => "gpkg_spatial_ref_sys",
        "FlatGeobuf" => "the file header",
        "GeoJSON" => "RFC 7946, or a legacy crs member",
        "GPX" => "the format: GPX is always WGS 84",
        _ => "the file",
    }
}

/// Turn what was declared and what was scanned into the report.
fn compose(
    opts: &Opts,
    schema: &Schema,
    files: &[std::path::PathBuf],
    crs: &CrsReport,
    scan: &Scan,
    declared_extent: Option<[f64; 4]>,
    stats: &ReadStats,
) -> Report {
    let csv = schema.format == "CSV";
    let n = scan.scanned;
    let mut lines: Vec<String> = Vec::new();
    let mut warnings: Vec<String> = Vec::new();
    let mut details = Map::new();
    let sample_words = match (scan.complete, n) {
        (true, 1) => "the one feature".to_string(),
        (true, _) => format!("all {} features", thousands(n)),
        (false, _) => format!("the first {}", plural(n, "feature", "features")),
    };
    let used = crs_short(&crs.used);
    // Verb agreement for a source with a single feature.
    let s = if n == 1 { "s" } else { "" };

    // Format, files, layers.
    details.insert("format".into(), json!(schema.format));
    let mut format_line = format!("format: {}", schema.format);
    if files.len() > 1 {
        let base = Path::new(opts.file.trim_end_matches(['/', '\\']));
        let names: Vec<String> = files
            .iter()
            .map(|f| {
                f.strip_prefix(base)
                    .ok()
                    .filter(|p| !p.as_os_str().is_empty())
                    .map(|p| p.display().to_string())
                    .or_else(|| f.file_name().map(|n| n.to_string_lossy().into_owned()))
                    .unwrap_or_else(|| f.display().to_string())
            })
            .collect();
        let shown: Vec<&str> = names.iter().take(FILES_SHOWN).map(String::as_str).collect();
        format_line.push_str(&format!(
            ", {} files read as one source in path order ({}{})",
            thousands(files.len() as u64),
            shown.join(", "),
            if names.len() > FILES_SHOWN {
                ", …"
            } else {
                ""
            }
        ));
        details.insert(
            "files".into(),
            json!({"count": files.len(), "first": shown}),
        );
    } else {
        details.insert(
            "files".into(),
            json!({"count": files.len().max(1), "first": [opts.file]}),
        );
    }
    lines.push(format_line);
    details.insert(
        "layers".into(),
        json!({"all": schema.layers, "selected": schema.layer}),
    );
    if !schema.layers.is_empty() {
        let listed: Vec<String> = schema
            .layers
            .iter()
            .map(|l| {
                if schema.layer.as_deref() == Some(l.as_str()) {
                    format!("{l} (inspected)")
                } else {
                    l.clone()
                }
            })
            .collect();
        lines.push(format!(
            "layers: {}{}",
            listed.join(", "),
            if schema.layers.len() > 1 {
                " — one layer per import; pick another with --layer"
            } else {
                ""
            }
        ));
    }

    // CRS, and whether the coordinates agree with it.
    // A local frame has no range to be inside: only an unstorable
    // geometry (an empty one, a non-finite coordinate) fails the check.
    let framed = opts.frame.is_some();
    let in_range = |e: &[f64; 4]| framed || in_wgs84_range(e);
    let scan_in_range = scan.extent.as_ref().is_none_or(in_range);
    let declared_in_range = declared_extent.as_ref().is_none_or(in_range);
    let plausible =
        scan_in_range && declared_in_range && scan.reproject_failures == 0 && scan.unencodable == 0;
    let mut crs_line = format!("CRS: {}", crs.handling);
    if crs.source == "file" {
        crs_line.push_str(&format!(" (declared by {})", crs_origin(schema.format)));
    }
    lines.push(crs_line);
    let mut crs_note: Option<String> = None;
    // GeoJSON "declares" WGS 84 by its standard alone; only a real
    // projection is worth a word (as in geo-import).
    let declares_other = schema.crs.as_ref().is_some_and(|c| *c != Crs::Wgs84);
    if let (Some(frame), Some(declared), true) = (&opts.frame, &crs.declared, declares_other) {
        let text = format!(
            "the file declares {declared}; --frame {frame} stores its coordinates as they are, \
             without reprojecting them"
        );
        lines.push(format!("CRS note: {text}"));
        warnings.push(text);
    }
    if n == 0 {
        lines.push("CRS check: no feature was read, so the coordinates were not checked".into());
    } else if plausible && framed {
        lines.push(format!(
            "CRS check: none to make — {sample_words} {} read as metres in the frame, which has \
             no range to be outside",
            if n == 1 { "is" } else { "are" }
        ));
    } else if plausible {
        lines.push(format!(
            "CRS check: {sample_words} land{s} inside lon ±180 / lat ±90 once read as {used}"
        ));
    } else {
        let mut why = match scan.extent.filter(|e| !in_range(e)) {
            Some(e) => format!(
                "read as {used}, {sample_words} span{s} x {} to {} and y {} to {}, outside lon \
                 ±180 / lat ±90",
                round5(e[0]),
                round5(e[2]),
                round5(e[1]),
                round5(e[3])
            ),
            None if scan.reproject_failures > 0 => format!(
                "{} of {sample_words} could not be transformed from {used} ({})",
                thousands(scan.reproject_failures),
                scan.first_reproject_failure.as_deref().unwrap_or("?")
            ),
            None if !declared_in_range => format!(
                "the extent the file declares falls outside lon ±180 / lat ±90 once read as {used}"
            ),
            None => format!(
                "{} of the features measured cannot be stored ({})",
                thousands(scan.unencodable),
                scan.first_unencodable.as_deref().unwrap_or("?")
            ),
        };
        why.push_str(match crs.source {
            "assumed" => {
                ": the coordinates do not look like WGS 84 — the file is in another CRS; pass \
                 --srid <EPSG code>, or --frame <key> if they are metres from a local origin (a \
                 floor plan, a robot's map)"
            }
            "frame" => "",
            "flag" => ": the coordinates do not look like the CRS --srid names",
            // A GeoJSON floor plan: WGS 84 by the standard, metres in fact.
            _ if crs.used == Crs::Wgs84 => {
                ": the coordinates do not look like the CRS the file declares; pass --srid \
                 <EPSG code> to override it, or --frame <key> if they are metres from a local \
                 origin (a floor plan, a robot's map)"
            }
            _ => {
                ": the coordinates do not look like the CRS the file declares; pass --srid \
                 <EPSG code> to override it"
            }
        });
        lines.push(format!("CRS check FAILED: {why}"));
        warnings.push(format!("CRS check failed: {why}"));
        crs_note = Some(why);
    }
    details.insert(
        "crs".into(),
        json!({
            "declared": crs.declared,
            "used": crs.used.label(),
            "epsg": crs.used.epsg(),
            "source": crs.source,
            "handling": crs.handling,
            "reprojected": crs.used != Crs::Wgs84,
            "frame": opts.frame,
            "plausible": if n == 0 { Value::Null } else { json!(plausible) },
            "note": crs_note,
        }),
    );

    // Feature count.
    let count = feature_count(scan, schema.feature_count, opts.bbox.is_some());
    let count_words = match count.basis {
        "scan" => format!("{} (exact: every feature was read)", thousands(count.count)),
        "metadata" => format!(
            "{} (exact: declared by the file; {} scanned)",
            thousands(count.count),
            thousands(n)
        ),
        _ => format!(
            "at least {} (the scan stopped at --sample {}; --full counts them all)",
            thousands(count.count),
            opts.sample
        ),
    };
    let mut count_line = format!("features: {count_words}");
    if opts.bbox.is_some() {
        count_line.push_str(&format!(
            "; inside --bbox {} ({} read outside it)",
            opts.bbox_text,
            thousands(scan.outside_bbox)
        ));
    }
    lines.push(count_line);
    if scan.bad_records > 0 {
        let text = format!(
            "{} could not be read and would be skipped by geo-import (first: {})",
            plural(scan.bad_records, "record", "records"),
            scan.first_bad.as_deref().unwrap_or("?")
        );
        lines.push(format!("unreadable: {text}"));
        warnings.push(text);
    }
    if stats.rows_without_geometry > 0 {
        lines.push(format!(
            "without geometry: {} no geometry and would not be imported",
            plural(stats.rows_without_geometry, "row has", "rows have")
        ));
    }
    details.insert(
        "features".into(),
        json!({
            "count": count.count,
            "exact": count.exact,
            "basis": count.basis,
            "declared": schema.feature_count,
            "scanned": n,
            "scanComplete": scan.complete,
            "badRecords": scan.bad_records,
            "withoutGeometry": stats.rows_without_geometry,
            "outsideBbox": scan.outside_bbox,
            "unencodable": scan.unencodable,
        }),
    );

    // Extent in WGS 84.
    let (extent, extent_basis) = if scan.complete || declared_extent.is_none() {
        (scan.extent, if scan.complete { "scan" } else { "sample" })
    } else {
        (declared_extent, "metadata")
    };
    let shown_extent = extent.filter(in_range);
    let finite = |e: &[f64; 4]| e.iter().all(|v| v.is_finite());
    match (&shown_extent, &extent) {
        (Some(e), _) if framed && finite(e) => lines.push(format!(
            "extent (the frame's metres): {} — {:.1} m by {:.1} m, {}",
            extent_json(e),
            e[2] - e[0],
            e[3] - e[1],
            match extent_basis {
                "scan" => "of every feature",
                "metadata" => "declared by the file",
                _ => "of the features scanned only",
            }
        )),
        (Some(e), _) => lines.push(format!(
            "extent (WGS 84): {} — {}",
            extent_json(e),
            match (extent_basis, crs.used == Crs::Wgs84) {
                ("scan", _) => "of every feature",
                ("metadata", true) => "declared by the file",
                ("metadata", false) => "declared by the file, reprojected",
                _ => "of the features scanned only",
            }
        )),
        (None, Some(_)) => lines.push(
            "extent (WGS 84): not known — the coordinates are out of range (see the CRS check)"
                .into(),
        ),
        (None, None) => lines.push("extent (WGS 84): not known — no feature was read".into()),
    }
    details.insert(
        "extent".into(),
        shown_extent
            .as_ref()
            .map(extent_json)
            .unwrap_or(Value::Null),
    );
    details.insert("extentBasis".into(), json!(extent_basis));

    // Geometry types.
    let mut types: Vec<(&str, u64)> = scan.geometry_types.iter().map(|(k, v)| (*k, *v)).collect();
    types.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
    if !types.is_empty() {
        let listed: Vec<String> = types
            .iter()
            .map(|(t, c)| format!("{} {t}", thousands(*c)))
            .collect();
        lines.push(format!(
            "geometry types (in {sample_words}): {}",
            listed.join(", ")
        ));
    }
    details.insert(
        "geometryTypes".into(),
        Value::Array(
            types
                .iter()
                .map(|(t, c)| json!({"geomType": t, "features": c}))
                .collect(),
        ),
    );

    // Columns.
    let key = key_report(scan);
    let mut columns_out: Vec<Value> = Vec::new();
    let mut column_lines: Vec<String> = Vec::new();
    let mut reserved: Vec<&str> = Vec::new();
    let mut type_hints: Vec<String> = Vec::new();
    for c in &scan.columns {
        let ty = c.type_name(csv);
        let nested = c.kinds.nested() > 0 || (c.present == 0 && ty == "nested");
        let is_reserved = is_reserved_prop(&c.name);
        let candidate = c.key_candidate(n);
        // A CSV column of text and numbers (codes, some with leading
        // zeros) should be read as text throughout.
        let hint = csv && c.declared.is_none() && c.kinds.text_and_numbers();
        if hint {
            type_hints.push(format!("{}:string", c.name));
        }
        if is_reserved {
            reserved.push(&c.name);
        }
        let mut line = format!("column {}: {ty}", c.name);
        if n > 0 {
            line.push_str(&format!(", {} null", percent(n - c.present.min(n), n)));
        }
        if let Some(e) = &c.example {
            line.push_str(&format!(", e.g. {e}"));
        }
        if candidate {
            line.push_str("; unique");
        }
        if hint {
            line.push_str(&format!(
                "; some values read as numbers and some as text (leading zeros?): \
                 --types {}:string keeps them all text",
                c.name
            ));
        }
        if nested {
            line.push_str(if c.kinds.object > 0 {
                "; nested: geo-import stores it as a JSON string, or lifts its fields to \
                 <column>_<field> properties with --flatten"
            } else {
                "; nested: geo-import stores it as a JSON string"
            });
        }
        if is_reserved {
            line.push_str(&format!(
                "; a convention name: geo-import stores it as src_{}",
                c.name
            ));
        }
        column_lines.push(line);
        columns_out.push(json!({
            "name": c.name,
            "type": ty,
            "declaredType": c.declared.map(ColumnType::name),
            "present": c.present,
            "nullRate": if n == 0 { Value::Null } else {
                json!(((n - c.present.min(n)) as f64 / n as f64 * 1e4).round() / 1e4)
            },
            "example": c.example,
            "nested": nested,
            "flattenable": c.kinds.object > 0,
            "reserved": is_reserved,
            "storedAs": if is_reserved { format!("src_{}", c.name) } else { c.name.clone() },
            "unique": candidate,
            "typesHint": if hint { json!(format!("{}:string", c.name)) } else { Value::Null },
        }));
    }
    let n_columns = scan.columns.len();
    lines.push(format!(
        "columns: {n_columns}{}",
        if n_columns == 0 || n == 0 {
            String::new()
        } else {
            format!(" (null rates and examples from {sample_words})")
        }
    ));
    let hidden = column_lines.len().saturating_sub(COLUMN_LINES);
    lines.extend(column_lines.into_iter().take(COLUMN_LINES));
    if hidden > 0 {
        lines.push(format!(
            "… and {hidden} more columns (--json lists them all)"
        ));
    }
    if !reserved.is_empty() {
        warnings.push(format!(
            "{} {} and will be stored as {}",
            reserved.join(", "),
            if reserved.len() == 1 {
                "is a convention name"
            } else {
                "are convention names"
            },
            reserved
                .iter()
                .map(|r| format!("src_{r}"))
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    details.insert("columns".into(), Value::Array(columns_out));

    // Key guidance.
    let scope = if scan.complete {
        String::new()
    } else {
        format!(" in {sample_words}")
    };
    let others = |skip: Option<&str>| {
        let rest: Vec<&str> = key
            .candidates
            .iter()
            .map(String::as_str)
            .filter(|c| Some(*c) != skip)
            .collect();
        if rest.is_empty() {
            String::new()
        } else {
            format!("; other unique columns{scope}: {}", rest.join(", "))
        }
    };
    let (key_flag, key_line) = match &key.advice {
        KeyAdvice::Native => (
            None,
            format!(
                "key: the format's own feature id — on every feature and unique{scope}; \
                 geo-import uses it without --key{}",
                others(None)
            ),
        ),
        KeyAdvice::Column(c) => (
            Some(c.as_str()),
            format!("key: --key {c} — {}{scope}{}", key.reason, others(Some(c))),
        ),
        KeyAdvice::Hash => (
            None,
            format!(
                "key: no id of the format's own and no id-like unique column — geo-import keys \
                 each feature by a hash of its geometry and properties{}",
                others(None)
            ),
        ),
    };
    lines.push(key_line);
    if key.native_id && !key.native_unique {
        let text = "the format's own feature ids repeat: features sharing an id would merge \
                    into one node — pass --key with a unique column"
            .to_string();
        lines.push(format!("key warning: {text}"));
        warnings.push(text);
    }
    details.insert(
        "key".into(),
        json!({
            "nativeId": key.native_id,
            "nativeIdUnique": key.native_unique,
            "candidates": key.candidates,
            "use": match &key.advice {
                KeyAdvice::Native => "native",
                KeyAdvice::Column(_) => "column",
                KeyAdvice::Hash => "hash",
            },
            "recommended": key_flag,
            "reason": key.reason,
            "uniquenessCheckedOn": n,
        }),
    );

    // Size guidance.
    let avg_vertices = if n == 0 {
        0.0
    } else {
        scan.vertices_total as f64 / n as f64
    };
    let bytes_per_row = scan.measured_bytes.checked_div(scan.measured);
    let total_bytes = bytes_per_row.map(|b| b * count.count);
    let mut size_line = format!(
        "size: {avg_vertices:.1} vertices per feature on average, at most {}",
        thousands(scan.vertices_max)
    );
    if let (Some(b), Some(t)) = (bytes_per_row, total_bytes) {
        size_line.push_str(&format!(
            "; about {} bytes per row as geo-import sends it (measured on {}); {}{} on the wire \
             for the {}",
            thousands(b),
            plural(scan.measured, "row", "rows"),
            if count.exact { "about " } else { "at least " },
            human_bytes(t),
            plural(count.count, "feature", "features"),
        ));
    }
    size_line.push_str("; how much the store grows is not estimated");
    lines.push(size_line);
    if scan.over_vertex_cap > 0 {
        let text = format!(
            "{} more than {} vertices (geo-import's default --max-vertices): such a feature is \
             simplified to fit, or skipped if it cannot be; raise --max-vertices to keep it whole",
            plural(scan.over_vertex_cap, "feature has", "features have"),
            thousands(IMPORT_MAX_VERTICES)
        );
        lines.push(format!("size warning: {text}"));
        warnings.push(text);
    }
    details.insert(
        "size".into(),
        json!({
            "avgVertices": (avg_vertices * 10.0).round() / 10.0,
            "maxVertices": scan.vertices_max,
            "overVertexCap": scan.over_vertex_cap,
            "vertexCap": IMPORT_MAX_VERTICES,
            "bytesPerRow": bytes_per_row,
            "rowsMeasured": scan.measured,
            "estimatedWireBytes": total_bytes,
            "estimatedWireBytesIsFloor": !count.exact,
            "storeGrowth": Value::Null,
        }),
    );

    // The command.
    let layer_flag = if schema.layers.len() > 1 || opts.read.layer.is_some() {
        schema.layer.as_deref().or(opts.read.layer.as_deref())
    } else {
        None
    };
    let label = guess_label(&opts.file, layer_flag);
    let mut types_flag: Vec<String> = Vec::new();
    if !opts.types_text.is_empty() {
        types_flag.push(opts.types_text.clone());
    }
    types_flag.extend(type_hints);
    let command = suggested_command(opts, &label, layer_flag, key_flag, &types_flag.join(","));
    lines.push(format!("import with: {command}"));
    details.insert("suggestedCommand".into(), json!(command));
    details.insert("suggestedLabel".into(), json!(label));
    details.insert("reader".into(), stats.to_json());

    let crs_words = match crs.source {
        "assumed" => "CRS undeclared (WGS 84 assumed)".to_string(),
        "frame" => format!(
            "local frame '{}' (metres)",
            opts.frame.as_deref().unwrap_or_default()
        ),
        _ => match &crs.used {
            Crs::Proj(_) => "a projection without an EPSG code".to_string(),
            other => other.label(),
        },
    };
    let headline = format!(
        "{}, {} ({}), {crs_words}, {}, extent {}",
        schema.format,
        plural(count.count, "feature", "features"),
        if count.exact { "exact" } else { "at least" },
        plural(n_columns as u64, "column", "columns"),
        shown_extent
            .as_ref()
            .map(|e| extent_json(e).to_string())
            .unwrap_or_else(|| "unknown".into()),
    );
    Report {
        headline,
        lines,
        warnings,
        details,
    }
}

/// One inspection over the session. The session is used only to report:
/// nothing is read from or written to the store.
pub fn inspect<S: Session>(session: &mut S, envelope: Envelope) -> Result<(), String> {
    session.run().read_only = true;
    let opts = envelope.opts()?;
    session.run().source = opts.file.clone();
    let report = analyse(&opts)?;
    for w in &report.warnings {
        session.run().warn(w.clone());
    }
    for (name, value) in report.details {
        session.run().detail(&name, value);
    }
    // The host prints the headline on one line and each "starter" on its
    // own, so the facts ride there. Under --json the summary object is
    // the whole output: it already carries every fact in `details`.
    let lines: &[String] = if envelope.json { &[] } else { &report.lines };
    session
        .finish(&report.headline, lines)
        .map_err(String::from)
}

#[cfg(test)]
mod tests {
    use super::*;
    use relate_geo::wkt_io::parse;

    fn fixture(name: &str) -> String {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures")
            .join(name)
            .display()
            .to_string()
    }

    fn opts(file: &str, extra: Value) -> Opts {
        let mut v = json!({"FILE": file});
        for (k, val) in extra.as_object().unwrap() {
            v[k] = val.clone();
        }
        serde_json::from_value::<Envelope>(v)
            .unwrap()
            .opts()
            .unwrap()
    }

    fn column<'a>(report: &'a Report, name: &str) -> &'a Value {
        report.details["columns"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["name"] == name)
            .unwrap_or_else(|| panic!("no column {name}"))
    }

    #[test]
    fn the_manifest_and_the_envelope_agree() {
        relate_geo_child::testing::assert_manifest_matches_envelope::<Envelope>(include_str!(
            "../package/extension.json"
        ));
    }

    /// The vertex cap this package warns about is geo-import's default.
    #[test]
    fn the_vertex_cap_is_geo_imports_default() {
        let manifest: Value =
            serde_json::from_str(include_str!("../../geo-import/package/extension.json")).unwrap();
        let cap = manifest["flags"]
            .as_array()
            .unwrap()
            .iter()
            .find(|f| f["name"] == "max-vertices")
            .expect("geo-import declares --max-vertices");
        assert_eq!(cap["default"], json!(IMPORT_MAX_VERTICES));
    }

    /// Every reader flag this package passes through is a geo-import
    /// flag of the same name, so the suggested command is always valid.
    #[test]
    fn the_reader_flags_are_geo_imports() {
        let theirs: Value =
            serde_json::from_str(include_str!("../../geo-import/package/extension.json")).unwrap();
        let has = |name: &str| {
            theirs["flags"]
                .as_array()
                .unwrap()
                .iter()
                .any(|f| f["name"] == name)
        };
        for flag in [
            "label",
            "layer",
            "key",
            "srid",
            "wkt-column",
            "lon-column",
            "lat-column",
            "types",
            "bbox",
        ] {
            assert!(has(flag), "geo-import has no --{flag}");
        }
    }

    #[test]
    fn defaults_and_refusals() {
        let e: Envelope = serde_json::from_value(json!({})).unwrap();
        assert_eq!(e.sample, 10_000);
        assert!(e.opts().unwrap_err().contains("FILE"));
        let bad = |extra: Value| {
            let mut v = json!({"FILE": "x.csv"});
            for (k, val) in extra.as_object().unwrap() {
                v[k] = val.clone();
            }
            serde_json::from_value::<Envelope>(v)
                .unwrap()
                .opts()
                .unwrap_err()
        };
        assert!(bad(json!({"sample": 0})).contains("--sample"));
        assert!(bad(json!({"srid": -5})).contains("--srid"));
        assert!(bad(json!({"bbox": "1,2"})).contains("--bbox"));
        assert!(bad(json!({"types": "zip"})).contains("--types"));
        let o = opts(
            "x.csv",
            json!({"srid": 32610, "lon-column": "x", "lat-column": "y", "types": "zip:string"}),
        );
        assert_eq!(o.read.assume_crs, Some(Crs::Epsg(32610)));
        assert_eq!(o.read.lon_column.as_deref(), Some("x"));
        assert_eq!(o.read.types.len(), 1);
    }

    fn kinds(values: &[Value]) -> Kinds {
        let mut k = Kinds::default();
        for v in values {
            k.observe(v);
        }
        k
    }

    #[test]
    fn types_are_inferred_from_the_values() {
        let t = |values: &[Value]| kinds(values).type_name(false);
        assert_eq!(t(&[json!("a"), json!("b")]), "string");
        assert_eq!(t(&[json!(1), json!(2)]), "int");
        assert_eq!(t(&[json!(1.5)]), "float");
        assert_eq!(t(&[json!(1), json!(2.5)]), "float", "ints widen to float");
        assert_eq!(t(&[json!(true), json!(false)]), "bool");
        assert_eq!(t(&[json!(["a", "b"])]), "list");
        assert_eq!(t(&[json!({"primary": "x"})]), "nested");
        assert_eq!(t(&[json!([{"a": 1}])]), "nested");
        assert_eq!(
            t(&[json!([1, "x"])]),
            "nested",
            "a mixed list is not storable"
        );
        assert_eq!(t(&[json!(null), json!(null)]), "unknown");
        assert_eq!(t(&[json!(null), json!(7)]), "int", "nulls are not values");
        assert_eq!(t(&[json!("a"), json!(true)]), "mixed");
        assert_eq!(t(&[json!("a"), json!({"b": 1})]), "mixed");
        // Text beside numbers: a mixed column, except in CSV, where the
        // reader made numbers of the cells that looked like them.
        let codes = [json!("02134"), json!(97204), json!("007")];
        assert_eq!(kinds(&codes).type_name(false), "mixed");
        assert_eq!(kinds(&codes).type_name(true), "string");
        assert!(kinds(&codes).text_and_numbers());
        assert!(!kinds(&[json!(1), json!(2)]).text_and_numbers());
    }

    #[test]
    fn a_declared_scalar_type_wins_and_a_declared_nested_one_is_looked_into() {
        let mut c = ColumnStats::new("pop", Some(ColumnType::Int));
        c.observe(&json!("12"));
        assert_eq!(c.type_name(false), "int");
        let mut c = ColumnStats::new("tags", Some(ColumnType::Nested));
        assert_eq!(c.type_name(false), "nested", "nothing seen yet");
        c.observe(&json!(["a", "b"]));
        assert_eq!(
            c.type_name(false),
            "list",
            "a flat list is stored as a list"
        );
        let mut c = ColumnStats::new("names", Some(ColumnType::Nested));
        c.observe(&json!({"primary": "x"}));
        assert_eq!(c.type_name(false), "nested");
    }

    #[test]
    fn examples_are_cut() {
        assert_eq!(example_text(&json!("short")), "short");
        assert_eq!(example_text(&json!(42)), "42");
        assert_eq!(example_text(&json!({"a": 1})), "{\"a\":1}");
        let long = example_text(&json!("x".repeat(200)));
        assert_eq!(long.chars().count(), EXAMPLE_CHARS + 1);
        assert!(long.ends_with('…'));
        // Cut on characters, not bytes.
        let wide = example_text(&json!("é".repeat(100)));
        assert_eq!(wide.chars().count(), EXAMPLE_CHARS + 1);
    }

    fn scan_of(features: Vec<Feature>) -> Scan {
        let mut scan = Scan::default();
        for f in features {
            let g = f.geometry.clone();
            scan.observe(f, &g, true, Some(4326));
        }
        scan.complete = true;
        scan
    }

    fn feat(key: &str, wkt: &str, props: Value) -> Feature {
        Feature {
            key: key.into(),
            geometry: parse(wkt).unwrap(),
            props: props.as_object().cloned().unwrap_or_default(),
        }
    }

    #[test]
    fn key_candidates_are_unique_and_never_missing() {
        let scan = scan_of(vec![
            feat(
                "",
                "POINT(1 1)",
                json!({"site_id": 10, "name": "a", "kind": "x", "opt": "p", "ratio": 0.5, "blank": "q"}),
            ),
            feat(
                "",
                "POINT(1 2)",
                json!({"site_id": 20, "name": "b", "kind": "x", "ratio": 1.5, "blank": ""}),
            ),
            feat(
                "",
                "POINT(1 3)",
                json!({"site_id": 30, "name": "c", "kind": "y", "opt": "r", "ratio": 2.5, "blank": "s"}),
            ),
        ]);
        let cand = |name: &str| {
            scan.columns
                .iter()
                .find(|c| c.name == name)
                .unwrap()
                .key_candidate(scan.scanned)
        };
        assert!(cand("site_id"));
        assert!(cand("name"));
        assert!(!cand("kind"), "repeats");
        assert!(!cand("opt"), "missing on one feature");
        assert!(!cand("ratio"), "a float is not a key");
        assert!(!cand("blank"), "an empty value cannot be a key");
        let k = key_report(&scan);
        assert!(!k.native_id);
        assert_eq!(k.candidates, ["name", "site_id"]);
        assert_eq!(k.advice, KeyAdvice::Column("site_id".into()));
        assert!(k.reason.contains("named like an id"), "{}", k.reason);
    }

    #[test]
    fn the_key_advice_prefers_native_ids_then_names_then_shapes_then_the_hash() {
        // A native id on every feature, unique.
        let scan = scan_of(vec![
            feat("b1", "POINT(1 1)", json!({"id": 1})),
            feat("b2", "POINT(1 2)", json!({"id": 2})),
        ]);
        let k = key_report(&scan);
        assert!(k.native_id && k.native_unique);
        assert_eq!(k.advice, KeyAdvice::Native);
        // Native ids that repeat are not advised; the id column is.
        let scan = scan_of(vec![
            feat("same", "POINT(1 1)", json!({"id": 1, "gid": 5})),
            feat("same", "POINT(1 2)", json!({"id": 2, "gid": 6})),
        ]);
        let k = key_report(&scan);
        assert!(k.native_id && !k.native_unique);
        assert_eq!(
            k.advice,
            KeyAdvice::Column("id".into()),
            "`id` before `gid`"
        );
        // No id-like name: identifier-shaped text wins over prose and
        // over plain numbers.
        let scan = scan_of(vec![
            feat(
                "",
                "POINT(1 1)",
                json!({"zip": "02134", "name": "Allston", "pop": 21000}),
            ),
            feat(
                "",
                "POINT(1 2)",
                json!({"zip": 97204, "name": "Portland Downtown", "pop": 1100}),
            ),
        ]);
        let k = key_report(&scan);
        assert_eq!(k.candidates, ["name", "pop", "zip"]);
        assert_eq!(k.advice, KeyAdvice::Column("zip".into()));
        assert!(k.reason.contains("read like identifiers"), "{}", k.reason);
        // Nothing id-like: the content hash.
        let scan = scan_of(vec![
            feat("", "POINT(1 1)", json!({"name": "Allston", "pop": 21000})),
            feat(
                "",
                "POINT(1 2)",
                json!({"name": "Portland Downtown", "pop": 1100}),
            ),
        ]);
        let k = key_report(&scan);
        assert_eq!(k.advice, KeyAdvice::Hash);
        assert_eq!(k.candidates, ["name", "pop"]);
        // Nothing scanned: nothing claimed.
        let k = key_report(&Scan::default());
        assert!(!k.native_id && k.candidates.is_empty());
        assert_eq!(k.advice, KeyAdvice::Hash);
    }

    #[test]
    fn id_like_names() {
        for yes in [
            "id",
            "ID",
            "gid",
            "FID",
            "OBJECTID",
            "key",
            "site_id",
            "OSM_ID",
            "siteId",
            "parcelID",
            "uuid",
            "zone_code",
        ] {
            assert!(id_like_name(yes), "{yes}");
        }
        for no in [
            "name", "width", "GRID", "paid", "valid", "kind", "idea", "Id2",
        ] {
            assert!(!id_like_name(no), "{no}");
        }
    }

    #[test]
    fn labels_are_guessed_from_the_file_stem() {
        let g = |f: &str| guess_label(f, None);
        assert_eq!(
            g("fixtures/downtown-buildings.geojson"),
            "DowntownBuildings"
        );
        assert_eq!(g("places.parquet"), "Places");
        assert_eq!(g("/data/tl_2023_us_county.shp"), "Tl2023UsCounty");
        assert_eq!(g("my data/Tax Lots.gpkg"), "TaxLots");
        assert_eq!(g("camelCase.csv"), "CamelCase");
        assert_eq!(g("2020-census.csv"), "Layer2020Census");
        // A directory, and a glob whose file part is only wildcards.
        assert_eq!(g("./transportation/"), "Transportation");
        assert_eq!(g("extract/segments/*.parquet"), "Segments");
        assert_eq!(g("parts/part-*.parquet"), "Part");
        assert_eq!(g("s3://bucket/release/theme=places/"), "ThemePlaces");
        assert_eq!(g("___.csv"), "Feature");
        // A layer names the label when the source has several.
        assert_eq!(guess_label("sites.gpkg", Some("sites_utm")), "SitesUtm");
        // Every guess is a valid label.
        for f in ["a b.csv", "é.csv", "9.csv", "x-1.y.geojson"] {
            assert!(relate_geo_child::ident(&g(f)).is_ok(), "{f} -> {}", g(f));
        }
    }

    #[test]
    fn the_crs_wording() {
        let r = crs_report(&Some(Crs::Wgs84), None);
        assert_eq!(r.handling, "EPSG:4326 — no reprojection");
        assert_eq!(
            (r.source, r.declared.as_deref()),
            ("file", Some("EPSG:4326"))
        );
        let r = crs_report(&Some(Crs::Epsg(26910)), None);
        assert_eq!(r.handling, "EPSG:26910 — reprojected to WGS 84");
        assert_eq!(r.used, Crs::Epsg(26910));
        let r = crs_report(&None, None);
        assert_eq!(
            r.handling,
            "undeclared — assumed WGS 84; pass --srid if it is not"
        );
        assert_eq!((r.source, r.used.clone()), ("assumed", Crs::Wgs84));
        assert_eq!(r.declared, None);
        // --srid wins over whatever the file says.
        let r = crs_report(&Some(Crs::Epsg(32610)), Some(2913));
        assert!(
            r.handling.starts_with("EPSG:2913 (from --srid"),
            "{}",
            r.handling
        );
        assert!(r.handling.ends_with("reprojected to WGS 84"));
        assert_eq!((r.source, r.used.clone()), ("flag", Crs::Epsg(2913)));
        let r = crs_report(&None, Some(4326));
        assert!(r.handling.ends_with("no reprojection"), "{}", r.handling);
        // A .prj without an authority code.
        let r = crs_report(&Some(Crs::Proj("+proj=utm +zone=10".into())), None);
        assert!(
            r.handling
                .starts_with("a projection without an EPSG code (+proj=utm +zone=10)"),
            "{}",
            r.handling
        );
        assert!(r.handling.ends_with("reprojected to WGS 84"));
    }

    #[test]
    fn the_range_check() {
        assert!(in_wgs84_range(&[-180.0, -90.0, 180.0, 90.0]));
        assert!(in_wgs84_range(&[-122.7, 45.5, -122.6, 45.6]));
        assert!(!in_wgs84_range(&[
            525_000.0,
            5_040_000.0,
            526_000.0,
            5_041_000.0
        ]));
        assert!(!in_wgs84_range(&[-122.7, 45.5, -122.6, 2608.0]));
        assert!(!in_wgs84_range(&[f64::NAN, 0.0, 1.0, 1.0]));
    }

    #[test]
    fn the_count_says_how_sure_it_is() {
        let mut scan = Scan {
            scanned: 4,
            complete: true,
            ..Scan::default()
        };
        // A complete scan is exact, whatever the file declares.
        let c = feature_count(&scan, Some(5), false);
        assert_eq!((c.count, c.exact, c.basis), (4, true, "scan"));
        scan.complete = false;
        let c = feature_count(&scan, Some(19_689), false);
        assert_eq!((c.count, c.exact, c.basis), (19_689, true, "metadata"));
        // Under --bbox the declared total is not the answer.
        let c = feature_count(&scan, Some(19_689), true);
        assert_eq!((c.count, c.exact, c.basis), (4, false, "sample"));
        let c = feature_count(&scan, None, false);
        assert_eq!((c.count, c.exact, c.basis), (4, false, "sample"));
    }

    #[test]
    fn the_suggested_command_repeats_the_reader_flags() {
        let o = opts("fixtures/downtown-buildings.geojson", json!({}));
        assert_eq!(
            suggested_command(&o, "DowntownBuildings", None, None, ""),
            "relate run geo-import fixtures/downtown-buildings.geojson --label DowntownBuildings \
             -d <store>"
        );
        let o = opts(
            "my data/points.csv",
            json!({
                "srid": 2913, "lon-column": "x coord", "lat-column": "y", "types": "zip:string",
                "bbox": "-123,45,-122,46", "sample": 50, "full": true
            }),
        );
        assert_eq!(
            suggested_command(&o, "Points", None, Some("zip"), "zip:string,fips:string"),
            "relate run geo-import 'my data/points.csv' --label Points --key zip --srid 2913 \
             --lon-column 'x coord' --lat-column y --types zip:string,fips:string \
             --bbox -123,45,-122,46 -d <store>"
        );
        let o = opts("sites.gpkg", json!({"layer": "sites_utm"}));
        assert_eq!(
            suggested_command(&o, "SitesUtm", Some("sites_utm"), None, ""),
            "relate run geo-import sites.gpkg --label SitesUtm --layer sites_utm -d <store>"
        );
    }

    #[test]
    fn numbers_for_people() {
        assert_eq!(thousands(0), "0");
        assert_eq!(thousands(999), "999");
        assert_eq!(thousands(1000), "1,000");
        assert_eq!(thousands(19_689), "19,689");
        assert_eq!(thousands(1_234_567), "1,234,567");
        assert_eq!(human_bytes(512), "512 bytes");
        assert_eq!(human_bytes(2048), "2.0 KiB");
        assert_eq!(human_bytes(8 * 1024 * 1024 + 512 * 1024), "8.5 MiB");
        assert_eq!(percent(0, 10), "0%");
        assert_eq!(percent(1, 4), "25%");
        assert_eq!(percent(1, 1000), "<1%");
        assert_eq!(percent(999, 1000), ">99%");
        assert_eq!(percent(10, 10), "100%");
    }

    #[test]
    fn a_geojson_file_is_described() {
        let r = analyse(&opts(&fixture("downtown-buildings.geojson"), json!({}))).unwrap();
        assert!(
            r.headline
                .starts_with("GeoJSON, 4 features (exact), EPSG:4326, 2 columns, extent ["),
            "{}",
            r.headline
        );
        let d = &r.details;
        assert_eq!(d["format"], "GeoJSON");
        assert_eq!(d["features"]["count"], 4);
        assert_eq!(d["features"]["exact"], true);
        assert_eq!(d["features"]["basis"], "scan");
        assert_eq!(d["extent"], json!([-122.679, 45.517, -122.676, 45.52]));
        assert_eq!(
            d["geometryTypes"],
            json!([{"geomType": "Polygon", "features": 4}])
        );
        assert_eq!(d["crs"]["plausible"], true);
        assert_eq!(d["crs"]["reprojected"], false);
        assert_eq!(column(&r, "floors")["type"], "int");
        assert_eq!(column(&r, "floors")["nullRate"], json!(0.0));
        assert_eq!(column(&r, "name")["example"], "Pioneer Tower");
        assert_eq!(d["key"]["use"], "native");
        assert_eq!(d["key"]["recommended"], Value::Null);
        assert_eq!(d["size"]["maxVertices"], 5);
        assert_eq!(d["size"]["rowsMeasured"], 4);
        assert!(d["size"]["bytesPerRow"].as_u64().unwrap() > 150);
        assert_eq!(d["size"]["storeGrowth"], Value::Null, "not invented");
        let cmd = d["suggestedCommand"].as_str().unwrap();
        assert!(cmd.ends_with("downtown-buildings.geojson --label DowntownBuildings -d <store>"));
        assert!(r.warnings.is_empty(), "{:?}", r.warnings);
        assert!(r
            .lines
            .iter()
            .any(|l| l.starts_with("import with: relate run geo-import ")));
    }

    #[test]
    fn a_sample_smaller_than_the_file_is_a_floor() {
        let r = analyse(&opts(
            &fixture("downtown-buildings.geojson"),
            json!({"sample": 2}),
        ))
        .unwrap();
        let d = &r.details;
        assert_eq!(d["features"]["count"], 2);
        assert_eq!(d["features"]["exact"], false);
        assert_eq!(d["features"]["basis"], "sample");
        assert_eq!(d["features"]["scanned"], 2);
        assert!(
            r.headline.contains("2 features (at least)"),
            "{}",
            r.headline
        );
        assert_eq!(d["size"]["estimatedWireBytesIsFloor"], true);
        // --full reads on.
        let r = analyse(&opts(
            &fixture("downtown-buildings.geojson"),
            json!({"sample": 2, "full": true}),
        ))
        .unwrap();
        assert_eq!(r.details["features"]["count"], 4);
        assert_eq!(r.details["features"]["exact"], true);
        assert_eq!(
            r.details["size"]["rowsMeasured"], 2,
            "rows are measured on the sample"
        );
        // A sample of exactly the file's size is known to be complete.
        let r = analyse(&opts(
            &fixture("downtown-buildings.geojson"),
            json!({"sample": 4}),
        ))
        .unwrap();
        assert_eq!(r.details["features"]["exact"], true);
    }

    #[test]
    fn the_bbox_is_applied_after_reprojection() {
        // Four of the five UTM points lie in this lon/lat box.
        let r = analyse(&opts(
            &fixture("adversarial/utm10n-esri-prj.shp"),
            json!({"bbox": "-122.70,45.50,-122.66,45.54"}),
        ))
        .unwrap();
        assert_eq!(r.details["features"]["count"], 4);
        assert_eq!(r.details["features"]["outsideBbox"], 1);
        assert!(r.details["suggestedCommand"]
            .as_str()
            .unwrap()
            .contains("--bbox -122.70,45.50,-122.66,45.54"));
    }

    #[test]
    fn projected_metres_read_as_degrees_fail_the_crs_check() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("utm.csv");
        std::fs::write(&p, "site,x,y\na,525260,5041100\nb,525300,5041200\n").unwrap();
        let file = p.display().to_string();
        let r = analyse(&opts(&file, json!({}))).unwrap();
        assert_eq!(r.details["crs"]["source"], "assumed");
        assert_eq!(r.details["crs"]["plausible"], false);
        assert_eq!(r.details["extent"], Value::Null);
        assert!(
            r.warnings
                .iter()
                .any(|w| w.contains("do not look like WGS 84") && w.contains("--srid")),
            "{:?}",
            r.warnings
        );
        assert!(r.lines.iter().any(|l| l.starts_with("CRS check FAILED")));
        assert!(r.headline.contains("extent unknown"), "{}", r.headline);
        // With the right CRS they land near Portland.
        let r = analyse(&opts(&file, json!({"srid": 32610}))).unwrap();
        assert_eq!(r.details["crs"]["plausible"], true);
        let e = r.details["extent"].as_array().unwrap();
        assert!((e[0].as_f64().unwrap() + 122.6765).abs() < 0.01, "{e:?}");
        assert!((e[1].as_f64().unwrap() - 45.52).abs() < 0.01, "{e:?}");
        assert!(r.details["suggestedCommand"]
            .as_str()
            .unwrap()
            .contains("--srid 32610"));
    }

    #[test]
    fn nested_and_reserved_columns_are_flagged() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("nested.geojson");
        std::fs::write(
            &p,
            r#"{"type":"FeatureCollection","features":[
              {"type":"Feature","properties":{"key":"a","names":{"primary":"x"},"tags":["p","q"],
                "sources":[{"dataset":"osm"}],"gone":null},
               "geometry":{"type":"Point","coordinates":[1,2]}},
              {"type":"Feature","properties":{"key":"a","names":{"primary":"y"},"tags":["r"]},
               "geometry":{"type":"Point","coordinates":[1,3]}}]}"#,
        )
        .unwrap();
        let r = analyse(&opts(&p.display().to_string(), json!({}))).unwrap();
        let names = column(&r, "names");
        assert_eq!(
            (names["type"].as_str(), names["nested"].as_bool()),
            (Some("nested"), Some(true))
        );
        assert_eq!(names["flattenable"], true);
        let sources = column(&r, "sources");
        assert_eq!(sources["nested"], true);
        assert_eq!(
            sources["flattenable"], false,
            "a list of objects is not lifted"
        );
        assert_eq!(sources["nullRate"], json!(0.5));
        let tags = column(&r, "tags");
        assert_eq!(
            (tags["type"].as_str(), tags["nested"].as_bool()),
            (Some("list"), Some(false))
        );
        let key = column(&r, "key");
        assert_eq!(key["reserved"], true);
        assert_eq!(key["storedAs"], "src_key");
        assert_eq!(key["unique"], false);
        // A null is no property at all: the reader drops it.
        assert!(r.details["columns"]
            .as_array()
            .unwrap()
            .iter()
            .all(|c| c["name"] != "gone"));
        assert!(
            r.warnings.iter().any(|w| w.contains("src_key")),
            "{:?}",
            r.warnings
        );
        assert_eq!(r.details["key"]["use"], "hash");
    }

    /// A floor plan in metres: without `--frame` its coordinates are read
    /// as degrees (and here happen to be in range, so nothing warns);
    /// with it the report says metres, skips the range check and repeats
    /// the flag in the import command.
    #[test]
    fn a_file_in_a_local_frame_is_described_in_its_metres() {
        let file = fixture("warehouse/rooms.geojson");
        let report = analyse(&opts(&file, json!({"frame": "wh"}))).unwrap();
        assert!(
            report.headline.contains("local frame 'wh' (metres)"),
            "{}",
            report.headline
        );
        let text = report.lines.join("\n");
        assert!(text.contains("CRS: none — the local frame 'wh'"), "{text}");
        assert!(text.contains("CRS check: none to make"), "{text}");
        assert!(
            text.contains("extent (the frame's metres): [0.0,-8.0,56.0,48.0] — 56.0 m by 56.0 m"),
            "{text}"
        );
        assert!(text.contains("--frame wh"), "{text}");
        assert_eq!(report.details["crs"]["source"], "frame");
        assert_eq!(report.details["crs"]["frame"], "wh");
        assert_eq!(report.details["crs"]["plausible"], true);
        assert!(report.warnings.is_empty(), "{:?}", report.warnings);
        // Coordinates far outside ±180 are fine in a frame and a failed
        // CRS check without one — whose advice now names --frame.
        let dir = tempfile::tempdir().unwrap();
        let big = dir.path().join("hall.geojson");
        std::fs::write(
            &big,
            r#"{"type":"FeatureCollection","features":[{"type":"Feature","properties":{},
               "geometry":{"type":"Point","coordinates":[412.5,-250.25]}}]}"#,
        )
        .unwrap();
        let big = big.to_string_lossy().to_string();
        let framed = analyse(&opts(&big, json!({"frame": "hall"}))).unwrap();
        assert_eq!(framed.details["crs"]["plausible"], true);
        assert_eq!(framed.details["features"]["unencodable"], 0);
        let unframed = analyse(&opts(&big, json!({}))).unwrap();
        assert_eq!(unframed.details["crs"]["plausible"], false);
        assert!(
            unframed
                .warnings
                .iter()
                .any(|w| w.contains("--frame <key>")),
            "{:?}",
            unframed.warnings
        );
        // A frame has no CRS to read its coordinates in.
        let e = serde_json::from_value::<Envelope>(
            json!({"FILE": "x.geojson", "frame": "wh", "srid": 2913}),
        )
        .unwrap()
        .opts()
        .unwrap_err();
        assert!(e.contains("--frame and --srid"), "{e}");
    }

    #[test]
    fn a_missing_file_and_an_unknown_format_are_errors_that_name_the_path() {
        let err = analyse(&opts("/no/such/file.geojson", json!({}))).unwrap_err();
        assert!(err.contains("/no/such/file.geojson"), "{err}");
        let err = analyse(&opts("data.xyz", json!({}))).unwrap_err();
        assert!(err.contains("data.xyz"), "{err}");
    }
}
