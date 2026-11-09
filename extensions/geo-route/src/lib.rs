//! `geo-route` (plan §6.6): reads the junction/segment graph through
//! paged reads, routes in child memory with `relate_geo::network`, and
//! writes answers back as graph structure (or GeoJSON with `--write
//! false`). All Cypher lives in [`cypher`] — same hoisting note as
//! osm-to-graph's.

pub mod cypher;

use geo::Coord;
use relate_geo::hull;
use relate_geo::model::StoredGeometry;
use relate_geo::network::{Network, SegmentRow};
use relate_geo::wire;
use relate_geo_child::{session::RealSession, statements, RunRecord, SessionError};
use relate_geo_io::geojson_writer;
use serde::Deserialize;
use serde_json::{json, Map, Value};
use std::path::PathBuf;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct Envelope {
    #[serde(default = "d_edge")]
    pub edge_type: String,
    #[serde(default = "d_node")]
    pub node_label: String,
    #[serde(default = "d_weight")]
    pub weight: String,
    #[serde(default = "d_speed")]
    pub speed_kph: i64,
    #[serde(default)]
    pub mode: String,
    #[serde(default)]
    pub pairs: String,
    #[serde(default)]
    pub origin: String,
    #[serde(default)]
    pub bands: Vec<String>,
    #[serde(default)]
    pub snap_label: String,
    #[serde(default)]
    pub facility_label: String,
    #[serde(default = "d_k")]
    pub k: i64,
    #[serde(default)]
    pub steps: bool,
    #[serde(default)]
    pub reachable: bool,
    #[serde(default = "d_true")]
    pub write: bool,
    #[serde(default)]
    pub out: String,
}

fn d_edge() -> String {
    "SEGMENT".into()
}
fn d_node() -> String {
    "Junction".into()
}
fn d_weight() -> String {
    "lengthM".into()
}
fn d_speed() -> i64 {
    30
}
fn d_k() -> i64 {
    5
}
fn d_true() -> bool {
    true
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Pairs,
    Isochrone,
    Snap,
    Matrix,
    NearestFacility,
}

#[derive(Debug)]
pub struct Opts {
    pub edge_type: String,
    pub node_label: String,
    pub weight: String,
    pub speed_kph: f64,
    pub mode: Mode,
    pub pairs: Option<PathBuf>,
    pub origin: Option<String>,
    pub bands: Vec<f64>,
    pub snap_label: Option<String>,
    pub facility_label: Option<String>,
    pub k: usize,
    pub steps: bool,
    pub reachable: bool,
    pub write: bool,
    pub out: Option<PathBuf>,
}

impl Envelope {
    pub fn opts(&self) -> Result<Opts, String> {
        let opt = |s: &String| (!s.is_empty()).then(|| s.clone());
        let mode = match self.mode.as_str() {
            "pairs" => Mode::Pairs,
            "isochrone" => Mode::Isochrone,
            "snap" => Mode::Snap,
            "matrix" => Mode::Matrix,
            "nearest-facility" => Mode::NearestFacility,
            other => {
                return Err(format!(
                    "--mode must be pairs|isochrone|snap|matrix|nearest-facility, got '{other}'"
                ))
            }
        };
        if mode == Mode::Pairs && self.pairs.is_empty() {
            return Err("--mode pairs needs --pairs <csv>".into());
        }
        if mode == Mode::Isochrone && (self.origin.is_empty() || self.bands.is_empty()) {
            return Err("--mode isochrone needs --origin and at least one --bands".into());
        }
        if mode == Mode::Snap && self.snap_label.is_empty() {
            return Err("--mode snap needs --snap-label".into());
        }
        if mode == Mode::NearestFacility
            && (self.snap_label.is_empty() || self.facility_label.is_empty())
        {
            return Err("--mode nearest-facility needs --snap-label and --facility-label".into());
        }
        if mode == Mode::Matrix && self.snap_label.is_empty() {
            return Err("--mode matrix needs --snap-label (the places to connect)".into());
        }
        let mut bands = Vec::new();
        for b in &self.bands {
            bands.push(b.parse::<f64>().map_err(|_| {
                format!("invalid --bands value '{b}' (metres, or seconds when --weight is time)")
            })?);
        }
        if self.k <= 0 {
            return Err("--k must be > 0".into());
        }
        if !self.write && self.out.is_empty() {
            return Err("--write false needs --out <path>".into());
        }
        Ok(Opts {
            edge_type: self.edge_type.clone(),
            node_label: self.node_label.clone(),
            weight: self.weight.clone(),
            speed_kph: self.speed_kph as f64,
            mode,
            pairs: opt(&self.pairs).map(PathBuf::from),
            origin: opt(&self.origin),
            bands,
            snap_label: opt(&self.snap_label),
            facility_label: opt(&self.facility_label),
            k: self.k as usize,
            steps: self.steps,
            reachable: self.reachable,
            write: self.write,
            out: opt(&self.out).map(PathBuf::from),
        })
    }
}

/// Read the whole network: junctions (key + loc) and segments
/// (endpoint keys + weight), paged.
fn read_network(session: &mut RealSession, opts: &Opts) -> Result<Network, SessionError> {
    let jstmt =
        statements::paged_read(&opts.node_label, &["loc"], None).map_err(SessionError::Geo)?;
    let mut junctions = Vec::new();
    let mut after = -1;
    loop {
        let (page, next) = session.read_page(&jstmt, after, 4096)?;
        if page.is_empty() {
            break;
        }
        for row in &page {
            let key = row.get("key").and_then(Value::as_str).unwrap_or_default();
            let Some(loc) = row.get("loc").and_then(wire::decode_point) else {
                continue;
            };
            junctions.push((key.to_string(), loc));
        }
        match next {
            Some(a) => after = a,
            None => break,
        }
    }
    if junctions.is_empty() {
        return Err(SessionError::Msg(format!(
            "no :{} nodes with loc found — import a street graph first (osm-to-graph)",
            opts.node_label
        )));
    }

    let estmt = cypher::paged_segments(&opts.node_label, &opts.edge_type, &opts.weight)
        .map_err(SessionError::Geo)?;
    let mut segments = Vec::new();
    let mut after = -1;
    loop {
        let (page, next) = session.read_page(&estmt, after, 2048)?;
        if page.is_empty() {
            break;
        }
        for row in &page {
            let (Some(a), Some(b)) = (
                row.get("a").and_then(Value::as_str),
                row.get("b").and_then(Value::as_str),
            ) else {
                continue;
            };
            let Some(w) = row.get("w").and_then(Value::as_f64) else {
                continue;
            };
            segments.push(SegmentRow {
                from: a.to_string(),
                to: b.to_string(),
                weight: w,
                key: row
                    .get("key")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string(),
            });
        }
        match next {
            Some(a) => after = a,
            None => break,
        }
    }
    Ok(Network::build(&junctions, &segments))
}

/// A `--origin` / pairs endpoint: a junction key, or `lon,lat` to snap.
enum Endpoint {
    Key(String),
    Snap(Coord<f64>),
}

fn parse_endpoint(s: &str) -> Result<Endpoint, String> {
    if let Some((a, b)) = s.split_once(',') {
        if let (Ok(x), Ok(y)) = (a.trim().parse::<f64>(), b.trim().parse::<f64>()) {
            return Ok(Endpoint::Snap(Coord { x, y }));
        }
    }
    Ok(Endpoint::Key(s.to_string()))
}

fn resolve(net: &Network, ep: &Endpoint) -> Result<petgraph::graph::NodeIndex, String> {
    match ep {
        Endpoint::Key(k) => net
            .node(k)
            .ok_or_else(|| format!("no junction with key '{k}'")),
        Endpoint::Snap(c) => net
            .nearest_node(*c)
            .map(|(idx, _)| idx)
            .ok_or_else(|| "the network is empty".to_string()),
    }
}

/// The weight-mode heuristic speed for A* (metre weights use a fast
/// road speed; time weights use the best plausible speed).
fn heuristic_speed(opts: &Opts) -> Option<f64> {
    Some(if opts.weight == "time" {
        33.0 // ~120 kph: never overestimates real road speeds
    } else {
        f64::INFINITY // metres: haversine is already a true lower bound
    })
}

/// One routing run.
pub fn route(mut session: RealSession, envelope: Envelope) -> Result<(), String> {
    let opts = envelope.opts()?;
    let net = read_network(&mut session, &opts).map_err(String::from)?;
    let outcome = match opts.mode {
        Mode::Pairs => mode_pairs(&mut session, &opts, &net),
        Mode::Isochrone => mode_isochrone(&mut session, &opts, &net),
        Mode::Snap => mode_snap(&mut session, &opts, &net),
        Mode::Matrix => mode_matrix(&mut session, &opts, &net),
        Mode::NearestFacility => mode_nearest_facility(&mut session, &opts, &net),
    }?;
    session
        .record_run(&RunRecord {
            tool: "geo-route",
            source: format!("{} via {}", opts.edge_type, opts.node_label),
            window: format!("mode={:?}", opts.mode),
            next_offset: None,
            written: outcome.1,
        })
        .map_err(String::from)?;
    session
        .report_output(&outcome.0, &outcome.2)
        .map_err(String::from)?;
    Ok(())
}

/// (summary, written, starters)
type Outcome = (String, u64, Vec<String>);

/// Read a `--pairs` CSV: `fromKey,toKey` or `fromLon,fromLat,toLon,toLat`.
fn read_pairs(path: &PathBuf) -> Result<Vec<(Endpoint, Endpoint)>, String> {
    let mut rdr = csv::Reader::from_path(path).map_err(|e| e.to_string())?;
    let headers: Vec<String> = rdr
        .headers()
        .map_err(|e| e.to_string())?
        .iter()
        .map(|s| s.to_string())
        .collect();
    let has = |n: &str| headers.iter().any(|h| h.eq_ignore_ascii_case(n));
    let coord_form = has("fromLon") && has("fromLat") && has("toLon") && has("toLat");
    let key_form = has("fromKey") && has("toKey");
    if !coord_form && !key_form {
        return Err(format!(
            "--pairs csv needs fromKey,toKey or fromLon,fromLat,toLon,toLat columns, got {headers:?}"
        ));
    }
    let get = |rec: &csv::StringRecord, name: &str| -> String {
        headers
            .iter()
            .position(|h| h.eq_ignore_ascii_case(name))
            .and_then(|i| rec.get(i))
            .unwrap_or("")
            .to_string()
    };
    let mut out = Vec::new();
    for rec in rdr.records() {
        let rec = rec.map_err(|e| e.to_string())?;
        if coord_form {
            let f = format!("{},{}", get(&rec, "fromLon"), get(&rec, "fromLat"));
            let t = format!("{},{}", get(&rec, "toLon"), get(&rec, "toLat"));
            out.push((parse_endpoint(&f)?, parse_endpoint(&t)?));
        } else {
            out.push((
                Endpoint::Key(get(&rec, "fromKey")),
                Endpoint::Key(get(&rec, "toKey")),
            ));
        }
    }
    Ok(out)
}

/// A routed path's stitched geometry: the LineString through the path's
/// junction coordinates (segment geometries stitch in a later release —
/// the junction chain is exact at junction resolution).
fn path_linestring(
    net: &Network,
    path: &[petgraph::graph::NodeIndex],
) -> Option<geo::LineString<f64>> {
    let coords: Vec<Coord<f64>> = path.iter().filter_map(|n| net.coord(*n)).collect();
    (coords.len() >= 2).then_some(geo::LineString(coords))
}

fn mode_pairs(session: &mut RealSession, opts: &Opts, net: &Network) -> Result<Outcome, String> {
    let pairs = read_pairs(opts.pairs.as_ref().unwrap())?;
    let mut rows = Vec::new();
    let mut step_rows = Vec::new();
    let mut features = Vec::new(); // for --write false GeoJSON
    let mut failed = 0usize;
    for (i, (from, to)) in pairs.iter().enumerate() {
        let (a, b) = (resolve(net, from)?, resolve(net, to)?);
        let Some((cost, path)) = net.shortest_path(a, b, heuristic_speed(opts)) else {
            failed += 1;
            continue;
        };
        let (dist_m, cost_s) = if opts.weight == "time" {
            (path_length_m(net, &path), cost)
        } else {
            (cost, path_cost_s(net, &path, opts.speed_kph))
        };
        let key = format!("route-{i}");
        if let Some(ls) = path_linestring(net, &path) {
            let geom = geo::Geometry::LineString(ls);
            let stored = StoredGeometry::encode(&geom).map_err(|e| e.to_string())?;
            let mut props = Map::new();
            props.insert("fromKey".into(), json!(net.key(a)));
            props.insert("toKey".into(), json!(net.key(b)));
            props.insert("distanceM".into(), json!(dist_m));
            props.insert("costS".into(), json!(cost_s));
            if opts.write {
                rows.push(stored_row(&key, &stored, props));
            } else {
                let mut fprops = Map::new();
                fprops.insert("distanceM".into(), json!(dist_m));
                fprops.insert("costS".into(), json!(cost_s));
                features.push(relate_geo::model::Feature {
                    key: key.clone(),
                    geometry: geom,
                    props: fprops,
                });
            }
            if opts.steps {
                for (seq, n) in path.iter().enumerate() {
                    step_rows.push(json!({
                        "route": key, "seq": seq as i64, "node": net.key(*n),
                    }));
                }
            }
        }
    }
    let mut written = 0u64;
    if opts.write {
        session
            .write_budgeted(cypher::merge_route(), rows.into_iter())
            .map_err(String::from)?;
        written += pairs.len() as u64 - failed as u64;
        if !step_rows.is_empty() {
            let n = step_rows.len() as u64;
            session
                .write_budgeted(cypher::merge_route_step(), step_rows.into_iter())
                .map_err(String::from)?;
            written += n;
        }
    } else {
        let mut f =
            std::fs::File::create(opts.out.as_ref().unwrap()).map_err(|e| format!("--out: {e}"))?;
        geojson_writer::write_feature_collection(&mut f, features.into_iter())
            .map_err(|e| e.to_string())?;
    }
    Ok((
        format!(
            "routed {} pairs ({} unreachable){}",
            pairs.len() - failed,
            failed,
            if opts.write { "" } else { " — written to GeoJSON, not the store" }
        ),
        written,
        vec![
            "MATCH (r:Route) RETURN r.key, round(r.distanceM) AS m, round(r.costS) AS s LIMIT 25".into(),
            "MATCH (r:Route)-[s:ROUTE_STEP]->(j:Junction) RETURN r.key, s.seq, j.key ORDER BY r.key, s.seq LIMIT 25".into(),
        ],
    ))
}

fn stored_row(key: &str, stored: &StoredGeometry, mut props: Map<String, Value>) -> Value {
    props.insert("geom".into(), json!(stored.geom));
    props.insert(
        "bbox".into(),
        Value::Array(stored.bbox.iter().map(|v| json!(v)).collect()),
    );
    props.insert("geomType".into(), json!(stored.geom_type));
    json!({
        "key": key,
        "lon": stored.lon,
        "lat": stored.lat,
        "props": props,
    })
}

/// Path length from junction coordinates (haversine per hop).
fn path_length_m(net: &Network, path: &[petgraph::graph::NodeIndex]) -> f64 {
    path.windows(2)
        .filter_map(|w| match (net.coord(w[0]), net.coord(w[1])) {
            (Some(a), Some(b)) => Some(relate_geo::measure::haversine_m(a, b)),
            _ => None,
        })
        .sum()
}

/// Time cost of a path in seconds: hop lengths at the default speed.
fn path_cost_s(net: &Network, path: &[petgraph::graph::NodeIndex], speed_kph: f64) -> f64 {
    let mps = (speed_kph * 1000.0 / 3600.0).max(1.0);
    path_length_m(net, path) / mps
}

fn mode_isochrone(
    session: &mut RealSession,
    opts: &Opts,
    net: &Network,
) -> Result<Outcome, String> {
    let origin = resolve(net, &parse_endpoint(opts.origin.as_ref().unwrap())?)?;
    let max_band = opts.bands.iter().cloned().fold(0.0, f64::max);
    let reached = net.reachable_within(origin, max_band);
    let points: Vec<(Coord<f64>, f64)> = reached
        .iter()
        .filter_map(|(idx, cost)| net.coord(*idx).map(|c| (c, *cost)))
        .collect();
    let bands = hull::bands(&points, &opts.bands, 2.0);

    let mut rows = Vec::new();
    let mut reached_rows = Vec::new();
    for (limit, poly) in &bands {
        let Some(poly) = poly else { continue };
        let geom = geo::Geometry::Polygon(poly.clone());
        let stored = StoredGeometry::encode(&geom).map_err(|e| e.to_string())?;
        let mut props = Map::new();
        props.insert("originKey".into(), json!(net.key(origin)));
        props.insert("band".into(), json!(limit));
        let in_band = points.iter().filter(|(_, c)| c <= limit).count();
        props.insert("nodes".into(), json!(in_band as i64));
        rows.push(stored_row(
            &format!("iso-{}-{limit}", net.key(origin)),
            &stored,
            props,
        ));
    }
    if opts.reachable {
        for (idx, cost) in &reached {
            reached_rows.push(json!({
                "node": net.key(*idx),
                "iso": format!("iso-{}", net.key(origin)),
                "cost": cost,
            }));
        }
    }
    let n_bands = rows.len() as u64;
    let mut written = n_bands;
    session
        .write_budgeted(cypher::merge_isochrone(), rows.into_iter())
        .map_err(String::from)?;
    if !reached_rows.is_empty() {
        written += reached_rows.len() as u64;
        session
            .write_budgeted(cypher::merge_reachable(), reached_rows.into_iter())
            .map_err(String::from)?;
    }
    Ok((
        format!(
            "isochrone from '{}': {n_bands} bands, {} junctions within {}",
            net.key(origin),
            reached.len(),
            max_band
        ),
        written,
        vec!["MATCH (i:Isochrone) RETURN i.key, i.band, i.nodes ORDER BY i.band".into()],
    ))
}

/// Read a label's points (key + loc) for snap/matrix/facility modes.
fn read_points(
    session: &mut RealSession,
    label: &str,
) -> Result<Vec<(String, Coord<f64>)>, SessionError> {
    let stmt = statements::paged_read(label, &["loc"], None).map_err(SessionError::Geo)?;
    let mut out = Vec::new();
    let mut after = -1;
    loop {
        let (page, next) = session.read_page(&stmt, after, 4096)?;
        if page.is_empty() {
            break;
        }
        for row in &page {
            let key = row.get("key").and_then(Value::as_str).unwrap_or_default();
            if let Some(c) = row.get("loc").and_then(wire::decode_point) {
                out.push((key.to_string(), c));
            }
        }
        match next {
            Some(a) => after = a,
            None => break,
        }
    }
    Ok(out)
}

fn mode_snap(session: &mut RealSession, opts: &Opts, net: &Network) -> Result<Outcome, String> {
    let label = opts.snap_label.as_ref().unwrap();
    let points = read_points(session, label).map_err(String::from)?;
    let rows: Vec<Value> = points
        .iter()
        .filter_map(|(key, c)| {
            net.nearest_node(*c)
                .map(|(idx, d)| json!({"a": key, "b": net.key(idx), "props": {"distanceM": d}}))
        })
        .collect();
    let n = rows.len() as u64;
    let stmt = cypher::merge_typed_rel(label, &opts.node_label, "NEAREST_NODE")
        .map_err(|e| e.to_string())?;
    session
        .write_budgeted(&stmt, rows.into_iter())
        .map_err(String::from)?;
    Ok((
        format!("snapped {n} :{label} nodes to their nearest :{}", opts.node_label),
        n,
        vec![format!(
            "MATCH (p:`{label}`)-[r:NEAREST_NODE]->(j:`{}`) RETURN p.key, j.key, round(r.distanceM) AS m ORDER BY m DESC LIMIT 25",
            opts.node_label
        )],
    ))
}

fn mode_matrix(session: &mut RealSession, opts: &Opts, net: &Network) -> Result<Outcome, String> {
    let label = opts.snap_label.as_ref().unwrap();
    let points = read_points(session, label).map_err(String::from)?;
    // Snap once, then one Dijkstra per source, taking the k nearest other
    // places by network distance (never all pairs, §6.6).
    let snapped: Vec<(String, petgraph::graph::NodeIndex)> = points
        .iter()
        .filter_map(|(key, c)| net.nearest_node(*c).map(|(idx, _)| (key.clone(), idx)))
        .collect();
    let mut rows = Vec::new();
    for (from_key, from_idx) in &snapped {
        let costs = petgraph::algo::dijkstra(net.graph(), *from_idx, None, |e| *e.weight());
        let mut nearest: Vec<(&String, f64)> = snapped
            .iter()
            .filter(|(k, _)| k != from_key)
            .filter_map(|(k, idx)| costs.get(idx).map(|c| (k, *c)))
            .collect();
        nearest.sort_by(|a, b| a.1.total_cmp(&b.1));
        for (to_key, cost) in nearest.into_iter().take(opts.k) {
            let (dist_m, cost_s) = if opts.weight == "time" {
                (cost * opts.speed_kph / 3.6, cost)
            } else {
                (cost, cost / (opts.speed_kph * 1000.0 / 3600.0))
            };
            rows.push(json!({
                "a": from_key, "b": to_key,
                "props": {"distanceM": dist_m, "costS": cost_s},
            }));
        }
    }
    let n = rows.len() as u64;
    let stmt =
        cypher::merge_typed_rel(label, label, "NETWORK_DISTANCE").map_err(|e| e.to_string())?;
    session
        .write_budgeted(&stmt, rows.into_iter())
        .map_err(String::from)?;
    Ok((
        format!("network-distance matrix over {n} pairs ({} places, k={})", snapped.len(), opts.k),
        n,
        vec![format!(
            "MATCH (a:`{label}`)-[r:NETWORK_DISTANCE]->(b:`{label}`) RETURN a.key, b.key, round(r.distanceM) AS m ORDER BY m LIMIT 25"
        )],
    ))
}

fn mode_nearest_facility(
    session: &mut RealSession,
    opts: &Opts,
    net: &Network,
) -> Result<Outcome, String> {
    let places = read_points(session, opts.snap_label.as_ref().unwrap()).map_err(String::from)?;
    let facilities =
        read_points(session, opts.facility_label.as_ref().unwrap()).map_err(String::from)?;
    if facilities.is_empty() {
        return Err(format!(
            "no :{} nodes found",
            opts.facility_label.as_ref().unwrap()
        ));
    }
    let facility_nodes: Vec<(String, petgraph::graph::NodeIndex)> = facilities
        .iter()
        .filter_map(|(key, c)| net.nearest_node(*c).map(|(idx, _)| (key.clone(), idx)))
        .collect();
    let sources: Vec<petgraph::graph::NodeIndex> =
        facility_nodes.iter().map(|(_, idx)| *idx).collect();
    let best = net.nearest_sources(&sources);
    // Junction → facility key, for labelling.
    let facility_at: std::collections::HashMap<_, _> = facility_nodes
        .into_iter()
        .map(|(k, idx)| (idx, k))
        .collect();
    let mut rows = Vec::new();
    for (key, c) in &places {
        let Some((junc, snap_d)) = net.nearest_node(*c) else {
            continue;
        };
        let Some((src, cost)) = best.get(&junc) else {
            continue;
        };
        let Some(fkey) = facility_at.get(src) else {
            continue;
        };
        let (dist_m, cost_s) = if opts.weight == "time" {
            (cost * opts.speed_kph / 3.6 + snap_d, *cost)
        } else {
            (
                cost + snap_d,
                (cost + snap_d) / (opts.speed_kph * 1000.0 / 3600.0),
            )
        };
        rows.push(json!({
            "a": key, "b": fkey,
            "props": {"distanceM": dist_m, "costS": cost_s},
        }));
    }
    let n = rows.len() as u64;
    let stmt = cypher::merge_typed_rel(
        opts.snap_label.as_ref().unwrap(),
        opts.facility_label.as_ref().unwrap(),
        "NEAREST_FACILITY",
    )
    .map_err(|e| e.to_string())?;
    session
        .write_budgeted(&stmt, rows.into_iter())
        .map_err(String::from)?;
    Ok((
        format!("assigned {n} places to their nearest facility by network distance"),
        n,
        vec!["MATCH (p)-[r:NEAREST_FACILITY]->(f) RETURN p.key, f.key, round(r.distanceM) AS m LIMIT 25".into()],
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn endpoints_parse_both_forms() {
        assert!(matches!(parse_endpoint("j-12").unwrap(), Endpoint::Key(_)));
        let Endpoint::Snap(c) = parse_endpoint("-122.67,45.52").unwrap() else {
            panic!()
        };
        assert!((c.x + 122.67).abs() < 1e-9);
    }

    #[test]
    fn mode_validation() {
        let e: Envelope = serde_json::from_value(json!({})).unwrap();
        assert!(e.opts().unwrap_err().contains("--mode"));
        let e: Envelope = serde_json::from_value(json!({"mode": "pairs"})).unwrap();
        assert!(e.opts().unwrap_err().contains("--pairs"));
        let e: Envelope =
            serde_json::from_value(json!({"mode": "isochrone", "origin": "a"})).unwrap();
        assert!(e.opts().unwrap_err().contains("--bands"));
        let e: Envelope = serde_json::from_value(
            json!({"mode": "isochrone", "origin": "-122.67,45.52", "bands": ["300", "600"]}),
        )
        .unwrap();
        let o = e.opts().unwrap();
        assert_eq!(o.bands, vec![300.0, 600.0]);
    }
}
