//! The transportation theme: connectors and segments, plus the derived
//! routable form — `(:Connector)-[:SEGMENT]->(:Connector)` split at every
//! interior connector (plan §6.4). The parquet decode is narrow: `id`,
//! `geometry` (WKB), `connectors` (list of `{connector_id, at}`), `class`,
//! `subtype`.

use geo::Coord;
use serde_json::Value;

use crate::cypher;
use crate::{parquet_files, starters, stop_status, Opts, ThemeOutcome};
use relate_geo::model::StoredGeometry;
use relate_geo_child::session::RealSession;

/// Run the transportation theme: connectors, segment nodes with
/// `ENDPOINT` edges, and the derived routable `(:Connector)-[:SEGMENT]->`
/// graph (§6.4).
pub fn run(session: &mut RealSession, opts: &Opts) -> Result<ThemeOutcome, String> {
    let connectors = read_connectors(opts)?;
    let segments = read_segments(opts)?;

    // Connectors.
    let conn_rows = connectors
        .iter()
        .map(|c| serde_json::json!({"key": c.id, "lon": c.coord.x, "lat": c.coord.y}));
    session
        .write_budgeted(cypher::merge_connector(), conn_rows)
        .map_err(String::from)?;

    // Segment nodes with the §3.1 set, plus ENDPOINT membership edges.
    let seg_rows: Vec<Value> = segments
        .iter()
        .map(|s| -> Result<Value, String> {
            let geom = geo::Geometry::LineString(s.line.clone());
            let stored = StoredGeometry::encode(&geom).map_err(|e| e.to_string())?;
            Ok(stored.row(&s.id, Some(4326), Default::default(), Default::default()))
        })
        .collect::<Result<_, _>>()?;
    let status = session
        .write_budgeted(cypher::merge_segment_node(), seg_rows.into_iter())
        .map_err(String::from)?;
    let (written_segments, seg_next) = stop_status(status, 0, opts.offset);

    let ep_rows: Vec<Value> = segments
        .iter()
        .flat_map(|s| {
            s.connectors
                .iter()
                .map(move |(cid, at)| serde_json::json!({"c": cid, "s": s.id, "at": at}))
        })
        .collect();
    let n_endpoints = ep_rows.len() as u64;
    session
        .write_budgeted(cypher::merge_endpoint(), ep_rows.into_iter())
        .map_err(String::from)?;

    // The derived routable graph.
    let mut edge_rows = Vec::new();
    for s in &segments {
        for e in split_segment(s) {
            let geom = geo::Geometry::LineString(e.line);
            let stored = StoredGeometry::encode(&geom).map_err(|e| e.to_string())?;
            let mut props = serde_json::Map::new();
            if let Some(m) = stored.length_m {
                props.insert("lengthM".into(), serde_json::json!(m));
            }
            if let Some(c) = &e.class {
                props.insert("class".into(), serde_json::json!(c));
            }
            props.insert("geom".into(), serde_json::json!(stored.geom));
            props.insert(
                "bbox".into(),
                Value::Array(stored.bbox.iter().map(|v| serde_json::json!(v)).collect()),
            );
            edge_rows.push(serde_json::json!({
                "key": e.key, "from": e.from, "to": e.to, "props": props,
            }));
        }
    }
    let n_edges = edge_rows.len() as u64;
    session
        .write_budgeted(cypher::merge_routable_segment(), edge_rows.into_iter())
        .map_err(String::from)?;

    let written = connectors.len() as u64 + written_segments + n_endpoints + n_edges;
    Ok(ThemeOutcome {
        written,
        next_offset: seg_next,
        summary: format!(
            "imported {} connectors, {written_segments} segments ({n_endpoints} endpoints), {n_edges} routable edges",
            connectors.len()
        ),
        starters: [
            starters("Segment"),
            vec!["MATCH (a:Connector)-[s:SEGMENT]->(b:Connector) RETURN a.key, b.key, round(s.lengthM) AS m LIMIT 25".into()],
        ]
        .concat(),
    })
}

/// Read connector parquet files: `id` + `geometry` (WKB point).
fn read_connectors(opts: &Opts) -> Result<Vec<Connector>, String> {
    let mut out = Vec::new();
    for file in parquet_files(&opts.path, "connector")? {
        decode_parquet(
            &file,
            &["id", "geometry"],
            &mut |cols| {
                let id = as_str(cols.get("id"))?;
                let coord = decode_point(cols.get("geometry"))?;
                Some(Connector { id, coord })
            },
            &mut out,
        )?;
    }
    Ok(out)
}

/// Read segment parquet files: `id`, `geometry` (WKB linestring),
/// `connectors` (list of `{connector_id, at}`), `class`, `subtype`.
fn read_segments(opts: &Opts) -> Result<Vec<SegmentRow>, String> {
    let mut out = Vec::new();
    for file in parquet_files(&opts.path, "segment")? {
        decode_parquet(
            &file,
            &["id", "geometry", "connectors", "class", "subtype"],
            &mut |cols| {
                let id = as_str(cols.get("id"))?;
                let line = decode_linestring(cols.get("geometry"))?;
                let connectors = decode_connectors(cols.get("connectors"));
                let class = cols
                    .get("class")
                    .and_then(|v| v.as_str().map(str::to_string));
                let subtype = cols
                    .get("subtype")
                    .and_then(|v| v.as_str().map(str::to_string));
                Some(SegmentRow {
                    id,
                    line,
                    connectors,
                    class,
                    subtype,
                })
            },
            &mut out,
        )?;
    }
    Ok(out)
}

/// The narrow arrow decode: stream record batches, project the named
/// columns to per-row JSON-ish values. Only the shapes Overture ships are
/// handled (utf8/binary/list-of-struct); anything else is skipped, not an
/// error.
fn decode_parquet<T>(
    file: &std::path::Path,
    columns: &[&str],
    row_fn: &mut dyn FnMut(std::collections::HashMap<String, Value>) -> Option<T>,
    out: &mut Vec<T>,
) -> Result<(), String> {
    use parquet::arrow::arrow_reader::ParquetRecordBatchReaderBuilder;
    let f = std::fs::File::open(file).map_err(|e| format!("{}: {e}", file.display()))?;
    let builder = ParquetRecordBatchReaderBuilder::try_new(f).map_err(|e| e.to_string())?;
    let reader = builder.build().map_err(|e| e.to_string())?;
    for batch in reader {
        let batch = batch.map_err(|e| e.to_string())?;
        let n = batch.num_rows();
        for i in 0..n {
            let mut cols = std::collections::HashMap::new();
            for name in columns {
                let Some(col) = batch.column_by_name(name) else {
                    continue;
                };
                if let Some(v) = cell_json(col.as_ref(), i) {
                    cols.insert(name.to_string(), v);
                }
            }
            if let Some(row) = row_fn(cols) {
                out.push(row);
            }
        }
    }
    Ok(())
}

/// One arrow cell as JSON (the narrow shape set above).
fn cell_json(col: &dyn arrow_array::Array, row: usize) -> Option<Value> {
    use arrow_array::{Array, BinaryArray, ListArray, StringArray, StructArray};
    if col.is_null(row) {
        return None;
    }
    if let Some(a) = col.as_any().downcast_ref::<StringArray>() {
        return Some(Value::String(a.value(row).to_string()));
    }
    if let Some(a) = col.as_any().downcast_ref::<arrow_array::LargeStringArray>() {
        return Some(Value::String(a.value(row).to_string()));
    }
    if let Some(a) = col.as_any().downcast_ref::<BinaryArray>() {
        return Some(Value::Array(
            a.value(row).iter().map(|b| Value::from(*b)).collect(),
        ));
    }
    if let Some(a) = col.as_any().downcast_ref::<arrow_array::Float64Array>() {
        return Some(Value::from(a.value(row)));
    }
    if let Some(a) = col.as_any().downcast_ref::<ListArray>() {
        let v = a.value(row);
        let mut items = Vec::new();
        for j in 0..v.len() {
            if let Some(s) = v.as_any().downcast_ref::<StructArray>() {
                let mut m = serde_json::Map::new();
                for (fi, field) in s.fields().iter().enumerate() {
                    if let Some(x) = cell_json(s.column(fi).as_ref(), j) {
                        m.insert(field.name().clone(), x);
                    }
                }
                items.push(Value::Object(m));
            } else if let Some(x) = cell_json(v.as_ref(), j) {
                items.push(x);
            }
        }
        return Some(Value::Array(items));
    }
    None
}

fn as_str(v: Option<&Value>) -> Option<String> {
    v.and_then(Value::as_str).map(str::to_string)
}

/// WKB bytes ride as a JSON byte array (the narrow decode's Binary form).
fn wkb_bytes(v: Option<&Value>) -> Option<Vec<u8>> {
    let Value::Array(bytes) = v? else { return None };
    bytes
        .iter()
        .map(Value::as_u64)
        .map(|b| b.map(|b| b as u8))
        .collect()
}

fn decode_point(v: Option<&Value>) -> Option<Coord<f64>> {
    let bytes = wkb_bytes(v)?;
    let g = relate_geo_io::wkb::parse_wkb(&bytes).ok()?;
    match g {
        geo::Geometry::Point(p) => Some(p.0),
        _ => None,
    }
}

fn decode_linestring(v: Option<&Value>) -> Option<geo::LineString<f64>> {
    let bytes = wkb_bytes(v)?;
    match relate_geo_io::wkb::parse_wkb(&bytes).ok()? {
        geo::Geometry::LineString(ls) => Some(ls),
        _ => None,
    }
}

/// The connectors list: `[{connector_id, at}, …]`.
fn decode_connectors(v: Option<&Value>) -> Vec<(String, f64)> {
    let Some(Value::Array(items)) = v else {
        return Vec::new();
    };
    items
        .iter()
        .filter_map(|item| {
            let m = item.as_object()?;
            let id = m.get("connector_id").and_then(Value::as_str)?.to_string();
            let at = m.get("at").and_then(Value::as_f64)?;
            Some((id, at))
        })
        .collect()
}

/// One connector (Overture `connector` type).
#[derive(Debug, Clone)]
pub struct Connector {
    pub id: String,
    pub coord: Coord<f64>,
}

/// One segment with its linearly-referenced connectors.
#[derive(Debug, Clone)]
pub struct SegmentRow {
    pub id: String,
    pub line: geo::LineString<f64>,
    /// (connector_id, at ∈ [0,1]); always contains the 0/1 endpoints in
    /// real data.
    pub connectors: Vec<(String, f64)>,
    pub class: Option<String>,
    pub subtype: Option<String>,
}

/// The derived routable edge: one piece of a segment between consecutive
/// connectors.
#[derive(Debug, Clone)]
pub struct RoutableEdge {
    pub key: String,
    pub from: String,
    pub to: String,
    pub line: geo::LineString<f64>,
    pub class: Option<String>,
}

/// Split a segment at its interior connectors (§6.4). `at` values are
/// fractions along the line; pieces outside [0,1] or degenerate are
/// skipped. Returns edges ordered along the segment.
pub fn split_segment(seg: &SegmentRow) -> Vec<RoutableEdge> {
    let mut cuts: Vec<(String, f64)> = seg.connectors.clone();
    cuts.sort_by(|a, b| a.1.total_cmp(&b.1));
    cuts.dedup_by(|a, b| a.1 == b.1);
    let mut out = Vec::new();
    for pair in cuts.windows(2) {
        let (from_id, a) = &pair[0];
        let (to_id, b) = &pair[1];
        if b - a < 1e-12 || *a < -1e-9 || *b > 1.0 + 1e-9 {
            continue;
        }
        let Some(piece) = line_substring(&seg.line, (*a).max(0.0), (*b).min(1.0)) else {
            continue;
        };
        if piece.0.len() < 2 {
            continue;
        }
        out.push(RoutableEdge {
            key: format!("{}/{}-{}", seg.id, out.len(), to_id),
            from: from_id.clone(),
            to: to_id.clone(),
            line: piece,
            class: seg.class.clone(),
        });
    }
    out
}

/// The [a, b] fraction range of a linestring (Euclidean). geo 0.33 has no
/// substring; this walks the polyline once, interpolating the cut points.
fn line_substring(ls: &geo::LineString<f64>, a: f64, b: f64) -> Option<geo::LineString<f64>> {
    let total: f64 = ls
        .lines()
        .map(|l| {
            let d = l.end - l.start;
            (d.x * d.x + d.y * d.y).sqrt()
        })
        .sum();
    if total == 0.0 {
        return None;
    }
    let (start_d, end_d) = (a * total, b * total);
    let mut out: Vec<Coord<f64>> = Vec::new();
    let mut acc = 0.0;
    for line in ls.lines() {
        let d = line.end - line.start;
        let seg_len = (d.x * d.x + d.y * d.y).sqrt();
        let seg_end = acc + seg_len;
        if seg_end < start_d || acc > end_d {
            acc = seg_end;
            continue;
        }
        if acc >= start_d && acc <= end_d && out.last().map(|c| *c != line.start).unwrap_or(true) {
            out.push(line.start);
        }
        if start_d > acc && start_d <= seg_end {
            let t = (start_d - acc) / seg_len.max(f64::EPSILON);
            out.push(line.start + d * t);
        }
        if end_d >= acc && end_d <= seg_end {
            let t = (end_d - acc) / seg_len.max(f64::EPSILON);
            out.push(line.start + d * t);
        }
        acc = seg_end;
    }
    // Dedupe consecutive equals, keep order.
    let mut dedup: Vec<Coord<f64>> = Vec::with_capacity(out.len());
    for c in out {
        if dedup.last().map(|p| *p != c).unwrap_or(true) {
            dedup.push(c);
        }
    }
    (dedup.len() >= 2).then_some(geo::LineString(dedup))
}

#[allow(dead_code)]
fn unused(_: &Opts, _: Value) {}

#[cfg(test)]
mod tests {
    use super::*;

    fn seg(connectors: &[(&str, f64)]) -> SegmentRow {
        SegmentRow {
            id: "seg-1".into(),
            line: geo::LineString(
                (0..=10)
                    .map(|i| Coord {
                        x: i as f64 * 0.001,
                        y: 0.0,
                    })
                    .collect(),
            ),
            connectors: connectors
                .iter()
                .map(|(id, at)| (id.to_string(), *at))
                .collect(),
            class: Some("primary".into()),
            subtype: Some("road".into()),
        }
    }

    #[test]
    fn splits_at_interior_connectors() {
        let s = seg(&[("a", 0.0), ("b", 0.5), ("c", 1.0)]);
        let edges = split_segment(&s);
        assert_eq!(edges.len(), 2);
        assert_eq!(edges[0].from, "a");
        assert_eq!(edges[0].to, "b");
        assert_eq!(edges[1].from, "b");
        // The first piece covers the first half of the line's x extent.
        let xs: Vec<f64> = edges[0].line.0.iter().map(|c| c.x).collect();
        assert!((*xs.last().unwrap() - 0.005).abs() < 1e-6, "{xs:?}");
    }

    #[test]
    fn endpoint_only_segments_yield_one_edge() {
        let s = seg(&[("a", 0.0), ("c", 1.0)]);
        let edges = split_segment(&s);
        assert_eq!(edges.len(), 1);
        assert_eq!(edges[0].line.0.len(), 11);
    }

    #[test]
    fn out_of_range_cuts_are_skipped() {
        let s = seg(&[("a", 0.0), ("bad", 1.5), ("c", 1.0)]);
        let edges = split_segment(&s);
        assert_eq!(edges.len(), 1);
        assert_eq!(edges[0].to, "c");
    }
}
