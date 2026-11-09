//! The `geo-enrich` logic (plan §6.2): read two labelled sets through
//! paged reads, compute spatial relationships in the child (R-tree +
//! DE-9IM / radius / kNN / H3), and write them back as relationships.

use geo::{Coord, Geometry};
use relate_geo::grid;
use relate_geo::index::SpatialIndex;
use relate_geo::measure;
use relate_geo::predicate::{self, Predicate};
use relate_geo::wire;
use relate_geo::wkt_io;
use relate_geo_child::{session::RealSession, statements, RunRecord, SessionError, WriteStatus};
use serde::Deserialize;
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, BTreeSet};

/// The request envelope (flag names verbatim, kebab-case).
#[derive(Debug, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct Envelope {
    #[serde(default)]
    pub from: String,
    #[serde(default)]
    pub to: String,
    #[serde(default)]
    pub predicate: String,
    #[serde(default)]
    pub r#type: String,
    #[serde(default)]
    pub distance_m: i64,
    #[serde(default = "default_k")]
    pub k: i64,
    #[serde(default = "default_res")]
    pub res: i64,
    #[serde(default)]
    pub props: Vec<String>,
    #[serde(default)]
    pub directed: bool,
    #[serde(default)]
    pub from_where: String,
    #[serde(default)]
    pub to_where: String,
    #[serde(default)]
    pub dry_run: bool,
}

fn default_k() -> i64 {
    5
}
fn default_res() -> i64 {
    9
}

/// The modes §6.2 ships in M1.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Mode {
    /// A DE-9IM predicate over full geometries.
    De9im(Predicate),
    /// Radius join over `loc` points.
    DWithin(f64),
    /// k nearest neighbours over `loc` points.
    Knn(usize),
    /// H3 lattice membership and adjacency.
    H3(h3o::Resolution),
    /// Delaunay triangulation adjacency over `loc` points.
    Delaunay,
    /// Voronoi adjacency over `loc` points (same edge set, different
    /// provenance).
    Voronoi,
}

#[derive(Debug)]
pub struct Opts {
    pub from: String,
    pub to: String,
    pub mode: Mode,
    pub rel_type: String,
    pub props: Vec<String>,
    pub directed: bool,
    pub from_where: Option<String>,
    pub to_where: Option<String>,
    pub dry_run: bool,
}

impl Envelope {
    pub fn opts(&self) -> Result<Opts, String> {
        if self.from.is_empty() {
            return Err("--from <label> is required".into());
        }
        let mode = match self.predicate.as_str() {
            "dwithin" => {
                if self.distance_m <= 0 {
                    return Err("--predicate dwithin needs --distance-m > 0".into());
                }
                Mode::DWithin(self.distance_m as f64)
            }
            "knn" => {
                if self.k <= 0 {
                    return Err("--predicate knn needs --k > 0".into());
                }
                Mode::Knn(self.k as usize)
            }
            "h3" => Mode::H3(grid::resolution(self.res).map_err(|e| e.to_string())?),
            "delaunay" => Mode::Delaunay,
            "voronoi" => Mode::Voronoi,
            other => Mode::De9im(other.parse::<Predicate>().map_err(|e| e.to_string())?),
        };
        let rel_type = if self.r#type.is_empty() {
            match mode {
                Mode::De9im(p) => p.default_rel_type().to_string(),
                Mode::DWithin(_) | Mode::Knn(_) => "NEAR".into(),
                Mode::H3(_) => "IN_CELL".into(),
                Mode::Delaunay | Mode::Voronoi => "ADJACENT".into(),
            }
        } else {
            self.r#type.clone()
        };
        let opt = |s: &String| (!s.is_empty()).then(|| s.clone());
        Ok(Opts {
            to: opt(&self.to).unwrap_or_else(|| self.from.clone()),
            from: self.from.clone(),
            mode,
            rel_type,
            props: self.props.clone(),
            directed: self.directed,
            from_where: opt(&self.from_where),
            to_where: opt(&self.to_where),
            dry_run: self.dry_run,
        })
    }
}

/// One side of the join, in memory: keys plus geometries or points.
struct Side {
    keys: Vec<String>,
    geoms: Vec<Geometry<f64>>,
    points: Vec<Coord<f64>>,
    index: SpatialIndex,
}

/// Read a label's `key` + `geom` (WKT) or `loc` (point) pages into memory.
fn read_side(
    session: &mut RealSession,
    label: &str,
    extra_where: Option<&String>,
    points_only: bool,
) -> Result<Side, SessionError> {
    let columns: &[&str] = if points_only { &["loc"] } else { &["geom"] };
    let stmt = statements::paged_read(label, columns, extra_where.map(String::as_str))
        .map_err(SessionError::Geo)?;
    let mut keys = Vec::new();
    let mut geoms = Vec::new();
    let mut points = Vec::new();
    for row in session.read_paged(&stmt, 512)? {
        let row = row?;
        let key = row
            .get("key")
            .and_then(Value::as_str)
            .ok_or_else(|| SessionError::Msg(format!("a :{label} node has no key property")))?
            .to_string();
        if points_only {
            let c = row
                .get("loc")
                .and_then(wire::decode_point)
                .ok_or_else(|| SessionError::Msg(format!(":{label} node '{key}' has no loc")))?;
            points.push(c);
            geoms.push(Geometry::Point(geo::Point(c)));
        } else {
            let wkt = row
                .get("geom")
                .and_then(Value::as_str)
                .ok_or_else(|| SessionError::Msg(format!(":{label} node '{key}' has no geom")))?;
            let g = wkt_io::parse(wkt)
                .map_err(|e| SessionError::Msg(format!(":{label} node '{key}': {e}")))?;
            geoms.push(g);
            points.push(Coord::zero());
        }
        keys.push(key);
    }
    let index = SpatialIndex::bulk_load(&geoms);
    Ok(Side {
        keys,
        geoms,
        points,
        index,
    })
}

/// One enrichment run.
pub fn enrich(mut session: RealSession, envelope: Envelope) -> Result<(), String> {
    let opts = envelope.opts()?;
    let outcome = match opts.mode {
        Mode::De9im(_) => run_de9im(&mut session, &opts),
        Mode::DWithin(_) => run_dwithin(&mut session, &opts),
        Mode::Knn(_) => run_knn(&mut session, &opts),
        Mode::H3(_) => run_h3(&mut session, &opts),
        Mode::Delaunay | Mode::Voronoi => run_mesh(&mut session, &opts),
    }?;
    session
        .record_run(&RunRecord {
            tool: "geo-enrich",
            source: format!("{} → {}", opts.from, opts.to),
            window: window_label(&opts),
            next_offset: None,
            written: outcome.written,
        })
        .map_err(String::from)?;
    session
        .report_output(&outcome.summary, &outcome.starters)
        .map_err(String::from)?;
    Ok(())
}

pub struct Outcome {
    pub written: u64,
    pub summary: String,
    pub starters: Vec<String>,
}

fn window_label(opts: &Opts) -> String {
    let mut s = format!("predicate={:?}", opts.mode);
    if opts.from_where.is_some() || opts.to_where.is_some() {
        s.push_str(" filtered");
    }
    if opts.dry_run {
        s.push_str(" dry-run");
    }
    s
}

/// The DE-9IM mode: bbox candidates, exact predicate, measured props.
/// The from-side streams a page at a time so reads and writes interleave
/// through the one session.
fn run_de9im(session: &mut RealSession, opts: &Opts) -> Result<Outcome, String> {
    let Mode::De9im(pred) = opts.mode else {
        unreachable!()
    };
    let to = read_side(session, &opts.to, opts.to_where.as_ref(), false).map_err(String::from)?;
    let self_join = opts.from == opts.to;

    let stmt = if self_join && !opts.directed {
        statements::merge_rel_undirected(&opts.from, &opts.to, &opts.rel_type)
    } else {
        statements::merge_rel(&opts.from, &opts.to, &opts.rel_type)
    }
    .map_err(|e| e.to_string())?;

    let from_stmt = statements::paged_read(&opts.from, &["geom"], opts.from_where.as_deref())
        .map_err(|e| e.to_string())?;
    let mut pairs: u64 = 0;
    let mut written: u64 = 0;
    let mut exhausted = false;
    let mut after = -1;
    loop {
        let (page, next) = session
            .read_page(&from_stmt, after, 512)
            .map_err(String::from)?;
        if page.is_empty() {
            break;
        }
        let mut page_rows = Vec::new();
        for row in &page {
            page_rows.extend(de9im_rows_for(row, &to, pred, opts, self_join)?);
        }
        pairs += page_rows.len() as u64;
        if !opts.dry_run {
            match session
                .write_budgeted(&stmt, page_rows.into_iter())
                .map_err(String::from)?
            {
                WriteStatus::Done => written = pairs,
                WriteStatus::BudgetExhausted { written: n } => {
                    written += n as u64;
                    exhausted = true;
                    break;
                }
            }
        }
        match next {
            Some(a) => after = a,
            None => break,
        }
    }
    if opts.dry_run {
        return Ok(dry_run_outcome(opts, pairs));
    }
    Ok(Outcome {
        written,
        summary: format!(
            "wrote {written} :{} relationships (:{} → :{}){}",
            opts.rel_type,
            opts.from,
            opts.to,
            if exhausted {
                " — budget exhausted; re-run to continue (MERGE is idempotent)"
            } else {
                ""
            }
        ),
        starters: vec![format!(
            "MATCH (a:`{}`)-[r:`{}`]->(b:`{}`) RETURN a.key, b.key LIMIT 25",
            opts.from, opts.rel_type, opts.to
        )],
    })
}

/// The rows one from-feature yields against the to-side.
fn de9im_rows_for(
    row: &Value,
    to: &Side,
    pred: Predicate,
    opts: &Opts,
    self_join: bool,
) -> Result<Vec<Value>, String> {
    let key = row
        .get("key")
        .and_then(Value::as_str)
        .ok_or("a from-node has no key")?;
    let wkt = row
        .get("geom")
        .and_then(Value::as_str)
        .ok_or_else(|| format!("from-node '{key}' has no geom"))?;
    let a = wkt_io::parse(wkt).map_err(|e| format!("from-node '{key}': {e}"))?;
    let abox = geo::BoundingRect::bounding_rect(&a)
        .ok_or_else(|| format!("from-node '{key}' has an empty geometry"))?;
    let mut out = Vec::new();
    for j in to.index.candidates(&abox) {
        let b = &to.geoms[j];
        if self_join && to.keys[j] == key {
            continue; // never relate a feature to itself
        }
        if !predicate::eval(pred, &a, b) {
            continue;
        }
        let props = measure_props(&a, b, &opts.props, None);
        out.push(rel_row(
            key,
            &to.keys[j],
            props,
            self_join && !opts.directed,
        ));
    }
    Ok(out)
}

/// The optional measured properties of §3.2.
fn measure_props(
    a: &Geometry<f64>,
    b: &Geometry<f64>,
    requested: &[String],
    distance_m: Option<f64>,
) -> Map<String, Value> {
    let mut props = Map::new();
    let wants = |n: &str| requested.iter().any(|r| r == n);
    if wants("overlapAreaM2") || wants("overlapFraction") || wants("sharedBoundaryM") {
        let o = predicate::overlap(a, b);
        if wants("overlapAreaM2") {
            if let Some(v) = o.area_m2 {
                props.insert("overlapAreaM2".into(), json!(v));
            }
        }
        if wants("overlapFraction") {
            if let Some(v) = o.fraction {
                props.insert("overlapFraction".into(), json!(v));
            }
        }
        if wants("sharedBoundaryM") {
            if let Some(v) = o.shared_boundary_m {
                props.insert("sharedBoundaryM".into(), json!(v));
            }
        }
    }
    if wants("distanceM") {
        if let Some(d) = distance_m {
            props.insert("distanceM".into(), json!(d));
        }
    }
    props
}

/// One relationship row; self-joins write low-key → high-key so the
/// undirected pair merges onto one relationship.
fn rel_row(a: &str, b: &str, props: Map<String, Value>, undirected: bool) -> Value {
    let mut row = Map::new();
    if undirected && b < a {
        row.insert("lo".into(), json!(b));
        row.insert("hi".into(), json!(a));
    } else if undirected {
        row.insert("lo".into(), json!(a));
        row.insert("hi".into(), json!(b));
    } else {
        row.insert("a".into(), json!(a));
        row.insert("b".into(), json!(b));
    }
    row.insert("props".into(), Value::Object(props));
    Value::Object(row)
}

/// The radius mode over `loc` points.
fn run_dwithin(session: &mut RealSession, opts: &Opts) -> Result<Outcome, String> {
    let Mode::DWithin(radius) = opts.mode else {
        unreachable!()
    };
    let to = read_side(session, &opts.to, opts.to_where.as_ref(), true).map_err(String::from)?;
    let self_join = opts.from == opts.to;

    let from_stmt = statements::paged_read(&opts.from, &["loc"], opts.from_where.as_deref())
        .map_err(|e| e.to_string())?;
    let mut pairs: u64 = 0;
    let mut after = -1;
    loop {
        let (page, next) = session
            .read_page(&from_stmt, after, 1024)
            .map_err(String::from)?;
        if page.is_empty() {
            break;
        }
        let mut page_rows = Vec::new();
        for row in &page {
            let Some(key) = row.get("key").and_then(Value::as_str) else {
                return Err("a from-node has no key".into());
            };
            let Some(c) = row.get("loc").and_then(wire::decode_point) else {
                return Err(format!("from-node '{key}' has no loc"));
            };
            for j in to.index.within_radius_m(c, radius) {
                let d = measure::haversine_m(c, to.points[j]);
                if d > radius || (self_join && to.keys[j] == key) {
                    continue;
                }
                let props = measure_props(
                    &Geometry::Point(geo::Point(c)),
                    &Geometry::Point(geo::Point(to.points[j])),
                    &opts.props,
                    Some(d),
                );
                page_rows.push(rel_row(
                    key,
                    &to.keys[j],
                    props,
                    self_join && !opts.directed,
                ));
            }
        }
        pairs += page_rows.len() as u64;
        if !write_pairs_page(session, opts, page_rows)? && !opts.dry_run {
            break; // budget exhausted
        }
        match next {
            Some(a) => after = a,
            None => break,
        }
    }
    Ok(pairs_outcome(opts, pairs, &format!("within {radius} m")))
}

/// The kNN mode over `loc` points.
fn run_knn(session: &mut RealSession, opts: &Opts) -> Result<Outcome, String> {
    let Mode::Knn(k) = opts.mode else {
        unreachable!()
    };
    let to = read_side(session, &opts.to, opts.to_where.as_ref(), true).map_err(String::from)?;
    let self_join = opts.from == opts.to;

    let from_stmt = statements::paged_read(&opts.from, &["loc"], opts.from_where.as_deref())
        .map_err(|e| e.to_string())?;
    let mut pairs: u64 = 0;
    let mut after = -1;
    loop {
        let (page, next) = session
            .read_page(&from_stmt, after, 1024)
            .map_err(String::from)?;
        if page.is_empty() {
            break;
        }
        let mut page_rows = Vec::new();
        for row in &page {
            let Some(key) = row.get("key").and_then(Value::as_str) else {
                return Err("a from-node has no key".into());
            };
            let Some(c) = row.get("loc").and_then(wire::decode_point) else {
                return Err(format!("from-node '{key}' has no loc"));
            };
            // k+1 candidates so a self-join's own point never crowds out a
            // neighbour; re-rank by true haversine.
            let mut cand: Vec<(usize, f64)> = to
                .index
                .nearest_candidates(c, k + 1)
                .into_iter()
                .map(|j| (j, measure::haversine_m(c, to.points[j])))
                .filter(|(j, _)| !self_join || to.keys[*j] != key)
                .collect();
            cand.sort_by(|a, b| a.1.total_cmp(&b.1));
            for (rank, (j, d)) in cand.into_iter().take(k).enumerate() {
                let mut props = measure_props(
                    &Geometry::Point(geo::Point(c)),
                    &Geometry::Point(geo::Point(to.points[j])),
                    &opts.props,
                    Some(d),
                );
                props.insert("rank".into(), json!(rank + 1));
                page_rows.push(rel_row(
                    key,
                    &to.keys[j],
                    props,
                    self_join && !opts.directed,
                ));
            }
        }
        pairs += page_rows.len() as u64;
        if !write_pairs_page(session, opts, page_rows)? && !opts.dry_run {
            break;
        }
        match next {
            Some(a) => after = a,
            None => break,
        }
    }
    Ok(pairs_outcome(opts, pairs, &format!("{k} nearest")))
}

/// Write one page of pair rows; `Ok(false)` means the budget ran out.
fn write_pairs_page(
    session: &mut RealSession,
    opts: &Opts,
    page_rows: Vec<Value>,
) -> Result<bool, String> {
    if opts.dry_run || page_rows.is_empty() {
        return Ok(true);
    }
    let stmt = if opts.from == opts.to && !opts.directed {
        statements::merge_rel_undirected(&opts.from, &opts.to, &opts.rel_type)
    } else {
        statements::merge_rel(&opts.from, &opts.to, &opts.rel_type)
    }
    .map_err(|e| e.to_string())?;
    Ok(matches!(
        session
            .write_budgeted(&stmt, page_rows.into_iter())
            .map_err(String::from)?,
        WriteStatus::Done
    ))
}

/// The point-mode outcome (kNN/dwithin write per page; the summary counts
/// pairs, which equals written rows unless the budget stopped the run).
fn pairs_outcome(opts: &Opts, pairs: u64, how: &str) -> Outcome {
    Outcome {
        written: if opts.dry_run { 0 } else { pairs },
        summary: if opts.dry_run {
            format!(
                "dry run: {pairs} pairs would be written as :{} (:{} → :{}, {how})",
                opts.rel_type, opts.from, opts.to
            )
        } else {
            format!(
                "wrote {pairs} :{} relationships (:{} → :{}, {how})",
                opts.rel_type, opts.from, opts.to
            )
        },
        starters: if opts.dry_run {
            vec![]
        } else {
            vec![format!(
                "MATCH (a:`{}`)-[r:`{}`]->(b:`{}`) RETURN a.key, b.key, r.distanceM AS m ORDER BY m LIMIT 25",
                opts.from, opts.rel_type, opts.to
            )]
        },
    }
}

/// The H3 lattice mode: `IN_CELL` edges plus `ADJACENT` cell edges.
fn run_h3(session: &mut RealSession, opts: &Opts) -> Result<Outcome, String> {
    let Mode::H3(res) = opts.mode else {
        unreachable!()
    };
    let res_u8 = u8::from(res);
    let from_stmt = statements::paged_read(&opts.from, &["loc"], opts.from_where.as_deref())
        .map_err(|e| e.to_string())?;

    // Pass 1: feature → cell edges, collecting the cells.
    let mut cells: BTreeSet<String> = BTreeSet::new();
    let mut edges: Vec<(String, String)> = Vec::new();
    for row in session.read_paged(&from_stmt, 1024).map_err(String::from)? {
        let row = row.map_err(String::from)?;
        let key = row
            .get("key")
            .and_then(Value::as_str)
            .ok_or("a from-node has no key")?;
        let c = row
            .get("loc")
            .and_then(wire::decode_point)
            .ok_or_else(|| format!("from-node '{key}' has no loc"))?;
        let cell = grid::cell_of(c, res).map_err(|e| e.to_string())?;
        cells.insert(cell.clone());
        edges.push((key.to_string(), cell));
    }
    let pairs = edges.len() as u64;
    if opts.dry_run {
        return Ok(dry_run_outcome(opts, pairs));
    }

    let cell_stmt = statements::merge_in_cell(&opts.from).map_err(|e| e.to_string())?;
    let rows = edges
        .iter()
        .map(|(key, cell)| json!({"key": key, "cell": cell, "res": res_u8}));
    session
        .write_budgeted(&cell_stmt, rows)
        .map_err(String::from)?;

    // ADJACENT edges: each cell's 1-ring, deduplicated by ordering.
    let mut adj: BTreeMap<(String, String), ()> = BTreeMap::new();
    for c in &cells {
        for n in grid::grid_disk(c, 1).map_err(|e| e.to_string())? {
            if n != *c && cells.contains(&n) {
                let pair = if *c < n {
                    (c.clone(), n)
                } else {
                    (n, c.clone())
                };
                adj.insert(pair, ());
            }
        }
    }
    let n_adj = adj.len() as u64;
    let rows = adj.into_keys().map(|(a, b)| json!({"a": a, "b": b}));
    session
        .write_budgeted(statements::merge_cell_adjacent(), rows)
        .map_err(String::from)?;

    Ok(Outcome {
        written: pairs + n_adj,
        summary: format!(
            "wrote {pairs} :IN_CELL edges into {} cells at res {res_u8} and {n_adj} :ADJACENT cell edges",
            cells.len()
        ),
        starters: vec![
            "MATCH (c:`H3Cell`) RETURN c.key, c.res LIMIT 25".into(),
            format!(
                "MATCH (n:`{}`)-[:`IN_CELL`]->(c:`H3Cell`) RETURN c.key AS cell, count(*) AS n ORDER BY n DESC LIMIT 10",
                opts.from
            ),
        ],
    })
}

/// The mesh modes (M2): Delaunay or Voronoi adjacency over the from-set's
/// `loc` points, written as `ADJACENT {distanceM}` edges. The mesh is a
/// property of one set, so `--to` is ignored and self-join is implied.
fn run_mesh(session: &mut RealSession, opts: &Opts) -> Result<Outcome, String> {
    let from =
        read_side(session, &opts.from, opts.from_where.as_ref(), true).map_err(String::from)?;
    let adjacency = match opts.mode {
        Mode::Delaunay => relate_geo::mesh::delaunay(&from.points),
        Mode::Voronoi => relate_geo::mesh::voronoi(&from.points),
        _ => unreachable!(),
    }
    .map_err(|e| e.to_string())?;
    let which = match opts.mode {
        Mode::Delaunay => "delaunay",
        Mode::Voronoi => "voronoi",
        _ => unreachable!(),
    };
    let pairs = adjacency.len() as u64;
    if opts.dry_run {
        return Ok(dry_run_outcome(opts, pairs));
    }
    let stmt = statements::merge_rel_undirected(&opts.from, &opts.from, &opts.rel_type)
        .map_err(|e| e.to_string())?;
    let rows = adjacency.iter().map(|e| {
        let (a, b) = (&from.keys[e.a], &from.keys[e.b]);
        let (lo, hi) = if a <= b { (a, b) } else { (b, a) };
        json!({"lo": lo, "hi": hi, "props": {"distanceM": e.distance_m}})
    });
    let status = session.write_budgeted(&stmt, rows).map_err(String::from)?;
    let written = match status {
        WriteStatus::Done => pairs,
        WriteStatus::BudgetExhausted { written } => written as u64,
    };
    Ok(Outcome {
        written,
        summary: format!(
            "wrote {written} :{} edges over :{} ({which} adjacency)",
            opts.rel_type, opts.from
        ),
        starters: vec![format!(
            "MATCH (a:`{}`)-[r:`{}`]->(b:`{}`) RETURN a.key, b.key, round(r.distanceM) AS m ORDER BY m LIMIT 25",
            opts.from, opts.rel_type, opts.from
        )],
    })
}

fn dry_run_outcome(opts: &Opts, n: u64) -> Outcome {
    Outcome {
        written: 0,
        summary: format!(
            "dry run: {n} pairs would be written as :{} (:{} → :{})",
            opts.rel_type, opts.from, opts.to
        ),
        starters: vec![],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_envelope_decodes_kebab_case_flags() {
        let e: Envelope = serde_json::from_value(serde_json::json!({
            "from": "Building",
            "predicate": "dwithin",
            "distance-m": 500,
            "from-where": "n.floors > 10",
            "type": "NEAR"
        }))
        .unwrap();
        let o = e.opts().unwrap();
        assert!(matches!(o.mode, Mode::DWithin(d) if d == 500.0));
        assert_eq!(o.from_where.as_deref(), Some("n.floors > 10"));
        assert_eq!(o.rel_type, "NEAR");
        // to defaults to from; the undirected merge applies.
        assert_eq!(o.to, "Building");
    }

    #[test]
    fn mode_defaults_and_refusals() {
        let mk = |json: serde_json::Value| -> Opts {
            Envelope::opts(&serde_json::from_value::<Envelope>(json).unwrap()).unwrap()
        };
        let err = |json: serde_json::Value| -> String {
            Envelope::opts(&serde_json::from_value::<Envelope>(json).unwrap()).unwrap_err()
        };
        assert_eq!(
            mk(json!({"from": "A", "predicate": "touches"})).rel_type,
            "TOUCHES"
        );
        assert_eq!(
            mk(json!({"from": "A", "predicate": "knn"})).rel_type,
            "NEAR"
        );
        let e = err(json!({"from": "A", "predicate": "dwithin", "distance-m": 0}));
        assert!(e.contains("--distance-m"));
        assert!(mk(json!({"from": "A", "predicate": "delaunay"})).rel_type == "ADJACENT");
        // from is required.
        assert!(Envelope::opts(&serde_json::from_value::<Envelope>(json!({})).unwrap()).is_err());
    }
}
