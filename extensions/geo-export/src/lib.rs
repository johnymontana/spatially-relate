//! `geo-export` (plan §6.7): paged reads → a file. Writes no graph, so
//! the session byte budget is irrelevant; the run still ends with
//! `report_output`. This release writes GeoJSON and CSV (WKT);
//! GeoParquet/FlatGeobuf writers are the deferred arrow chunk.

use relate_geo::wire;
use relate_geo::wkt_io;
use relate_geo_child::{session::RealSession, statements, RunRecord};
use relate_geo_io::geojson_writer;
use relate_geo_io::Window;
use serde::Deserialize;
use serde_json::{Map, Value};

#[derive(Debug, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct Envelope {
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub rel_type: String,
    #[serde(default)]
    pub r#where: String,
    #[serde(default = "d_format")]
    pub format: String,
    #[serde(default)]
    pub out: String,
    #[serde(default)]
    pub props: Vec<String>,
    #[serde(default)]
    pub rels_as_lines: bool,
    #[serde(default)]
    pub bbox: String,
}

fn d_format() -> String {
    "geojson".into()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    GeoJson,
    Csv,
}

pub struct Opts {
    pub label: Option<String>,
    pub rel_type: Option<String>,
    pub r#where: Option<String>,
    pub format: Format,
    pub out: std::path::PathBuf,
    pub props: Vec<String>,
    pub rels_as_lines: bool,
    pub bbox: Option<geo::Rect<f64>>,
}

impl Envelope {
    pub fn opts(&self) -> Result<Opts, String> {
        let format = match self.format.as_str() {
            "geojson" => Format::GeoJson,
            "csv" => Format::Csv,
            other => {
                return Err(format!(
                    "--format {other} lands with the arrow writers; this release writes geojson and csv"
                ))
            }
        };
        let opt = |s: &String| (!s.is_empty()).then(|| s.clone());
        let (label, rel_type) = (opt(&self.label), opt(&self.rel_type));
        if label.is_some() == rel_type.is_some() {
            return Err("exactly one of --label or --rel-type is required".into());
        }
        if self.out.is_empty() {
            return Err("--out <path> is required".into());
        }
        let bbox = if self.bbox.is_empty() {
            None
        } else {
            Some(Window::parse_bbox(&self.bbox)?)
        };
        Ok(Opts {
            label,
            rel_type,
            r#where: opt(&self.r#where),
            format,
            out: std::path::PathBuf::from(&self.out),
            props: self.props.clone(),
            rels_as_lines: self.rels_as_lines,
            bbox,
        })
    }
}

/// Keep the requested `--props`, plus the convention columns.
fn pick_props(row: &Value, props: &[String]) -> Map<String, Value> {
    let mut out = Map::new();
    for (k, v) in row.as_object().into_iter().flatten() {
        if matches!(
            k.as_str(),
            "id" | "geom" | "loc" | "a" | "b" | "geomA" | "geomB"
        ) {
            continue;
        }
        if !props.is_empty() && !props.iter().any(|p| p == k) && k != "key" {
            continue;
        }
        out.insert(k.clone(), v.clone());
    }
    out
}

/// Whether a geometry passes the bbox clip.
fn in_clip(geom: &geo::Geometry<f64>, bbox: &Option<geo::Rect<f64>>) -> bool {
    use geo::BoundingRect;
    let Some(clip) = bbox else { return true };
    let Some(r) = geom.bounding_rect() else {
        return false;
    };
    !(r.max().x < clip.min().x
        || r.min().x > clip.max().x
        || r.max().y < clip.min().y
        || r.min().y > clip.max().y)
}

/// The export run.
pub fn export(mut session: RealSession, envelope: Envelope) -> Result<(), String> {
    let opts = envelope.opts()?;
    let mut features = Vec::new();

    if let Some(label) = &opts.label {
        let stmt = statements::paged_read(label, &["geom"], opts.r#where.as_deref())
            .map_err(|e| e.to_string())?;
        let mut after = -1;
        loop {
            let (page, next) = session.read_page(&stmt, after, 512).map_err(String::from)?;
            if page.is_empty() {
                break;
            }
            for row in &page {
                let key = row
                    .get("key")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                let Some(wkt) = row.get("geom").and_then(Value::as_str) else {
                    continue;
                };
                let geom = wkt_io::parse(wkt).map_err(|e| format!("key '{key}': {e}"))?;
                if !in_clip(&geom, &opts.bbox) {
                    continue;
                }
                features.push(relate_geo::model::Feature {
                    key,
                    geometry: geom,
                    props: pick_props(row, &opts.props),
                });
            }
            match next {
                Some(a) => after = a,
                None => break,
            }
        }
    } else {
        // Relationship export: each rel's own `geom`, or a two-point line
        // between endpoint `loc`s when --rels-as-lines.
        let rel = opts.rel_type.as_ref().unwrap();
        let stmt = rel_read(rel, opts.r#where.as_deref(), opts.rels_as_lines)
            .map_err(|e| e.to_string())?;
        let mut after = -1;
        loop {
            let (page, next) = session.read_page(&stmt, after, 512).map_err(String::from)?;
            if page.is_empty() {
                break;
            }
            for row in &page {
                let key = row
                    .get("key")
                    .and_then(Value::as_str)
                    .map(str::to_string)
                    .unwrap_or_else(|| {
                        row.get("id")
                            .and_then(Value::as_i64)
                            .map(|i| i.to_string())
                            .unwrap_or_default()
                    });
                let geom: Option<Result<geo::Geometry<f64>, String>> =
                    if let Some(wkt) = row.get("geom").and_then(Value::as_str) {
                        Some(wkt_io::parse(wkt).map_err(|e| e.to_string()))
                    } else if opts.rels_as_lines {
                        match (
                            row.get("geomA").and_then(wire::decode_point),
                            row.get("geomB").and_then(wire::decode_point),
                        ) {
                            (Some(a), Some(b)) if a != b => {
                                Some(Ok(geo::Geometry::LineString(geo::LineString(vec![a, b]))))
                            }
                            (Some(a), _) => Some(Ok(geo::Geometry::Point(geo::Point(a)))),
                            _ => None,
                        }
                    } else {
                        None
                    };
                let Some(geom) = geom else { continue };
                let geom = geom?;
                if !in_clip(&geom, &opts.bbox) {
                    continue;
                }
                features.push(relate_geo::model::Feature {
                    key,
                    geometry: geom,
                    props: pick_props(row, &opts.props),
                });
            }
            match next {
                Some(a) => after = a,
                None => break,
            }
        }
    }

    let count = features.len() as u64;
    let mut f = std::fs::File::create(&opts.out)
        .map_err(|e| format!("cannot create {}: {e}", opts.out.display()))?;
    match opts.format {
        Format::GeoJson => {
            geojson_writer::write_feature_collection(&mut f, features.into_iter())
                .map_err(|e| e.to_string())?;
        }
        Format::Csv => {
            relate_geo_io::csv_writer::write_csv(&mut f, features).map_err(|e| e.to_string())?;
        }
    }

    session
        .record_run(&RunRecord {
            tool: "geo-export",
            source: opts
                .label
                .clone()
                .unwrap_or_else(|| format!("-[:{}]-", opts.rel_type.as_deref().unwrap())),
            window: opts
                .bbox
                .map(|_| "bbox=clipped".to_string())
                .unwrap_or_default(),
            next_offset: None,
            written: count,
        })
        .map_err(String::from)?;
    session
        .report_output(
            &format!("exported {count} features to {}", opts.out.display()),
            &[],
        )
        .map_err(String::from)?;
    Ok(())
}

/// The relationship read: rel `geom` if present, endpoint `loc`s when
/// lines are wanted.
fn rel_read(
    rel_type: &str,
    extra_where: Option<&str>,
    with_endpoints: bool,
) -> Result<String, relate_geo::Error> {
    let r = relate_geo_child::ident(rel_type)?;
    let w = extra_where
        .map(|w| format!("AND ({w})"))
        .unwrap_or_default();
    let endpoints = if with_endpoints {
        ", a.loc AS geomA, b.loc AS geomB"
    } else {
        ""
    };
    Ok(format!(
        "MATCH (a)-[r:{r}]->(b) WHERE id(r) > $after {w} \
         RETURN id(r) AS id, r.key AS key, r.geom AS geom{endpoints} \
         ORDER BY id(r) LIMIT $limit"
    ))
}
