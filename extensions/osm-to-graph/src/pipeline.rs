//! The import as passes over the file, writing through a [`Sink`].
//!
//! ```text
//! pass 0  nodes      (only with --bbox) ids of the nodes inside the box
//! pass 1  ways       EVERY selected way: count node references, so the
//!         relations  junction set is fixed for the whole file; note which
//!                    nodes this run's window needs; read restrictions
//! pass 2  nodes      coordinates of the needed nodes; places
//! pass 3  ways       the window's ways, in batches: junction rows, then
//!                    the arcs between them
//! tail               turn restrictions (the last window only)
//! ```
//!
//! Because pass 1 always covers the whole file, a window only decides
//! *which ways are written*, never how they are split: any sequence of
//! windows writes exactly the graph one run writes. The cursor is the
//! ordinal of a way among the selected ways, in file order.
//!
//! Memory is the node table (seventeen bytes per node of a selected way)
//! plus one batch of rows; ways are never all held at once.

use crate::build::{
    place_row, read_restriction, restriction_row, way_rows, MemberType, Network, NodeTable,
    NodeTableBuilder, Restriction, RestrictionSkip, WayAttrs, WayTags,
};
use crate::pbf::{Flow, Input, Pbf, NODES, RELATIONS, WAYS};
use geo::Coord;
use osmpbf::{PrimitiveBlock, RelMemberType};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap, HashSet};

/// Ways per write batch in pass 3.
const BATCH_WAYS: usize = 2_000;
/// Place rows per write in pass 2.
const BATCH_PLACES: usize = 2_000;

/// What a run was asked to do, lowered from the flags.
#[derive(Debug, Clone)]
pub struct Plan {
    /// The extract to read: a file on disk, or its bytes in memory.
    pub input: Input,
    pub network: Network,
    /// `[min lon, min lat, max lon, max lat]` in units of 1e-7 degrees.
    pub bbox: Option<[i64; 4]>,
    /// Keep shape points inside segments (the default). Off: every node
    /// of a way is a junction.
    pub simplify: bool,
    /// The tag keys that make a node a place; `None` writes no places.
    pub place_keys: Option<Vec<String>>,
    pub way_tags: HashSet<String>,
    pub turn_restrictions: bool,
    /// The first way of the window (an ordinal among selected ways).
    pub offset: u64,
    /// The window's length in ways; `None` runs to the end.
    pub max_ways: Option<u64>,
}

impl Plan {
    /// The ordinal one past the window's last way.
    fn end(&self) -> u64 {
        match self.max_ways {
            Some(m) => self.offset.saturating_add(m),
            None => u64::MAX,
        }
    }
}

/// The write phases, in the order a run can reach them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Phase {
    Places,
    Junctions,
    Segments,
    NoTurns,
    OnlyTurns,
}

impl Phase {
    pub fn name(self) -> &'static str {
        match self {
            Self::Places => "places",
            Self::Junctions => "junctions",
            Self::Segments => "segments",
            Self::NoTurns => "no-turns",
            Self::OnlyTurns => "only-turns",
        }
    }
}

/// What a write did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Written {
    /// Rows the store accepted, in order from the first.
    pub rows: u64,
    /// False when the store ran out of room before the last row.
    pub complete: bool,
}

/// Where rows go: the session in a real run, a recorder in tests.
pub trait Sink {
    fn write(&mut self, phase: Phase, rows: Vec<Value>) -> Result<Written, String>;
}

/// What a run found and how far it got. Row and creation counts are not
/// here: those are the host's, and the session keeps them.
#[derive(Debug, Default)]
pub struct Outcome {
    pub invalid_measurements: u64,
    /// Selected ways in the whole file.
    pub ways_selected: u64,
    /// Ways of this run's window that were written in full.
    pub ways_written: u64,
    /// Nodes of selected ways, and how many of them are junctions.
    pub nodes_indexed: u64,
    pub junctions_in_file: u64,
    /// Bytes the node table held.
    pub table_bytes: u64,
    /// Ways cut short at a node the file does not hold.
    pub ways_cut: u64,
    /// Where the next run starts, when this one did not finish the file.
    pub next_offset: Option<u64>,
    /// Source records left out, each with its reason.
    pub skips: Vec<String>,
    /// Things the user should know.
    pub warnings: Vec<String>,
    /// Turn restrictions read and left out, by reason.
    pub restriction_skips: BTreeMap<RestrictionSkip, u64>,
}

// ---- reading helpers ---------------------------------------------------------

/// The tags of a node of either encoding.
#[derive(Clone)]
enum NodeTags<'a> {
    Plain(osmpbf::TagIter<'a>),
    Dense(osmpbf::DenseTagIter<'a>),
}

impl<'a> Iterator for NodeTags<'a> {
    type Item = (&'a str, &'a str);
    fn next(&mut self) -> Option<Self::Item> {
        match self {
            Self::Plain(t) => t.next(),
            Self::Dense(t) => t.next(),
        }
    }
}

/// Call `f(id, lon, lat, tags)` for every node of a block, coordinates
/// in units of 1e-7 degrees.
fn for_each_node<'a>(block: &'a PrimitiveBlock, mut f: impl FnMut(i64, i32, i32, NodeTags<'a>)) {
    for group in block.groups() {
        for n in group.nodes() {
            f(
                n.id(),
                n.decimicro_lon(),
                n.decimicro_lat(),
                NodeTags::Plain(n.tags()),
            );
        }
        for n in group.dense_nodes() {
            f(
                n.id(),
                n.decimicro_lon(),
                n.decimicro_lat(),
                NodeTags::Dense(n.tags()),
            );
        }
    }
}

fn in_bbox(bbox: &[i64; 4], lon: i32, lat: i32) -> bool {
    let (lon, lat) = (i64::from(lon), i64::from(lat));
    lon >= bbox[0] && lon <= bbox[2] && lat >= bbox[1] && lat <= bbox[3]
}

/// Which ways a run imports: the network, and with `--bbox` the ids of
/// the nodes inside the box (a way is in if any of its nodes is).
struct Selector {
    network: Network,
    inside: Option<Vec<i64>>,
}

impl Selector {
    fn in_box(&self, refs: &[i64]) -> bool {
        match &self.inside {
            Some(inside) => refs.iter().any(|r| inside.binary_search(r).is_ok()),
            None => true,
        }
    }
}

/// Pass 0: the sorted ids of the nodes inside `bbox`.
fn nodes_inside(pbf: &mut Pbf, bbox: &[i64; 4]) -> Result<Vec<i64>, String> {
    let mut inside = Vec::new();
    pbf.scan(NODES, |block| {
        for_each_node(block, |id, lon, lat, _| {
            if in_bbox(bbox, lon, lat) {
                inside.push(id);
            }
        });
        Ok(Flow::Continue)
    })?;
    inside.sort_unstable();
    inside.dedup();
    Ok(inside)
}

/// What pass 1 learns.
struct Survey {
    table: NodeTable,
    ways_selected: u64,
    restrictions: Vec<Restriction>,
    restriction_skips: BTreeMap<RestrictionSkip, u64>,
}

/// Pass 1: every selected way of the file.
fn survey(pbf: &mut Pbf, plan: &Plan, selector: &Selector) -> Result<Survey, String> {
    let mut builder = NodeTableBuilder::new();
    let mut ordinal = 0u64;
    let mut restrictions = Vec::new();
    let mut restriction_skips: BTreeMap<RestrictionSkip, u64> = BTreeMap::new();
    let mut refs: Vec<i64> = Vec::new();
    let wanted = if plan.turn_restrictions {
        WAYS | RELATIONS
    } else {
        WAYS
    };
    pbf.scan(wanted, |block| {
        for group in block.groups() {
            for way in group.ways() {
                if !crate::build::selects(&WayTags::read(way.tags()), selector.network) {
                    continue;
                }
                refs.clear();
                refs.extend(way.refs());
                if !selector.in_box(&refs) {
                    continue;
                }
                refs.dedup();
                let in_window = ordinal >= plan.offset && ordinal < plan.end();
                builder.add_way(&refs, in_window);
                ordinal += 1;
            }
            if !plan.turn_restrictions {
                continue;
            }
            for relation in group.relations() {
                let members = relation.members().map(|m| {
                    let kind = match m.member_type {
                        RelMemberType::Node => MemberType::Node,
                        RelMemberType::Way => MemberType::Way,
                        RelMemberType::Relation => MemberType::Other,
                    };
                    (kind, m.member_id, m.role().unwrap_or(""))
                });
                match read_restriction(relation.id(), relation.tags(), members) {
                    Ok(Some(r)) => restrictions.push(r),
                    Ok(None) => {}
                    Err(skip) => *restriction_skips.entry(skip).or_default() += 1,
                }
            }
        }
        Ok(Flow::Continue)
    })?;
    Ok(Survey {
        table: builder.finish(!plan.simplify),
        ways_selected: ordinal,
        restrictions,
        restriction_skips,
    })
}

/// Pass 2: coordinates for the nodes the window needs, and the places.
/// Returns false when the store ran out of room while writing places.
fn locate_and_place(
    pbf: &mut Pbf,
    plan: &Plan,
    table: &mut NodeTable,
    place_keys: Option<&[String]>,
    sink: &mut dyn Sink,
    out: &mut Outcome,
) -> Result<bool, String> {
    let mut rows: Vec<Value> = Vec::new();
    let mut room = true;
    pbf.scan(NODES, |block| {
        for_each_node(block, |id, lon, lat, tags| {
            table.locate(id, lon, lat);
            let Some(keys) = place_keys else { return };
            if plan.bbox.as_ref().is_some_and(|b| !in_bbox(b, lon, lat)) {
                return;
            }
            let at = Coord {
                x: f64::from(lon) / 1e7,
                y: f64::from(lat) / 1e7,
            };
            match place_row(id, at, tags, keys) {
                Some(Ok(row)) => rows.push(row),
                Some(Err(reason)) => out.skips.push(reason),
                None => {}
            }
        });
        if rows.len() >= BATCH_PLACES {
            let written = sink.write(Phase::Places, std::mem::take(&mut rows))?;
            if !written.complete {
                room = false;
                return Ok(Flow::Stop);
            }
        }
        Ok(Flow::Continue)
    })?;
    if room && !rows.is_empty() {
        room = sink.write(Phase::Places, rows)?.complete;
    }
    Ok(room)
}

/// A way of the window, waiting for its batch.
struct Pending {
    ordinal: u64,
    id: i64,
    refs: Vec<i64>,
    attrs: WayAttrs,
}

/// Write one batch: the junctions its ways touch, then their arcs.
/// `Err(ordinal)` in the inner result is the first way that did not land
/// in full when the store ran out of room.
fn flush(
    batch: &mut Vec<Pending>,
    table: &mut NodeTable,
    sink: &mut dyn Sink,
    out: &mut Outcome,
) -> Result<Result<(), u64>, String> {
    let Some(first) = batch.first().map(|w| w.ordinal) else {
        return Ok(Ok(()));
    };
    let mut junctions = Vec::new();
    let mut arcs = Vec::new();
    let mut arcs_per_way: Vec<u64> = Vec::with_capacity(batch.len());
    for w in batch.iter() {
        if w.refs.len() < 2 {
            out.skips
                .push(format!("way {} has fewer than two nodes", w.id));
            arcs_per_way.push(0);
            continue;
        }
        let rows = way_rows(w.id, &w.refs, &w.attrs, table)?;
        if rows.missing > 0 {
            out.ways_cut += 1;
            if rows.arcs.is_empty() {
                out.skips.push(format!(
                    "way {}: too many of its nodes are missing from the file",
                    w.id
                ));
            }
        }
        arcs_per_way.push(rows.arcs.len() as u64);
        junctions.extend(rows.junctions);
        arcs.extend(rows.arcs);
    }
    let ways = batch.len() as u64;
    batch.clear();
    if !junctions.is_empty() && !sink.write(Phase::Junctions, junctions)?.complete {
        return Ok(Err(first));
    }
    if !arcs.is_empty() {
        let written = sink.write(Phase::Segments, arcs)?;
        if !written.complete {
            // The ways whose arcs all landed are done; the cursor stops
            // at the first one that is not. (Its arcs MERGE again.)
            let mut landed = 0u64;
            let mut done = 0u64;
            for n in arcs_per_way {
                if landed + n > written.rows {
                    break;
                }
                landed += n;
                done += 1;
            }
            out.ways_written += done;
            return Ok(Err(first + done));
        }
    }
    out.ways_written += ways;
    Ok(Ok(()))
}

/// Run the import.
pub fn run(plan: &Plan, sink: &mut dyn Sink) -> Result<Outcome, String> {
    let mut pbf = match &plan.input {
        Input::Path(path) => Pbf::open(path)?,
        Input::Bytes(bytes) => Pbf::from_bytes(crate::xml::normalize(bytes.clone())?),
    };
    let mut out = Outcome::default();

    let selector = Selector {
        network: plan.network,
        inside: match &plan.bbox {
            Some(bbox) => Some(nodes_inside(&mut pbf, bbox)?),
            None => None,
        },
    };

    let Survey {
        mut table,
        ways_selected,
        restrictions,
        restriction_skips,
    } = survey(&mut pbf, plan, &selector)?;
    out.ways_selected = ways_selected;
    out.nodes_indexed = table.len() as u64;
    out.junctions_in_file = table.junction_count() as u64;
    out.table_bytes = table.bytes() as u64;
    if plan.offset > ways_selected {
        out.warnings.push(format!(
            "--offset {} is past the last of the {ways_selected} selected ways",
            plan.offset
        ));
    }
    // The last window is the one that reaches the end of the ways. It
    // also writes what needs the whole network: the turn restrictions.
    let is_last = plan.end() >= ways_selected;
    // Places are nodes, not ways, so no way window owns them: the window
    // that starts the file writes them all.
    let place_keys = plan.place_keys.as_deref().filter(|_| plan.offset == 0);

    if table.needed_count() > 0 || place_keys.is_some() {
        let room = locate_and_place(&mut pbf, plan, &mut table, place_keys, sink, &mut out)?;
        if !room {
            out.next_offset = Some(plan.offset);
            return Ok(out);
        }
    }

    // Pass 3. The restrictions' member ways are picked up on the way,
    // wherever in the file they are.
    let want_restrictions = plan.turn_restrictions && is_last && !restrictions.is_empty();
    let member_ids: HashSet<i64> = if want_restrictions {
        restrictions
            .iter()
            .flat_map(|r| [r.from_way, r.to_way])
            .collect()
    } else {
        HashSet::new()
    };
    let mut member_ways: HashMap<i64, Vec<i64>> = HashMap::new();
    let mut ordinal = 0u64;
    let mut batch: Vec<Pending> = Vec::new();
    let mut stopped_at: Option<u64> = None;
    let has_window = plan.offset < ways_selected && plan.offset < plan.end();
    if has_window || want_restrictions {
        pbf.scan(WAYS, |block| {
            for group in block.groups() {
                for way in group.ways() {
                    let Some(mut attrs) =
                        WayAttrs::select(&WayTags::read(way.tags()), plan.network)
                    else {
                        continue;
                    };
                    let mut refs: Vec<i64> = way.refs().collect();
                    if !selector.in_box(&refs) {
                        continue;
                    }
                    refs.dedup();
                    let this = ordinal;
                    ordinal += 1;
                    if member_ids.contains(&way.id()) {
                        member_ways.insert(way.id(), refs.clone());
                    }
                    if this < plan.offset {
                        continue;
                    }
                    if this >= plan.end() {
                        // Past the window: nothing more to read here.
                        return Ok(Flow::Stop);
                    }
                    if !plan.way_tags.is_empty() {
                        for field in attrs.retain_tags(way.tags(), &plan.way_tags) {
                            out.invalid_measurements += 1;
                            if out.invalid_measurements <= 20 {
                                out.warnings.push(format!(
                                    "way w{}: unsupported or invalid {field}, kept raw tag only",
                                    way.id()
                                ));
                            }
                        }
                    }
                    batch.push(Pending {
                        ordinal: this,
                        id: way.id(),
                        refs,
                        attrs,
                    });
                    if batch.len() >= BATCH_WAYS {
                        if let Err(at) = flush(&mut batch, &mut table, sink, &mut out)? {
                            stopped_at = Some(at);
                            return Ok(Flow::Stop);
                        }
                    }
                }
            }
            Ok(Flow::Continue)
        })?;
        if stopped_at.is_none() {
            if let Err(at) = flush(&mut batch, &mut table, sink, &mut out)? {
                stopped_at = Some(at);
            }
        }
    }
    if out.ways_cut > 0 {
        out.warnings.push(format!(
            "{} ways refer to nodes that are missing from the file (a clipped extract?) or \
             off the globe, and were cut there",
            out.ways_cut
        ));
    }
    if let Some(at) = stopped_at {
        out.next_offset = Some(at);
        return Ok(out);
    }
    if !is_last {
        out.next_offset = Some(plan.end());
        return Ok(out);
    }

    // Tail: turn restrictions.
    if plan.turn_restrictions {
        out.restriction_skips = restriction_skips;
        let (mut no, mut only) = (Vec::new(), Vec::new());
        for r in &restrictions {
            match restriction_row(r, &member_ways, &table) {
                Ok(row) if r.is_only() => only.push(row),
                Ok(row) => no.push(row),
                Err(skip) => *out.restriction_skips.entry(skip).or_default() += 1,
            }
        }
        let total: u64 = out.restriction_skips.values().sum();
        if total > 0 {
            let parts: Vec<String> = out
                .restriction_skips
                .iter()
                .map(|(why, n)| format!("{n} {}", why.label()))
                .collect();
            out.warnings.push(format!(
                "{total} turn restrictions were not stored: {}",
                parts.join(", ")
            ));
        }
        for (phase, rows) in [(Phase::NoTurns, no), (Phase::OnlyTurns, only)] {
            if !rows.is_empty() && !sink.write(phase, rows)?.complete {
                // Every way is in; a re-run from here redoes only the tail.
                out.next_offset = Some(ways_selected.max(plan.offset));
                return Ok(out);
            }
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixture::{self, contract_facts, Layout, Osm};
    use std::collections::BTreeSet;
    use std::path::PathBuf;

    /// Records what a run writes; optionally a store that fills up.
    #[derive(Default)]
    struct Recorder {
        rows: Vec<(Phase, Value)>,
        /// Rows the "store" still has room for.
        room: Option<u64>,
    }

    impl Sink for Recorder {
        fn write(&mut self, phase: Phase, rows: Vec<Value>) -> Result<Written, String> {
            let n = rows.len() as u64;
            let take = match self.room {
                Some(room) => room.min(n),
                None => n,
            };
            if let Some(room) = &mut self.room {
                *room -= take;
            }
            self.rows
                .extend(rows.into_iter().take(take as usize).map(|row| (phase, row)));
            Ok(Written {
                rows: take,
                complete: take == n,
            })
        }
    }

    impl Recorder {
        fn keys(&self, phase: Phase) -> BTreeSet<String> {
            self.rows
                .iter()
                .filter(|(p, _)| *p == phase)
                .map(|(_, r)| r["key"].as_str().unwrap().to_string())
                .collect()
        }

        fn count(&self, phase: Phase) -> usize {
            self.rows.iter().filter(|(p, _)| *p == phase).count()
        }

        fn row(&self, phase: Phase, key: &str) -> &Value {
            self.rows
                .iter()
                .find(|(p, r)| *p == phase && r["key"] == key)
                .map(|(_, r)| r)
                .unwrap_or_else(|| panic!("no {} row {key}", phase.name()))
        }

        /// The graph as a set: junction keys, and every arc with its
        /// ends, flags and geometry.
        fn graph(&self) -> (BTreeSet<String>, BTreeSet<String>) {
            let arcs = self
                .rows
                .iter()
                .filter(|(p, _)| *p == Phase::Segments)
                .map(|(_, r)| format!("{} {}>{} {}", r["key"], r["from"], r["to"], r["props"]))
                .collect();
            (self.keys(Phase::Junctions), arcs)
        }
    }

    fn write(osm: &Osm, layout: Layout) -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("fixture.osm.pbf");
        std::fs::write(&path, osm.to_pbf_with(layout)).unwrap();
        (dir, path)
    }

    fn plan(file: &std::path::Path) -> Plan {
        Plan {
            input: Input::Path(file.to_path_buf()),
            network: Network::All,
            bbox: None,
            simplify: true,
            place_keys: None,
            way_tags: HashSet::new(),
            turn_restrictions: false,
            offset: 0,
            max_ways: None,
        }
    }

    fn import(plan: &Plan) -> (Recorder, Outcome) {
        let mut rec = Recorder::default();
        let out = run(plan, &mut rec).unwrap();
        (rec, out)
    }

    #[test]
    fn selected_tags_follow_all_pieces_and_windows_independently_of_pois() {
        let (_dir, path) = write(&fixture::contract(), Layout::default());
        let mut request = plan(&path);
        request.way_tags = ["surface", "width", "lanes:forward", "key", "geom"]
            .into_iter()
            .map(String::from)
            .collect();
        let (rec, out) = import(&request);
        assert_eq!(out.invalid_measurements, 1);
        assert_eq!(rec.count(Phase::Places), 0);
        for piece in [0, 1] {
            for dir in ["f", "r"] {
                let key = format!("w110/{piece}/{dir}");
                let row = rec.row(Phase::Segments, &key);
                assert_eq!(row["key"], key);
                let props = &row["props"];
                assert_eq!(props["osm_key"], "way-key");
                assert_eq!(props["osm_geom"], "way-geom");
                assert_eq!(props["osm_surface"], "cobblestone");
                assert_eq!(props["osm_lanes_3Aforward"], "2");
                assert_eq!(props["osmForwardLanes"], 2);
                assert_eq!(props["osmWidthM"], 18.0 * 0.3048);
                assert!(props.get("osm_bridge").is_none());
                assert!(props["geom"].as_str().unwrap().starts_with("LINESTRING"));
            }
        }
        let invalid = &rec.row(Phase::Segments, "w101/0/f")["props"];
        assert_eq!(invalid["osm_width"], "narrow");
        assert_eq!(invalid["osm_surface"], "unknown_shale");
        assert!(invalid.get("osmWidthM").is_none());
        assert_eq!(
            rec.row(Phase::Segments, "w102/0/f")["props"]["osmWidthM"],
            4.25
        );
        assert!(rec.row(Phase::Segments, "w100/0/f")["props"]
            .get("osmWidthM")
            .is_none());
        assert_eq!(windowed(&request, 2).0.graph(), rec.graph());
        assert_ne!(
            crate::build::way_property("lanes:forward"),
            crate::build::way_property("lanes_3Aforward")
        );
    }

    #[test]
    fn grade_separation_does_not_force_a_junction_at_equal_coordinates() {
        let mut data = Osm::default();
        for (id, x, y) in [
            (1, 0., 1.),
            (2, 1., 1.),
            (3, 2., 1.),
            (4, 3., 1.),
            (5, 1., 0.),
            (6, 2., 0.),
            (7, 1., 1.),
            (8, 1., 2.),
        ] {
            data.node(id, x, y, &[]);
        }
        data.way(
            1,
            &[1, 2, 3, 4],
            &[("highway", "primary"), ("bridge", "yes")],
        );
        data.way(2, &[2, 5], &[("highway", "primary")]);
        data.way(3, &[3, 6], &[("highway", "primary")]);
        data.way(4, &[7, 8], &[("highway", "primary"), ("tunnel", "yes")]);
        let (_dir, path) = write(&data, Layout::default());
        let mut request = plan(&path);
        request.way_tags = HashSet::from(["bridge".into(), "tunnel".into()]);
        let (rec, _) = import(&request);
        for piece in 0..3 {
            for dir in ["f", "r"] {
                let row = rec.row(Phase::Segments, &format!("w1/{piece}/{dir}"));
                assert_eq!(row["props"]["osm_bridge"], "yes");
                assert_ne!(row["from"], "n7");
                assert_ne!(row["to"], "n7");
            }
        }
        assert_eq!(rec.row(Phase::Segments, "w4/0/f")["from"], "n7");
    }

    #[test]
    fn the_contract_network_imports_as_documented() {
        let (_dir, path) = write(&fixture::contract(), Layout::default());
        let (rec, out) = import(&plan(&path));
        assert_eq!(out.ways_selected, contract_facts::WAYS);
        assert_eq!(out.ways_written, contract_facts::WAYS);
        assert_eq!(out.next_offset, None);
        assert!(out.skips.is_empty() && out.warnings.is_empty(), "{out:?}");
        let expected: BTreeSet<String> = contract_facts::JUNCTIONS
            .iter()
            .map(|id| format!("n{id}"))
            .collect();
        assert_eq!(rec.keys(Phase::Junctions), expected);
        assert_eq!(out.junctions_in_file, expected.len() as u64);
        assert_eq!(rec.count(Phase::Segments) as u64, contract_facts::SEGMENTS);
        // Nothing asked for, nothing written.
        assert_eq!(rec.count(Phase::Places), 0);
        assert_eq!(rec.count(Phase::NoTurns) + rec.count(Phase::OnlyTurns), 0);

        // The private road leaves no trace: no arcs, and its far end is
        // not a junction.
        assert!(!rec
            .keys(Phase::Segments)
            .iter()
            .any(|k| k.starts_with("w104/")));
        assert!(!rec.keys(Phase::Junctions).contains("n14"));

        // The T-intersection in the middle of Main Street splits it.
        let a = rec.row(Phase::Segments, "w110/0/f");
        assert_eq!((&a["from"], &a["to"]), (&"n3".into(), &"n4".into()));
        let b = rec.row(Phase::Segments, "w110/1/f");
        assert_eq!((&b["from"], &b["to"]), (&"n4".into(), &"n5".into()));

        // oneway=-1: the car arc is the reverse one, from node 9 to 4.
        let r = rec.row(Phase::Segments, "w102/0/r");
        assert_eq!((&r["from"], &r["to"]), (&"n9".into(), &"n4".into()));
        assert_eq!(r["props"]["car"], true);
        assert_eq!(rec.row(Phase::Segments, "w102/0/f")["props"]["car"], false);

        // The roundabout is a closed way split where East Road joins.
        let r = rec.row(Phase::Segments, "w108/1/f");
        assert_eq!((&r["from"], &r["to"]), (&"n31".into(), &"n5".into()));
        // Zone speed limits parse (F-55).
        assert_eq!(
            rec.row(Phase::Segments, "w105/0/f")["props"]["maxspeedKph"],
            120.0
        );
    }

    #[test]
    fn any_layout_of_the_file_gives_the_same_graph() {
        let osm = fixture::contract();
        let (_d1, dense) = write(&osm, Layout::default());
        let (a, _) = import(&plan(&dense));
        for layout in [
            // Plain nodes, a handful of entities per blob.
            Layout {
                dense: false,
                block: 3,
                zlib: false,
            },
            // zlib streams, as real extracts have, one entity per blob.
            Layout {
                dense: true,
                block: 1,
                zlib: true,
            },
        ] {
            let (_d2, path) = write(&osm, layout);
            let (b, _) = import(&plan(&path));
            assert_eq!(a.graph(), b.graph(), "{layout:?}");
        }
    }

    /// Run `plan` as consecutive windows of `size` ways, following each
    /// run's `next_offset`, and return everything written.
    fn windowed(base: &Plan, size: u64) -> (Recorder, u64) {
        let mut all = Recorder::default();
        let mut offset = 0u64;
        let mut runs = 0u64;
        loop {
            let mut p = base.clone();
            p.offset = offset;
            p.max_ways = Some(size);
            let out = run(&p, &mut all).unwrap();
            runs += 1;
            match out.next_offset {
                Some(next) => {
                    assert_eq!(next, offset + size, "the cursor counts ways");
                    offset = next;
                }
                None => return (all, runs),
            }
        }
    }

    #[test]
    fn windows_write_the_graph_one_run_writes() {
        // F-17, F-33. In the grid nearly every crossing is in the middle
        // of some way whose crossing way is in another window.
        let (_dir, path) = write(&fixture::grid(12), Layout::default());
        let base = plan(&path);
        let (whole, out) = import(&base);
        assert_eq!(whole.keys(Phase::Junctions).len(), 144);
        assert_eq!(out.junctions_in_file, 144);
        let size = out.ways_selected.div_ceil(4);
        let (parts, runs) = windowed(&base, size);
        assert_eq!(runs, 4);
        assert_eq!(parts.graph(), whole.graph());
        // A junction two windows share is sent by each (MERGE folds
        // them); an arc is sent exactly once.
        assert_eq!(parts.count(Phase::Segments), whole.count(Phase::Segments));
        assert!(parts.count(Phase::Junctions) >= whole.count(Phase::Junctions));
        // One way at a time is the same graph again.
        let (single, runs) = windowed(&base, 1);
        assert_eq!(runs, out.ways_selected);
        assert_eq!(single.graph(), whole.graph());
    }

    #[test]
    fn windows_agree_without_simplification_and_inside_a_bbox() {
        let (_dir, path) = write(
            &fixture::grid(8),
            Layout {
                block: 50,
                zlib: true,
                ..Layout::default()
            },
        );
        let mut base = plan(&path);
        base.simplify = false;
        let (whole, out) = import(&base);
        // Every node of every way is a junction: 64 crossings and 112
        // shape nodes.
        assert_eq!(whole.keys(Phase::Junctions).len(), 64 + 112);
        let (parts, _) = windowed(&base, out.ways_selected.div_ceil(3));
        assert_eq!(parts.graph(), whole.graph());

        // A box around the south-west 3 by 3 crossings.
        let mut boxed = plan(&path);
        boxed.bbox = Some([
            -1_227_000_500,
            455_000_000 - 500,
            -1_226_978_000,
            455_022_000,
        ]);
        let (whole, out) = import(&boxed);
        assert!(
            out.ways_selected > 0 && out.ways_selected < 40,
            "{}",
            out.ways_selected
        );
        // Ways are kept whole, so junctions just outside the box appear.
        assert!(whole.keys(Phase::Junctions).len() > 9);
        let (parts, _) = windowed(&boxed, 5);
        assert_eq!(parts.graph(), whole.graph());
    }

    #[test]
    fn a_full_store_stops_at_a_way_and_the_next_run_completes_the_graph() {
        let (_dir, path) = write(&fixture::grid(10), Layout::default());
        let base = plan(&path);
        let (whole, total) = import(&base);
        // Room for 300 rows: the first batch's junctions go in, its arcs
        // only partly.
        let mut first = Recorder {
            room: Some(300),
            ..Recorder::default()
        };
        let out = run(&base, &mut first).unwrap();
        let next = out.next_offset.expect("the run stopped early");
        assert!(next > 0 && next < total.ways_selected, "{next}");
        assert_eq!(out.ways_written, next);
        // Continue from the cursor with room to spare.
        let mut rest = base.clone();
        rest.offset = next;
        let (second, out) = import(&rest);
        assert_eq!(out.next_offset, None);
        let (mut junctions, mut arcs) = first.graph();
        let (j2, a2) = second.graph();
        junctions.extend(j2);
        arcs.extend(a2);
        assert_eq!((junctions, arcs), whole.graph());
    }

    #[test]
    fn a_big_import_goes_out_in_batches_and_stops_between_them_cleanly() {
        // 3,020 ways: two batches. Whole, in four windows, and with a
        // store that fills up during the second batch's arcs.
        let (_dir, path) = write(&fixture::grid(60), Layout::default());
        let base = plan(&path);
        let (whole, total) = import(&base);
        assert!(total.ways_selected as usize > BATCH_WAYS);
        assert_eq!(whole.keys(Phase::Junctions).len(), 3_600);
        assert_eq!(
            whole.count(Phase::Junctions),
            3_600,
            "each junction is sent once a run"
        );
        assert_eq!(whole.count(Phase::Segments), 2 * 2 * 60 * 59);
        let (parts, runs) = windowed(&base, total.ways_selected.div_ceil(4));
        assert_eq!(runs, 4);
        assert_eq!(parts.graph(), whole.graph());

        let mut first = Recorder {
            room: Some(14_000),
            ..Recorder::default()
        };
        let out = run(&base, &mut first).unwrap();
        let next = out.next_offset.expect("the run stopped early");
        assert!(
            next > BATCH_WAYS as u64 && next < total.ways_selected,
            "{next}"
        );
        let mut rest = base.clone();
        rest.offset = next;
        let (second, _) = import(&rest);
        let (mut junctions, mut arcs) = first.graph();
        let (j2, a2) = second.graph();
        junctions.extend(j2);
        arcs.extend(a2);
        assert_eq!((junctions, arcs), whole.graph());
    }

    #[test]
    fn places_are_opt_in_and_keyed_by_tag() {
        let (_dir, path) = write(&fixture::contract(), Layout::default());
        let mut p = plan(&path);
        p.place_keys = Some(
            crate::build::DEFAULT_PLACE_KEYS
                .iter()
                .map(|s| s.to_string())
                .collect(),
        );
        let (rec, _) = import(&p);
        let expected: BTreeSet<String> = ["n40", "n41", "n42"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        assert_eq!(rec.keys(Phase::Places), expected);
        let cafe = rec.row(Phase::Places, "n40");
        assert_eq!(cafe["props"]["name"], "Corner Cafe");
        assert_eq!(cafe["geom"], "POINT(-122.6785 45.5212)");

        p.place_keys = Some(vec!["historic".into()]);
        let (rec, _) = import(&p);
        assert_eq!(
            rec.keys(Phase::Places).into_iter().collect::<Vec<_>>(),
            ["n43"]
        );

        // Places belong to the window that starts the file.
        p.offset = 5;
        let (rec, _) = import(&p);
        assert_eq!(rec.count(Phase::Places), 0);
        // And to the box.
        let mut boxed = plan(&path);
        boxed.place_keys = Some(vec!["amenity".into(), "shop".into()]);
        boxed.bbox = Some([-1_226_790_000, 455_210_000, -1_226_780_000, 455_215_000]);
        let (rec, _) = import(&boxed);
        assert_eq!(
            rec.keys(Phase::Places).into_iter().collect::<Vec<_>>(),
            ["n40"]
        );
    }

    #[test]
    fn turn_restrictions_are_opt_in_typed_and_written_by_the_last_window() {
        let (_dir, path) = write(&fixture::contract(), Layout::default());
        let mut p = plan(&path);
        p.turn_restrictions = true;
        let (rec, out) = import(&p);
        // F-19: prohibitions and mandatory turns are different types.
        assert_eq!(
            rec.keys(Phase::NoTurns).into_iter().collect::<Vec<_>>(),
            ["r900"]
        );
        assert_eq!(
            rec.keys(Phase::OnlyTurns).into_iter().collect::<Vec<_>>(),
            ["r901"]
        );
        let no = rec.row(Phase::NoTurns, "r900");
        assert_eq!(
            (&no["from"], &no["via"], &no["to"]),
            (&"n8".into(), &"n3".into(), &"n1".into())
        );
        assert_eq!(no["kind"], "no_left_turn");
        assert_eq!(
            (&no["fromWay"], &no["toWay"]),
            (&"w101".into(), &"w100".into())
        );
        let only = rec.row(Phase::OnlyTurns, "r901");
        assert_eq!((&only["from"], &only["to"]), (&"n1".into(), &"n4".into()));
        // The conditional one and the via-way one are counted, not stored.
        assert_eq!(out.restriction_skips[&RestrictionSkip::Conditional], 1);
        assert_eq!(out.restriction_skips[&RestrictionSkip::ViaWay], 1);
        assert_eq!(out.warnings.len(), 1, "{:?}", out.warnings);
        assert!(
            out.warnings[0].contains("1 conditional"),
            "{:?}",
            out.warnings
        );

        // In windows: only the last one writes them, with member ways
        // from earlier windows.
        let (parts, runs) = windowed(&p, 4);
        assert_eq!(runs, 3);
        assert_eq!(parts.count(Phase::NoTurns), 1);
        assert_eq!(parts.count(Phase::OnlyTurns), 1);
        assert_eq!(parts.row(Phase::NoTurns, "r900"), no);

        // An offset at the very end (where a run that filled the store
        // during the tail resumes) writes the restrictions and no ways.
        let mut tail = p.clone();
        tail.offset = contract_facts::WAYS;
        let (rec, out) = import(&tail);
        assert_eq!(rec.rows.len(), 2);
        assert_eq!(rec.row(Phase::NoTurns, "r900"), no);
        assert_eq!(out.next_offset, None);

        // A store that fills up during the tail hands on that offset.
        let mut full = Recorder {
            room: Some(13 + 27),
            ..Recorder::default()
        };
        let out = run(&p, &mut full).unwrap();
        assert_eq!(out.next_offset, Some(contract_facts::WAYS));
        assert_eq!(out.ways_written, contract_facts::WAYS);

        // A restriction on a way the network leaves out is dropped.
        p.network = Network::Drive;
        let mut osm = fixture::contract();
        osm.relation(
            950,
            &[
                (fixture::MemberKind::Way, 103, "from"),
                (fixture::MemberKind::Node, 3, "via"),
                (fixture::MemberKind::Way, 100, "to"),
            ],
            &[("type", "restriction"), ("restriction", "no_right_turn")],
        );
        let (_d, path) = write(&osm, Layout::default());
        p.input = Input::Path(path);
        let (rec, out) = import(&p);
        assert_eq!(rec.count(Phase::NoTurns), 1);
        assert_eq!(out.restriction_skips[&RestrictionSkip::OutsideNetwork], 1);
    }

    #[test]
    fn the_network_narrows_the_selection_not_the_flags() {
        let (_dir, path) = write(&fixture::contract(), Layout::default());
        let mut p = plan(&path);
        p.network = Network::Drive;
        let (rec, out) = import(&p);
        // No footway, no steps.
        assert_eq!(out.ways_selected, contract_facts::WAYS - 2);
        assert!(!rec
            .keys(Phase::Segments)
            .iter()
            .any(|k| k.starts_with("w103/")));
        // A drive import still says who else may use each arc.
        let main = rec.row(Phase::Segments, "w100/0/f");
        assert_eq!(main["props"]["foot"], true);
        // Oak Avenue's reverse arc is there for walkers.
        assert_eq!(rec.row(Phase::Segments, "w101/0/r")["props"]["car"], false);
        // Node 13 was only on the footway and the steps.
        assert!(!rec.keys(Phase::Junctions).contains("n13"));

        p.network = Network::Walk;
        let (rec, out) = import(&p);
        assert_eq!(out.ways_selected, contract_facts::WAYS - 1, "no motorway");
        assert!(rec.keys(Phase::Segments).contains("w106/0/f"));
    }

    #[test]
    fn odd_input_is_skipped_and_counted() {
        let mut osm = Osm::default();
        osm.node(1, -122.68, 45.52, &[]);
        osm.node(2, -122.679, 45.52, &[]);
        osm.node(3, -122.678, 45.52, &[]);
        // Node 4 is referenced and absent; node 9 is out of range.
        osm.node(9, -122.677, 95.0, &[("amenity", "bench")]);
        osm.way(10, &[1, 2, 3, 4], &[("highway", "residential")]);
        osm.way(11, &[3], &[("highway", "residential")]);
        osm.way(12, &[2, 2], &[("highway", "service")]);
        osm.way(13, &[3, 9], &[("highway", "path")]);
        let (_dir, path) = write(&osm, Layout::default());
        let mut p = plan(&path);
        p.place_keys = Some(vec!["amenity".into()]);
        let (rec, out) = import(&p);
        // Way 10 survives up to the gap; node 3 becomes its end.
        assert_eq!(
            rec.keys(Phase::Segments).into_iter().collect::<Vec<_>>(),
            ["w10/0/f", "w10/0/r"]
        );
        assert_eq!(rec.row(Phase::Segments, "w10/0/f")["to"], "n3");
        assert_eq!(out.ways_selected, 4);
        assert_eq!(out.ways_written, 4);
        // Two stub ways, one way with no usable part, one bad place.
        assert_eq!(out.skips.len(), 4, "{:?}", out.skips);
        assert!(
            out.warnings[0].starts_with("2 ways refer to nodes"),
            "{:?}",
            out.warnings
        );
        assert_eq!(rec.count(Phase::Places), 0);
    }

    #[test]
    fn an_offset_past_the_end_writes_nothing_and_says_so() {
        let (_dir, path) = write(&fixture::contract(), Layout::default());
        let mut p = plan(&path);
        p.offset = 500;
        let (rec, out) = import(&p);
        assert!(rec.rows.is_empty());
        assert_eq!(out.next_offset, None);
        assert!(
            out.warnings[0].contains("past the last"),
            "{:?}",
            out.warnings
        );
    }

    #[test]
    fn a_file_that_is_not_pbf_is_an_error() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("not.osm.pbf");
        std::fs::write(&path, b"").unwrap();
        let mut rec = Recorder::default();
        let err = run(&plan(&path), &mut rec).unwrap_err();
        assert!(err.contains("no OSM data"), "{err}");
    }

    /// The committed fixture as one in-memory buffer runs the same
    /// passes (the index is built, then reused) and writes the same
    /// graph as the file on disk.
    #[test]
    fn an_extract_in_memory_imports_like_the_file_on_disk() {
        let fixture = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../fixtures/osm/contract.osm.pbf"
        );
        let bytes = std::fs::read(fixture).unwrap_or_else(|e| panic!("{fixture}: {e}"));
        for bbox in [
            None,
            Some([-1_227_000_000, 455_000_000, -1_226_000_000, 456_000_000]),
        ] {
            let mut from_bytes = plan(std::path::Path::new(fixture));
            from_bytes.input = Input::Bytes(bytes.clone());
            from_bytes.bbox = bbox;
            let mut from_disk = plan(std::path::Path::new(fixture));
            from_disk.bbox = bbox;
            let (a, out_a) = import(&from_disk);
            let (b, out_b) = import(&from_bytes);
            assert_eq!(a.graph(), b.graph(), "{bbox:?}");
            assert_eq!(out_a.ways_selected, out_b.ways_selected, "{bbox:?}");
            assert_eq!(out_a.ways_written, out_b.ways_written, "{bbox:?}");
            assert_eq!(out_a.junctions_in_file, out_b.junctions_in_file, "{bbox:?}");
            assert_eq!(out_a.next_offset, out_b.next_offset, "{bbox:?}");
            assert_eq!(out_a.skips, out_b.skips, "{bbox:?}");
        }
    }
}
