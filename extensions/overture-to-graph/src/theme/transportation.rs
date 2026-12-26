//! The transportation theme as the street network of
//! `docs/conventions.md`: connectors become `(:Connector:Junction)`
//! nodes, and every stretch of a segment between two consecutive
//! connectors becomes one `SEGMENT` relationship per direction of travel
//! (`relate_geo::arcs`), exactly as `osm-to-graph` writes OpenStreetMap.
//!
//! The passes of one run:
//!
//! 1. *(windowed runs only)* the selected segments are scanned for the
//!    connectors this run needs and the box they lie in;
//! 2. the connectors are read into a table of id → coordinates (the
//!    needed ones of that box when windowed, otherwise all of them);
//! 3. the segments are streamed, cut at their connectors, and written a
//!    chunk at a time: the chunk's new junctions, then its arcs.
//!
//! Nothing of a segment is held once its chunk is written; the table is
//! 32 bytes a connector.
//!
//! Each pass is a function over an [`Input`] ([`scan`],
//! [`load_connectors`], [`write`], after [`begin`]); [`run`] is the four
//! in order over paths. A caller whose reads cannot happen inside a pass
//! (the browser bridge fetches byte ranges before each one, and only
//! knows which connectors to fetch once [`scan`] has run) calls the same
//! four with its fetches in between.

use geo::{BoundingRect, Coord, Geometry, Point, Rect};
use relate_geo::arcs::{arc_rows, Piece};
use relate_geo::profile::Access;
use relate_geo::{Feature, StoredGeometry};
use relate_geo_child::statements::{self, network as net, overture};
use relate_geo_child::Session;
use relate_geo_io::is_record_error;
use serde_json::{json, Map, Value};
use std::path::PathBuf;

use super::{feature_row, input_err, present_columns, Input, PathInput};
use crate::network::{
    connector_refs, max_speed_kph, road_flags, road_surface, split_using, traced_directions,
    ConnectorTable, Directions, IdSet, RuleTally,
};
use crate::window::in_bbox;
use crate::{flatten, has_typed_dir, typed_path, Opts, Theme};

/// The segment columns an arc is built from. ([`scan`] reads two of
/// them; a caller that fetches before a pass fetches these once.)
pub const SEGMENT_COLUMNS: &[&str] = &[
    "subtype",
    "class",
    "connectors",
    "access_restrictions",
    "speed_limits",
    "names",
    "road_surface",
    "road_flags",
];

pub fn segment_columns(opts: &Opts) -> Vec<&'static str> {
    let mut columns = SEGMENT_COLUMNS.to_vec();
    if opts.intervals {
        columns.extend(["width_rules", "level_rules"]);
    }
    if opts.audit_limit > 0 {
        columns.extend(["version", "prohibited_transitions"]);
    }
    columns
}

#[derive(Debug, Default, Clone, PartialEq)]
struct Audit {
    limit: usize,
    entries: Vec<Value>,
    total: u64,
    turns: std::collections::BTreeMap<String, u64>,
}

impl Audit {
    fn append(&mut self, other: Self) {
        self.limit = other.limit;
        self.total += other.total;
        self.entries.extend(
            other
                .entries
                .into_iter()
                .take(self.limit.saturating_sub(self.entries.len())),
        );
        for (key, value) in other.turns {
            self.count_turn(&key, value);
        }
    }
    // Apply the same limit when combining committed chunks. A source
    // can have a different set of turn types in every chunk.
    fn count_turn(&mut self, kind: &str, count: u64) {
        let key = if self.turns.len() < 64 || self.turns.contains_key(kind) {
            kind
        } else {
            "other"
        };
        *self.turns.entry(key.to_owned()).or_default() += count;
    }

    fn segment(&mut self, f: &Feature) {
        if let Some(turns) = f
            .props
            .get("prohibited_transitions")
            .and_then(Value::as_array)
        {
            for turn in turns {
                let kind = turn
                    .get("type")
                    .or_else(|| turn.get("prohibition_type"))
                    .and_then(Value::as_str)
                    .filter(|s| s.len() <= 64)
                    .unwrap_or("unspecified");
                self.count_turn(kind, 1);
            }
        }
    }
}

/// The connector columns the table is built from: none beyond the id
/// and the point every read carries.
pub const CONNECTOR_COLUMNS: &[&str] = &[];

/// Segments per chunk, and the arc rows that end a chunk early.
const CHUNK_SEGMENTS: u64 = 2_000;
const CHUNK_ARCS: usize = 10_000;

/// A segment's subtype; a file without the column is a road network.
fn subtype_of(f: &Feature) -> &str {
    f.props
        .get("subtype")
        .and_then(Value::as_str)
        .unwrap_or("road")
}

/// What was made of the segments of the chunks that landed.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Tally {
    audit: Audit,
    pub segments: u64,
    pub pieces: u64,
    /// Pieces nobody may travel in either direction: not written.
    pub closed_pieces: u64,
    /// Pieces not written for want of a connector, the segments they
    /// belong to, and the references that found no connector.
    pub lost_pieces: u64,
    pub cut_segments: u64,
    pub missing_refs: u64,
    pub first_missing: Option<(String, String)>,
    pub rules: RuleTally,
    pub on_vertex: u64,
    pub interpolated: u64,
    pub degenerate: u64,
}

impl Tally {
    fn add(&mut self, o: Tally) {
        self.audit.append(o.audit);
        self.segments += o.segments;
        self.pieces += o.pieces;
        self.closed_pieces += o.closed_pieces;
        self.lost_pieces += o.lost_pieces;
        self.cut_segments += o.cut_segments;
        self.missing_refs += o.missing_refs;
        if self.first_missing.is_none() {
            self.first_missing = o.first_missing;
        }
        self.rules.add(&o.rules);
        self.on_vertex += o.on_vertex;
        self.interpolated += o.interpolated;
        self.degenerate += o.degenerate;
    }
}

/// The rows of the segments read since the last write.
#[derive(Debug, Default)]
pub struct Chunk {
    /// The ordinal of the chunk's first segment: where a run resumes
    /// when the chunk does not land.
    pub start: u64,
    pub junctions: Vec<Value>,
    pub arcs: Vec<Value>,
    pub segment_nodes: Vec<Value>,
    pub endpoints: Vec<Value>,
    /// Source records that could not be used, and why.
    pub skips: Vec<String>,
    pub tally: Tally,
}

/// The junction row of a connector: a point with the whole convention.
fn junction_row(id: &str, at: Coord<f64>) -> Result<Value, String> {
    let stored = StoredGeometry::encode(&Geometry::Point(Point(at)))
        .map_err(|e| format!("connector '{id}': {e}"))?;
    Ok(stored.row(id, None, Map::new(), Map::new()))
}

/// Turn one selected segment into rows of `chunk`. `written` is every
/// connector whose junction row this run has already made.
pub fn build(
    f: &Feature,
    table: &ConnectorTable,
    written: &mut IdSet,
    segment_nodes: bool,
    chunk: &mut Chunk,
) {
    build_with_intervals(f, table, written, segment_nodes, false, chunk);
}

fn build_with_intervals(
    f: &Feature,
    table: &ConnectorTable,
    written: &mut IdSet,
    segment_nodes: bool,
    intervals: bool,
    chunk: &mut Chunk,
) {
    chunk.tally.segments += 1;
    let key = f.key.as_str();
    if key.is_empty() {
        chunk.skips.push("a segment without an id".into());
        return;
    }
    let Geometry::LineString(line) = &f.geometry else {
        chunk
            .skips
            .push(format!("segment '{key}': its geometry is not a line"));
        return;
    };
    let refs = connector_refs(f.props.get("connectors"));
    if refs.len() < 2 {
        chunk
            .skips
            .push(format!("segment '{key}' names fewer than two connectors"));
        return;
    }
    let subtype = subtype_of(f);
    let road = subtype == "road";
    let class = f
        .props
        .get("class")
        .and_then(Value::as_str)
        .unwrap_or("unknown");
    let name = flatten::primary_name(&f.props);

    let audit = &mut chunk.tally.audit;
    let base = audit.entries.len();
    if audit.limit > 0 {
        audit.segment(f);
    }
    let cut = split_using(line, &refs, |id| table.get(id), intervals);
    if audit.limit > 0 {
        audit.total += (refs.len() - 1) as u64;
        for pair in refs.windows(2).take(audit.limit - base) {
            let missing = pair.iter().any(|r| table.get(&r.id).is_none());
            audit
                .entries
                .push(json!({"segment":key, "version":f.props.get("version"),
                "from":pair[0].id, "to":pair[1].id,"start":pair[0].at,"end":pair[1].at,
                "outcome":if missing {"missingReference"}else{"degenerate"}}));
        }
    }
    let t = &mut chunk.tally;
    t.lost_pieces += cut.lost as u64;
    t.cut_segments += u64::from(cut.lost > 0);
    t.missing_refs += cut.missing.len() as u64;
    if t.first_missing.is_none() {
        if let Some(c) = cut.missing.first() {
            t.first_missing = Some((key.to_string(), c.clone()));
        }
    }
    t.on_vertex += cut.on_vertex as u64;
    t.interpolated += cut.interpolated as u64;
    t.degenerate += cut.degenerate as u64;

    let mut junction = |id: &str, chunk: &mut Chunk| {
        if written.contains(id) {
            return;
        }
        if let Some(at) = table.get(id) {
            match junction_row(id, at) {
                Ok(row) => {
                    written.insert(id);
                    chunk.junctions.push(row);
                }
                Err(e) => chunk.skips.push(e),
            }
        }
    };

    for piece in &cut.pieces {
        let (a, b) = (piece.a, piece.b);
        // Rail and water are in the graph for what they are; nobody
        // walks, cycles or drives along them.
        let entry = chunk.tally.audit.entries.get_mut(base + piece.ordinal);
        let mut rules = Vec::new();
        let mut rule_count = 0;
        let dirs = if road {
            traced_directions(
                class,
                f.props.get("access_restrictions"),
                a,
                b,
                &mut chunk.tally.rules,
                |index| {
                    rule_count += 1;
                    if entry.is_some() && rules.len() < 64 {
                        rules.push(index);
                    }
                },
            )
        } else {
            Directions {
                forward: Access::ALL,
                backward: Access::ALL,
                oneway: false,
            }
        };
        let mut extra = Map::new();
        if let Some(surface) = road_surface(f.props.get("road_surface"), a, b) {
            extra.insert("roadSurface".into(), json!(surface));
        }
        let flags = road_flags(f.props.get("road_flags"), a, b);
        if !flags.is_empty() {
            extra.insert("roadFlags".into(), json!(flags));
        }
        let mut rows = arc_rows(&Piece {
            source_key: key,
            piece: piece.ordinal,
            from: &piece.from,
            to: &piece.to,
            line: &piece.line,
            class,
            subtype,
            forward: dirs.forward,
            backward: dirs.backward,
            oneway: dirs.oneway,
            maxspeed_kph: max_speed_kph(f.props.get("speed_limits"), a, b),
            name,
            extra,
        });
        if let Some(entry) = entry {
            entry["outcome"] = json!(if rows.is_empty() { "closed" } else { "written" });
            entry["directions"] = json!(rows
                .iter()
                .map(
                    |r| if r["key"].as_str().is_some_and(|key| key.ends_with("/r")) {
                        -1
                    } else {
                        1
                    }
                )
                .collect::<Vec<_>>());
            entry["ruleCount"] = json!(rule_count);
            entry["rulesTruncated"] = json!(rule_count > rules.len());
            entry["rules"] = json!(rules);
        }
        if rows.is_empty() {
            chunk.tally.closed_pieces += 1;
            continue;
        }
        if intervals {
            for row in &mut rows {
                let reverse = row["key"].as_str().is_some_and(|key| key.ends_with("/r"));
                let evidence = crate::network::intervals(&f.props, a, b, reverse);
                row["props"]["sourceStart"] = json!(a);
                row["props"]["sourceEnd"] = json!(b);
                row["props"]["sourceDirection"] = evidence["direction"].clone();
                row["props"]["roadIntervals"] =
                    Value::String(relate_geo::model::sorted_json(evidence));
            }
        }
        if !road {
            for row in &mut rows {
                for mode in ["foot", "bike", "car"] {
                    row["props"][mode] = json!(false);
                }
            }
        }
        chunk.tally.pieces += 1;
        junction(&piece.from, chunk);
        junction(&piece.to, chunk);
        chunk.arcs.extend(rows);
    }

    if segment_nodes {
        let mut props = Map::new();
        if let Some(n) = name {
            props.insert("name".into(), json!(n));
        }
        props.insert("class".into(), json!(class));
        props.insert("subtype".into(), json!(subtype));
        match feature_row("segment", key, &f.geometry, props, 0.0, 0) {
            Ok(row) => {
                chunk.segment_nodes.push(row);
                for r in refs.iter().filter(|r| table.get(&r.id).is_some()) {
                    junction(&r.id, chunk);
                    chunk
                        .endpoints
                        .push(json!({"c": r.id, "s": key, "at": r.at}));
                }
            }
            Err(e) => chunk.skips.push(e),
        }
    }
}

/// The statements of the run's phases ([`begin`] builds them).
pub struct Statements {
    junctions: String,
    arcs: String,
    segment_nodes: String,
}

/// Write one chunk: its junctions first, so every arc finds its ends.
/// `Ok(false)` when the store ran out of room before the chunk was
/// whole; nothing of it is tallied then, and the run resumes at its
/// first segment.
fn flush<S: Session>(
    session: &mut S,
    statements: &Statements,
    chunk: &mut Chunk,
    total: &mut Tally,
) -> Result<bool, String> {
    let chunk = std::mem::take(chunk);
    let phases: [(&str, &str, Vec<Value>); 4] = [
        ("junctions", &statements.junctions, chunk.junctions),
        (
            "segment-nodes",
            &statements.segment_nodes,
            chunk.segment_nodes,
        ),
        ("segments", &statements.arcs, chunk.arcs),
        ("endpoints", overture::merge_endpoint(), chunk.endpoints),
    ];
    for (phase, statement, rows) in phases {
        if rows.is_empty() {
            continue;
        }
        let report = session
            .write(phase, statement, rows.into_iter())
            .map_err(String::from)?;
        if !report.complete() {
            return Ok(false);
        }
    }
    for reason in chunk.skips {
        session.run().skip(reason);
    }
    total.add(chunk.tally);
    Ok(true)
}

/// Where the segments and the connectors are.
pub fn locate(opts: &Opts) -> Result<(PathBuf, PathBuf), String> {
    let find = |flag: &Option<PathBuf>, type_name: &str| -> Result<PathBuf, String> {
        if let Some(path) = flag {
            return Ok(path.clone());
        }
        let base = opts
            .path
            .as_deref()
            .ok_or("the transportation theme needs --segments and --connectors, or a directory")?;
        if has_typed_dir(base, Theme::Transportation, type_name) {
            Ok(typed_path(base, Theme::Transportation, type_name))
        } else {
            Err(format!(
                "{} has no type={type_name}/ directory: pass a transportation theme directory \
                 (type=segment/ and type=connector/ inside it), or name the data with \
                 --segments <path> and --connectors <path>",
                base.display()
            ))
        }
    };
    Ok((
        find(&opts.segments, "segment")?,
        find(&opts.connectors, "connector")?,
    ))
}

fn grow(extent: &mut Option<Rect<f64>>, r: Rect<f64>) {
    *extent = Some(match *extent {
        None => r,
        Some(e) => Rect::new(
            Coord {
                x: e.min().x.min(r.min().x),
                y: e.min().y.min(r.min().y),
            },
            Coord {
                x: e.max().x.max(r.max().x),
                y: e.max().y.max(r.max().y),
            },
        ),
    });
}

/// What a windowed run needs of the connector data ([`scan`] finds it):
/// the connectors its segments name, and the box those segments lie in.
#[derive(Debug, Default)]
pub struct Needed {
    ids: IdSet,
    extent: Option<Rect<f64>>,
}

impl Needed {
    /// The box the connectors are read in: a hair wider than the
    /// segments' own, so that a connector on its edge is not lost to the
    /// reader's float covering. `None` when no segment has an extent.
    pub fn clip(&self) -> Option<Rect<f64>> {
        self.extent.map(|e| {
            let pad = 1e-6;
            Rect::new(
                Coord {
                    x: e.min().x - pad,
                    y: e.min().y - pad,
                },
                Coord {
                    x: e.max().x + pad,
                    y: e.max().y + pad,
                },
            )
        })
    }

    /// Whether the window's segments name no connector at all: the
    /// connector data is then opened and not read.
    pub fn is_empty(&self) -> bool {
        self.ids.is_empty()
    }
}

/// The connectors of a run ([`load_connectors`] reads them): where each
/// one is, and what the read was.
#[derive(Debug, Default)]
pub struct Connectors {
    table: ConnectorTable,
    read: u64,
    bad: Vec<String>,
    reader: Value,
}

/// Whether a segment is of a `--subtypes` subtype.
fn selected(opts: &Opts, f: &Feature) -> bool {
    let subtype = subtype_of(f);
    opts.subtypes.iter().any(|s| s == subtype)
}

/// Whether the segment of this ordinal lies after the run's window.
fn past_window(opts: &Opts, ordinal: u64) -> bool {
    opts.limit
        .map(|l| opts.offset + l)
        .is_some_and(|end| ordinal >= end)
}

/// Import the transportation theme. Returns the headline and starters.
pub fn run<S: Session>(session: &mut S, opts: &Opts) -> Result<(String, Vec<String>), String> {
    let (segments_path, connectors_path) = locate(opts)?;
    let (mut segments, mut connectors) = (PathInput(segments_path), PathInput(connectors_path));
    run_inputs(session, opts, &mut segments, &mut connectors)
}

/// Drive the same passes for already available inputs on disk or in memory.
pub fn run_inputs<S: Session>(
    session: &mut S,
    opts: &Opts,
    segments: &mut dyn Input,
    connectors: &mut dyn Input,
) -> Result<(String, Vec<String>), String> {
    let statements = begin(session, opts, &segments.label(), &connectors.label())?;
    let needed = scan(opts, segments)?;
    let connectors = load_connectors(connectors, needed)?;
    write(session, opts, &statements, segments, connectors)
}

/// Start a run: name its two sources in the run record, make the
/// indexes, and build the statements of its phases.
pub fn begin<S: Session>(
    session: &mut S,
    opts: &Opts,
    segments: &str,
    connectors: &str,
) -> Result<Statements, String> {
    session.run().source = segments.to_string();
    session.run().detail("connectorsSource", connectors);
    session.run().detail("subtypes", json!(opts.subtypes));

    let geo = |e: relate_geo::Error| e.to_string();
    let mut ddl = vec![
        statements::range_index("Junction").map_err(geo)?,
        statements::point_index("Junction").map_err(geo)?,
    ];
    if opts.segment_nodes {
        ddl.push(statements::range_index("Segment").map_err(geo)?);
        ddl.push(statements::point_index("Segment").map_err(geo)?);
    }
    session.ensure_schema(&ddl).map_err(String::from)?;
    Ok(Statements {
        junctions: net::merge_junction(Some("Connector")).map_err(geo)?,
        arcs: net::merge_segment("Junction").map_err(geo)?,
        segment_nodes: statements::merge_feature("Segment", false).map_err(geo)?,
    })
}

/// Pass 1: what the run's window needs of the connector data. A windowed
/// run (`--bbox`, `--max-rows`, `--offset`) reads only the connectors its
/// segments name, in the box those segments lie in; an unwindowed run
/// reads them all, and this is `None`.
pub fn scan(opts: &Opts, segments: &mut dyn Input) -> Result<Option<Needed>, String> {
    let offset = opts.offset;
    let windowed = opts.bbox.is_some() || opts.limit.is_some() || offset > 0;
    if !windowed {
        return Ok(None);
    }
    let (mut source, schema) = segments.open(opts.bbox, None)?;
    source.set_columns(Some(present_columns(&schema, &["subtype", "connectors"])));
    let (mut needed, mut ordinal) = (Needed::default(), 0u64);
    for item in source.features().map_err(|e| input_err(segments, e))? {
        let f = match item {
            Ok(f) => f,
            Err(e) if is_record_error(&e) => continue,
            Err(e) => return Err(input_err(segments, e)),
        };
        if !selected(opts, &f) || !in_bbox(&f, opts.bbox.as_ref()) {
            continue;
        }
        ordinal += 1;
        if ordinal <= offset {
            continue;
        }
        if past_window(opts, ordinal - 1) {
            break;
        }
        for r in connector_refs(f.props.get("connectors")) {
            needed.ids.insert(&r.id);
        }
        if let Some(r) = f.geometry.bounding_rect() {
            grow(&mut needed.extent, r);
        }
    }
    Ok(Some(needed))
}

/// Pass 2: the connectors, as a table of id → coordinates — the ones
/// `needed` names, read in its box ([`Needed::clip`]), or all of them
/// for an unwindowed run.
pub fn load_connectors(
    connectors: &mut dyn Input,
    needed: Option<Needed>,
) -> Result<Connectors, String> {
    let mut loaded = Connectors::default();
    let clip = needed.as_ref().and_then(Needed::clip);
    let nothing_needed = needed.as_ref().is_some_and(Needed::is_empty);
    let columns = CONNECTOR_COLUMNS.iter().map(|c| c.to_string()).collect();
    let (mut source, _) = connectors.open(clip, Some(columns))?;
    if !nothing_needed {
        for item in source.features().map_err(|e| input_err(connectors, e))? {
            let f = match item {
                Ok(f) => f,
                Err(e) if is_record_error(&e) => {
                    loaded.bad.push(e.to_string());
                    continue;
                }
                Err(e) => return Err(input_err(connectors, e)),
            };
            loaded.read += 1;
            let Geometry::Point(p) = &f.geometry else {
                loaded
                    .bad
                    .push(format!("connector '{}' is not a point", f.key));
                continue;
            };
            if needed.as_ref().is_none_or(|n| n.ids.contains(&f.key)) {
                loaded.table.insert(&f.key, p.0);
            }
        }
    }
    loaded.reader = source.stats().to_json();
    Ok(loaded)
}

/// Pass 3: the segments, cut at their connectors and written a chunk at
/// a time; then the run's warnings and details. Returns the headline
/// and the starters.
pub fn write<S: Session>(
    session: &mut S,
    opts: &Opts,
    statements: &Statements,
    segments: &mut dyn Input,
    connectors: Connectors,
) -> Result<(String, Vec<String>), String> {
    let Connectors {
        table,
        read: connectors_read,
        bad: bad_connectors,
        reader: connectors_reader,
    } = connectors;
    let (offset, limit) = (opts.offset, opts.limit);
    let segments_label = segments.label();

    let (mut source, schema) = segments.open(opts.bbox, None)?;
    source.set_columns(Some(present_columns(&schema, &segment_columns(opts))));
    let mut written = IdSet::default();
    let mut total = Tally::default();
    let mut chunk = Chunk {
        start: offset,
        ..Chunk::default()
    };
    let (mut ordinal, mut outside_bbox) = (0u64, 0u64);
    let mut more = false;
    let mut stopped_at: Option<u64> = None;
    {
        let features = source.features().map_err(|e| input_err(segments, e))?;
        for item in features {
            let f = match item {
                Ok(f) => f,
                Err(e) if is_record_error(&e) => {
                    // A record of this window: after its first segment
                    // and before the one that ends it.
                    if ordinal >= offset && !past_window(opts, ordinal) {
                        chunk.skips.push(e.to_string());
                    }
                    continue;
                }
                Err(e) => return Err(input_err(segments, e)),
            };
            if !selected(opts, &f) {
                continue;
            }
            if !in_bbox(&f, opts.bbox.as_ref()) {
                outside_bbox += 1;
                continue;
            }
            let this = ordinal;
            ordinal += 1;
            if this < offset {
                continue;
            }
            if past_window(opts, this) {
                more = true;
                break;
            }
            chunk.tally.audit.limit = opts.audit_limit;
            build_with_intervals(
                &f,
                &table,
                &mut written,
                opts.segment_nodes,
                opts.intervals,
                &mut chunk,
            );
            if chunk.tally.segments >= CHUNK_SEGMENTS || chunk.arcs.len() >= CHUNK_ARCS {
                let start = chunk.start;
                if !flush(session, statements, &mut chunk, &mut total)? {
                    stopped_at = Some(start);
                    break;
                }
                chunk.start = this + 1;
            }
        }
    }
    if stopped_at.is_none() {
        let start = chunk.start;
        if !flush(session, statements, &mut chunk, &mut total)? {
            stopped_at = Some(start);
        }
    }
    let segments_reader = source.stats().to_json();

    match stopped_at {
        Some(start) => session.continue_from("offset", start as i64),
        None if more => session.continue_from("offset", (offset + limit.unwrap_or(0)) as i64),
        None => {}
    }

    // What the user should know.
    if total.lost_pieces > 0 {
        let (segment, connector) = total.first_missing.clone().unwrap_or_default();
        session.run().warn(format!(
            "{} pieces of {} segments were not written: {} connector references are not in \
             the connector data (a clipped extract?); the segments were cut there. First: \
             segment '{segment}' at connector '{connector}'",
            total.lost_pieces, total.cut_segments, total.missing_refs
        ));
    }
    if !bad_connectors.is_empty() {
        session.run().warn(format!(
            "{} connector records could not be read (first: {})",
            bad_connectors.len(),
            bad_connectors[0]
        ));
    }
    if total.interpolated > 0 {
        session.run().warn(format!(
            "{} connectors are on no vertex of their segment and were placed by their linear \
             reference",
            total.interpolated
        ));
    }
    let run = session.run();
    if opts.audit_limit > 0 {
        let audit = &total.audit;
        run.detail(
            "pieceAudit",
            json!({"entries":audit.entries,"total":audit.total,
          "truncated":audit.total>audit.entries.len() as u64,"unsupportedTurns":audit.turns,
          "turnColumn":schema.has_column("prohibited_transitions")}),
        );
    }
    run.detail("segmentsWritten", total.segments);
    run.detail("pieces", total.pieces);
    run.detail("closedPieces", total.closed_pieces);
    run.detail("lostPieces", total.lost_pieces);
    run.detail("missingConnectorRefs", total.missing_refs);
    run.detail("connectorsRead", connectors_read);
    run.detail("connectorsLoaded", table.len() as u64);
    run.detail("connectorTableBytes", table.len() as u64 * 32);
    run.detail(
        "accessRules",
        json!({
            "applied": total.rules.applied,
            "conditional": total.rules.conditional,
            "otherModes": total.rules.other_modes,
            "elsewhere": total.rules.elsewhere,
            "malformed": total.rules.malformed,
        }),
    );
    run.detail(
        "cuts",
        json!({
            "onVertex": total.on_vertex,
            "interpolated": total.interpolated,
            "degenerate": total.degenerate,
        }),
    );
    if opts.bbox.is_some() {
        run.detail("outsideBbox", outside_bbox);
    }
    run.detail(
        "reader",
        json!({"segments": segments_reader, "connectors": connectors_reader}),
    );

    // The headline: the host's counts, phase by phase.
    let tally = session.run_ref();
    let (junctions, arcs) = (tally.phase("junctions"), tally.phase("segments"));
    let mut text = format!(
        "merged {} junctions ({} created) and {} SEGMENT arcs ({} created)",
        junctions.rows_sent,
        junctions.counts.nodes_created,
        arcs.rows_sent,
        arcs.counts.relationships_created,
    );
    text.push_str(&match stopped_at {
        // The chunk the store filled in is not whole: its rows that
        // landed are counted above, its segments are the next run's.
        Some(_) => format!("; {} segments are complete", total.segments),
        None => format!(" from {} segments", total.segments),
    });
    if opts.segment_nodes {
        let (nodes, ends) = (tally.phase("segment-nodes"), tally.phase("endpoints"));
        text.push_str(&format!(
            ", {} :Segment nodes ({} created) with {} ENDPOINT relationships ({} created)",
            nodes.rows_sent,
            nodes.counts.nodes_created,
            ends.rows_sent,
            ends.counts.relationships_created
        ));
    }
    text.push_str(&format!(", in {segments_label}"));

    let starters = vec![
        "MATCH (j:Junction) RETURN count(j) AS junctions".to_string(),
        "MATCH ()-[s:SEGMENT]->() RETURN s.class AS class, count(*) AS arcs, \
         round(sum(s.lengthM)) AS metres ORDER BY metres DESC"
            .to_string(),
        "MATCH (a:Junction)-[s:SEGMENT {car: true}]->(b:Junction) \
         RETURN a.key, b.key, s.name, round(s.lengthM) AS metres LIMIT 25"
            .to_string(),
    ];
    Ok((text, starters))
}

#[cfg(test)]
mod tests {
    use super::*;
    use relate_geo::wkt_io::parse;

    fn table() -> ConnectorTable {
        let mut t = ConnectorTable::default();
        for (id, x) in [("a", -122.680), ("b", -122.679), ("c", -122.678)] {
            t.insert(id, Coord { x, y: 45.52 });
        }
        t
    }

    fn segment(key: &str, props: Value) -> Feature {
        let mut f = Feature::new(
            key,
            parse("LINESTRING(-122.68 45.52,-122.679 45.52,-122.678 45.52)").unwrap(),
        );
        f.props = props.as_object().unwrap().clone();
        f
    }

    fn connectors(list: &[(&str, f64)]) -> Value {
        Value::Array(
            list.iter()
                .map(|(id, at)| json!({"connector_id": id, "at": at}))
                .collect(),
        )
    }

    fn built(f: &Feature, segment_nodes: bool) -> Chunk {
        let mut chunk = Chunk::default();
        build(
            f,
            &table(),
            &mut IdSet::default(),
            segment_nodes,
            &mut chunk,
        );
        chunk
    }

    #[test]
    fn audit_limits_span_chunks_and_retain_exact_rule_totals() {
        let mut total = Audit::default();
        for i in 0..70 {
            let mut chunk = Chunk::default();
            chunk.tally.audit.limit = 1;
            let f = segment(
                "road",
                json!({
                    "subtype":"road", "class":"secondary",
                    "connectors":connectors(&[("a",0.),("c",1.)]),
                    "prohibited_transitions":[{"type":format!("turn-{i}")}],
                    "access_restrictions":vec![json!({"access_type":"denied"}); 66],
                }),
            );
            build(&f, &table(), &mut IdSet::default(), false, &mut chunk);
            total.append(chunk.tally.audit);
        }
        assert_eq!(total.total, 70);
        assert_eq!(total.entries.len(), 1);
        assert_eq!(total.entries[0]["ruleCount"], 66);
        assert_eq!(total.entries[0]["rulesTruncated"], true);
        assert_eq!(total.entries[0]["rules"].as_array().unwrap().len(), 64);
        assert_eq!(total.turns.len(), 65);
        assert_eq!(total.turns["other"], 6);
        assert_eq!(total.turns.values().sum::<u64>(), 70);
    }

    fn keys(rows: &[Value]) -> Vec<&str> {
        rows.iter().map(|r| r["key"].as_str().unwrap()).collect()
    }

    /// F-09: a two-way road is two arcs per piece, each carrying the
    /// contract's properties; the old code wrote one, in digitised
    /// direction only.
    #[test]
    fn a_two_way_road_is_an_arc_each_way_per_piece() {
        let f = segment(
            "seg",
            json!({
                "subtype": "road", "class": "residential",
                "names": {"primary": "SW Main St"},
                "connectors": connectors(&[("a", 0.0), ("b", 0.5), ("c", 1.0)]),
                "speed_limits": [{"max_speed": {"value": 20, "unit": "mph"}}],
                "road_surface": [{"value": "paved"}],
                "road_flags": [{"values": ["is_bridge"], "between": [0.5, 1.0]}],
            }),
        );
        let chunk = built(&f, false);
        assert_eq!(
            keys(&chunk.arcs),
            ["seg/0/f", "seg/0/r", "seg/1/f", "seg/1/r"]
        );
        assert_eq!(keys(&chunk.junctions), ["a", "b", "c"]);
        let (f0, r1) = (&chunk.arcs[0], &chunk.arcs[3]);
        assert_eq!((&f0["from"], &f0["to"]), (&json!("a"), &json!("b")));
        assert_eq!((&r1["from"], &r1["to"]), (&json!("c"), &json!("b")));
        let p = &f0["props"];
        assert_eq!(p["sourceKey"], "seg");
        assert_eq!(p["class"], "residential");
        assert_eq!(p["subtype"], "road");
        assert_eq!(p["name"], "SW Main St");
        assert_eq!(p["roadSurface"], "paved");
        assert!(p.get("roadFlags").is_none());
        assert_eq!(r1["props"]["roadFlags"], json!(["is_bridge"]));
        assert!((p["maxspeedKph"].as_f64().unwrap() - 32.186_88).abs() < 1e-9);
        assert_eq!(
            (&p["foot"], &p["bike"], &p["car"]),
            (&json!(true), &json!(true), &json!(true))
        );
        assert_eq!(p["oneway"], false);
        assert_eq!(p["geom"], "LINESTRING(-122.68 45.52,-122.679 45.52)");
        assert_eq!(
            r1["props"]["geom"],
            "LINESTRING(-122.678 45.52,-122.679 45.52)"
        );
        // A junction is a point with the whole convention.
        let j = &chunk.junctions[0];
        assert_eq!(j["geom"], "POINT(-122.68 45.52)");
        assert_eq!(j["geomType"], "Point");
        assert_eq!((&j["lon"], &j["lat"]), (&json!(-122.68), &json!(45.52)));
        assert_eq!(
            chunk.tally,
            Tally {
                segments: 1,
                pieces: 2,
                on_vertex: 3,
                ..Tally::default()
            }
        );
        assert!(chunk.skips.is_empty());
    }

    #[test]
    fn a_one_way_road_keeps_a_walkable_reverse_arc() {
        let f = segment(
            "one",
            json!({
                "subtype": "road", "class": "secondary",
                "connectors": connectors(&[("a", 0.0), ("c", 1.0)]),
                "access_restrictions": [{"access_type": "denied", "when": {"heading": "backward"}}],
            }),
        );
        let chunk = built(&f, false);
        assert_eq!(keys(&chunk.arcs), ["one/0/f", "one/0/r"]);
        let (fwd, rev) = (&chunk.arcs[0]["props"], &chunk.arcs[1]["props"]);
        assert_eq!((&fwd["car"], &fwd["oneway"]), (&json!(true), &json!(true)));
        assert_eq!(
            (&rev["car"], &rev["bike"], &rev["foot"], &rev["oneway"]),
            (&json!(false), &json!(false), &json!(true), &json!(true))
        );
        assert_eq!(chunk.tally.rules.applied, 1);
    }

    /// A motorway against its direction is nobody's: one arc, not two.
    #[test]
    fn a_direction_nobody_may_use_is_not_written() {
        let f = segment(
            "mw",
            json!({
                "class": "motorway",
                "connectors": connectors(&[("a", 0.0), ("c", 1.0)]),
                "access_restrictions": [{"access_type": "denied", "when": {"heading": "backward"}}],
            }),
        );
        assert_eq!(keys(&built(&f, false).arcs), ["mw/0/f"]);
        // A road closed to everyone: no arcs, and no junctions for it.
        let f = segment(
            "closed",
            json!({
                "class": "service",
                "connectors": connectors(&[("a", 0.0), ("c", 1.0)]),
                "access_restrictions": [{"access_type": "denied"}],
            }),
        );
        let chunk = built(&f, false);
        assert!(chunk.arcs.is_empty() && chunk.junctions.is_empty());
        assert_eq!((chunk.tally.pieces, chunk.tally.closed_pieces), (0, 1));
    }

    /// F-09: rail is in the graph when asked for, and no street profile
    /// can travel it.
    #[test]
    fn rail_is_written_for_no_street_mode() {
        let f = segment(
            "tram",
            json!({
                "subtype": "rail", "class": "tram",
                "connectors": connectors(&[("a", 0.0), ("c", 1.0)]),
            }),
        );
        let chunk = built(&f, false);
        assert_eq!(keys(&chunk.arcs), ["tram/0/f", "tram/0/r"]);
        for arc in &chunk.arcs {
            let p = &arc["props"];
            assert_eq!(p["subtype"], "rail");
            assert_eq!(p["class"], "tram");
            assert_eq!(
                (&p["foot"], &p["bike"], &p["car"]),
                (&json!(false), &json!(false), &json!(false))
            );
        }
    }

    /// F-35: a connector the data lacks costs the pieces that end on it,
    /// is counted, and is not fatal.
    #[test]
    fn a_missing_connector_is_counted_not_fatal() {
        let f = segment(
            "cut",
            json!({
                "class": "residential",
                "connectors": connectors(&[("a", 0.0), ("b", 0.5), ("gone", 1.0)]),
            }),
        );
        let chunk = built(&f, false);
        assert_eq!(keys(&chunk.arcs), ["cut/0/f", "cut/0/r"]);
        assert_eq!(keys(&chunk.junctions), ["a", "b"]);
        let t = &chunk.tally;
        assert_eq!((t.lost_pieces, t.cut_segments, t.missing_refs), (1, 1, 1));
        assert_eq!(
            t.first_missing,
            Some(("cut".to_string(), "gone".to_string()))
        );
        assert!(chunk.skips.is_empty());
    }

    #[test]
    fn a_junction_is_written_once_a_run() {
        let mut chunk = Chunk::default();
        let mut written = IdSet::default();
        let first = segment(
            "s1",
            json!({"class": "residential", "connectors": connectors(&[("a", 0.0), ("b", 0.5)])}),
        );
        let second = segment(
            "s2",
            json!({"class": "residential", "connectors": connectors(&[("b", 0.5), ("c", 1.0)])}),
        );
        build(&first, &table(), &mut written, false, &mut chunk);
        build(&second, &table(), &mut written, false, &mut chunk);
        assert_eq!(keys(&chunk.junctions), ["a", "b", "c"]);
        assert_eq!(written.len(), 3);
    }

    #[test]
    fn unusable_segments_are_skipped_with_a_reason() {
        let no_connectors = segment("lonely", json!({"class": "residential"}));
        let chunk = built(&no_connectors, false);
        assert_eq!(
            chunk.skips,
            ["segment 'lonely' names fewer than two connectors"]
        );
        let mut polygon = segment(
            "area",
            json!({"connectors": connectors(&[("a", 0.0), ("c", 1.0)])}),
        );
        polygon.geometry = parse("POLYGON((0 0,1 0,1 1,0 0))").unwrap();
        assert_eq!(
            built(&polygon, false).skips,
            ["segment 'area': its geometry is not a line"]
        );
        assert_eq!(
            built(&segment("", json!({})), false).skips,
            ["a segment without an id"]
        );
    }

    #[test]
    fn segment_nodes_ride_along_when_asked() {
        let f = segment(
            "seg",
            json!({
                "class": "residential", "names": {"primary": "SW Main St"},
                "connectors": connectors(&[("a", 0.0), ("b", 0.5), ("gone", 1.0)]),
            }),
        );
        let chunk = built(&f, true);
        assert_eq!(keys(&chunk.segment_nodes), ["seg"]);
        let node = &chunk.segment_nodes[0];
        assert_eq!(node["geomType"], "LineString");
        assert_eq!(
            node["props"],
            json!({"name": "SW Main St", "class": "residential", "subtype": "road"})
        );
        assert_eq!(
            chunk.endpoints,
            [
                json!({"c": "a", "s": "seg", "at": 0.0}),
                json!({"c": "b", "s": "seg", "at": 0.5}),
            ]
        );
        assert!(built(&f, false).segment_nodes.is_empty());
    }

    #[test]
    fn the_network_files_are_found_or_named() {
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path();
        let mut opts = Opts {
            theme: Theme::Transportation,
            path: Some(base.to_path_buf()),
            segments: None,
            connectors: None,
            bbox: None,
            offset: 0,
            limit: None,
            raw_props: false,
            subtypes: vec!["road".into()],
            selection: Default::default(),
            intervals: false,
            audit_limit: 0,
            segment_nodes: false,
            simplify_m: 0.0,
            max_vertices: 0,
        };
        let e = locate(&opts).unwrap_err();
        assert!(e.contains("has no type=segment/ directory"), "{e}");
        assert!(
            e.contains("--segments <path> and --connectors <path>"),
            "{e}"
        );
        std::fs::create_dir_all(base.join("type=segment")).unwrap();
        std::fs::create_dir_all(base.join("type=connector")).unwrap();
        assert_eq!(
            locate(&opts).unwrap(),
            (base.join("type=segment"), base.join("type=connector"))
        );
        // A flag wins over the directory, for its own type only.
        opts.connectors = Some(PathBuf::from("elsewhere/connectors.parquet"));
        assert_eq!(
            locate(&opts).unwrap(),
            (
                base.join("type=segment"),
                PathBuf::from("elsewhere/connectors.parquet")
            )
        );
    }
}
