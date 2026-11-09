//! The `geo-import` import logic (plan §6.1): open the source *after* the
//! handshake, reproject to WGS 84, simplify, encode the §3.1 property set,
//! stream rows under the session budget, and stop at a clean feature
//! boundary with a `GeoImportRun` record and a continuation command.

use relate_geo::grid;
use relate_geo::model::StoredGeometry;
use relate_geo::simplify::{enforce_vertex_cap, simplify_m};
use relate_geo_child::{session::RealSession, statements, RunRecord, WriteStatus};
use relate_geo_io::csv_wkt::CsvSource;
use relate_geo_io::geojson_reader::GeoJsonSource;
use relate_geo_io::{FeatureSource, Window};
use serde::Deserialize;
use serde_json::Map;
use std::path::PathBuf;

/// The request envelope: resolved flag values keyed by the manifest's
/// flag names verbatim (kebab-case), the positional verbatim.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct Envelope {
    #[serde(rename = "FILE", default)]
    pub file: Option<String>,
    #[serde(default = "default_label")]
    pub label: String,
    #[serde(default)]
    pub layer: String,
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
    #[serde(default = "default_true")]
    pub point_index: bool,
    #[serde(default)]
    pub props: Vec<String>,
    #[serde(default)]
    pub layer_node: bool,
}

fn default_label() -> String {
    "Feature".into()
}
fn default_max_vertices() -> i64 {
    50_000
}
fn default_true() -> bool {
    true
}

/// The validated, lowered options.
#[derive(Debug)]
pub struct Opts {
    pub file: PathBuf,
    pub label: String,
    pub layer: Option<String>,
    pub key: Option<String>,
    pub srid: Option<i64>,
    pub wkt_column: Option<String>,
    pub lon_column: Option<String>,
    pub lat_column: Option<String>,
    pub simplify_m: f64,
    pub max_vertices: usize,
    pub h3_res: Vec<h3o::Resolution>,
    pub window: Window,
    pub point_index: bool,
    pub props: Vec<String>,
}

impl Envelope {
    pub fn opts(&self) -> Result<Opts, String> {
        let file = self
            .file
            .as_ref()
            .ok_or_else(|| "the FILE positional is required".to_string())?;
        let file = PathBuf::from(file);
        if !file.is_file() {
            return Err(format!("not a file: {}", file.display()));
        }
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
        let window = Window {
            bbox,
            offset: self.offset as usize,
            limit: (self.limit > 0).then_some(self.limit as usize),
        };
        let opt = |s: &String| (!s.is_empty()).then(|| s.clone());
        Ok(Opts {
            file,
            label: self.label.clone(),
            layer: opt(&self.layer),
            key: opt(&self.key),
            srid,
            wkt_column: opt(&self.wkt_column),
            lon_column: opt(&self.lon_column),
            lat_column: opt(&self.lat_column),
            simplify_m: self.simplify_m as f64,
            max_vertices: self.max_vertices.max(0) as usize,
            h3_res,
            window,
            point_index: self.point_index,
            props: self.props.clone(),
        })
    }
}

/// Open the source by extension. GeoJSON and CSV ship in M1; Shapefile,
/// FlatGeobuf, GeoParquet, GeoPackage and GPX land with M2.
pub fn open_source(opts: &Opts) -> Result<Box<dyn FeatureSource>, String> {
    let ext = opts
        .file
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    match ext.as_str() {
        "geojson" | "json" => Ok(Box::new(GeoJsonSource::new(
            &opts.file,
            opts.key.clone(),
            opts.props.clone(),
        ))),
        "csv" => Ok(Box::new(CsvSource::new(
            &opts.file,
            opts.wkt_column.clone(),
            opts.lon_column.clone(),
            opts.lat_column.clone(),
            opts.key.clone(),
            opts.props.clone(),
        ))),
        "shp" => Ok(Box::new(relate_geo_io::shapefile::ShapefileSource::new(
            &opts.file,
            opts.key.clone(),
        ))),
        "fgb" => Ok(Box::new(relate_geo_io::flatgeobuf::FlatgeobufSource::new(
            &opts.file,
        ))),
        "parquet" | "geoparquet" => Ok(Box::new(relate_geo_io::geoparquet::GeoparquetSource::new(
            &opts.file,
        ))),
        "gpkg" => Ok(Box::new(relate_geo_io::geopackage::GpkgSource::new(
            &opts.file,
            opts.layer.clone(),
        ))),
        "gpx" => Ok(Box::new(relate_geo_io::gpx::GpxSource::new(&opts.file))),
        other => Err(format!(
            "unsupported format '.{other}': geo-import reads GeoJSON, CSV, Shapefile (.shp), \
             FlatGeobuf (.fgb), GeoParquet (.parquet), GeoPackage (.gpkg) and GPX (.gpx)"
        )),
    }
}

/// One import over the session.
pub fn import(mut session: RealSession, envelope: Envelope) -> Result<(), String> {
    let opts = envelope.opts()?;
    let mut source = open_source(&opts)?;
    let schema = source
        .schema()
        .map_err(|e| format!("cannot read {}: {e}", opts.file.display()))?;
    let source_srid = opts.srid.or(schema.srid);

    // Schema before the first write (§6.1).
    let mut ddl = vec![statements::range_index(&opts.label).map_err(|e| e.to_string())?];
    if opts.point_index {
        ddl.push(statements::point_index(&opts.label).map_err(|e| e.to_string())?);
    }
    session.ensure_schema(&ddl).map_err(String::from)?;

    let statement = statements::merge_feature(&opts.label, !opts.h3_res.is_empty())
        .map_err(|e| e.to_string())?;

    let mut extent: Option<[f64; 4]> = None;
    let mut produced: u64 = 0;
    let mut iter_err: Option<String> = None;

    let features = source
        .read(&opts.window)
        .map_err(|e| format!("cannot read {}: {e}", opts.file.display()))?;
    let rows = features.map_while(|item| {
        let f = match item {
            Ok(f) => f,
            Err(e) => {
                iter_err = Some(e.to_string());
                return None;
            }
        };
        match encode_row(&f, source_srid, &opts) {
            Ok(row) => {
                produced += 1;
                if let Some(b) = row.get("bbox").and_then(|b| b.as_array()) {
                    let b: Vec<f64> = b.iter().filter_map(|x| x.as_f64()).collect();
                    if b.len() == 4 {
                        extent = Some(match extent {
                            None => [b[0], b[1], b[2], b[3]],
                            Some(e) => [
                                e[0].min(b[0]),
                                e[1].min(b[1]),
                                e[2].max(b[2]),
                                e[3].max(b[3]),
                            ],
                        });
                    }
                }
                Some(row)
            }
            Err(e) => {
                iter_err = Some(e);
                None
            }
        }
    });

    let status = session
        .write_budgeted(&statement, rows)
        .map_err(String::from)?;
    if let Some(e) = iter_err {
        return Err(e);
    }
    let (written, next_offset) = match status {
        WriteStatus::Done => (produced, None),
        WriteStatus::BudgetExhausted { written: n } => {
            (n as u64, Some(opts.offset_label() + n as i64))
        }
    };

    session
        .record_run(&RunRecord {
            tool: "geo-import",
            source: opts.file.display().to_string(),
            window: window_label(&opts),
            next_offset,
            written,
        })
        .map_err(String::from)?;

    let (summary, starters) = summarize(&opts, written, next_offset, extent);
    session
        .report_output(&summary, &starters)
        .map_err(String::from)?;
    Ok(())
}

/// Reproject, simplify, cap, and encode one feature into its write row.
fn encode_row(
    f: &relate_geo::model::Feature,
    source_srid: Option<i64>,
    opts: &Opts,
) -> Result<serde_json::Value, String> {
    let geom = relate_geo::crs::to_wgs84(&f.geometry, source_srid)
        .map_err(|e| format!("feature '{}': {e}", f.key))?;
    let geom = simplify_m(&geom, opts.simplify_m);
    let geom = enforce_vertex_cap(&geom, &f.key, opts.max_vertices).map_err(|e| e.to_string())?;
    let stored = StoredGeometry::encode(&geom).map_err(|e| e.to_string())?;
    let mut h3 = Map::new();
    for res in &opts.h3_res {
        let cell = grid::cell_of(
            geo::Coord {
                x: stored.lon,
                y: stored.lat,
            },
            *res,
        )
        .map_err(|e| e.to_string())?;
        h3.insert(
            format!("h3r{}", u8::from(*res)),
            serde_json::Value::String(cell),
        );
    }
    Ok(stored.row(&f.key, source_srid, f.props.clone(), h3))
}

fn window_label(opts: &Opts) -> String {
    let mut s = format!("offset={}", opts.offset_label());
    if let Some(l) = opts.window.limit {
        s.push_str(&format!(" limit={l}"));
    }
    if opts.window.bbox.is_some() {
        s.push_str(" bbox=clipped");
    }
    s
}

impl Opts {
    fn offset_label(&self) -> i64 {
        self.window.offset as i64
    }
}

/// Compose the summary line and the three starter queries (§6.1).
pub fn summarize(
    opts: &Opts,
    written: u64,
    next_offset: Option<i64>,
    extent: Option<[f64; 4]>,
) -> (String, Vec<String>) {
    let l = &opts.label;
    let mut text = format!(
        "imported {written} features into :{l} from {}",
        opts.file.display()
    );
    if let Some(next) = next_offset {
        text.push_str(&format!(
            " — the session byte budget ran out; continue with: relate run geo-import {} --label {l} --offset {next}",
            opts.file.display()
        ));
    }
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

    /// The envelope's keys are the manifest's flag names verbatim
    /// (kebab-case) and the positional rides under its declared name —
    /// the spike finding docs/spike.md §5 pins.
    #[test]
    fn the_envelope_decodes_kebab_case_flags() {
        let e: Envelope = serde_json::from_value(serde_json::json!({
            "FILE": concat!(env!("CARGO_MANIFEST_DIR"), "/../../fixtures/downtown-buildings.geojson"),
            "label": "Building",
            "srid": 3857,
            "wkt-column": "geom",
            "simplify-m": 10,
            "max-vertices": 100,
            "h3": ["8", "9"],
            "bbox": "-123,45,-122,46",
            "limit": 10,
            "offset": 5,
            "point-index": false,
            "props": ["name"],
            "layer-node": true
        }))
        .unwrap();
        assert!(e
            .file
            .as_deref()
            .unwrap()
            .ends_with("downtown-buildings.geojson"));
        assert_eq!(e.srid, 3857);
        assert_eq!(e.wkt_column, "geom");
        assert_eq!(e.max_vertices, 100);
        assert_eq!(e.h3, vec!["8".to_string(), "9".to_string()]);
        assert!(!e.point_index);
        let o = e.opts().unwrap();
        assert_eq!(o.max_vertices, 100);
        assert_eq!(o.window.offset, 5);
        assert_eq!(o.window.limit, Some(10));
        assert!(o.window.bbox.is_some());
        assert_eq!(o.h3_res.len(), 2);
    }

    #[test]
    fn defaults_and_refusals() {
        let e: Envelope = serde_json::from_value(serde_json::json!({})).unwrap();
        assert_eq!(e.label, "Feature");
        assert!(e.point_index);
        // FILE is required; a missing file refuses; a bad bbox refuses.
        assert!(e.opts().is_err());
        let mut e = e;
        e.file = Some("no-such-file.geojson".into());
        assert_eq!(e.opts().unwrap_err(), "not a file: no-such-file.geojson");
        let fixture = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../fixtures/downtown-buildings.geojson"
        );
        e.file = Some(fixture.into());
        e.bbox = "1,2,3".into();
        assert!(e.opts().unwrap_err().contains("--bbox"));
    }
}
