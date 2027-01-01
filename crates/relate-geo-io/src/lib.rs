//! `relate-geo-io` — format readers and writers.
//!
//! # The reader contract
//!
//! Every format is read through one door and behaves the same way:
//!
//! ```no_run
//! use relate_geo_io::{open, ReadOptions};
//! let mut source = open(std::path::Path::new("parcels.shp"), &ReadOptions::default())?;
//! let schema = source.schema()?;          // columns, CRS, count, extent
//! for feature in source.features()? {     // a true iterator
//!     let feature = feature?;
//!     // feature.key      — the format's own feature id, or ""
//!     // feature.geometry — in the SOURCE CRS (see `schema.crs`)
//!     // feature.props    — every property (minus the `columns` hint)
//! }
//! let stats = source.stats();             // rows scanned, row groups read
//! # Ok::<(), std::io::Error>(())
//! ```
//!
//! * [`open`] picks the reader from the file extension. A directory (walked
//!   recursively) or a `*`/`?` glob of same-format files is one source,
//!   read in sorted path order. A remote path — an `https://` object, a
//!   public `s3://bucket/key.parquet`, or an `s3://bucket/prefix/` of
//!   part files — is GeoParquet read over HTTP range requests (module
//!   [`remote`], cargo feature `remote`): the footer, then only the column
//!   chunks of the row groups the clip leaves. A remote source refuses to
//!   stream without a clip unless [`ReadOptions::allow_full_remote`] is
//!   set. Without the feature a remote path is refused with one sentence.
//! * [`FeatureSource::schema`] tells the truth about the source: property
//!   columns (with a coarse type where the format declares one), the CRS
//!   as `Option<Crs>` — `None` means *the file declares none*; a declared
//!   CRS the reader cannot understand is an **error**, never a silent
//!   fallback to lon/lat, unless the caller set [`ReadOptions::assume_crs`]
//!   — and the feature count and extent when the format knows them
//!   without a scan.
//! * [`FeatureSource::features`] streams. No reader builds the whole
//!   source in memory first: GeoParquet decodes one record batch at a
//!   time, shapefile / FlatGeobuf / GeoPackage / CSV / GeoJSON one record
//!   at a time. (GPX parses its document, then hands tracks out one by
//!   one without a second copy.)
//! * Readers do **not** apply a key policy, a property allow-list, an
//!   offset/limit window, or an exact bbox clip. The caller does, in one
//!   place, the same way for every format (`geo-import` is the exemplar):
//!   `Feature::resolve_key` → property filter → reproject → exact clip →
//!   window. Two hints let a reader skip work cheaply, and both are only
//!   hints: the projection ([`ReadOptions::columns`] /
//!   [`FeatureSource::set_columns`]: decode only these property columns)
//!   and the clip ([`ReadOptions::clip`] / [`FeatureSource::set_clip`]), a
//!   box **in the source CRS** — a reader may drop rows or whole row
//!   groups that fall outside it, and may equally return them. Both can
//!   be set after `schema()`, once the CRS and the columns are known.
//! * Errors: an item `Err` whose kind is [`io::ErrorKind::InvalidData`] is
//!   one bad record — the iterator carries on and the caller may skip and
//!   count it ([`is_record_error`]). Any other kind is fatal: the source
//!   cannot continue and the iterator ends after it.
//! * [`FeatureSource::stats`] reports what was actually read, for the run
//!   summary: files, rows scanned, rows without a geometry, rows dropped
//!   by the clip hint, for GeoParquet row groups read against total, and
//!   for a remote read the requests made and the bytes fetched.
//!
//! | Format | Extensions | Native id (`Feature::key`) | CRS comes from | Layers |
//! | --- | --- | --- | --- | --- |
//! | GeoJSON | `.geojson` `.json` | the feature `id` | RFC 7946 (WGS 84); a legacy `crs` member before `features` is honoured | no |
//! | CSV | `.csv` | none | undeclared | no |
//! | Shapefile | `.shp` (+ `.dbf`, `.shx`, `.prj`) | none | the `.prj` sidecar | no |
//! | FlatGeobuf | `.fgb` | none | the header CRS | no |
//! | GeoParquet | `.parquet` `.geoparquet` | an `id` (else `fid`) column | the `geo` metadata (absent `crs` = OGC:CRS84) | no |
//! | GeoPackage | `.gpkg` | the integer primary key | `gpkg_spatial_ref_sys` | yes |
//! | GPX | `.gpx` | none | always WGS 84 | no |
//!
//! [`open_bytes`] is the same door for a buffer already in memory (a
//! browser upload): the caller names the format, and a shapefile's
//! sidecars come as named buffers. A GeoPackage upload is a standalone
//! SQLite image held in memory and queried read-only.
//!
//! GeoParquet specifics (module [`geoparquet`]): row groups are pruned on
//! the covering-bbox column statistics, only the needed columns are
//! decoded (`ProjectionMask`), nested columns arrive intact as
//! `serde_json` values (struct → object, list → array, map → object), and
//! file access goes through a [`parquet::file::reader::ChunkReader`]
//! factory ([`geoparquet::GeoparquetSource::from_opener`]); the remote
//! reader's [`remote::RangeReader`] is such a `ChunkReader`.
//!
//! # Writers
//!
//! [`geojson_writer`] and [`csv_writer`] serve the exporters.

pub mod csv_wkt;
pub mod csv_writer;
#[cfg(feature = "flatgeobuf")]
pub mod flatgeobuf;
pub mod geojson_reader;
pub mod geojson_writer;
#[cfg(feature = "geopackage")]
pub mod geopackage;
#[cfg(feature = "geoparquet")]
pub mod geoparquet;
#[cfg(feature = "geoparquet")]
pub mod geoparquet_writer;
#[cfg(feature = "gpx")]
pub mod gpx;
pub mod linear;
#[cfg(feature = "geoparquet")]
pub mod remote;
#[cfg(feature = "shapefile")]
pub mod shapefile;
#[cfg(feature = "geoparquet")]
pub mod table;
#[cfg(any(feature = "geopackage", feature = "geoparquet"))]
pub mod wkb;

use geo::Rect;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub use relate_geo::crs::Crs;
pub use relate_geo::model::Feature;

/// `Read + Seek` as one object-safe trait, for boxing a file or an
/// in-memory cursor behind one reader type.
#[cfg(any(feature = "flatgeobuf", feature = "shapefile"))]
pub(crate) trait ReadSeek: io::Read + io::Seek {}
#[cfg(any(feature = "flatgeobuf", feature = "shapefile"))]
impl<T: io::Read + io::Seek> ReadSeek for T {}

/// Where a reader's bytes come from: a file on disk ([`open`]), or a
/// buffer the caller already holds ([`open_bytes`]). Both hand out a
/// fresh reader per pass: the path streams from disk, the buffer
/// cursors over memory.
#[derive(Clone)]
pub(crate) enum Input {
    Path(PathBuf),
    Bytes(Arc<[u8]>),
}

impl Input {
    /// A fresh buffered reader over the input.
    pub(crate) fn reader(&self) -> io::Result<Box<dyn io::BufRead>> {
        Ok(match self {
            Self::Path(path) => Box::new(io::BufReader::with_capacity(
                1 << 16,
                std::fs::File::open(path)?,
            )),
            Self::Bytes(bytes) => Box::new(io::Cursor::new(bytes.clone())),
        })
    }

    /// A fresh seekable reader over the input.
    #[cfg(feature = "flatgeobuf")]
    pub(crate) fn cursor(&self) -> io::Result<Box<dyn ReadSeek>> {
        Ok(match self {
            Self::Path(path) => Box::new(io::BufReader::with_capacity(
                1 << 16,
                std::fs::File::open(path)?,
            )),
            Self::Bytes(bytes) => Box::new(io::Cursor::new(bytes.clone())),
        })
    }
}

/// Where the documentation for getting remote data lives; named in the
/// refusal of a remote path by a build without the `remote` feature.
pub const REMOTE_RECIPE: &str = "docs/recipes/overture.md";

/// A caller's window over a source: bbox clip (WGS 84), offset, limit.
/// Readers do not take one — the importer applies it after reprojection —
/// but every package parses its `--bbox`/`--offset`/`--limit` into this.
#[derive(Debug, Clone, Default)]
pub struct Window {
    pub bbox: Option<Rect<f64>>,
    pub offset: usize,
    pub limit: Option<usize>,
}

impl Window {
    /// Parse a `--bbox minLon,minLat,maxLon,maxLat` flag value.
    pub fn parse_bbox(s: &str) -> Result<Rect<f64>, String> {
        let parts: Vec<&str> = s.split(',').collect();
        if parts.len() != 4 {
            return Err(format!(
                "--bbox expects minLon,minLat,maxLon,maxLat, got '{s}'"
            ));
        }
        let n = |p: &str| {
            p.trim()
                .parse::<f64>()
                .ok()
                .filter(|v| v.is_finite())
                .ok_or_else(|| format!("--bbox number '{p}' is not a finite number"))
        };
        let (minx, miny) = (n(parts[0])?, n(parts[1])?);
        let (maxx, maxy) = (n(parts[2])?, n(parts[3])?);
        if minx > maxx || miny > maxy {
            return Err(format!("--bbox min exceeds max in '{s}'"));
        }
        Ok(Rect::new(
            geo::Coord { x: minx, y: miny },
            geo::Coord { x: maxx, y: maxy },
        ))
    }
}

/// Whether two boxes share at least a point (closed intervals).
pub fn rects_intersect(a: &Rect<f64>, b: &Rect<f64>) -> bool {
    !(a.max().x < b.min().x
        || a.min().x > b.max().x
        || a.max().y < b.min().y
        || a.min().y > b.max().y)
}

/// A coarse property type: what a format declares for a column, and what
/// a caller may force with a type override.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColumnType {
    String,
    Int,
    Float,
    Bool,
    /// A struct, list or map (declared by a format; not a valid override).
    Nested,
}

impl ColumnType {
    /// The name used in `--types col:<name>`.
    pub fn name(self) -> &'static str {
        match self {
            Self::String => "string",
            Self::Int => "int",
            Self::Float => "float",
            Self::Bool => "bool",
            Self::Nested => "nested",
        }
    }

    /// Parse an override type name.
    pub fn parse(s: &str) -> Result<Self, String> {
        match s.trim().to_ascii_lowercase().as_str() {
            "string" | "str" | "text" => Ok(Self::String),
            "int" | "integer" => Ok(Self::Int),
            "float" | "double" | "number" => Ok(Self::Float),
            "bool" | "boolean" => Ok(Self::Bool),
            other => Err(format!(
                "unknown type '{other}' (expected string, int, float or bool)"
            )),
        }
    }

    /// A text cell as this type. The text is taken as written: `string`
    /// keeps it verbatim (leading zeros and all).
    pub fn from_text(self, text: &str) -> Result<Value, String> {
        let t = text.trim();
        match self {
            Self::String | Self::Nested => Ok(Value::String(text.to_string())),
            Self::Int => t
                .parse::<i64>()
                .map(Value::from)
                .map_err(|_| format!("'{text}' is not an int")),
            Self::Float => t
                .parse::<f64>()
                .ok()
                .and_then(serde_json::Number::from_f64)
                .map(Value::Number)
                .ok_or_else(|| format!("'{text}' is not a float")),
            Self::Bool => match t.to_ascii_lowercase().as_str() {
                "true" | "t" | "yes" | "y" | "1" => Ok(Value::Bool(true)),
                "false" | "f" | "no" | "n" | "0" => Ok(Value::Bool(false)),
                _ => Err(format!("'{text}' is not a bool")),
            },
        }
    }

    /// An already-typed value as this type (for formats that carry their
    /// own types). Nulls pass through.
    pub fn coerce(self, v: &Value) -> Result<Value, String> {
        match (self, v) {
            (_, Value::Null) => Ok(Value::Null),
            (Self::String, Value::String(_)) => Ok(v.clone()),
            (Self::String, other) => {
                Ok(Value::String(relate_geo::model::sorted_json(other.clone())))
            }
            (Self::Nested, _) => Ok(v.clone()),
            (Self::Int, Value::Number(n)) => {
                if let Some(i) = n.as_i64() {
                    Ok(Value::from(i))
                } else {
                    match n.as_f64() {
                        Some(f) if f.fract() == 0.0 && f.abs() < 9.0e15 => {
                            Ok(Value::from(f as i64))
                        }
                        _ => Err(format!("{n} is not an int")),
                    }
                }
            }
            (Self::Float, Value::Number(n)) => n
                .as_f64()
                .and_then(serde_json::Number::from_f64)
                .map(Value::Number)
                .ok_or_else(|| format!("{n} is not a float")),
            (Self::Bool, Value::Bool(_)) => Ok(v.clone()),
            (Self::Int, Value::Bool(b)) => Ok(Value::from(i64::from(*b))),
            (_, Value::String(s)) => self.from_text(s),
            (_, other) => Err(format!("{other} is not a {}", self.name())),
        }
    }
}

/// Parse a `--types` value: a comma list of `column:type` pairs, e.g.
/// `zip:string,pop:int`. The type is what follows the last colon, so a
/// column name may itself contain colons.
pub fn parse_types(spec: &str) -> Result<BTreeMap<String, ColumnType>, String> {
    let mut out = BTreeMap::new();
    for pair in spec.split(',').map(str::trim).filter(|p| !p.is_empty()) {
        let (name, ty) = pair
            .rsplit_once(':')
            .ok_or_else(|| format!("--types expects column:type pairs, got '{pair}'"))?;
        if name.is_empty() {
            return Err(format!("--types: '{pair}' names no column"));
        }
        let ty = ColumnType::parse(ty).map_err(|e| format!("--types {pair}: {e}"))?;
        out.insert(name.to_string(), ty);
    }
    Ok(out)
}

/// How to read a source. `Default` reads everything with every default.
#[derive(Debug, Clone, Default)]
pub struct ReadOptions {
    /// The layer of a multi-layer source (GeoPackage). An error for a
    /// format without layers.
    pub layer: Option<String>,
    /// CSV: the WKT geometry column (default: sniffed from the header).
    pub wkt_column: Option<String>,
    /// CSV: the longitude / x column (default: sniffed).
    pub lon_column: Option<String>,
    /// CSV: the latitude / y column (default: sniffed).
    pub lat_column: Option<String>,
    /// Column type overrides (`--types`). CSV applies them to the cell
    /// text; other formats coerce the typed value.
    pub types: BTreeMap<String, ColumnType>,
    /// Projection hint: the property columns the caller needs. `None`
    /// means all. A reader may return more.
    pub columns: Option<Vec<String>>,
    /// Clip hint: a box **in the source CRS**. A reader may skip rows (or
    /// row groups) outside it cheaply; the caller still does the exact
    /// test. [`FeatureSource::set_clip`] sets it after the CRS is known.
    pub clip: Option<Rect<f64>>,
    /// The caller asserts the source CRS (`--srid`): the file's own
    /// declaration is not consulted, so an unreadable one is not an error.
    pub assume_crs: Option<Crs>,
    /// Let a **remote** source stream without a clip (or with a clip it
    /// cannot prune on): the whole of every object is then downloaded.
    /// Off by default, so that a missing `--bbox` on a 277 GB Overture
    /// theme is an error rather than a download. Ignored by local sources.
    pub allow_full_remote: bool,
}

impl ReadOptions {
    /// Whether the projection hint asks for `name` (always true without
    /// a hint).
    pub fn wants(&self, name: &str) -> bool {
        self.columns
            .as_ref()
            .is_none_or(|c| c.iter().any(|x| x == name))
    }
}

/// One property column of a source.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Column {
    pub name: String,
    /// The declared type, when the format declares one.
    pub ty: Option<ColumnType>,
}

/// What a source can tell about itself before the rows stream.
#[derive(Debug, Clone, Default)]
pub struct Schema {
    /// The format's name (`"GeoJSON"`, `"GeoParquet"`, …).
    pub format: &'static str,
    /// Property columns in source order (the geometry column excluded).
    /// Empty when the format has no declared schema (GeoJSON).
    pub columns: Vec<Column>,
    /// The source CRS: `None` when the file declares none.
    pub crs: Option<Crs>,
    /// The number of features, when the format knows without a scan.
    pub feature_count: Option<u64>,
    /// The extent in the source CRS, when the format knows without a scan.
    pub extent: Option<Rect<f64>>,
    /// The layer being read, for layered formats.
    pub layer: Option<String>,
    /// Every layer of a layered source.
    pub layers: Vec<String>,
}

impl Schema {
    /// The property column names.
    pub fn column_names(&self) -> Vec<String> {
        self.columns.iter().map(|c| c.name.clone()).collect()
    }

    /// Whether the source declares a column called `name`; `None` when
    /// the format has no declared schema to ask.
    pub fn has_column(&self, name: &str) -> Option<bool> {
        if self.columns.is_empty() {
            None
        } else {
            Some(self.columns.iter().any(|c| c.name == name))
        }
    }
}

/// What a reader actually read, for the run summary.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ReadStats {
    /// Overture release file selections or index fallback reasons.
    pub indexes: Vec<Value>,
    /// Bytes spent on STAC release indexes (included in bytes_fetched).
    pub index_bytes: u64,
    /// Files opened for reading.
    pub files: u64,
    /// Records the reader looked at (decoded or tested against the clip).
    pub rows_scanned: u64,
    /// Records with no geometry (not yielded; a row without one is not a
    /// feature).
    pub rows_without_geometry: u64,
    /// Records dropped by the clip hint before decoding.
    pub rows_clipped: u64,
    /// GeoParquet: row groups in the file(s).
    pub row_groups_total: Option<u64>,
    /// GeoParquet: row groups actually read (the rest were pruned on
    /// their bbox statistics).
    pub row_groups_read: Option<u64>,
    /// Remote GeoParquet: row groups that held at least one row in the
    /// clip — the only ones whose data columns were fetched.
    pub row_groups_matched: Option<u64>,
    /// Remote: files with at least one such row group (`files` counts
    /// every file whose footer was read).
    pub files_read: Option<u64>,
    /// Remote: HTTP requests made (listing, footers and data; retries
    /// included).
    pub requests: u64,
    /// Remote: response body bytes received.
    pub bytes_fetched: u64,
    /// Verified remote ranges reused from the opt-in local cache.
    pub reused_bytes: u64,
    /// Remote: the requests that fetched Parquet footers …
    pub footer_requests: u64,
    /// … and their bytes. The rest of `bytes_fetched` is listing and data.
    pub footer_bytes: u64,
}

impl ReadStats {
    /// Add another source's numbers (a directory of files is one source).
    pub fn merge(&mut self, other: &ReadStats) {
        self.indexes.extend_from_slice(&other.indexes);
        self.index_bytes += other.index_bytes;
        self.files += other.files;
        self.rows_scanned += other.rows_scanned;
        self.rows_without_geometry += other.rows_without_geometry;
        self.rows_clipped += other.rows_clipped;
        let add = |a: Option<u64>, b: Option<u64>| match (a, b) {
            (None, None) => None,
            (a, b) => Some(a.unwrap_or(0) + b.unwrap_or(0)),
        };
        self.row_groups_total = add(self.row_groups_total, other.row_groups_total);
        self.row_groups_read = add(self.row_groups_read, other.row_groups_read);
        self.row_groups_matched = add(self.row_groups_matched, other.row_groups_matched);
        self.files_read = add(self.files_read, other.files_read);
        self.requests += other.requests;
        self.bytes_fetched += other.bytes_fetched;
        self.reused_bytes += other.reused_bytes;
        self.footer_requests += other.footer_requests;
        self.footer_bytes += other.footer_bytes;
    }

    /// The stats as a JSON object (camelCase), ready for
    /// `session.run().detail("reader", ..)`.
    pub fn to_json(&self) -> Value {
        let mut v = json!({
            "files": self.files,
            "rowsScanned": self.rows_scanned,
            "rowsWithoutGeometry": self.rows_without_geometry,
            "rowsClipped": self.rows_clipped,
        });
        if !self.indexes.is_empty() {
            v["indexes"] = json!(self.indexes);
            v["indexBytes"] = json!(self.index_bytes);
        }
        if let Some(t) = self.row_groups_total {
            v["rowGroups"] = json!(t);
            v["rowGroupsRead"] = json!(self.row_groups_read.unwrap_or(0));
        }
        if let Some(m) = self.row_groups_matched {
            v["rowGroupsMatched"] = json!(m);
        }
        if let Some(f) = self.files_read {
            v["filesRead"] = json!(f);
        }
        if self.requests > 0 {
            v["requests"] = json!(self.requests);
            v["bytesFetched"] = json!(self.bytes_fetched);
            v["reusedBytes"] = json!(self.reused_bytes);
            v["footerRequests"] = json!(self.footer_requests);
            v["footerBytes"] = json!(self.footer_bytes);
        }
        v
    }
}

/// The feature stream of a source.
pub type FeatureIter<'a> = Box<dyn Iterator<Item = io::Result<Feature>> + 'a>;

/// One opened source (see the crate docs for the contract).
pub trait FeatureSource {
    /// Columns, CRS, count and extent — read from headers and metadata,
    /// never by scanning the features.
    fn schema(&mut self) -> io::Result<Schema>;

    /// Set (or clear) the clip hint, a box in the source CRS. Call it
    /// before [`Self::features`].
    fn set_clip(&mut self, clip: Option<Rect<f64>>);

    /// Set (or clear) the projection hint: the property columns the
    /// caller needs (`None` = all). Like the clip it can be set after
    /// the schema is known; call it before [`Self::features`].
    fn set_columns(&mut self, columns: Option<Vec<String>>);

    /// Stream the features: native id (or `""`) as the key, geometry in
    /// the source CRS, all properties. Each call starts from the top.
    fn features(&mut self) -> io::Result<FeatureIter<'_>>;

    /// What the last [`Self::features`] stream has read so far.
    fn stats(&self) -> ReadStats;
}

/// A single bad record: the stream carries on after it.
pub fn bad_record(text: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, text.into())
}

/// A failure of the source itself: the stream ends after it.
pub fn fatal(text: impl Into<String>) -> io::Error {
    io::Error::other(text.into())
}

/// Whether a stream error is one bad record (skippable) rather than a
/// failure of the source.
pub fn is_record_error(e: &io::Error) -> bool {
    e.kind() == io::ErrorKind::InvalidData
}

/// The formats [`open`] reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    GeoJson,
    Csv,
    Shapefile,
    FlatGeobuf,
    GeoParquet,
    GeoPackage,
    Gpx,
}

impl Format {
    /// The format a file's extension names.
    pub fn from_path(path: &Path) -> Option<Self> {
        let ext = path.extension()?.to_string_lossy().to_lowercase();
        Some(match ext.as_str() {
            "geojson" | "json" => Self::GeoJson,
            "csv" => Self::Csv,
            "shp" => Self::Shapefile,
            "fgb" => Self::FlatGeobuf,
            "parquet" | "geoparquet" => Self::GeoParquet,
            "gpkg" => Self::GeoPackage,
            "gpx" => Self::Gpx,
            _ => return None,
        })
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::GeoJson => "GeoJSON",
            Self::Csv => "CSV",
            Self::Shapefile => "Shapefile",
            Self::FlatGeobuf => "FlatGeobuf",
            Self::GeoParquet => "GeoParquet",
            Self::GeoPackage => "GeoPackage",
            Self::Gpx => "GPX",
        }
    }

    /// Whether a file of this format can hold several layers.
    pub fn has_layers(self) -> bool {
        matches!(self, Self::GeoPackage)
    }
}

/// The formats, for an "unsupported" message.
pub const SUPPORTED: &str = "GeoJSON (.geojson, .json), CSV (.csv), Shapefile (.shp), \
     FlatGeobuf (.fgb), GeoParquet (.parquet), GeoPackage (.gpkg) and GPX (.gpx)";

/// Whether `path` names something remote (`s3://…`, `https://…`).
pub fn is_remote(path: &Path) -> bool {
    let s = path.to_string_lossy();
    match s.find("://") {
        Some(i) => {
            i > 0
                && s[..i]
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '+' || c == '-' || c == '.')
        }
        None => false,
    }
}

#[cfg(not(feature = "remote"))]
fn remote_refusal(path: &Path) -> io::Error {
    io::Error::new(
        io::ErrorKind::Unsupported,
        format!(
            "remote reads are not supported in this build ({}; cargo feature 'remote'): \
             extract the area you need to a local file first — {REMOTE_RECIPE} shows the \
             DuckDB route",
            path.display()
        ),
    )
}

fn no_layers(format: Format) -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidInput,
        format!(
            "--layer does not apply: {} files have no layers",
            format.name()
        ),
    )
}

/// A remote path as a source (GeoParquet over HTTP range requests).
#[cfg(feature = "remote")]
fn open_remote(
    path: &Path,
    opts: &ReadOptions,
    max_transfer_bytes: Option<u64>,
) -> io::Result<Box<dyn FeatureSource>> {
    if opts.layer.is_some() {
        return Err(no_layers(Format::GeoParquet));
    }
    let source = remote::open_bounded(&path.to_string_lossy(), opts, max_transfer_bytes)?;
    Ok(with_types(source, opts))
}

#[cfg(not(feature = "remote"))]
fn open_remote(path: &Path, _: &ReadOptions, _: Option<u64>) -> io::Result<Box<dyn FeatureSource>> {
    Err(remote_refusal(path))
}

/// Open `path` with the reader its extension names. A directory or a
/// glob of same-format files is one source, read in sorted order; so is
/// a remote `s3://bucket/prefix/` (see [`remote`]).
pub fn open(path: &Path, opts: &ReadOptions) -> io::Result<Box<dyn FeatureSource>> {
    open_bounded(path, opts, None)
}

/// Use the usual source selection with an optional HTTP response body budget.
pub fn open_bounded(
    path: &Path,
    opts: &ReadOptions,
    max_transfer_bytes: Option<u64>,
) -> io::Result<Box<dyn FeatureSource>> {
    if is_remote(path) {
        return open_remote(path, opts, max_transfer_bytes);
    }
    let files = resolve_paths(path)?;
    let format = Format::from_path(&files[0]).ok_or_else(|| unsupported(&files[0]))?;
    if opts.layer.is_some() && !format.has_layers() {
        return Err(no_layers(format));
    }
    let mut sources = Vec::with_capacity(files.len());
    for f in &files {
        let name = f
            .strip_prefix(path)
            .unwrap_or(f)
            .to_string_lossy()
            .into_owned();
        sources.push((name, open_one(f, format, opts)?));
    }
    let source = concatenate(sources)?;
    // CSV types its own cells from the text; the other formats carry
    // types, which an override coerces.
    Ok(if format == Format::Csv {
        source
    } else {
        with_types(source, opts)
    })
}

/// Open a buffer held in memory with the reader for `format` — a browser
/// upload, say. The reader is the one [`open`] gives a file of the
/// format, over the bytes instead of a path. A shapefile's sidecars come
/// as named buffers, matched on the extension either case (`.shx`, `.dbf`,
/// `.prj`); the other formats take none and ignore them. A GeoPackage
/// must be a self-contained database image without a write-ahead log.
#[allow(unused_variables)]
pub fn open_bytes(
    format: Format,
    bytes: Vec<u8>,
    sidecars: Vec<(String, Vec<u8>)>,
    opts: &ReadOptions,
) -> io::Result<Box<dyn FeatureSource>> {
    if opts.layer.is_some() && !format.has_layers() {
        return Err(no_layers(format));
    }
    let source: Box<dyn FeatureSource> = match format {
        Format::GeoJson => Box::new(geojson_reader::GeoJsonSource::from_bytes(bytes, opts)),
        Format::Csv => Box::new(csv_wkt::CsvSource::from_bytes(bytes, opts)),
        #[cfg(feature = "shapefile")]
        Format::Shapefile => Box::new(shapefile::ShapefileSource::from_bytes(
            bytes, sidecars, opts,
        )),
        #[cfg(not(feature = "shapefile"))]
        Format::Shapefile => return not_built(format, "shapefile"),
        #[cfg(feature = "flatgeobuf")]
        Format::FlatGeobuf => Box::new(flatgeobuf::FlatgeobufSource::from_bytes(bytes, opts)),
        #[cfg(not(feature = "flatgeobuf"))]
        Format::FlatGeobuf => return not_built(format, "flatgeobuf"),
        #[cfg(feature = "geoparquet")]
        Format::GeoParquet => Box::new(geoparquet::GeoparquetSource::from_bytes(
            "in-memory GeoParquet",
            bytes,
            opts,
        )),
        #[cfg(not(feature = "geoparquet"))]
        Format::GeoParquet => return not_built(format, "geoparquet"),
        #[cfg(feature = "geopackage")]
        Format::GeoPackage => Box::new(geopackage::GpkgSource::from_bytes(&bytes, opts)?),
        #[cfg(not(feature = "geopackage"))]
        Format::GeoPackage => return not_built(format, "geopackage"),
        #[cfg(feature = "gpx")]
        Format::Gpx => Box::new(gpx::GpxSource::from_bytes(bytes, opts)),
        #[cfg(not(feature = "gpx"))]
        Format::Gpx => return not_built(format, "gpx"),
    };
    if !opts.types.is_empty() && format != Format::Csv {
        return Ok(Box::new(Typed {
            inner: source,
            types: opts.types.clone(),
        }));
    }
    Ok(source)
}

fn unsupported(path: &Path) -> io::Error {
    let ext = path
        .extension()
        .map(|e| format!(".{}", e.to_string_lossy()))
        .unwrap_or_else(|| "no extension".into());
    io::Error::new(
        io::ErrorKind::Unsupported,
        format!(
            "unsupported format ({ext}) for {}: the readers take {SUPPORTED}",
            path.display()
        ),
    )
}

/// A reader of a format this build lacks says so (features off).
#[allow(dead_code)] // every reader is built with default features
fn not_built(format: Format, feature: &str) -> io::Result<Box<dyn FeatureSource>> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        format!(
            "this build has no {} reader (cargo feature '{feature}')",
            format.name()
        ),
    ))
}

#[allow(unused_variables)]
fn open_one(path: &Path, format: Format, opts: &ReadOptions) -> io::Result<Box<dyn FeatureSource>> {
    match format {
        Format::GeoJson => Ok(Box::new(geojson_reader::GeoJsonSource::new(path, opts))),
        Format::Csv => Ok(Box::new(csv_wkt::CsvSource::new(path, opts))),
        #[cfg(feature = "shapefile")]
        Format::Shapefile => Ok(Box::new(shapefile::ShapefileSource::new(path, opts))),
        #[cfg(not(feature = "shapefile"))]
        Format::Shapefile => not_built(format, "shapefile"),
        #[cfg(feature = "flatgeobuf")]
        Format::FlatGeobuf => Ok(Box::new(flatgeobuf::FlatgeobufSource::new(path, opts))),
        #[cfg(not(feature = "flatgeobuf"))]
        Format::FlatGeobuf => not_built(format, "flatgeobuf"),
        #[cfg(feature = "geoparquet")]
        Format::GeoParquet => Ok(Box::new(geoparquet::GeoparquetSource::new(path, opts))),
        #[cfg(not(feature = "geoparquet"))]
        Format::GeoParquet => not_built(format, "geoparquet"),
        #[cfg(feature = "geopackage")]
        Format::GeoPackage => Ok(Box::new(geopackage::GpkgSource::new(path, opts))),
        #[cfg(not(feature = "geopackage"))]
        Format::GeoPackage => not_built(format, "geopackage"),
        #[cfg(feature = "gpx")]
        Format::Gpx => Ok(Box::new(gpx::GpxSource::new(path, opts))),
        #[cfg(not(feature = "gpx"))]
        Format::Gpx => not_built(format, "gpx"),
    }
}

/// The files a path names: the file itself; every supported file under a
/// directory (recursively; names starting with `.` or `_` are skipped);
/// or the matches of a `*`/`?` glob. Sorted, and all of one format.
pub fn resolve_paths(path: &Path) -> io::Result<Vec<PathBuf>> {
    let mut files = Vec::new();
    if path.is_file() {
        return Ok(vec![path.to_path_buf()]);
    } else if path.is_dir() {
        walk(path, &mut files)?;
    } else if has_glob(&path.to_string_lossy()) {
        for hit in glob(path)? {
            if hit.is_dir() {
                walk(&hit, &mut files)?;
            } else if Format::from_path(&hit).is_some() {
                files.push(hit);
            }
        }
    } else {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            format!("no such file or directory: {}", path.display()),
        ));
    }
    files.sort();
    files.dedup();
    let Some(first) = files.first() else {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            format!(
                "no supported file under {}: the readers take {SUPPORTED}",
                path.display()
            ),
        ));
    };
    let format = Format::from_path(first);
    if let Some(other) = files.iter().find(|f| Format::from_path(f) != format) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!(
                "{} holds more than one format ({} and {}); name one with a glob such as \
                 '{}/*.{}'",
                path.display(),
                first.display(),
                other.display(),
                path.display(),
                first
                    .extension()
                    .map(|e| e.to_string_lossy().into_owned())
                    .unwrap_or_default()
            ),
        ));
    }
    Ok(files)
}

fn walk(dir: &Path, out: &mut Vec<PathBuf>) -> io::Result<()> {
    let mut entries: Vec<PathBuf> = std::fs::read_dir(dir)?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .collect();
    entries.sort();
    for p in entries {
        let name = p
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        if name.starts_with('.') || name.starts_with('_') {
            continue;
        }
        if p.is_dir() {
            walk(&p, out)?;
        } else if Format::from_path(&p).is_some() {
            out.push(p);
        }
    }
    Ok(())
}

fn has_glob(s: &str) -> bool {
    s.contains('*') || s.contains('?')
}

/// Expand a `*`/`?` glob, component by component.
fn glob(pattern: &Path) -> io::Result<Vec<PathBuf>> {
    let mut current: Vec<PathBuf> = vec![PathBuf::new()];
    for comp in pattern.components() {
        let text = comp.as_os_str().to_string_lossy().into_owned();
        let mut next = Vec::new();
        if has_glob(&text) {
            for base in &current {
                let dir = if base.as_os_str().is_empty() {
                    Path::new(".")
                } else {
                    base.as_path()
                };
                let Ok(rd) = std::fs::read_dir(dir) else {
                    continue;
                };
                for entry in rd.filter_map(|e| e.ok()) {
                    let name = entry.file_name().to_string_lossy().into_owned();
                    if wildcard_match(&text, &name) {
                        next.push(base.join(&name));
                    }
                }
            }
        } else {
            for base in &current {
                let p = base.join(comp.as_os_str());
                next.push(p);
            }
        }
        current = next;
    }
    current.retain(|p| p.exists());
    current.sort();
    Ok(current)
}

/// `*` matches any run of characters, `?` exactly one.
pub fn wildcard_match(pattern: &str, text: &str) -> bool {
    let (p, t): (Vec<char>, Vec<char>) = (pattern.chars().collect(), text.chars().collect());
    let (mut pi, mut ti) = (0usize, 0usize);
    let mut star: Option<(usize, usize)> = None;
    while ti < t.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == t[ti]) {
            pi += 1;
            ti += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star = Some((pi, ti));
            pi += 1;
        } else if let Some((sp, st)) = star {
            pi = sp + 1;
            ti = st + 1;
            star = Some((sp, st + 1));
        } else {
            return false;
        }
    }
    p[pi..].iter().all(|c| *c == '*')
}

/// Read same-format files as one stream in the supplied order. A directory
/// upload uses the same schema merge, CRS checks and error handling as paths.
pub fn concatenate(
    mut parts: Vec<(String, Box<dyn FeatureSource>)>,
) -> io::Result<Box<dyn FeatureSource>> {
    match parts.len() {
        0 => Err(fatal("no files to read")),
        1 => Ok(parts.remove(0).1),
        _ => {
            let (names, sources) = parts.into_iter().unzip();
            Ok(Box::new(MultiSource { sources, names }))
        }
    }
}

/// Apply type overrides to an already open non-CSV source, including a
/// GeoParquet stream over the browser's fetch API.
pub fn with_types(source: Box<dyn FeatureSource>, opts: &ReadOptions) -> Box<dyn FeatureSource> {
    if opts.types.is_empty() {
        source
    } else {
        Box::new(Typed {
            inner: source,
            types: opts.types.clone(),
        })
    }
}

/// Several same-format files read as one source, in order.
struct MultiSource {
    sources: Vec<Box<dyn FeatureSource>>,
    names: Vec<String>,
}

impl FeatureSource for MultiSource {
    fn schema(&mut self) -> io::Result<Schema> {
        let mut merged: Option<Schema> = None;
        for (source, name) in self.sources.iter_mut().zip(&self.names) {
            let s = source
                .schema()
                .map_err(|e| io::Error::new(e.kind(), format!("{name}: {e}")))?;
            match &mut merged {
                None => merged = Some(s),
                Some(m) => {
                    if m.crs != s.crs {
                        return Err(io::Error::new(
                            io::ErrorKind::InvalidData,
                            format!(
                                "{name} is in a different coordinate system ({}) from the \
                                 files before it ({}); import them separately",
                                crs_label(&s.crs),
                                crs_label(&m.crs)
                            ),
                        ));
                    }
                    for c in s.columns {
                        if !m.columns.iter().any(|x| x.name == c.name) {
                            m.columns.push(c);
                        }
                    }
                    m.feature_count = match (m.feature_count, s.feature_count) {
                        (Some(a), Some(b)) => Some(a + b),
                        _ => None,
                    };
                    m.extent = match (m.extent, s.extent) {
                        (Some(a), Some(b)) => Some(Rect::new(
                            geo::Coord {
                                x: a.min().x.min(b.min().x),
                                y: a.min().y.min(b.min().y),
                            },
                            geo::Coord {
                                x: a.max().x.max(b.max().x),
                                y: a.max().y.max(b.max().y),
                            },
                        )),
                        _ => None,
                    };
                }
            }
        }
        merged.ok_or_else(|| fatal("no files to read"))
    }

    fn set_clip(&mut self, clip: Option<Rect<f64>>) {
        for s in &mut self.sources {
            s.set_clip(clip);
        }
    }

    fn set_columns(&mut self, columns: Option<Vec<String>>) {
        for s in &mut self.sources {
            s.set_columns(columns.clone());
        }
    }

    fn features(&mut self) -> io::Result<FeatureIter<'_>> {
        let iter = self.sources.iter_mut().zip(self.names.iter()).flat_map(
            |(source, name)| -> FeatureIter<'_> {
                let label = move |e: io::Error| io::Error::new(e.kind(), format!("{name}: {e}"));
                match source.features() {
                    Ok(it) => Box::new(it.map(move |item| item.map_err(label))),
                    // A file that cannot be opened ends the whole stream.
                    Err(e) => Box::new(std::iter::once(Err(io::Error::other(format!(
                        "{name}: {e}"
                    ))))),
                }
            },
        );
        Ok(Box::new(StopAfterFatal {
            inner: iter,
            stopped: false,
        }))
    }

    fn stats(&self) -> ReadStats {
        let mut total = ReadStats::default();
        for s in &self.sources {
            total.merge(&s.stats());
        }
        total
    }
}

fn crs_label(crs: &Option<Crs>) -> String {
    crs.as_ref()
        .map(|c| c.label())
        .unwrap_or_else(|| "undeclared".into())
}

/// Ends a stream after its first fatal error (the contract every reader
/// keeps on its own; this enforces it across a chain of files).
struct StopAfterFatal<I> {
    inner: I,
    stopped: bool,
}

impl<I: Iterator<Item = io::Result<Feature>>> Iterator for StopAfterFatal<I> {
    type Item = io::Result<Feature>;
    fn next(&mut self) -> Option<Self::Item> {
        if self.stopped {
            return None;
        }
        let item = self.inner.next()?;
        if let Err(e) = &item {
            if !is_record_error(e) {
                self.stopped = true;
            }
        }
        Some(item)
    }
}

/// Applies type overrides to a source that carries its own types.
struct Typed {
    inner: Box<dyn FeatureSource>,
    types: BTreeMap<String, ColumnType>,
}

impl FeatureSource for Typed {
    fn schema(&mut self) -> io::Result<Schema> {
        let mut s = self.inner.schema()?;
        for c in &mut s.columns {
            if let Some(t) = self.types.get(&c.name) {
                c.ty = Some(*t);
            }
        }
        Ok(s)
    }

    fn set_clip(&mut self, clip: Option<Rect<f64>>) {
        self.inner.set_clip(clip);
    }

    fn set_columns(&mut self, columns: Option<Vec<String>>) {
        // A column with a type override must still be read.
        self.inner.set_columns(columns);
    }

    fn features(&mut self) -> io::Result<FeatureIter<'_>> {
        let types = &self.types;
        Ok(Box::new(self.inner.features()?.map(move |item| {
            let mut f = item?;
            for (name, ty) in types {
                if let Some(v) = f.props.get_mut(name) {
                    *v = ty
                        .coerce(v)
                        .map_err(|e| bad_record(format!("column '{name}': {e}")))?;
                }
            }
            Ok(f)
        })))
    }

    fn stats(&self) -> ReadStats {
        self.inner.stats()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    /// A build without the `remote` feature refuses every remote path in
    /// one sentence that names the way out.
    #[cfg(not(feature = "remote"))]
    #[test]
    fn remote_paths_are_refused_in_one_sentence() {
        for p in [
            "s3://overturemaps-us-west-2/release/x/theme=places",
            "https://example.com/a.parquet",
            "az://container/a.parquet",
        ] {
            let err = open(Path::new(p), &ReadOptions::default())
                .err()
                .expect("remote must refuse");
            assert_eq!(err.kind(), io::ErrorKind::Unsupported);
            let text = err.to_string();
            assert!(
                text.contains("remote reads are not supported in this build"),
                "{text}"
            );
            assert!(text.contains(REMOTE_RECIPE), "{text}");
        }
    }

    /// With the feature, the schemes it does not speak are still refused
    /// (before any request is made), and so is a format it cannot range.
    #[cfg(feature = "remote")]
    #[test]
    fn unsupported_remote_paths_are_refused_without_a_request() {
        for (p, kind, says) in [
            (
                "az://container/a.parquet",
                io::ErrorKind::Unsupported,
                "'az://' is not supported",
            ),
            (
                "https://example.invalid/roads.geojson",
                io::ErrorKind::Unsupported,
                "GeoParquet (.parquet) only",
            ),
            (
                "s3://Not_A_Bucket/x.parquet",
                io::ErrorKind::InvalidInput,
                "not an S3 bucket name",
            ),
        ] {
            let err = open(Path::new(p), &ReadOptions::default())
                .err()
                .expect("must refuse");
            assert_eq!(err.kind(), kind, "{p}: {err}");
            assert!(err.to_string().contains(says), "{p}: {err}");
        }
        let layered = ReadOptions {
            layer: Some("roads".into()),
            ..Default::default()
        };
        let err = open(Path::new("https://example.invalid/a.parquet"), &layered)
            .err()
            .unwrap();
        assert!(err.to_string().contains("have no layers"), "{err}");
    }

    #[test]
    fn remote_paths_are_recognised() {
        assert!(is_remote(Path::new("s3://bucket/prefix/")));
        assert!(is_remote(Path::new("https://example.com/a.parquet")));
        assert!(!is_remote(Path::new("/tmp/a.parquet")));
        assert!(!is_remote(Path::new("odd name://x/a.parquet")));
    }

    #[test]
    fn stats_merge_and_serialise_the_remote_counters() {
        let mut a = ReadStats {
            files: 1,
            requests: 3,
            bytes_fetched: 100,
            footer_requests: 1,
            footer_bytes: 60,
            files_read: Some(1),
            row_groups_matched: Some(2),
            ..Default::default()
        };
        a.merge(&ReadStats {
            files: 2,
            requests: 4,
            bytes_fetched: 50,
            ..Default::default()
        });
        assert_eq!((a.files, a.requests, a.bytes_fetched), (3, 7, 150));
        let v = a.to_json();
        assert_eq!(v["requests"], 7);
        assert_eq!(v["bytesFetched"], 150);
        assert_eq!(v["footerRequests"], 1);
        assert_eq!(v["footerBytes"], 60);
        assert_eq!(v["filesRead"], 1);
        assert_eq!(v["rowGroupsMatched"], 2);
        // A local read says nothing about the network.
        let local = ReadStats::default().to_json();
        assert!(local.get("requests").is_none() && local.get("filesRead").is_none());
    }

    #[test]
    fn unknown_extensions_and_missing_files_say_so() {
        let dir = tempfile::tempdir().unwrap();
        let odd = dir.path().join("data.xyz");
        std::fs::write(&odd, "x").unwrap();
        let err = open(&odd, &ReadOptions::default()).err().unwrap();
        assert!(
            err.to_string().contains("unsupported format (.xyz)"),
            "{err}"
        );
        let err = open(&dir.path().join("nope.csv"), &ReadOptions::default())
            .err()
            .unwrap();
        assert_eq!(err.kind(), io::ErrorKind::NotFound);
    }

    #[test]
    fn a_layer_is_an_error_for_formats_without_layers() {
        let dir = tempfile::tempdir().unwrap();
        let csv = dir.path().join("a.csv");
        std::fs::write(&csv, "lon,lat\n1,2\n").unwrap();
        let opts = ReadOptions {
            layer: Some("roads".into()),
            ..Default::default()
        };
        let err = open(&csv, &opts).err().unwrap();
        assert!(
            err.to_string().contains("CSV files have no layers"),
            "{err}"
        );
    }

    fn csv(dir: &Path, name: &str, rows: &[(&str, f64, f64)]) -> PathBuf {
        let p = dir.join(name);
        if let Some(parent) = p.parent() {
            std::fs::create_dir_all(parent).unwrap();
        }
        let mut f = std::fs::File::create(&p).unwrap();
        writeln!(f, "name,lon,lat").unwrap();
        for (n, x, y) in rows {
            writeln!(f, "{n},{x},{y}").unwrap();
        }
        p
    }

    fn names(source: &mut dyn FeatureSource) -> Vec<String> {
        source
            .features()
            .unwrap()
            .map(|f| f.unwrap().props["name"].as_str().unwrap().to_string())
            .collect()
    }

    #[test]
    fn a_directory_is_one_source_in_sorted_order() {
        let dir = tempfile::tempdir().unwrap();
        csv(dir.path(), "part-b.csv", &[("c", 3.0, 3.0)]);
        csv(
            dir.path(),
            "part-a.csv",
            &[("a", 1.0, 1.0), ("b", 2.0, 2.0)],
        );
        csv(dir.path(), "nested/part-c.csv", &[("d", 4.0, 4.0)]);
        std::fs::write(dir.path().join("_SUCCESS"), "").unwrap();
        std::fs::write(dir.path().join("notes.txt"), "ignored").unwrap();
        let mut src = open(dir.path(), &ReadOptions::default()).unwrap();
        // Sorted by path: nested/part-c, part-a, part-b.
        assert_eq!(names(src.as_mut()), ["d", "a", "b", "c"]);
        assert_eq!(src.stats().files, 3);
        assert_eq!(src.stats().rows_scanned, 4);
        assert_eq!(src.schema().unwrap().column_names(), ["name"]);
    }

    #[test]
    fn a_glob_is_one_source() {
        let dir = tempfile::tempdir().unwrap();
        csv(dir.path(), "part-2.csv", &[("b", 2.0, 2.0)]);
        csv(dir.path(), "part-1.csv", &[("a", 1.0, 1.0)]);
        csv(dir.path(), "other.csv", &[("z", 9.0, 9.0)]);
        let pattern = dir.path().join("part-?.csv");
        let mut src = open(&pattern, &ReadOptions::default()).unwrap();
        assert_eq!(names(src.as_mut()), ["a", "b"]);
        let none = dir.path().join("nothing-*.csv");
        assert_eq!(
            open(&none, &ReadOptions::default()).err().unwrap().kind(),
            io::ErrorKind::NotFound
        );
    }

    #[test]
    fn mixed_formats_in_a_directory_refuse() {
        let dir = tempfile::tempdir().unwrap();
        csv(dir.path(), "a.csv", &[("a", 1.0, 1.0)]);
        std::fs::write(
            dir.path().join("b.geojson"),
            r#"{"type":"FeatureCollection","features":[]}"#,
        )
        .unwrap();
        let err = open(dir.path(), &ReadOptions::default()).err().unwrap();
        assert!(err.to_string().contains("more than one format"), "{err}");
    }

    #[test]
    fn wildcards() {
        assert!(wildcard_match("*.parquet", "part-0001.parquet"));
        assert!(wildcard_match("part-?.csv", "part-1.csv"));
        assert!(!wildcard_match("part-?.csv", "part-10.csv"));
        assert!(wildcard_match("*", "anything"));
        assert!(wildcard_match("a*b*c", "aXXbYYc"));
        assert!(!wildcard_match("a*b*c", "aXXbYY"));
    }

    #[test]
    fn type_names_and_coercion() {
        let t = parse_types("zip:string, pop:int,ratio:float,open:bool").unwrap();
        assert_eq!(t["zip"], ColumnType::String);
        assert_eq!(t["pop"], ColumnType::Int);
        assert!(parse_types("zip").is_err());
        assert!(parse_types("zip:decimal").is_err());
        assert_eq!(
            ColumnType::String.from_text("02134").unwrap(),
            json!("02134")
        );
        assert_eq!(ColumnType::Int.from_text("02134").unwrap(), json!(2134));
        assert!(ColumnType::Int.from_text("n/a").is_err());
        assert_eq!(ColumnType::Bool.from_text("Yes").unwrap(), json!(true));
        assert_eq!(ColumnType::Int.coerce(&json!(5000.0)).unwrap(), json!(5000));
        assert!(ColumnType::Int.coerce(&json!(5000.5)).is_err());
        assert_eq!(ColumnType::String.coerce(&json!(7)).unwrap(), json!("7"));
    }

    #[test]
    fn type_overrides_reach_formats_that_carry_types() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("a.geojson");
        std::fs::write(
            &p,
            r#"{"type":"FeatureCollection","features":[
              {"type":"Feature","properties":{"zip":2134,"pop":"12"},
               "geometry":{"type":"Point","coordinates":[1,2]}}]}"#,
        )
        .unwrap();
        let opts = ReadOptions {
            types: parse_types("zip:string,pop:int").unwrap(),
            ..Default::default()
        };
        let mut src = open(&p, &opts).unwrap();
        let f = src.features().unwrap().next().unwrap().unwrap();
        assert_eq!(f.props["zip"], json!("2134"));
        assert_eq!(f.props["pop"], json!(12));
    }
}
