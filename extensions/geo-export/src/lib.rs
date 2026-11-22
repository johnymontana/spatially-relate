//! `geo-export`: a labelled set of nodes, or the relationships of one
//! type, back to a file — GeoJSON, newline-delimited GeoJSON, or CSV with
//! a WKT column.
//!
//! The package only reads the store. Each page of the paged read carries
//! the whole property map of its nodes (`properties(n)`), so every
//! property is exported without naming it; one feature is written to the
//! file as it is read, so memory is one page whatever the export's size.
//!
//! Per row, in this order:
//!
//! 1. the geometry: `geom` (WKT) when present, else a Point from `loc`
//!    (for relationships: `geom`, else with `--rels-as-lines` a straight
//!    line between the endpoints' `loc`s). A row with neither is counted
//!    and left out;
//! 2. the properties: all of them except the convention's geometry
//!    columns, or the `--props` subset, or with `--no-props` only `key`;
//! 3. the feature is written, and counted once it is on the file.
//!
//! The file is written beside its destination as `<out>.partial` and
//! renamed when complete, so a failed run never leaves half a document
//! under the name asked for. The run stores no `GeoImportRun`.

#![deny(unused_must_use)]

use geo::Geometry;
use relate_geo::{wire, wkt_io};
use relate_geo_child::statements::export as stmts;
use relate_geo_child::{check_fragment, Session};
use relate_geo_io::csv_writer::CsvWriter;
use relate_geo_io::geojson_writer::{Framing, GeoJsonWriter};
use relate_geo_io::Window;
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::collections::BTreeSet;
use std::fs::File;
use std::io::{self, BufWriter, Write};
use std::path::{Path, PathBuf};

/// The request envelope (flag names verbatim, kebab-case).
#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub struct Envelope {
    /// Export the nodes of this label.
    #[serde(default)]
    pub label: String,
    /// Export the relationships of this type.
    #[serde(default)]
    pub rel_type: String,
    /// A predicate over `n` (nodes) or `r` (relationships).
    #[serde(default)]
    pub r#where: String,
    #[serde(default)]
    pub bbox: String,
    /// Stop after this many features (0 = all).
    #[serde(default)]
    pub limit: i64,
    /// Export only these properties (and `key`).
    #[serde(default)]
    pub props: Vec<String>,
    /// Export the geometry and `key` only.
    #[serde(default)]
    pub no_props: bool,
    /// A relationship without its own `geom` is drawn as a straight line
    /// between its endpoints' `loc`s.
    #[serde(default)]
    pub rels_as_lines: bool,
    /// `geojson`, `geojsonl` or `csv`; empty = from the `--out` extension.
    #[serde(default)]
    pub format: String,
    #[serde(default)]
    pub out: String,
    #[serde(default)]
    pub overwrite: bool,
    #[serde(default)]
    pub json: bool,
}

/// The output format.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    /// One RFC 7946 `FeatureCollection`.
    GeoJson,
    /// One feature per line.
    GeoJsonLines,
    /// `key`, `geom` (WKT) and one column per property.
    Csv,
}

impl Format {
    /// The value of `--format` (and of `details.format`).
    pub fn name(self) -> &'static str {
        match self {
            Self::GeoJson => "geojson",
            Self::GeoJsonLines => "geojsonl",
            Self::Csv => "csv",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::GeoJson => "GeoJSON",
            Self::GeoJsonLines => "newline-delimited GeoJSON",
            Self::Csv => "CSV",
        }
    }

    fn parse(s: &str) -> Option<Self> {
        Some(match s.to_ascii_lowercase().as_str() {
            "geojson" | "json" => Self::GeoJson,
            "geojsonl" | "geojsonseq" | "ndjson" | "jsonl" | "ndgeojson" => Self::GeoJsonLines,
            "csv" => Self::Csv,
            _ => return None,
        })
    }

    /// The format `--format` names, else the one the `--out` extension
    /// names.
    pub fn resolve(flag: &str, out: &Path) -> Result<Self, String> {
        const KNOWN: &str = "geojson, geojsonl or csv";
        if !flag.is_empty() {
            return Self::parse(flag)
                .ok_or_else(|| format!("unknown --format '{flag}' (expected {KNOWN})"));
        }
        out.extension()
            .and_then(|e| Self::parse(&e.to_string_lossy()))
            .ok_or_else(|| {
                format!(
                    "cannot tell the format from '{}': name the file .geojson, .geojsonl or \
                     .csv, or pass --format ({KNOWN})",
                    out.display()
                )
            })
    }
}

/// What is exported.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    /// The nodes of a label.
    Label(String),
    /// The relationships of a type.
    RelType(String),
}

impl Target {
    /// How the target reads in a message: `:Building`, `[:SEGMENT]`.
    fn pattern(&self) -> String {
        match self {
            Self::Label(l) => format!(":{l}"),
            Self::RelType(r) => format!("[:{r}]"),
        }
    }
}

/// Which properties ride along.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Select {
    /// Everything but the convention's geometry columns.
    All,
    /// The named ones, and `key`.
    Named(Vec<String>),
    /// `key` only.
    None,
}

/// Convention properties the default leaves out: the geometry is the
/// feature's geometry, and these describe its stored form.
const GEOMETRY_COLUMNS: &[&str] = &["bbox", "srid", "geomType"];

impl Select {
    /// Whether the property `name` is exported. `geom` and `loc` never
    /// are (they are the geometry); `key` always is.
    pub fn keeps(&self, name: &str) -> bool {
        match name {
            "geom" | "loc" => false,
            "key" => true,
            _ => match self {
                Self::All => !GEOMETRY_COLUMNS.contains(&name),
                Self::Named(names) => names.iter().any(|n| n == name),
                Self::None => false,
            },
        }
    }
}

/// The validated options.
#[derive(Debug)]
pub struct Opts {
    pub target: Target,
    /// The checked `--where` fragment.
    pub filter: Option<String>,
    /// `[minLon, minLat, maxLon, maxLat]`.
    pub bbox: Option<[f64; 4]>,
    pub limit: Option<u64>,
    pub select: Select,
    pub rels_as_lines: bool,
    pub format: Format,
    pub out: PathBuf,
    pub overwrite: bool,
}

impl Envelope {
    pub fn opts(&self) -> Result<Opts, String> {
        let target = match (self.label.is_empty(), self.rel_type.is_empty()) {
            (false, true) => Target::Label(self.label.clone()),
            (true, false) => Target::RelType(self.rel_type.clone()),
            _ => return Err("exactly one of --label or --rel-type is required".into()),
        };
        if self.out.is_empty() {
            return Err("--out <path> is required".into());
        }
        let out = PathBuf::from(&self.out);
        let format = Format::resolve(&self.format, &out)?;
        let filter = if self.r#where.trim().is_empty() {
            None
        } else {
            check_fragment("where", &self.r#where)?;
            Some(self.r#where.clone())
        };
        let bbox = if self.bbox.is_empty() {
            None
        } else {
            let r = Window::parse_bbox(&self.bbox)?;
            Some([r.min().x, r.min().y, r.max().x, r.max().y])
        };
        if self.limit < 0 {
            return Err("--limit must be non-negative".into());
        }
        let named: Vec<String> = self
            .props
            .iter()
            .filter(|p| !p.is_empty())
            .cloned()
            .collect();
        let select = match (self.no_props, named.is_empty()) {
            (true, false) => return Err("--props and --no-props cannot be combined".into()),
            (true, true) => Select::None,
            (false, false) => Select::Named(named),
            (false, true) => Select::All,
        };
        if self.rels_as_lines && matches!(target, Target::Label(_)) {
            return Err("--rels-as-lines applies to --rel-type exports only".into());
        }
        Ok(Opts {
            target,
            filter,
            bbox,
            limit: (self.limit > 0).then_some(self.limit as u64),
            select,
            rels_as_lines: self.rels_as_lines,
            format,
            out,
            overwrite: self.overwrite,
        })
    }
}

/// One feature ready for the file.
#[derive(Debug, Clone, PartialEq)]
pub struct Exported {
    /// The node's or relationship's `key`, when it has one: the feature
    /// `id` in GeoJSON, the `key` column in CSV.
    pub key: Option<String>,
    pub geometry: Geometry<f64>,
    pub props: Map<String, Value>,
}

/// What one row of a page turned into.
#[derive(Debug, Clone, PartialEq)]
pub enum Row {
    Feature(Exported),
    /// Nothing to draw: no `geom`, and no `loc` to fall back on.
    NoGeometry,
    /// A `geom` that is not WKT; the text says which row and why.
    Bad(String),
}

/// A stored value as it is exported: scalars and lists of scalars pass
/// through (so numbers stay numbers and booleans booleans); a point
/// becomes its WKT; anything else becomes JSON text. `None` for null.
pub fn export_value(v: &Value) -> Option<Value> {
    match v {
        Value::Null => None,
        Value::String(_) | Value::Number(_) | Value::Bool(_) => Some(v.clone()),
        Value::Array(items) => {
            let scalar = |x: &Value| x.is_string() || x.is_number() || x.is_boolean();
            if items.iter().all(scalar) {
                Some(v.clone())
            } else {
                Some(Value::String(v.to_string()))
            }
        }
        Value::Object(_) => match wire::decode_point(v) {
            Some(c) => Some(Value::String(wkt_io::to_wkt(&Geometry::Point(geo::Point(
                c,
            ))))),
            None => Some(Value::String(v.to_string())),
        },
    }
}

fn key_of(props: &Map<String, Value>) -> Option<String> {
    match props.get("key") {
        Some(Value::String(s)) if !s.is_empty() => Some(s.clone()),
        Some(Value::Number(n)) => Some(n.to_string()),
        _ => None,
    }
}

fn selected(props: &Map<String, Value>, select: &Select) -> Map<String, Value> {
    let mut out = Map::new();
    for (name, v) in props {
        if select.keeps(name) {
            if let Some(v) = export_value(v) {
                out.insert(name.clone(), v);
            }
        }
    }
    out
}

/// A stored `geom`: `Some(Ok)` parsed, `Some(Err)` present but not WKT,
/// `None` absent.
fn stored_geom(props: &Map<String, Value>) -> Option<Result<Geometry<f64>, String>> {
    match props.get("geom") {
        None | Some(Value::Null) => None,
        Some(Value::String(wkt)) => Some(wkt_io::parse(wkt).map_err(|e| e.to_string())),
        Some(other) => Some(Err(format!("it is {other}, not a WKT string"))),
    }
}

/// One row of a node page (`{id, props}`) as a feature.
pub fn node_row(row: &Value, select: &Select) -> Row {
    let empty = Map::new();
    let props = row
        .get("props")
        .and_then(Value::as_object)
        .unwrap_or(&empty);
    let key = key_of(props);
    let geometry = match stored_geom(props) {
        Some(Ok(g)) => g,
        Some(Err(e)) => {
            return Row::Bad(format!(
                "node '{}': its geom cannot be read ({e})",
                key.as_deref().unwrap_or("?")
            ))
        }
        None => match props.get("loc").and_then(wire::decode_point) {
            Some(c) => Geometry::Point(geo::Point(c)),
            None => return Row::NoGeometry,
        },
    };
    Row::Feature(Exported {
        key,
        geometry,
        props: selected(props, select),
    })
}

/// One row of a relationship page (`{id, props, from, to[, fromLoc,
/// toLoc]}`) as a feature. `from` and `to`, the endpoint keys, are added
/// to the properties unless `--no-props` asked for none.
pub fn rel_row(row: &Value, select: &Select, as_lines: bool) -> Row {
    let empty = Map::new();
    let props = row
        .get("props")
        .and_then(Value::as_object)
        .unwrap_or(&empty);
    let key = key_of(props);
    let geometry = match stored_geom(props) {
        Some(Ok(g)) => g,
        Some(Err(e)) => {
            return Row::Bad(format!(
                "relationship '{}' ({} -> {}): its geom cannot be read ({e})",
                key.as_deref().unwrap_or("?"),
                row.get("from").and_then(Value::as_str).unwrap_or("?"),
                row.get("to").and_then(Value::as_str).unwrap_or("?"),
            ))
        }
        None => {
            let end = |name: &str| row.get(name).and_then(wire::decode_point);
            match (as_lines, end("fromLoc"), end("toLoc")) {
                (true, Some(a), Some(b)) if a != b => {
                    Geometry::LineString(geo::LineString(vec![a, b]))
                }
                _ => return Row::NoGeometry,
            }
        }
    };
    let mut out = selected(props, select);
    if *select != Select::None {
        for end in ["from", "to"] {
            if let Some(v) = row.get(end).and_then(export_value) {
                out.insert(end.to_string(), v);
            }
        }
    }
    Row::Feature(Exported {
        key,
        geometry,
        props: out,
    })
}

/// The file being written: features go to `<out>.partial`, which takes
/// the destination's name only when the export completed.
struct Partial {
    tmp: PathBuf,
    dest: PathBuf,
    committed: bool,
}

impl Partial {
    fn create(dest: &Path) -> Result<(Self, File), String> {
        let mut name = dest
            .file_name()
            .ok_or_else(|| format!("--out '{}' names no file", dest.display()))?
            .to_os_string();
        name.push(".partial");
        let tmp = dest.with_file_name(name);
        let file =
            File::create(&tmp).map_err(|e| format!("cannot create {}: {e}", tmp.display()))?;
        Ok((
            Self {
                tmp,
                dest: dest.to_path_buf(),
                committed: false,
            },
            file,
        ))
    }

    /// Give the finished file its name; returns its size in bytes.
    fn commit(mut self) -> Result<u64, String> {
        std::fs::rename(&self.tmp, &self.dest)
            .map_err(|e| format!("cannot write {}: {e}", self.dest.display()))?;
        self.committed = true;
        Ok(std::fs::metadata(&self.dest).map(|m| m.len()).unwrap_or(0))
    }
}

impl Drop for Partial {
    fn drop(&mut self) {
        if !self.committed {
            let _ = std::fs::remove_file(&self.tmp);
        }
    }
}

/// The format-specific writer behind one `write`.
enum Sink<W: Write> {
    GeoJson(GeoJsonWriter<W>),
    Csv(Box<CsvWriter<W>>),
}

impl<W: Write> Sink<W> {
    fn new(w: W, format: Format, columns: &[String]) -> io::Result<Self> {
        Ok(match format {
            Format::GeoJson => Self::GeoJson(GeoJsonWriter::new(w, Framing::Collection)?),
            Format::GeoJsonLines => Self::GeoJson(GeoJsonWriter::new(w, Framing::Lines)?),
            Format::Csv => Self::Csv(Box::new(CsvWriter::new(w, columns)?)),
        })
    }

    fn write(&mut self, f: &Exported) -> io::Result<()> {
        match self {
            Self::GeoJson(w) => w.write(f.key.as_deref(), &f.geometry, &f.props),
            Self::Csv(w) => w.write(f.key.as_deref(), &f.geometry, &f.props),
        }
    }

    /// Features on the writer so far.
    fn written(&self) -> u64 {
        match self {
            Self::GeoJson(w) => w.written(),
            Self::Csv(w) => w.written(),
        }
    }

    /// Finish the document; returns the writer and any property names a
    /// tabular format had no column for.
    fn finish(self) -> io::Result<(W, Vec<String>)> {
        match self {
            Self::GeoJson(w) => Ok((w.finish()?, Vec::new())),
            Self::Csv(w) => {
                let dropped = w.dropped();
                Ok((w.finish()?, dropped))
            }
        }
    }
}

/// Rows asked for per page. The session halves a page that would not fit
/// one response; the loop then keeps the smaller size.
const PAGE: usize = 4096;

fn window_label(opts: &Opts) -> String {
    let mut parts = Vec::new();
    if let Some([a, b, c, d]) = opts.bbox {
        parts.push(format!("bbox={a},{b},{c},{d}"));
    }
    if let Some(l) = opts.limit {
        parts.push(format!("limit={l}"));
    }
    if let Some(w) = &opts.filter {
        parts.push(format!("where={w}"));
    }
    parts.join(" ")
}

/// One export run: the file, then [`export_sink`].
pub fn export<S: Session>(session: &mut S, envelope: Envelope) -> Result<(), String> {
    // Read-only from the first line: a refused invocation must not leave
    // a failed-run record in a store this package never writes to.
    session.run().read_only = true;
    let opts = envelope.opts()?;
    session.run().source = opts.target.pattern();
    session.run().window = window_label(&opts);
    if opts.out.exists() && !opts.overwrite {
        return Err(format!(
            "{} already exists; pass --overwrite to replace it",
            opts.out.display()
        ));
    }

    let (partial, file) = Partial::create(&opts.out)?;
    let (written, limit_reached) = export_sink(session, &opts, BufWriter::new(file))?;
    let bytes = partial.commit()?;

    let pattern = opts.target.pattern();
    let run = session.run();
    run.detail("out", opts.out.display().to_string());
    run.detail("bytes", bytes);
    let headline = format!(
        "exported {written} features from {pattern} to {} ({}, {bytes} bytes){}",
        opts.out.display(),
        opts.format.label(),
        if limit_reached {
            " — stopped at --limit"
        } else {
            ""
        }
    );
    session.finish(&headline, &[]).map_err(String::from)
}

/// The store-to-writer half of an export: the CSV header read, the paged
/// scan, one feature written as it is read. Warnings and the run's
/// details ride the run record; the pair returned is the features written
/// and whether `--limit` stopped the scan. `geo-export` writes a file;
/// the wasm bridge writes an in-memory buffer.
pub fn export_sink<S: Session, W: Write>(
    session: &mut S,
    opts: &Opts,
    out: W,
) -> Result<(u64, bool), String> {
    let is_rel = matches!(opts.target, Target::RelType(_));
    let bbox = opts.bbox.map(|b| {
        if is_rel {
            stmts::rel_in_bbox(b, opts.rels_as_lines)
        } else {
            stmts::node_in_bbox(b)
        }
    });
    let filters: Vec<&str> = [opts.filter.as_deref(), bbox.as_deref()]
        .into_iter()
        .flatten()
        .collect();
    let (page_stmt, names_stmt) = match &opts.target {
        Target::Label(l) => (
            stmts::node_page(l, &filters),
            stmts::node_property_names(l, &filters),
        ),
        Target::RelType(r) => (
            stmts::rel_page(r, &filters, opts.rels_as_lines),
            stmts::rel_property_names(r, &filters),
        ),
    };
    let page_stmt = page_stmt.map_err(|e| e.to_string())?;

    // A table needs its header before the first row: ask the store for
    // the property names up front (one aggregate read), so no property
    // is lost to a header guessed from the first rows.
    let mut columns: Vec<String> = Vec::new();
    if opts.format == Format::Csv {
        let names_stmt = names_stmt.map_err(|e| e.to_string())?;
        let names = session
            .read_rows(&names_stmt, json!({}))
            .map_err(String::from)?;
        columns = names
            .iter()
            .filter_map(|r| r.get("name").and_then(Value::as_str))
            .filter(|n| opts.select.keeps(n))
            .map(str::to_string)
            .collect();
        if is_rel && opts.select != Select::None {
            for end in ["from", "to"] {
                if !columns.iter().any(|c| c == end) {
                    columns.push(end.to_string());
                }
            }
        }
    }

    let io_err = |e: io::Error| format!("cannot write {}: {e}", opts.out.display());
    let mut sink = Sink::new(out, opts.format, &columns).map_err(io_err)?;

    let mut rows_read = 0u64;
    let mut without_geometry = 0u64;
    let mut seen: BTreeSet<String> = BTreeSet::new();
    let mut limit_reached = false;
    let mut after = -1i64;
    let mut page = PAGE;
    'pages: loop {
        // With a limit, ask for no more than is still wanted.
        let want = match opts.limit {
            Some(l) => page.min((l - sink.written()) as usize),
            None => page,
        };
        if want == 0 {
            limit_reached = true;
            break;
        }
        let (rows, next) = session
            .read_page(&page_stmt, after, want)
            .map_err(String::from)?;
        let got = rows.len();
        for row in &rows {
            rows_read += 1;
            let made = if is_rel {
                rel_row(row, &opts.select, opts.rels_as_lines)
            } else {
                node_row(row, &opts.select)
            };
            match made {
                Row::Feature(f) => {
                    sink.write(&f).map_err(io_err)?;
                    if let Select::Named(names) = &opts.select {
                        for n in names {
                            if f.props.contains_key(n) && !seen.contains(n) {
                                seen.insert(n.clone());
                            }
                        }
                    }
                    if opts.limit.is_some_and(|l| sink.written() >= l) {
                        limit_reached = true;
                        break 'pages;
                    }
                }
                Row::NoGeometry => without_geometry += 1,
                Row::Bad(reason) => session.run().skip(reason),
            }
        }
        match next {
            Some(a) => {
                after = a;
                if got < want {
                    // The session shrank the page to fit the response cap.
                    page = got.max(1);
                }
            }
            None => break,
        }
    }

    let written = sink.written();
    let (mut w, dropped) = sink.finish().map_err(io_err)?;
    w.flush().map_err(io_err)?;
    drop(w);

    let pattern = opts.target.pattern();
    if rows_read == 0 {
        session.run().warn(format!(
            "nothing matched {pattern}{}: the file holds no features (geo-describe lists what \
             the store has)",
            if filters.is_empty() {
                ""
            } else {
                " with these filters"
            }
        ));
    }
    if without_geometry > 0 {
        session.run().warn(match &opts.target {
            Target::Label(_) => format!(
                "{without_geometry} {pattern} nodes have neither geom nor loc and were not \
                 exported"
            ),
            Target::RelType(_) if opts.rels_as_lines => format!(
                "{without_geometry} {pattern} relationships have no geom and no two distinct \
                 endpoint locations, and were not exported"
            ),
            Target::RelType(_) => format!(
                "{without_geometry} {pattern} relationships have no geom and were not exported \
                 (--rels-as-lines draws them as straight lines between their endpoints)"
            ),
        });
    }
    if let Select::Named(names) = &opts.select {
        let missing: Vec<&str> = names
            .iter()
            .filter(|n| opts.select.keeps(n) && !seen.contains(*n))
            .map(String::as_str)
            .collect();
        if !missing.is_empty() && written > 0 {
            session.run().warn(format!(
                "--props {} is on none of the exported features",
                missing.join(", ")
            ));
        }
        for n in names
            .iter()
            .filter(|n| matches!(n.as_str(), "geom" | "loc"))
        {
            session.run().warn(format!(
                "--props {n}: the geometry is the feature's geometry and is not repeated as a \
                 property"
            ));
        }
    }
    if !dropped.is_empty() {
        session.run().warn(format!(
            "properties without a column were left out (they appeared after the header was \
             read): {}",
            dropped.join(", ")
        ));
    }

    let run = session.run();
    run.detail("features", written);
    run.detail("rowsRead", rows_read);
    run.detail("withoutGeometry", without_geometry);
    run.detail("format", opts.format.name());
    run.detail("limitReached", limit_reached);
    match &opts.target {
        Target::Label(l) => run.detail("label", l.clone()),
        Target::RelType(r) => run.detail("relType", r.clone()),
    }
    if opts.format == Format::Csv {
        run.detail("columns", json!(columns));
    }

    Ok((written, limit_reached))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn envelope(extra: Value) -> Envelope {
        let mut v = json!({"label": "Building", "out": "b.geojson"});
        for (k, val) in extra.as_object().unwrap() {
            v[k] = val.clone();
        }
        serde_json::from_value(v).unwrap()
    }

    #[test]
    fn the_manifest_and_the_envelope_agree() {
        relate_geo_child::testing::assert_manifest_matches_envelope::<Envelope>(include_str!(
            "../package/extension.json"
        ));
    }

    #[test]
    fn the_format_comes_from_the_flag_or_the_extension() {
        let f = |flag: &str, out: &str| Format::resolve(flag, Path::new(out));
        assert_eq!(f("", "a.geojson").unwrap(), Format::GeoJson);
        assert_eq!(f("", "a.JSON").unwrap(), Format::GeoJson);
        assert_eq!(f("", "a.csv").unwrap(), Format::Csv);
        assert_eq!(f("", "a.geojsonl").unwrap(), Format::GeoJsonLines);
        assert_eq!(f("", "a.ndjson").unwrap(), Format::GeoJsonLines);
        // The flag wins over the extension.
        assert_eq!(f("csv", "a.txt").unwrap(), Format::Csv);
        assert_eq!(f("geojsonl", "a.geojson").unwrap(), Format::GeoJsonLines);
        assert!(f("", "a.txt").unwrap_err().contains("--format"));
        assert!(f("", "noext").unwrap_err().contains("--format"));
        assert!(f("parquet", "a.parquet")
            .unwrap_err()
            .contains("unknown --format"));
    }

    #[test]
    fn exactly_one_target_and_an_output() {
        let e: Envelope = serde_json::from_value(json!({"out": "x.csv"})).unwrap();
        assert!(e.opts().unwrap_err().contains("exactly one"));
        let e = envelope(json!({"rel-type": "SEGMENT"}));
        assert!(e.opts().unwrap_err().contains("exactly one"));
        let e: Envelope = serde_json::from_value(json!({"label": "B"})).unwrap();
        assert!(e.opts().unwrap_err().contains("--out"));
        let e: Envelope =
            serde_json::from_value(json!({"rel-type": "SEGMENT", "out": "s.geojsonl"})).unwrap();
        let o = e.opts().unwrap();
        assert_eq!(o.target, Target::RelType("SEGMENT".into()));
        assert_eq!(o.format, Format::GeoJsonLines);
        assert_eq!(o.select, Select::All);
        assert_eq!(o.limit, None);
    }

    #[test]
    fn flags_are_validated() {
        assert!(envelope(json!({"props": ["a"], "no-props": true}))
            .opts()
            .unwrap_err()
            .contains("cannot be combined"));
        assert!(envelope(json!({"rels-as-lines": true}))
            .opts()
            .unwrap_err()
            .contains("--rel-type"));
        assert!(envelope(json!({"limit": -1}))
            .opts()
            .unwrap_err()
            .contains("--limit"));
        assert!(envelope(json!({"bbox": "1,2,3"}))
            .opts()
            .unwrap_err()
            .contains("--bbox"));
        // A fragment that could change the statement is refused.
        assert!(envelope(json!({"where": "true) DETACH DELETE n //"}))
            .opts()
            .is_err());
        let o = envelope(json!({
            "where": "n.floors > 10", "bbox": "-123,45,-122,46", "limit": 5,
            "props": ["name", ""], "overwrite": true
        }))
        .opts()
        .unwrap();
        assert_eq!(o.filter.as_deref(), Some("n.floors > 10"));
        assert_eq!(o.bbox, Some([-123.0, 45.0, -122.0, 46.0]));
        assert_eq!(o.limit, Some(5));
        assert_eq!(o.select, Select::Named(vec!["name".into()]));
        assert!(o.overwrite);
        assert_eq!(
            window_label(&o),
            "bbox=-123,45,-122,46 limit=5 where=n.floors > 10"
        );
    }

    #[test]
    fn the_default_keeps_everything_but_the_geometry_columns() {
        let all = Select::All;
        for kept in [
            "key",
            "name",
            "floors",
            "areaM2",
            "lengthM",
            "perimeterM",
            "h3r9",
            "sourceSrid",
        ] {
            assert!(all.keeps(kept), "{kept}");
        }
        for left in ["loc", "geom", "bbox", "srid", "geomType"] {
            assert!(!all.keeps(left), "{left}");
        }
        let named = Select::Named(vec!["name".into(), "geomType".into(), "geom".into()]);
        assert!(named.keeps("name") && named.keeps("key"));
        assert!(named.keeps("geomType"), "a named convention column is kept");
        assert!(!named.keeps("floors"));
        assert!(!named.keeps("geom"), "the geometry is never a property");
        let none = Select::None;
        assert!(none.keeps("key"));
        assert!(!none.keeps("name") && !none.keeps("areaM2"));
    }

    fn building() -> Value {
        json!({"id": 7, "props": {
            "key": "b1", "name": "Pioneer Tower", "floors": 42, "height": 120.5,
            "listed": true, "tags": ["office", "tower"], "opened": "1984-05-01T00:00:00Z",
            "geom": "POLYGON((0 0,1 0,1 1,0 1,0 0))", "geomType": "Polygon",
            "bbox": [0.0, 0.0, 1.0, 1.0], "srid": 4326, "areaM2": 12308778361.469452,
            "perimeterM": 443770.917248, "h3r9": "8928308280fffff",
            "loc": {"srid": 4326, "crs": "wgs-84", "longitude": 0.5, "latitude": 0.5}
        }})
    }

    /// Review F-24: the old exporter wrote `{"key": …}` and nothing else.
    #[test]
    fn a_node_exports_its_properties_with_their_types() {
        let Row::Feature(f) = node_row(&building(), &Select::All) else {
            panic!("a feature");
        };
        assert_eq!(f.key.as_deref(), Some("b1"));
        assert_eq!(
            wkt_io::to_wkt(&f.geometry),
            "POLYGON((0 0,1 0,1 1,0 1,0 0))"
        );
        assert_eq!(
            Value::Object(f.props),
            json!({
                "key": "b1", "name": "Pioneer Tower", "floors": 42, "height": 120.5,
                "listed": true, "tags": ["office", "tower"],
                "opened": "1984-05-01T00:00:00Z", "areaM2": 12308778361.469452,
                "perimeterM": 443770.917248, "h3r9": "8928308280fffff"
            })
        );
    }

    #[test]
    fn props_restrict_and_no_props_leaves_the_key() {
        let named = Select::Named(vec!["floors".into(), "nope".into()]);
        let Row::Feature(f) = node_row(&building(), &named) else {
            panic!("a feature");
        };
        assert_eq!(Value::Object(f.props), json!({"key": "b1", "floors": 42}));
        let Row::Feature(f) = node_row(&building(), &Select::None) else {
            panic!("a feature");
        };
        assert_eq!(Value::Object(f.props), json!({"key": "b1"}));
        assert_eq!(f.key.as_deref(), Some("b1"));
    }

    /// Review F-24: a label with only `loc` used to export nothing.
    #[test]
    fn a_loc_only_node_is_a_point() {
        let row = json!({"id": 1, "props": {
            "key": "c1", "kind": "connector",
            "loc": {"srid": 4326, "crs": "wgs-84", "longitude": -122.6775, "latitude": 45.5189}
        }});
        let Row::Feature(f) = node_row(&row, &Select::All) else {
            panic!("a feature");
        };
        assert_eq!(wkt_io::to_wkt(&f.geometry), "POINT(-122.6775 45.5189)");
        assert_eq!(
            Value::Object(f.props),
            json!({"key": "c1", "kind": "connector"})
        );
    }

    #[test]
    fn rows_without_a_geometry_are_told_apart_from_bad_ones() {
        let none = json!({"id": 1, "props": {"key": "n1", "text": "a note"}});
        assert_eq!(node_row(&none, &Select::All), Row::NoGeometry);
        assert_eq!(node_row(&json!({"id": 2}), &Select::All), Row::NoGeometry);
        let bad = json!({"id": 3, "props": {"key": "n3", "geom": "POLYGON((oops"}});
        let Row::Bad(reason) = node_row(&bad, &Select::All) else {
            panic!("bad");
        };
        assert!(reason.contains("node 'n3'"), "{reason}");
        // A non-string geom is not silently replaced by loc.
        let odd = json!({"id": 4, "props": {"key": "n4", "geom": 5,
            "loc": {"longitude": 1.0, "latitude": 2.0}}});
        assert!(matches!(node_row(&odd, &Select::All), Row::Bad(_)));
    }

    #[test]
    fn values_pass_through_or_become_text() {
        assert_eq!(export_value(&json!(null)), None);
        assert_eq!(export_value(&json!(3)), Some(json!(3)));
        assert_eq!(export_value(&json!(2.0)), Some(json!(2.0)));
        assert_eq!(export_value(&json!(false)), Some(json!(false)));
        assert_eq!(export_value(&json!("02134")), Some(json!("02134")));
        assert_eq!(export_value(&json!([1, 2])), Some(json!([1, 2])));
        assert_eq!(export_value(&json!([])), Some(json!([])));
        // A point property that is not `loc` is written as WKT.
        assert_eq!(
            export_value(
                &json!({"srid": 4326, "crs": "wgs-84", "longitude": 1.5, "latitude": 2.0})
            ),
            Some(json!("POINT(1.5 2)"))
        );
        assert_eq!(
            export_value(&json!({"months": 1, "days": 2})),
            Some(json!("{\"days\":2,\"months\":1}"))
        );
        assert_eq!(
            export_value(&json!([{"longitude": 1.0, "latitude": 2.0}])),
            Some(json!("[{\"latitude\":2.0,\"longitude\":1.0}]"))
        );
    }

    fn segment() -> Value {
        json!({"id": 3, "from": "j1", "to": "j2", "props": {
            "key": "w1/0/f", "sourceKey": "w1", "class": "residential", "lengthM": 78.2,
            "car": true, "foot": true, "oneway": false, "name": "SW Alder St",
            "geom": "LINESTRING(-122.678 45.518,-122.677 45.518)",
            "bbox": [-122.678, 45.518, -122.677, 45.518]
        }})
    }

    #[test]
    fn a_relationship_exports_its_line_properties_and_endpoints() {
        let Row::Feature(f) = rel_row(&segment(), &Select::All, false) else {
            panic!("a feature");
        };
        assert_eq!(f.key.as_deref(), Some("w1/0/f"));
        assert_eq!(
            wkt_io::to_wkt(&f.geometry),
            "LINESTRING(-122.678 45.518,-122.677 45.518)"
        );
        assert_eq!(
            Value::Object(f.props),
            json!({
                "key": "w1/0/f", "sourceKey": "w1", "class": "residential", "lengthM": 78.2,
                "car": true, "foot": true, "oneway": false, "name": "SW Alder St",
                "from": "j1", "to": "j2"
            })
        );
        let named = Select::Named(vec!["class".into()]);
        let Row::Feature(f) = rel_row(&segment(), &named, false) else {
            panic!("a feature");
        };
        assert_eq!(
            Value::Object(f.props),
            json!({"key": "w1/0/f", "class": "residential", "from": "j1", "to": "j2"})
        );
        let Row::Feature(f) = rel_row(&segment(), &Select::None, false) else {
            panic!("a feature");
        };
        assert_eq!(Value::Object(f.props), json!({"key": "w1/0/f"}));
    }

    #[test]
    fn a_relationship_without_geom_needs_rels_as_lines() {
        let near = json!({"id": 9, "from": "a", "to": "b", "props": {"distanceM": 41.5},
            "fromLoc": {"longitude": 1.0, "latitude": 2.0},
            "toLoc": {"longitude": 1.5, "latitude": 2.5}});
        assert_eq!(rel_row(&near, &Select::All, false), Row::NoGeometry);
        let Row::Feature(f) = rel_row(&near, &Select::All, true) else {
            panic!("a feature");
        };
        assert_eq!(f.key, None);
        assert_eq!(wkt_io::to_wkt(&f.geometry), "LINESTRING(1 2,1.5 2.5)");
        assert_eq!(
            Value::Object(f.props),
            json!({"distanceM": 41.5, "from": "a", "to": "b"})
        );
        // A self-loop has no line to draw.
        let mut same = near.clone();
        same["toLoc"] = same["fromLoc"].clone();
        assert_eq!(rel_row(&same, &Select::All, true), Row::NoGeometry);
    }

    #[test]
    fn a_partial_file_takes_its_name_only_on_commit() {
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("out.geojson");
        {
            let (_partial, mut f) = Partial::create(&dest).unwrap();
            f.write_all(b"half").unwrap();
            assert!(dir.path().join("out.geojson.partial").exists());
        }
        assert!(!dest.exists(), "an abandoned export leaves no file");
        assert!(!dir.path().join("out.geojson.partial").exists());
        let (partial, mut f) = Partial::create(&dest).unwrap();
        f.write_all(b"whole").unwrap();
        drop(f);
        assert_eq!(partial.commit().unwrap(), 5);
        assert_eq!(std::fs::read_to_string(&dest).unwrap(), "whole");
        assert!(!dir.path().join("out.geojson.partial").exists());
    }

    #[test]
    fn the_sink_counts_what_it_wrote() {
        let Row::Feature(f) = node_row(&building(), &Select::All) else {
            panic!("a feature");
        };
        let mut sink =
            Sink::new(Vec::new(), Format::Csv, &["name".into(), "floors".into()]).unwrap();
        sink.write(&f).unwrap();
        sink.write(&f).unwrap();
        assert_eq!(sink.written(), 2);
        let (buf, dropped) = sink.finish().unwrap();
        let text = String::from_utf8(buf).unwrap();
        assert!(text.starts_with("key,geom,name,floors\n"), "{text}");
        assert!(text.contains("b1,\"POLYGON((0 0,1 0,1 1,0 1,0 0))\",Pioneer Tower,42"));
        assert!(dropped.contains(&"height".to_string()));
        let mut sink = Sink::new(Vec::new(), Format::GeoJsonLines, &[]).unwrap();
        sink.write(&f).unwrap();
        assert_eq!(sink.written(), 1);
        let (buf, dropped) = sink.finish().unwrap();
        assert!(dropped.is_empty());
        let v: Value = serde_json::from_slice(&buf).unwrap();
        assert_eq!(v["id"], "b1");
        assert_eq!(v["properties"]["floors"], 42);
    }
}
