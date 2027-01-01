//! The `geo-enrich` logic (plan §6.2): read two labelled sets through
//! paged reads, compute spatial relationships in the child (R-tree +
//! DE-9IM / radius / kNN / H3 / mesh), and write them back as
//! relationships.
//!
//! Three rules this module exists to keep (each was a silent wrong
//! answer once):
//!
//! - **Direction.** A symmetric predicate on a self-join is written once
//!   per unordered pair, smaller key to larger. An asymmetric one
//!   (`within`, `contains`, `covers`, `coveredBy`, `knn`) is always written in the
//!   direction that holds.
//! - **Distance.** Nearest-neighbour and radius candidates come from an
//!   index on the sphere and are ranked by geodesic distance; degree
//!   space is never used as a metric.
//! - **Space.** Both sides are in one space: WGS 84, or one local frame
//!   (`docs/conventions.md`, "Local frames"). In a frame every distance,
//!   tolerance and search window is the frame's own metres on a plane; a
//!   join across two spaces is refused, never computed.
//! - **Counts.** Every number in the summary is the host's count of what
//!   was written, and a run that stops early says where to resume.

#![deny(unused_must_use)]

mod matching;
mod reconcile;

use geo::{Coord, Geometry};
use relate_geo::grid;
use relate_geo::index::{PointIndex, SpatialIndex};
use relate_geo::predicate::{self, Predicate};
use relate_geo::wide::{self, Shape};
use relate_geo::wire;
use relate_geo::wkt_io;
use relate_geo::Space;
use relate_geo::{measure, seam};
use relate_geo_child::{check_fragment, statements, Session, SessionError};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, BTreeSet};

/// The request envelope (flag names verbatim, kebab-case).
#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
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
    /// Restrict the from-side to features whose `loc` is in this box.
    #[serde(default)]
    pub bbox: String,
    /// Start at the from-node with this id (a previous run's
    /// `nextOffset`).
    #[serde(default)]
    pub from_cursor: i64,
    /// Process at most this many from-nodes in this run (0 = all).
    #[serde(default)]
    pub from_limit: i64,
    /// Boundary tolerance in metres for `touches` and `sharedBoundaryM`.
    #[serde(default)]
    pub tolerance_m: String,
    /// `dwithin` between full geometries (edge to edge) instead of
    /// between representative points.
    #[serde(default)]
    pub geometry: bool,
    #[serde(default)]
    pub dry_run: bool,
    #[serde(default)]
    pub json: bool,
    #[serde(default)]
    pub min_score: String,
    #[serde(default)]
    pub match_margin: String,
    #[serde(default)]
    pub scope: String,
    #[serde(default)]
    pub facts: String,
}

fn default_k() -> i64 {
    5
}
fn default_res() -> i64 {
    9
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Mode {
    /// A DE-9IM predicate over full geometries.
    De9im(Predicate),
    /// Radius join, in metres.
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

impl Mode {
    fn name(&self) -> String {
        match self {
            Self::De9im(p) => p.default_rel_type().to_lowercase(),
            Self::DWithin(d) => format!("dwithin {d} m"),
            Self::Knn(k) => format!("knn {k}"),
            Self::H3(r) => format!("h3 res {}", u8::from(*r)),
            Self::Delaunay => "delaunay".into(),
            Self::Voronoi => "voronoi".into(),
        }
    }

    /// Whether `a R b` implies `b R a`.
    fn symmetric(&self) -> bool {
        match self {
            Self::De9im(p) => predicate::is_symmetric(*p),
            Self::DWithin(_) | Self::Delaunay | Self::Voronoi => true,
            Self::Knn(_) | Self::H3(_) => false,
        }
    }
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
    /// `--bbox` over the from-side's `loc`, in the label's own
    /// coordinates: `[minX, minY, maxX, maxY]`.
    pub bbox: Option<[f64; 4]>,
    /// The space both sides are in; read from the store before the join
    /// ([`spaces`]), WGS 84 until then.
    pub space: Space,
    /// The local frame both sides are in, when they are in one.
    pub frame: Option<String>,
    pub from_cursor: i64,
    pub from_limit: Option<u64>,
    pub tolerance_m: f64,
    pub geometry: bool,
    pub dry_run: bool,
}

impl Opts {
    /// The from-side's filter: `--from-where` and the `--bbox` clip, the
    /// box read in the space the label is in.
    fn filter_from(&self) -> Option<String> {
        let clip = self
            .bbox
            .map(|b| statements::loc_in_bbox("n", b, self.space == Space::Planar));
        match (&self.from_where, clip) {
            (Some(w), Some(clip)) => Some(format!("({w}) AND {clip}")),
            (Some(w), None) => Some(w.clone()),
            (None, clip) => clip,
        }
    }

    fn self_join(&self) -> bool {
        self.from == self.to
    }

    /// One relationship per unordered pair, smaller key to larger: only
    /// for a symmetric relationship within one label, and only when the
    /// user did not ask for both directions.
    fn undirected(&self) -> bool {
        self.self_join() && !self.directed && self.mode.symmetric()
    }
}

impl Envelope {
    pub fn opts(&self) -> Result<Opts, String> {
        if self.from.is_empty() {
            return Err("--from <label> is required".into());
        }
        let mode = match self.predicate.as_str() {
            "" => {
                return Err(format!(
                    "--predicate is required (one of: {}, dwithin, knn, h3, delaunay, voronoi)",
                    Predicate::ALL.join(", ")
                ))
            }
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
        let from_where = opt(&self.from_where);
        if let Some(w) = &from_where {
            check_fragment("from-where", w)?;
        }
        let to_where = opt(&self.to_where);
        if let Some(w) = &to_where {
            check_fragment("to-where", w)?;
        }
        let bbox = if self.bbox.is_empty() {
            None
        } else {
            Some(parse_bbox(&self.bbox)?)
        };
        if self.from_cursor < 0 || self.from_limit < 0 {
            return Err("--from-cursor and --from-limit must be non-negative".into());
        }
        let windowed = self.from_cursor > 0 || self.from_limit > 0;
        if windowed && matches!(mode, Mode::H3(_) | Mode::Delaunay | Mode::Voronoi) {
            return Err(format!(
                "--from-cursor/--from-limit do not apply to --predicate {}: a lattice or mesh is \
                 a property of the whole set",
                self.predicate
            ));
        }
        let tolerance_m = if self.tolerance_m.is_empty() {
            predicate::DEFAULT_TOLERANCE_M
        } else {
            self.tolerance_m
                .parse::<f64>()
                .ok()
                .filter(|t| t.is_finite() && *t >= 0.0)
                .ok_or_else(|| {
                    format!(
                        "--tolerance-m '{}' is not a non-negative number",
                        self.tolerance_m
                    )
                })?
        };
        if self.geometry && !matches!(mode, Mode::DWithin(_)) {
            return Err(
                "--geometry applies to --predicate dwithin only (kNN uses representative points)"
                    .into(),
            );
        }
        Ok(Opts {
            to: opt(&self.to).unwrap_or_else(|| self.from.clone()),
            from: self.from.clone(),
            mode,
            rel_type,
            props: self.props.clone(),
            directed: self.directed,
            from_where,
            to_where,
            bbox,
            space: Space::Geographic,
            frame: None,
            from_cursor: self.from_cursor,
            from_limit: (self.from_limit > 0).then_some(self.from_limit as u64),
            tolerance_m,
            geometry: self.geometry,
            dry_run: self.dry_run,
        })
    }
}

fn parse_bbox(s: &str) -> Result<[f64; 4], String> {
    let parts: Vec<f64> = s
        .split(',')
        .map(|p| {
            p.trim()
                .parse::<f64>()
                .map_err(|e| format!("--bbox number '{p}': {e}"))
        })
        .collect::<Result<_, _>>()?;
    if parts.len() != 4 || parts.iter().any(|v| !v.is_finite()) {
        return Err(format!(
            "--bbox expects minLon,minLat,maxLon,maxLat (minX,minY,maxX,maxY in a local frame), \
             got '{s}'"
        ));
    }
    if parts[1] > parts[3] {
        return Err(format!("--bbox min exceeds max in '{s}'"));
    }
    Ok([parts[0], parts[1], parts[2], parts[3]])
}

/// What a side needs in memory.
#[derive(Clone, Copy, PartialEq)]
enum Need {
    Points,
    /// Full geometry for the DE-9IM predicates, at any width.
    Shapes,
    /// Full geometry for distances, which need one local projection.
    Geometries,
}

/// The to-side of the join, in memory.
struct Side {
    /// For a filtered symmetric join, can each target be a source too?
    /// None when all targets qualify. Independent of the source cursor.
    eligible: Option<Vec<bool>>,
    ids: Vec<i64>,
    keys: Vec<String>,
    shapes: Vec<Shape>,
    points: Vec<Coord<f64>>,
    boxes: SpatialIndex,
    sphere: PointIndex,
}

/// One node read from either side.
struct Node {
    id: i64,
    key: String,
    shape: Option<Shape>,
    point: Option<Coord<f64>>,
}

fn decode_node(row: &Value, label: &str, need: Need, space: Space) -> Result<Node, String> {
    let id = row
        .get("id")
        .and_then(Value::as_i64)
        .ok_or_else(|| format!("a :{label} row has no id"))?;
    let key = row
        .get("key")
        .and_then(Value::as_str)
        .ok_or_else(|| format!("a :{label} node has no key property (was it imported by a spatially-relate package?)"))?
        .to_string();
    let (shape, point) = match need {
        Need::Points => {
            let c = row
                .get("loc")
                .and_then(wire::decode_point)
                .ok_or_else(|| format!(":{label} node '{key}' has no loc"))?;
            (None, Some(c))
        }
        Need::Shapes | Need::Geometries => {
            let wkt = row
                .get("geom")
                .and_then(Value::as_str)
                .ok_or_else(|| format!(":{label} node '{key}' has no geom"))?;
            let g = wkt_io::parse(wkt).map_err(|e| format!(":{label} node '{key}': {e}"))?;
            let shape = if need == Need::Shapes {
                Shape::prepare(g, space)
            } else {
                seam::prepare(g, space).map(Shape::Narrow)
            };
            let shape = shape.map_err(|e| format!(":{label} node '{key}': {e}"))?;
            (Some(shape), None)
        }
    };
    Ok(Node {
        id,
        key,
        shape,
        point,
    })
}

fn columns(need: Need) -> &'static [&'static str] {
    match need {
        Need::Points => &["loc"],
        Need::Shapes | Need::Geometries => &["geom"],
    }
}

/// The geometry of a shape read for distances ([`Need::Geometries`]).
fn planar(shape: &Shape) -> Result<&Geometry, String> {
    shape
        .narrow()
        .ok_or_else(|| "full-geometry distances need features under 180° wide".into())
}

/// Read a whole label into memory.
fn read_side(
    session: &mut impl Session,
    label: &str,
    extra_where: Option<&str>,
    membership: Option<&str>,
    need: Need,
    space: Space,
) -> Result<Side, String> {
    let stmt =
        statements::paged_read_with_membership(label, columns(need), extra_where, membership)
            .map_err(|e| e.to_string())?;
    let mut side = Side {
        eligible: membership.map(|_| Vec::new()),
        ids: Vec::new(),
        keys: Vec::new(),
        shapes: Vec::new(),
        points: Vec::new(),
        boxes: SpatialIndex::bulk_load(&[]),
        sphere: PointIndex::bulk_load(&[]),
    };
    for row in session
        .read_paged(&stmt, 512)
        .map_err(|e: SessionError| e.to_string())?
    {
        let row = row.map_err(String::from)?;
        let node = decode_node(&row, label, need, space)?;
        if let Some(eligible) = &mut side.eligible {
            eligible.push(
                row["eligible"]
                    .as_bool()
                    .ok_or("missing source membership")?,
            );
        }
        side.ids.push(node.id);
        side.keys.push(node.key);
        if let Some(s) = node.shape {
            side.shapes.push(s);
        }
        if let Some(p) = node.point {
            side.points.push(p);
        }
    }
    match need {
        Need::Points => side.sphere = PointIndex::bulk_load_in(&side.points, space),
        Need::Shapes | Need::Geometries => {
            side.boxes = SpatialIndex::bulk_load_shapes(&side.shapes, space)
        }
    }
    Ok(side)
}

/// One enrichment run.
pub fn enrich(session: &mut impl Session, envelope: Envelope) -> Result<(), String> {
    // Said before the flags are checked: a dry run that is refused, or
    // that fails, must leave the store as it found it.
    session.run().dry_run = envelope.dry_run;
    let proposal = envelope.predicate == "match";
    let supplied = envelope.predicate == "facts";
    session.run().read_only = proposal;
    let mut envelope = envelope;
    if !proposal && (!envelope.min_score.is_empty() || !envelope.match_margin.is_empty()) {
        return Err("match thresholds require --predicate match".into());
    }
    if supplied != !envelope.facts.is_empty() || supplied && envelope.scope.is_empty() {
        return Err("--predicate facts requires --scope and --facts".into());
    }
    if proposal || supplied {
        if envelope.to.is_empty() {
            return Err("supply --to for matching or derived facts".into());
        }
        envelope.predicate = "dwithin".into();
        if envelope.distance_m == 0 {
            envelope.distance_m = 5;
        }
        envelope.geometry = true;
    }
    let mut opts = envelope.opts()?;
    let scope = if !envelope.scope.is_empty() {
        if proposal
            || opts.from_limit.is_some()
            || opts.from_cursor != 0
            || !matches!(opts.mode, Mode::De9im(_) | Mode::DWithin(_) | Mode::Knn(_))
        {
            return Err(
                "a scope requires a complete, unwindowed pair join or supplied facts".into(),
            );
        }
        Some(reconcile::parse(&envelope.scope)?)
    } else {
        None
    };
    session.run().source = format!("{} → {}", opts.from, opts.to);
    // Refuse a join across two spaces before anything is read or written.
    opts.frame = spaces(session, &opts)?;
    if let Some(frame) = &opts.frame {
        if opts.bbox.is_some_and(|b| b[0] > b[2]) {
            return Err("--bbox minX exceeds maxX in a local frame".into());
        }
        opts.space = Space::Planar;
        session.run().detail("frame", frame.clone());
    }
    session.run().window = window_label(&opts);
    session.run().dry_run = opts.dry_run;
    session.run().detail("predicate", opts.mode.name());
    session.run().detail("type", opts.rel_type.clone());
    let (message, starters) = if proposal {
        session.run().detail("predicate", "match");
        matching::propose(session, &opts, &envelope)
    } else if supplied {
        session.run().detail("predicate", "facts");
        reconcile::supplied(session, &opts, &envelope)
    } else {
        match opts.mode {
            Mode::De9im(_) | Mode::DWithin(_) | Mode::Knn(_) => run_pairs(session, &opts, scope),
            Mode::H3(_) => run_h3(session, &opts),
            Mode::Delaunay | Mode::Voronoi => run_mesh(session, &opts),
        }
    }?;
    session.finish(&message, &starters).map_err(String::from)
}

/// The local frame a label's features are in (`None`: WGS 84, or the
/// label is empty). A label is in one space throughout, so one node
/// answers for all of them.
fn label_frame(session: &mut impl Session, label: &str) -> Result<Option<String>, String> {
    let stmt = statements::label_frame(label).map_err(|e| e.to_string())?;
    let rows = session.read_rows(&stmt, json!({})).map_err(String::from)?;
    Ok(rows
        .first()
        .and_then(|r| r.get("frame"))
        .and_then(Value::as_str)
        .map(str::to_string))
}

/// The frame both sides of the join are in, `None` for WGS 84. Two
/// spaces are a refusal: metres from one origin and degrees (or metres
/// from another origin) have no distance between them.
fn spaces(session: &mut impl Session, opts: &Opts) -> Result<Option<String>, String> {
    let from = label_frame(session, &opts.from)?;
    let needs_to = matches!(opts.mode, Mode::De9im(_) | Mode::DWithin(_) | Mode::Knn(_));
    let to = if opts.self_join() || !needs_to {
        from.clone()
    } else {
        label_frame(session, &opts.to)?
    };
    if from != to {
        let name = |f: &Option<String>| match f {
            Some(k) => format!("the local frame '{k}'"),
            None => "WGS 84".to_string(),
        };
        return Err(format!(
            ":{} is in {} and :{} is in {}: a spatial relationship never joins two spaces \
             (docs/conventions.md, \"Local frames\")",
            opts.from,
            name(&from),
            opts.to,
            name(&to)
        ));
    }
    if from.is_some() && matches!(opts.mode, Mode::H3(_)) {
        return Err(format!(
            "--predicate h3 does not apply to :{}, which is in the local frame '{}': H3 cells \
             are on the globe",
            opts.from,
            from.as_deref().unwrap_or_default()
        ));
    }
    Ok(from)
}

fn window_label(opts: &Opts) -> String {
    let mut s = format!("predicate={}", opts.mode.name());
    if opts.from_cursor > 0 {
        s.push_str(&format!(" from-cursor={}", opts.from_cursor));
    }
    if let Some(l) = opts.from_limit {
        s.push_str(&format!(" from-limit={l}"));
    }
    if opts.from_where.is_some() || opts.to_where.is_some() || opts.bbox.is_some() {
        s.push_str(" filtered");
    }
    s
}

/// How many pairs a dry run names in `details.samplePairs`: enough to
/// draw what the predicate would link, not the whole answer.
const SAMPLE_PAIRS: usize = 300;

/// One match against the to-side: its index there, and the relationship
/// properties.
type Match = (usize, Map<String, Value>);

/// Geometry index hits are counted before excluding the source itself.
/// Count one refinement per remaining pair, including bbox short circuits
/// inside the exact predicate. A symmetric self-join can test both orders.
#[derive(Default)]
struct PairSearch {
    candidates: u64,
    refinements: u64,
}

/// The rows one from-node yields against the to-side.
fn matches_for(
    a: &Node,
    to: &Side,
    opts: &Opts,
    search: &mut PairSearch,
) -> Result<Vec<Match>, String> {
    let mut out = Vec::new();
    match opts.mode {
        Mode::De9im(pred) => {
            let sa = a.shape.as_ref().expect("geometries were read");
            not_empty(sa, &a.key)?;
            let tolerant = pred == Predicate::Touches && opts.tolerance_m > 0.0;
            let radius = tolerant.then_some(opts.tolerance_m);
            for j in to.boxes.candidates_for(sa, radius, opts.space) {
                search.candidates += 1;
                if to.ids[j] == a.id {
                    continue; // never relate a feature to itself
                }
                search.refinements += 1;
                let sb = &to.shapes[j];
                let refused = |e| {
                    format!(
                        "cannot compare :{} '{}' to :{} '{}': {e}",
                        opts.from, a.key, opts.to, to.keys[j]
                    )
                };
                let holds = if tolerant {
                    wide::touches_within(sa, sb, opts.tolerance_m, opts.space)
                } else {
                    wide::eval(pred, sa, sb, opts.space)
                }
                .map_err(refused)?;
                if holds {
                    // overlapFraction is relative to the stored start node.
                    let (start, end) = if opts.undirected() && a.key > to.keys[j] {
                        (sb, sa)
                    } else {
                        (sa, sb)
                    };
                    out.push((j, measure_props(start, end, opts).map_err(refused)?));
                }
            }
        }
        Mode::DWithin(radius) if opts.geometry => {
            let sa = a.shape.as_ref().expect("geometries were read");
            not_empty(sa, &a.key)?;
            for j in to.boxes.candidates_for(sa, Some(radius), opts.space) {
                search.candidates += 1;
                if to.ids[j] == a.id {
                    continue;
                }
                search.refinements += 1;
                let d = full_distance(
                    planar(sa)?,
                    planar(&to.shapes[j])?,
                    opts,
                    &a.key,
                    &to.keys[j],
                )?;
                if d <= radius {
                    out.push((j, distance_props(opts, d, None)));
                }
            }
        }
        Mode::DWithin(radius) => {
            let c = a.point.expect("points were read");
            for (j, d) in to.sphere.within_m(c, radius) {
                if to.ids[j] != a.id {
                    out.push((j, distance_props(opts, d, None)));
                }
            }
        }
        Mode::Knn(k) => {
            let c = a.point.expect("points were read");
            for (rank, (j, d)) in to
                .sphere
                .nearest(c, k, |j| to.ids[j] == a.id)
                .into_iter()
                .enumerate()
            {
                out.push((j, distance_props(opts, d, Some(rank + 1))));
            }
        }
        _ => unreachable!("lattice and mesh modes do not pair"),
    }
    Ok(out)
}

fn not_empty(shape: &Shape, key: &str) -> Result<(), String> {
    if shape.boxes().is_empty() {
        return Err(format!("from-node '{key}' has an empty geometry"));
    }
    Ok(())
}

fn full_distance(
    a: &Geometry,
    b: &Geometry,
    opts: &Opts,
    from: &str,
    to: &str,
) -> Result<f64, String> {
    measure::geometry_distance_in(a,b,opts.space).ok_or_else(|| format!(
        "cannot measure :{} '{from}' to :{} '{to}' in one local projection. Split large features or use loc. Full geometry requires at most 2° per axis, latitude within ±85° and longitude scale variation within 0.9%",
        opts.from,opts.to))
}

fn distance_props(opts: &Opts, d: f64, rank: Option<usize>) -> Map<String, Value> {
    let mut props = Map::new();
    if opts.props.iter().any(|p| p == "distanceM") {
        props.insert("distanceM".into(), json!(d));
    }
    if let Some(r) = rank {
        props.insert("rank".into(), json!(r));
    }
    props
}

/// The optional measured properties of §3.2.
fn measure_props(a: &Shape, b: &Shape, opts: &Opts) -> Result<Map<String, Value>, &'static str> {
    let mut props = Map::new();
    let wants = |n: &str| opts.props.iter().any(|r| r == n);
    if wants("overlapAreaM2") || wants("overlapFraction") || wants("sharedBoundaryM") {
        let o = wide::overlap(a, b, opts.tolerance_m, opts.space)?;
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
        if let Some(d) = wide::distance_m(a, b, opts.space)? {
            props.insert("distanceM".into(), json!(d));
        }
    }
    Ok(props)
}

/// The pairing modes (DE-9IM, radius, kNN). The to-side is held in
/// memory with its index; the from-side streams a page at a time so
/// reads and writes interleave through the one session. Endpoints are
/// written by node id.
fn run_pairs(
    session: &mut impl Session,
    opts: &Opts,
    scope: Option<reconcile::Scope>,
) -> Result<(String, Vec<String>), String> {
    let need = match opts.mode {
        Mode::De9im(_) => Need::Shapes,
        Mode::DWithin(_) if opts.geometry => Need::Geometries,
        _ => Need::Points,
    };
    let undirected = opts.undirected();
    let filter_from = opts.filter_from();
    let different_sets = undirected && filter_from != opts.to_where;
    let membership = if different_sets {
        filter_from.as_deref()
    } else {
        None
    };
    let to = read_side(
        session,
        &opts.to,
        opts.to_where.as_deref(),
        membership,
        need,
        opts.space,
    )?;
    let stmt = statements::merge_rel_by_id(&opts.from, &opts.to, &opts.rel_type)
        .map_err(|e| e.to_string())?;
    let from_stmt = statements::paged_read(&opts.from, columns(need), filter_from.as_deref())
        .map_err(|e| e.to_string())?;

    let mut staged = Vec::new();
    let mut pairs: u64 = 0;
    let mut from_nodes: u64 = 0;
    // A dry run writes nothing, so it shows instead: the first pairs it
    // found, by key, for whoever wants to look before writing.
    let mut sample: Vec<Value> = Vec::new();
    let mut search = PairSearch::default();
    let mut after = opts.from_cursor - 1;
    let mut resume: Option<i64> = None;
    'pages: loop {
        let (page, next) = session
            .read_page(&from_stmt, after, 512)
            .map_err(String::from)?;
        if page.is_empty() {
            break;
        }
        let page_start = page[0]
            .get("id")
            .and_then(Value::as_i64)
            .unwrap_or(after + 1);
        let mut rows = Vec::new();
        let mut last_id = after;
        let mut limit_hit = false;
        for row in &page {
            if opts.from_limit.is_some_and(|l| from_nodes >= l) {
                limit_hit = true;
                break;
            }
            let a = decode_node(row, &opts.from, need, opts.space)?;
            from_nodes += 1;
            last_id = a.id;
            // When both orientations qualify, only the smaller source
            // owns the pair. Otherwise keep the sole eligible orientation,
            // canonicalizing its endpoints for preview, scope and write.
            // Target IDs are sorted by the paged read. Never use the
            // current page to infer eligibility on another page.
            let also_target =
                !different_sets || opts.to_where.is_none() || to.ids.binary_search(&a.id).is_ok();
            for (j, props) in matches_for(&a, &to, opts, &mut search)? {
                let mut start = (&a.key, a.id);
                let mut end = (&to.keys[j], to.ids[j]);
                if undirected && a.key >= to.keys[j] {
                    if a.key == to.keys[j]
                        || (also_target && to.eligible.as_ref().is_none_or(|set| set[j]))
                    {
                        continue;
                    }
                    std::mem::swap(&mut start, &mut end);
                }
                if opts.dry_run && sample.len() < SAMPLE_PAIRS {
                    sample.push(json!([start.0, end.0]));
                }
                if scope.is_some() {
                    if staged.len() >= 8192 {
                        return Err("too many assertions in one complete partition".into());
                    }
                    staged.push(reconcile::Fact {
                        from: start.0.clone(),
                        to: end.0.clone(),
                        predicate: opts.rel_type.clone(),
                        occurrence: String::new(),
                        evidence: Value::Object(props),
                    });
                } else if opts.dry_run {
                    // The preview needs the bounded key sample only.
                    pairs += 1;
                } else {
                    rows.push(json!({"a": start.1, "b": end.1, "props": props}));
                }
            }
        }
        pairs += rows.len() as u64;
        if !opts.dry_run && !rows.is_empty() {
            let report = session
                .write("relationships", &stmt, rows.into_iter())
                .map_err(String::from)?;
            if !report.complete() {
                // The page did not fully land; MERGE makes redoing it safe.
                resume = Some(page_start);
                break 'pages;
            }
        }
        if limit_hit {
            resume = Some(last_id + 1);
            break;
        }
        match next {
            Some(a) => after = a,
            None => break,
        }
    }
    if let Some(cursor) = resume {
        session.continue_from("from-cursor", cursor);
    }
    if let Some(scope) = scope {
        return reconcile::publish(
            session,
            opts,
            scope,
            staged,
            (from_nodes as usize, to.ids.len()),
            false,
        );
    }
    session.run().detail("pairs", pairs);
    session.run().detail("fromNodes", from_nodes);
    if opts.dry_run {
        session.run().detail("samplePairs", json!(sample));
        let method = match opts.mode {
            Mode::De9im(Predicate::Touches) if opts.tolerance_m > 0.0 => {
                Some("expanded bbox + tolerant touches")
            }
            Mode::De9im(_) => Some("bbox + DE-9IM"),
            Mode::DWithin(_) if opts.geometry => Some("expanded bbox + geometry distance"),
            _ => None,
        };
        if let Some(method) = method {
            session.run().detail(
                "search",
                json!({
                    "method": method,
                    "toNodes": to.ids.len(),
                    "candidates": search.candidates,
                    "refinements": search.refinements,
                    "sampleTruncated": pairs > SAMPLE_PAIRS as u64
                }),
            );
        }
    }

    let how = match opts.mode {
        Mode::DWithin(r) if opts.geometry => format!(", within {r} m edge to edge"),
        Mode::DWithin(r) => format!(", within {r} m"),
        Mode::Knn(k) => format!(", {k} nearest"),
        _ => String::new(),
    };
    let arrow = if undirected { "—" } else { "→" };
    if opts.dry_run {
        return Ok((
            format!(
                "dry run: {pairs} :{} relationships would be written (:{} {arrow} :{}{how})",
                opts.rel_type, opts.from, opts.to
            ),
            vec![],
        ));
    }
    let phase = session.run_ref().phase("relationships");
    let pattern = if undirected {
        format!(
            "(a:`{}`)-[r:`{}`]-(b:`{}`)",
            opts.from, opts.rel_type, opts.to
        )
    } else {
        format!(
            "(a:`{}`)-[r:`{}`]->(b:`{}`)",
            opts.from, opts.rel_type, opts.to
        )
    };
    let starter = if opts.props.iter().any(|p| p == "distanceM") {
        format!("MATCH {pattern} RETURN a.key, b.key, round(r.distanceM) AS m ORDER BY m LIMIT 25")
    } else {
        format!("MATCH {pattern} RETURN a.key, b.key LIMIT 25")
    };
    Ok((
        format!(
            "merged {} :{} relationships ({} created) from {from_nodes} :{} nodes (:{} {arrow} :{}{how})",
            phase.rows_sent,
            opts.rel_type,
            phase.counts.relationships_created,
            opts.from,
            opts.from,
            opts.to
        ),
        vec![starter],
    ))
}

/// The H3 lattice mode: `IN_CELL` edges plus `ADJACENT` cell edges.
fn run_h3(session: &mut impl Session, opts: &Opts) -> Result<(String, Vec<String>), String> {
    let Mode::H3(res) = opts.mode else {
        unreachable!()
    };
    let res_u8 = u8::from(res);
    let filter_from = opts.filter_from();
    let from_stmt = statements::paged_read(&opts.from, &["loc"], filter_from.as_deref())
        .map_err(|e| e.to_string())?;

    // Pass 1: feature → cell edges, collecting the cells.
    let mut cells: BTreeSet<String> = BTreeSet::new();
    let mut edges: Vec<(String, String)> = Vec::new();
    for row in session.read_paged(&from_stmt, 1024).map_err(String::from)? {
        let node = decode_node(
            &row.map_err(String::from)?,
            &opts.from,
            Need::Points,
            opts.space,
        )?;
        let cell =
            grid::cell_of(node.point.expect("points were read"), res).map_err(|e| e.to_string())?;
        cells.insert(cell.clone());
        edges.push((node.key, cell));
    }
    // ADJACENT edges: each cell's 1-ring, one row per unordered pair.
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
    session.run().detail("cells", cells.len() as u64);
    if opts.dry_run {
        session.run().detail("pairs", edges.len() as u64);
        return Ok((
            format!(
                "dry run: {} :IN_CELL relationships into {} cells at res {res_u8} and {} adjacent cell pairs would be written",
                edges.len(),
                cells.len(),
                adj.len()
            ),
            vec![],
        ));
    }

    let cell_stmt = statements::merge_in_cell(&opts.from).map_err(|e| e.to_string())?;
    let rows = edges
        .iter()
        .map(|(key, cell)| json!({"key": key, "cell": cell, "res": res_u8}));
    let in_cell = session
        .write("in_cell", &cell_stmt, rows)
        .map_err(String::from)?;
    // A store that filled up during IN_CELL refuses ADJACENT too; the
    // session reports the capacity stop and both true counts.
    let rows = adj.into_keys().map(|(a, b)| json!({"a": a, "b": b}));
    let adjacent = session
        .write("adjacent", statements::merge_cell_adjacent(), rows)
        .map_err(String::from)?;

    Ok((
        format!(
            "merged {} :IN_CELL relationships ({} created) into {} cells at res {res_u8}, and {} adjacent cell pairs ({} :ADJACENT relationships created){}",
            in_cell.rows_sent,
            in_cell.counts.relationships_created,
            cells.len(),
            adjacent.rows_sent,
            adjacent.counts.relationships_created,
            if in_cell.complete() && adjacent.complete() { "" } else { " — incomplete" }
        ),
        vec![
            "MATCH (c:`H3Cell`) RETURN c.key, c.res LIMIT 25".into(),
            format!(
                "MATCH (n:`{}`)-[:`IN_CELL`]->(c:`H3Cell`) RETURN c.key AS cell, count(*) AS n ORDER BY n DESC LIMIT 10",
                opts.from
            ),
        ],
    ))
}

/// The mesh modes: Delaunay or Voronoi adjacency over the from-set's
/// `loc` points, written as `ADJACENT {distanceM}` relationships. The
/// mesh is a property of one set, so `--to` is ignored and the
/// relationship is symmetric (one per pair, smaller key to larger).
fn run_mesh(session: &mut impl Session, opts: &Opts) -> Result<(String, Vec<String>), String> {
    let filter_from = opts.filter_from();
    let from = read_side(
        session,
        &opts.from,
        filter_from.as_deref(),
        None,
        Need::Points,
        opts.space,
    )?;
    let (adjacency, which) = match opts.mode {
        Mode::Delaunay => (
            relate_geo::mesh::delaunay_in(&from.points, opts.space),
            "delaunay",
        ),
        Mode::Voronoi => (
            relate_geo::mesh::voronoi_in(&from.points, opts.space),
            "voronoi",
        ),
        _ => unreachable!(),
    };
    let adjacency = adjacency.map_err(|e| e.to_string())?;
    let pairs = adjacency.len() as u64;
    session.run().detail("pairs", pairs);
    if opts.dry_run {
        let sample: Vec<Value> = adjacency
            .iter()
            .take(SAMPLE_PAIRS)
            .map(|e| json!([from.keys[e.a], from.keys[e.b]]))
            .collect();
        session.run().detail("samplePairs", json!(sample));
        return Ok((
            format!(
                "dry run: {pairs} :{} relationships would be written over :{} ({which} adjacency)",
                opts.rel_type, opts.from
            ),
            vec![],
        ));
    }
    let stmt = statements::merge_rel_by_id(&opts.from, &opts.from, &opts.rel_type)
        .map_err(|e| e.to_string())?;
    let rows = adjacency.iter().map(|e| {
        let (lo, hi) = if from.keys[e.a] <= from.keys[e.b] {
            (e.a, e.b)
        } else {
            (e.b, e.a)
        };
        json!({"a": from.ids[lo], "b": from.ids[hi], "props": {"distanceM": e.distance_m}})
    });
    let report = session
        .write("relationships", &stmt, rows)
        .map_err(String::from)?;
    Ok((
        format!(
            "merged {} :{} relationships ({} created) over :{} ({which} adjacency){}",
            report.rows_sent,
            opts.rel_type,
            report.counts.relationships_created,
            opts.from,
            if report.complete() { "" } else { " — incomplete" }
        ),
        vec![format!(
            "MATCH (a:`{}`)-[r:`{}`]-(b:`{}`) RETURN a.key, b.key, round(r.distanceM) AS m ORDER BY m LIMIT 25",
            opts.from, opts.rel_type, opts.from
        )],
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn opts(json: Value) -> Result<Opts, String> {
        Envelope::opts(&serde_json::from_value::<Envelope>(json).unwrap())
    }

    #[test]
    fn the_manifest_and_the_envelope_agree() {
        relate_geo_child::testing::assert_manifest_matches_envelope::<Envelope>(include_str!(
            "../package/extension.json"
        ));
    }

    #[test]
    fn the_envelope_decodes_kebab_case_flags() {
        let o = opts(json!({
            "from": "Building",
            "predicate": "dwithin",
            "distance-m": 500,
            "from-where": "n.floors > 10",
            "type": "NEAR"
        }))
        .unwrap();
        assert!(matches!(o.mode, Mode::DWithin(d) if d == 500.0));
        assert_eq!(o.from_where.as_deref(), Some("n.floors > 10"));
        assert_eq!(o.rel_type, "NEAR");
        // to defaults to from.
        assert_eq!(o.to, "Building");
    }

    /// The review's F-01: only symmetric predicates may take the
    /// one-relationship-per-pair shortcut on a self-join.
    #[test]
    fn only_symmetric_self_joins_are_undirected() {
        let self_join =
            |p: &str| opts(json!({"from": "Zone", "predicate": p, "distance-m": 10})).unwrap();
        for p in [
            "touches",
            "intersects",
            "overlaps",
            "crosses",
            "equals",
            "dwithin",
            "delaunay",
        ] {
            assert!(self_join(p).undirected(), "{p} is symmetric");
        }
        for p in ["within", "contains", "covers", "coveredBy", "knn"] {
            assert!(!self_join(p).undirected(), "{p} must keep its direction");
        }
        // Two labels are never undirected; --directed opts out.
        let two = opts(json!({"from": "A", "to": "B", "predicate": "touches"})).unwrap();
        assert!(!two.undirected());
        let forced = opts(json!({"from": "A", "predicate": "touches", "directed": true})).unwrap();
        assert!(!forced.undirected());
    }

    #[test]
    fn mode_defaults_and_refusals() {
        assert_eq!(
            opts(json!({"from": "A", "predicate": "touches"}))
                .unwrap()
                .rel_type,
            "TOUCHES"
        );
        assert_eq!(
            opts(json!({"from": "A", "predicate": "knn"}))
                .unwrap()
                .rel_type,
            "NEAR"
        );
        let e = opts(json!({"from": "A", "predicate": "dwithin", "distance-m": 0})).unwrap_err();
        assert!(e.contains("--distance-m"));
        assert_eq!(
            opts(json!({"from": "A", "predicate": "delaunay"}))
                .unwrap()
                .rel_type,
            "ADJACENT"
        );
        // from and predicate are required.
        assert!(opts(json!({})).is_err());
        assert!(opts(json!({"from": "A"}))
            .unwrap_err()
            .contains("--predicate"));
        // A window makes no sense for a lattice.
        let e = opts(json!({"from": "A", "predicate": "h3", "from-limit": 10})).unwrap_err();
        assert!(e.contains("whole set"), "{e}");
        // --geometry is a dwithin option.
        assert!(opts(json!({"from": "A", "predicate": "knn", "geometry": true})).is_err());
    }

    #[test]
    fn fragments_and_windows_are_validated() {
        let e = opts(
            json!({"from": "A", "predicate": "touches", "from-where": "true) DETACH DELETE n //"}),
        )
        .unwrap_err();
        assert!(e.contains("--from-where"), "{e}");
        let o = opts(json!({
            "from": "A", "predicate": "touches", "from-where": "n.x > 1",
            "bbox": "-123,45,-122,46", "tolerance-m": "0.5", "from-cursor": 40, "from-limit": 10
        }))
        .unwrap();
        let w = o.filter_from().unwrap();
        assert!(
            w.starts_with("(n.x > 1) AND point.withinBBox(n.loc, point({longitude: -123.0"),
            "{w}"
        );
        // The same box on a label in a local frame is read in its metres.
        let framed = Opts {
            space: Space::Planar,
            ..o
        };
        let w = framed.filter_from().unwrap();
        assert!(w.contains("point({x: -123.0, y: 45.0})"), "{w}");
        assert_eq!(o.tolerance_m, 0.5);
        assert_eq!((o.from_cursor, o.from_limit), (40, Some(10)));
        assert!(opts(json!({"from": "A", "predicate": "touches", "bbox": "1,2,3"})).is_err());
        assert!(opts(json!({"from": "A", "predicate": "touches", "tolerance-m": "-1"})).is_err());
    }
}
