//! The session-free half of `osm-to-graph`: what the tags of a way mean
//! (who may travel it, in which direction), which nodes are junctions,
//! how a way splits at them, and the rows that result. Nothing here
//! reads a file or talks to the host, so all of it is unit-tested.
//!
//! The shapes are the network contract of `docs/conventions.md`: the
//! access defaults and speed parsing come from `relate_geo::profile`,
//! and every `SEGMENT` row is built by `relate_geo::arcs::arc_rows`, the
//! same two modules `overture-to-graph` uses.

use geo::{Coord, LineString};
use relate_geo::arcs::{arc_rows, Piece};
use relate_geo::model::StoredGeometry;
use relate_geo::profile::{class_access, parse_maxspeed, Access, Profile};
use serde_json::{json, Map, Value};
use std::collections::HashMap;

// ---- keys ------------------------------------------------------------------

/// A junction's (and a place's) key: `n<osm node id>`.
pub fn node_key(id: i64) -> String {
    format!("n{id}")
}

/// A way's key, the `sourceKey` of its arcs: `w<osm way id>`.
pub fn way_key(id: i64) -> String {
    format!("w{id}")
}

// ---- which ways, and who may use them --------------------------------------

/// `--network`: which ways are imported. It only selects ways; every arc
/// carries all three of `foot`, `bike` and `car` whatever was selected.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Network {
    /// Ways a car may use in at least one direction.
    Drive,
    /// Ways open to people on foot.
    Walk,
    /// Ways open to bicycles in at least one direction.
    Bike,
    /// Every routable way.
    All,
}

impl Network {
    pub const NAMES: &'static str = "all|drive|walk|bike";

    pub fn parse(s: &str) -> Result<Self, String> {
        Ok(match s {
            "drive" => Self::Drive,
            "walk" => Self::Walk,
            "bike" => Self::Bike,
            "all" => Self::All,
            other => return Err(format!("invalid --network '{other}' ({})", Self::NAMES)),
        })
    }

    /// Whether a way with these rules belongs to the network.
    pub fn admits(self, rules: &Rules) -> bool {
        let either = |p: Profile| rules.forward.allows(p) || rules.backward.allows(p);
        match self {
            Self::Drive => either(Profile::Drive),
            Self::Walk => either(Profile::Walk),
            Self::Bike => either(Profile::Bike),
            Self::All => true,
        }
    }
}

/// The `highway` values that are roads or paths one can route over.
/// Everything else (`construction`, `proposed`, `platform`, `bus_stop`,
/// `rest_area`, `corridor`, `busway`, `raceway`, …) is not imported.
pub const ROUTABLE: &[&str] = &[
    "motorway",
    "motorway_link",
    "trunk",
    "trunk_link",
    "primary",
    "primary_link",
    "secondary",
    "secondary_link",
    "tertiary",
    "tertiary_link",
    "unclassified",
    "residential",
    "living_street",
    "service",
    "road",
    "track",
    "path",
    "footway",
    "pedestrian",
    "steps",
    "cycleway",
    "bridleway",
];

/// The tags of a way that decide anything here.
#[derive(Debug, Default, Clone, Copy)]
pub struct WayTags<'a> {
    pub highway: Option<&'a str>,
    pub access: Option<&'a str>,
    pub foot: Option<&'a str>,
    pub bicycle: Option<&'a str>,
    pub vehicle: Option<&'a str>,
    pub motor_vehicle: Option<&'a str>,
    pub motorcar: Option<&'a str>,
    pub oneway: Option<&'a str>,
    pub oneway_bicycle: Option<&'a str>,
    /// `cycleway=opposite*` on the way or one of its sides.
    pub contraflow: bool,
    pub junction: Option<&'a str>,
    pub area: Option<&'a str>,
    pub maxspeed: Option<&'a str>,
    pub name: Option<&'a str>,
}

impl<'a> WayTags<'a> {
    pub fn read(tags: impl IntoIterator<Item = (&'a str, &'a str)>) -> Self {
        let mut t = Self::default();
        for (k, v) in tags {
            match k {
                "highway" => t.highway = Some(v),
                "access" => t.access = Some(v),
                "foot" => t.foot = Some(v),
                "bicycle" => t.bicycle = Some(v),
                "vehicle" => t.vehicle = Some(v),
                "motor_vehicle" => t.motor_vehicle = Some(v),
                "motorcar" => t.motorcar = Some(v),
                "oneway" => t.oneway = Some(v),
                "oneway:bicycle" => t.oneway_bicycle = Some(v),
                "cycleway" | "cycleway:left" | "cycleway:right" | "cycleway:both" => {
                    t.contraflow |= v.starts_with("opposite");
                }
                "junction" => t.junction = Some(v),
                "area" => t.area = Some(v),
                "maxspeed" => t.maxspeed = Some(v),
                "name" => t.name = Some(v),
                _ => {}
            }
        }
        t
    }
}

/// Who may use a way, per direction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rules {
    /// In the digitised direction (first node to last).
    pub forward: Access,
    /// Against it.
    pub backward: Access,
    /// The way is one-way for vehicles (tagged or implied).
    pub oneway: bool,
}

/// Access values that open a way to a mode.
const ALLOW: &[&str] = &["yes", "designated", "permissive", "official"];
/// Access values that close it. `dismount` and `use_sidepath` close a way
/// to the bicycle (or foot) they are set on.
const DENY: &[&str] = &[
    "no",
    "private",
    "agricultural",
    "forestry",
    "military",
    "emergency",
    "psv",
    "bus",
    "dismount",
    "use_sidepath",
];

/// Apply one mode tag: an allowing value opens, a denying value closes,
/// anything else (`destination`, `customers`, a typo) leaves the default.
fn apply(value: Option<&str>, flag: &mut bool) {
    match value {
        Some(v) if ALLOW.contains(&v) => *flag = true,
        Some(v) if DENY.contains(&v) => *flag = false,
        _ => {}
    }
}

/// The access rules of a way, or `None` when it is not a routable road
/// or nobody may use it in either direction (such a way is not imported:
/// it must not create junctions, let alone arcs).
///
/// Order, most general first, each step overriding the one before:
///
/// 1. the class default, `profile::class_access(highway)`;
/// 2. `access`: a denying value closes the way to everyone;
/// 3. `vehicle` (bicycles and cars), then `foot`, `bicycle`,
///    `motor_vehicle`, `motorcar` for their own mode;
/// 4. direction: `oneway` (or the one-way implied by a roundabout or a
///    motorway) closes the other direction to cars and bicycles, never to
///    feet; `oneway:bicycle=no` and `cycleway=opposite*` reopen it to
///    bicycles.
pub fn way_rules(t: &WayTags<'_>) -> Option<Rules> {
    let highway = t.highway?;
    if !ROUTABLE.contains(&highway) || t.area == Some("yes") {
        return None;
    }
    let mut a = class_access(highway);
    if t.access.is_some_and(|v| DENY.contains(&v)) {
        a = Access::NONE;
    }
    apply(t.vehicle, &mut a.bike);
    apply(t.vehicle, &mut a.car);
    apply(t.foot, &mut a.foot);
    apply(t.bicycle, &mut a.bike);
    apply(t.motor_vehicle, &mut a.car);
    apply(t.motorcar, &mut a.car);

    #[derive(PartialEq)]
    enum Flow {
        Both,
        Forward,
        Backward,
    }
    let implied = t.junction == Some("roundabout") || highway == "motorway";
    let flow = match t.oneway {
        Some("yes" | "true" | "1") => Flow::Forward,
        Some("-1" | "reverse") => Flow::Backward,
        Some("no" | "false" | "0") => Flow::Both,
        _ if implied => Flow::Forward,
        _ => Flow::Both,
    };
    let (mut forward, mut backward) = (a, a);
    match flow {
        Flow::Forward => {
            backward.car = false;
            backward.bike = false;
        }
        Flow::Backward => {
            forward.car = false;
            forward.bike = false;
        }
        Flow::Both => {}
    }
    match t.oneway_bicycle {
        Some("no" | "false" | "0") => {
            forward.bike = a.bike;
            backward.bike = a.bike;
        }
        Some("yes" | "true" | "1") => backward.bike = false,
        Some("-1" | "reverse") => forward.bike = false,
        _ if t.contraflow => {
            forward.bike = a.bike;
            backward.bike = a.bike;
        }
        _ => {}
    }
    if !forward.any() && !backward.any() {
        return None;
    }
    Some(Rules {
        forward,
        backward,
        oneway: flow != Flow::Both,
    })
}

/// The properties of a way its arcs carry.
#[derive(Debug, Clone, PartialEq)]
pub struct WayAttrs {
    pub selected: Map<String, Value>,
    /// The raw `highway` value (`class` is its normalised form).
    pub highway: String,
    pub rules: Rules,
    pub maxspeed_kph: Option<f64>,
    pub name: Option<String>,
}

impl WayAttrs {
    /// The attributes of a way that belongs to `network`, or `None`.
    pub fn select(t: &WayTags<'_>, network: Network) -> Option<Self> {
        let rules = way_rules(t)?;
        if !network.admits(&rules) {
            return None;
        }
        Some(Self {
            selected: Map::new(),
            highway: t.highway?.to_string(),
            rules,
            maxspeed_kph: t.maxspeed.and_then(parse_maxspeed),
            name: t.name.map(str::to_string),
        })
    }
}

/// An injective ASCII identifier for any UTF-8 OSM tag key. Escape the
/// escape character too, so "lanes:forward" and "lanes_3Aforward" differ.
pub fn way_property(key: &str) -> String {
    use std::fmt::Write;
    let mut out = String::from("osm_");
    for byte in key.bytes() {
        if byte.is_ascii_alphanumeric() {
            out.push(char::from(byte));
        } else {
            write!(out, "_{byte:02X}").expect("writing to a string");
        }
    }
    out
}

fn width_m(raw: &str) -> Option<f64> {
    let s = raw.trim();
    let (value, factor) = if let Some(feet) = s.strip_suffix("ft") {
        (feet, 0.3048)
    } else if let Some(cm) = s.strip_suffix("cm") {
        (cm, 0.01)
    } else {
        (s.strip_suffix('m').unwrap_or(s), 1.0)
    };
    let width = value.trim().parse::<f64>().ok()? * factor;
    (width.is_finite() && width > 0.0).then_some(width)
}

impl WayAttrs {
    /// Keep only selected keys. Width and counts are supplementary values,
    /// never inputs to routing. Report malformed measurements once per way.
    pub fn retain_tags<'a>(
        &mut self,
        tags: impl Iterator<Item = (&'a str, &'a str)>,
        wanted: &std::collections::HashSet<String>,
    ) -> Vec<String> {
        let mut invalid = Vec::new();
        for (key, value) in tags.filter(|(key, _)| wanted.contains(*key)) {
            self.selected.insert(way_property(key), json!(value));
            let (name, number) = match key {
                "width" => ("osmWidthM", width_m(value).map(|x| json!(x))),
                "layer" => (
                    "osmLayer",
                    value.trim().parse::<i32>().ok().map(|x| json!(x)),
                ),
                "lanes" | "lanes:forward" | "lanes:backward" => (
                    match key {
                        "lanes:forward" => "osmForwardLanes",
                        "lanes:backward" => "osmBackwardLanes",
                        _ => "osmLanes",
                    },
                    value.trim().parse::<u32>().ok().map(|x| json!(x)),
                ),
                _ => continue,
            };
            if let Some(v) = number {
                self.selected.insert(name.to_owned(), v);
            } else {
                invalid.push(key.to_owned());
            }
        }
        invalid
    }
}

/// Whether a way belongs to `network` (the test both way passes apply).
pub fn selects(t: &WayTags<'_>, network: Network) -> bool {
    way_rules(t).is_some_and(|rules| network.admits(&rules))
}

/// A way's node references with consecutive repeats removed.
pub fn clean_refs(refs: &[i64]) -> Vec<i64> {
    let mut out: Vec<i64> = Vec::with_capacity(refs.len());
    for r in refs {
        if out.last() != Some(r) {
            out.push(*r);
        }
    }
    out
}

// ---- the node table --------------------------------------------------------

const JUNCTION: u8 = 1;
const NEEDED: u8 = 2;
const LOCATED: u8 = 4;
const WRITTEN: u8 = 8;

/// Collects the node references of every selected way of the file.
///
/// One `i64` per reference and nothing else: `id << 1`, with the low bit
/// set when the reference comes from a way inside this run's window (its
/// coordinates will be needed). A way's two end nodes are entered twice,
/// so after sorting, "appears at least twice" is exactly the junction
/// rule: a way end, a node shared by two ways, or a node one way visits
/// twice.
#[derive(Debug, Default)]
pub struct NodeTableBuilder {
    entries: Vec<i64>,
}

impl NodeTableBuilder {
    pub fn new() -> Self {
        Self::default()
    }

    /// Enter one selected way. `refs` must be [`clean_refs`]-cleaned; a
    /// way with fewer than two nodes contributes nothing.
    pub fn add_way(&mut self, refs: &[i64], in_window: bool) {
        if refs.len() < 2 {
            return;
        }
        let bit = i64::from(in_window);
        // Node ids fit 62 bits with room to spare (they are below 2^35
        // today); the shift keeps their order, negative ids included.
        let enc = |id: i64| (id << 1) | bit;
        self.entries.extend(refs.iter().map(|r| enc(*r)));
        self.entries.push(enc(refs[0]));
        self.entries.push(enc(refs[refs.len() - 1]));
    }

    /// Sort, and fold the references into one row per node.
    /// `all_junctions` is `--no-simplify`: every node becomes a junction.
    pub fn finish(self, all_junctions: bool) -> NodeTable {
        let mut entries = self.entries;
        entries.sort_unstable();
        let mut flags: Vec<u8> = Vec::new();
        // Compact in place: `entries[..w]` becomes the distinct ids.
        let mut w = 0usize;
        let mut r = 0usize;
        while r < entries.len() {
            let id = entries[r] >> 1;
            let mut count = 0usize;
            let mut needed = false;
            while r < entries.len() && entries[r] >> 1 == id {
                needed |= entries[r] & 1 == 1;
                count += 1;
                r += 1;
            }
            let mut f = 0u8;
            if count >= 2 || all_junctions {
                f |= JUNCTION;
            }
            if needed {
                f |= NEEDED;
            }
            entries[w] = id;
            flags.push(f);
            w += 1;
        }
        entries.truncate(w);
        entries.shrink_to_fit();
        flags.shrink_to_fit();
        let n = entries.len();
        NodeTable {
            ids: entries,
            flags,
            lon: vec![0; n],
            lat: vec![0; n],
        }
    }
}

/// Every node of the selected ways: its id, whether it is a junction,
/// and (for the nodes this run's window needs) its coordinates in units
/// of 1e-7 degrees. Seventeen bytes a node.
#[derive(Debug)]
pub struct NodeTable {
    ids: Vec<i64>,
    flags: Vec<u8>,
    lon: Vec<i32>,
    lat: Vec<i32>,
}

impl NodeTable {
    pub fn len(&self) -> usize {
        self.ids.len()
    }

    pub fn is_empty(&self) -> bool {
        self.ids.is_empty()
    }

    /// Junctions across the whole file (not just this window).
    pub fn junction_count(&self) -> usize {
        self.flags.iter().filter(|f| **f & JUNCTION != 0).count()
    }

    /// Nodes whose coordinates this run needs.
    pub fn needed_count(&self) -> usize {
        self.flags.iter().filter(|f| **f & NEEDED != 0).count()
    }

    /// The bytes the table holds.
    pub fn bytes(&self) -> usize {
        self.ids.len() * 17
    }

    /// The row of a node id.
    pub fn find(&self, id: i64) -> Option<usize> {
        self.ids.binary_search(&id).ok()
    }

    pub fn id(&self, i: usize) -> i64 {
        self.ids[i]
    }

    pub fn is_junction(&self, i: usize) -> bool {
        self.flags[i] & JUNCTION != 0
    }

    pub fn is_located(&self, i: usize) -> bool {
        self.flags[i] & LOCATED != 0
    }

    /// Record a node's coordinates if this run needs them. Returns
    /// whether it did. Coordinates off the globe are not recorded, so
    /// such a node counts as missing and cuts the ways through it.
    pub fn locate(&mut self, id: i64, lon_e7: i32, lat_e7: i32) -> bool {
        let Some(i) = self.find(id) else {
            return false;
        };
        let on_globe =
            lon_e7.unsigned_abs() <= 1_800_000_000 && lat_e7.unsigned_abs() <= 900_000_000;
        if self.flags[i] & NEEDED == 0 || !on_globe {
            return false;
        }
        self.lon[i] = lon_e7;
        self.lat[i] = lat_e7;
        self.flags[i] |= LOCATED;
        true
    }

    pub fn coord(&self, i: usize) -> Coord<f64> {
        Coord {
            x: f64::from(self.lon[i]) / 1e7,
            y: f64::from(self.lat[i]) / 1e7,
        }
    }

    /// Make a node a junction after the fact (the end of a way cut short
    /// by a node missing from the file).
    fn force_junction(&mut self, i: usize) {
        self.flags[i] |= JUNCTION;
    }

    /// Mark a junction as written in this run; true the first time.
    fn mark_written(&mut self, i: usize) -> bool {
        let first = self.flags[i] & WRITTEN == 0;
        self.flags[i] |= WRITTEN;
        first
    }
}

// ---- splitting ---------------------------------------------------------------

/// One piece of a way between two junctions: rows of the node table,
/// from the piece's first node to its last.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WayPiece {
    /// The piece's ordinal within its way (the `<piece>` of the arc key).
    pub ordinal: usize,
    pub nodes: Vec<usize>,
}

/// A way split at the junctions.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Split {
    pub pieces: Vec<WayPiece>,
    /// References to nodes the file does not hold (a clipped extract).
    pub missing: usize,
}

/// Split a way at every junction it passes through. Shape points stay
/// inside the pieces, so the geometry is kept whole.
///
/// A reference to a node that is not in the file cuts the way there: the
/// nodes on either side of the gap become junctions, and what lies
/// between two gaps is kept if it is at least two nodes long. That
/// depends only on the way and the file, so it is the same in every
/// window.
pub fn split_way(refs: &[i64], table: &mut NodeTable) -> Split {
    let mut split = Split::default();
    let mut ordinal = 0usize;
    let mut run: Vec<usize> = Vec::new();
    let mut close = |run: &mut Vec<usize>, table: &mut NodeTable, pieces: &mut Vec<WayPiece>| {
        if run.len() >= 2 {
            table.force_junction(run[0]);
            table.force_junction(run[run.len() - 1]);
            let mut start = 0usize;
            for i in 1..run.len() {
                if i == run.len() - 1 || table.is_junction(run[i]) {
                    pieces.push(WayPiece {
                        ordinal,
                        nodes: run[start..=i].to_vec(),
                    });
                    ordinal += 1;
                    start = i;
                }
            }
        }
        run.clear();
    };
    for r in refs {
        match table.find(*r).filter(|i| table.is_located(*i)) {
            Some(i) => run.push(i),
            None => {
                split.missing += 1;
                close(&mut run, table, &mut split.pieces);
            }
        }
    }
    close(&mut run, table, &mut split.pieces);
    split
}

// ---- rows ----------------------------------------------------------------------

/// The `Junction` row of a node (the full geometry convention).
pub fn junction_row(table: &NodeTable, i: usize) -> Result<Value, String> {
    point_row(table.id(i), table.coord(i), Map::new())
}

/// A node as a convention row: key `n<id>`, a `Point` geometry, `props`.
pub fn point_row(id: i64, at: Coord<f64>, props: Map<String, Value>) -> Result<Value, String> {
    let stored = StoredGeometry::encode(&geo::Geometry::Point(geo::Point(at)))
        .map_err(|e| format!("node {id}: {e}"))?;
    Ok(stored.row(&node_key(id), None, props, Map::new()))
}

/// The rows one way contributes: the junctions it touches that this run
/// has not written yet, and its arcs.
#[derive(Debug, Default)]
pub struct WayRows {
    pub junctions: Vec<Value>,
    pub arcs: Vec<Value>,
    pub missing: usize,
}

/// Split a way and build its rows. Arc keys are
/// `w<way id>/<piece>/f` and `/r`.
pub fn way_rows(
    way_id: i64,
    refs: &[i64],
    attrs: &WayAttrs,
    table: &mut NodeTable,
) -> Result<WayRows, String> {
    let split = split_way(refs, table);
    let mut rows = WayRows {
        missing: split.missing,
        ..WayRows::default()
    };
    let source_key = way_key(way_id);
    let mut extra = attrs.selected.clone();
    extra.insert("highway".into(), json!(attrs.highway));
    for piece in &split.pieces {
        let (a, b) = (piece.nodes[0], piece.nodes[piece.nodes.len() - 1]);
        for end in [a, b] {
            if table.mark_written(end) {
                rows.junctions.push(junction_row(table, end)?);
            }
        }
        let line = LineString(piece.nodes.iter().map(|i| table.coord(*i)).collect());
        let (from, to) = (node_key(table.id(a)), node_key(table.id(b)));
        rows.arcs.extend(arc_rows(&Piece {
            source_key: &source_key,
            piece: piece.ordinal,
            from: &from,
            to: &to,
            line: &line,
            class: &attrs.highway,
            subtype: "road",
            forward: attrs.rules.forward,
            backward: attrs.rules.backward,
            oneway: attrs.rules.oneway,
            maxspeed_kph: attrs.maxspeed_kph,
            name: attrs.name.as_deref(),
            extra: extra.clone(),
        }));
    }
    Ok(rows)
}

// ---- places ----------------------------------------------------------------------

/// The tag keys that make a node a place when `--tags` names none.
pub const DEFAULT_PLACE_KEYS: &[&str] = &["amenity", "shop", "tourism"];

/// The `Place` row of a tagged node, or `None` when it carries none of
/// `keys`. Every tag becomes a string property; a tag named like a
/// convention property is stored as `src_<name>` by the row builder.
pub fn place_row<'a>(
    id: i64,
    at: Coord<f64>,
    tags: impl Iterator<Item = (&'a str, &'a str)> + Clone,
    keys: &[String],
) -> Option<Result<Value, String>> {
    if !tags.clone().any(|(k, _)| keys.iter().any(|want| want == k)) {
        return None;
    }
    let mut props = Map::new();
    for (k, v) in tags {
        props.insert(k.to_string(), Value::String(v.to_string()));
    }
    Some(point_row(id, at, props))
}

// ---- turn restrictions -------------------------------------------------------------

/// A `type=restriction` relation that can be stored: one from-way, one
/// via node, one to-way.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Restriction {
    pub id: i64,
    pub from_way: i64,
    pub via_node: i64,
    pub to_way: i64,
    /// The raw `restriction` value: `no_left_turn`, `only_straight_on`, …
    pub kind: String,
}

impl Restriction {
    /// `only_*` restrictions are mandatory turns; `no_*` are prohibitions.
    pub fn is_only(&self) -> bool {
        self.kind.starts_with("only_")
    }
}

/// Why a restriction relation was not stored.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum RestrictionSkip {
    /// Time- or condition-dependent (`restriction:conditional`, `hour_on`…).
    Conditional,
    /// The via member is a way (or several).
    ViaWay,
    /// `except` exempts a mode this graph routes, or the restriction is
    /// for one vehicle class only (`restriction:hgv`).
    ModeSpecific,
    /// Not exactly one from-way, one via node and one to-way, or a
    /// `restriction` value that is neither `no_*` nor `only_*`.
    Malformed,
    /// A member way is not part of the imported network.
    OutsideNetwork,
    /// The via node is not an end of the from-way or of the to-way.
    Ambiguous,
}

impl RestrictionSkip {
    /// A short name for the JSON summary.
    pub fn id(self) -> &'static str {
        match self {
            Self::Conditional => "conditional",
            Self::ViaWay => "viaWay",
            Self::ModeSpecific => "modeSpecific",
            Self::Malformed => "malformed",
            Self::OutsideNetwork => "outsideNetwork",
            Self::Ambiguous => "ambiguous",
        }
    }

    /// The reason in words, for the warning.
    pub fn label(self) -> &'static str {
        match self {
            Self::Conditional => "conditional",
            Self::ViaWay => "with a via way",
            Self::ModeSpecific => "for or exempting single vehicle classes",
            Self::Malformed => "malformed",
            Self::OutsideNetwork => "on ways outside the imported network",
            Self::Ambiguous => "whose via node is not at the end of both ways",
        }
    }
}

/// A relation member, as far as restrictions care.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MemberType {
    Node,
    Way,
    Other,
}

/// Modes of `except` this graph routes: a restriction that exempts one
/// of them cannot be stored as a plain relationship.
const ROUTED_MODES: &[&str] = &["bicycle", "motorcar", "motor_vehicle", "vehicle"];

/// Read a relation. `Ok(None)`: not a turn restriction at all.
pub fn read_restriction<'a>(
    id: i64,
    tags: impl IntoIterator<Item = (&'a str, &'a str)>,
    members: impl IntoIterator<Item = (MemberType, i64, &'a str)>,
) -> Result<Option<Restriction>, RestrictionSkip> {
    let mut is_restriction = false;
    let mut kind = None;
    let mut conditional = false;
    let mut mode_key = false;
    let mut except = None;
    for (k, v) in tags {
        match k {
            "type" => is_restriction = v == "restriction",
            "restriction" => kind = Some(v),
            "except" => except = Some(v),
            "day_on" | "day_off" | "hour_on" | "hour_off" => conditional = true,
            k if k.ends_with(":conditional") => conditional = true,
            k if k.starts_with("restriction:") => mode_key = true,
            _ => {}
        }
    }
    if !is_restriction {
        return Ok(None);
    }
    if conditional {
        return Err(RestrictionSkip::Conditional);
    }
    let Some(kind) = kind else {
        return Err(if mode_key {
            RestrictionSkip::ModeSpecific
        } else {
            RestrictionSkip::Malformed
        });
    };
    if except.is_some_and(|e| e.split(';').any(|m| ROUTED_MODES.contains(&m.trim()))) {
        return Err(RestrictionSkip::ModeSpecific);
    }
    if !(kind.starts_with("no_") || kind.starts_with("only_")) {
        return Err(RestrictionSkip::Malformed);
    }
    let (mut from, mut to, mut via) = (Vec::new(), Vec::new(), Vec::new());
    for (member_type, member_id, role) in members {
        match (role, member_type) {
            ("from", MemberType::Way) => from.push(member_id),
            ("to", MemberType::Way) => to.push(member_id),
            ("via", MemberType::Node) => via.push(member_id),
            ("via", _) => return Err(RestrictionSkip::ViaWay),
            _ => {}
        }
    }
    match (from.as_slice(), via.as_slice(), to.as_slice()) {
        ([f], [v], [t]) => Ok(Some(Restriction {
            id,
            from_way: *f,
            via_node: *v,
            to_way: *t,
            kind: kind.to_string(),
        })),
        _ => Err(RestrictionSkip::Malformed),
    }
}

/// The junction next to `via` along a way that ends at `via`.
fn neighbour_junction(refs: &[i64], via: i64, table: &NodeTable) -> Option<i64> {
    let junction = |id: &&i64| table.find(**id).is_some_and(|i| table.is_junction(i));
    let (first, last) = (*refs.first()?, *refs.last()?);
    match (first == via, last == via) {
        (true, false) => refs[1..].iter().find(junction).copied(),
        (false, true) => refs[..refs.len() - 1].iter().rev().find(junction).copied(),
        // A closed way through `via`, or `via` in the middle: which arm
        // of the way is meant cannot be told.
        _ => None,
    }
}

/// The relationship row of a restriction:
/// `(a)-[:NO_TURN|ONLY_TURN {key, via, fromWay, toWay, kind}]->(b)`,
/// where `a` is the junction before `via` on the from-way and `b` the
/// junction after it on the to-way. `ways` holds the cleaned node
/// references of the selected member ways.
pub fn restriction_row(
    r: &Restriction,
    ways: &HashMap<i64, Vec<i64>>,
    table: &NodeTable,
) -> Result<Value, RestrictionSkip> {
    let from = ways
        .get(&r.from_way)
        .ok_or(RestrictionSkip::OutsideNetwork)?;
    let to = ways.get(&r.to_way).ok_or(RestrictionSkip::OutsideNetwork)?;
    let a = neighbour_junction(from, r.via_node, table).ok_or(RestrictionSkip::Ambiguous)?;
    let b = neighbour_junction(to, r.via_node, table).ok_or(RestrictionSkip::Ambiguous)?;
    Ok(json!({
        "key": format!("r{}", r.id),
        "from": node_key(a),
        "to": node_key(b),
        "via": node_key(r.via_node),
        "fromWay": way_key(r.from_way),
        "toWay": way_key(r.to_way),
        "kind": r.kind,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rules(tags: &[(&str, &str)]) -> Option<Rules> {
        way_rules(&WayTags::read(tags.iter().copied()))
    }

    /// `(foot, bike, car)` forward, then backward.
    fn flags(tags: &[(&str, &str)]) -> ((bool, bool, bool), (bool, bool, bool)) {
        let r = rules(tags).unwrap_or_else(|| panic!("{tags:?} is not routable"));
        (
            (r.forward.foot, r.forward.bike, r.forward.car),
            (r.backward.foot, r.backward.bike, r.backward.car),
        )
    }

    const ALL: (bool, bool, bool) = (true, true, true);
    const NONE: (bool, bool, bool) = (false, false, false);
    const FOOT: (bool, bool, bool) = (true, false, false);
    const CAR: (bool, bool, bool) = (false, false, true);

    #[test]
    fn class_defaults_come_from_the_shared_table() {
        assert_eq!(flags(&[("highway", "residential")]), (ALL, ALL));
        assert_eq!(flags(&[("highway", "footway")]), (FOOT, FOOT));
        assert_eq!(flags(&[("highway", "steps")]), (FOOT, FOOT));
        assert_eq!(
            flags(&[("highway", "cycleway")]),
            ((true, true, false), (true, true, false))
        );
        // A trunk road: no feet, and not one-way unless tagged.
        assert_eq!(
            flags(&[("highway", "trunk")]),
            ((false, true, true), (false, true, true))
        );
    }

    #[test]
    fn access_closes_a_way_and_a_mode_tag_reopens_it() {
        // F-55: a private road is not routable at all.
        assert_eq!(
            rules(&[("highway", "service"), ("access", "private")]),
            None
        );
        assert_eq!(rules(&[("highway", "residential"), ("access", "no")]), None);
        assert_eq!(
            flags(&[
                ("highway", "service"),
                ("access", "private"),
                ("foot", "yes")
            ]),
            (FOOT, FOOT)
        );
        assert_eq!(
            flags(&[
                ("highway", "track"),
                ("access", "no"),
                ("bicycle", "designated")
            ]),
            ((false, true, false), (false, true, false))
        );
        // Allowing values of `access` do not widen the class default.
        assert_eq!(
            flags(&[("highway", "footway"), ("access", "yes")]),
            (FOOT, FOOT)
        );
        // Values that are neither allow nor deny leave the default.
        assert_eq!(
            flags(&[("highway", "service"), ("access", "destination")]),
            (ALL, ALL)
        );
    }

    #[test]
    fn mode_tags_apply_to_their_mode() {
        assert_eq!(
            flags(&[("highway", "residential"), ("foot", "no")]),
            ((false, true, true), (false, true, true))
        );
        assert_eq!(
            flags(&[("highway", "residential"), ("bicycle", "no")]),
            ((true, false, true), (true, false, true))
        );
        assert_eq!(
            flags(&[("highway", "residential"), ("bicycle", "dismount")]),
            ((true, false, true), (true, false, true))
        );
        assert_eq!(
            flags(&[("highway", "footway"), ("bicycle", "yes")]),
            ((true, true, false), (true, true, false))
        );
        for key in ["motor_vehicle", "motorcar"] {
            assert_eq!(
                flags(&[("highway", "residential"), (key, "no")]),
                ((true, true, false), (true, true, false)),
                "{key}=no"
            );
            assert_eq!(
                flags(&[("highway", "residential"), (key, "private")]),
                ((true, true, false), (true, true, false)),
                "{key}=private"
            );
            assert_eq!(
                flags(&[("highway", "pedestrian"), (key, "permissive")]),
                ((true, false, true), (true, false, true)),
                "{key}=permissive"
            );
        }
        // `vehicle` covers bicycles and cars; the specific tag wins.
        assert_eq!(
            flags(&[("highway", "residential"), ("vehicle", "no")]),
            (FOOT, FOOT)
        );
        assert_eq!(
            flags(&[
                ("highway", "residential"),
                ("vehicle", "no"),
                ("bicycle", "yes")
            ]),
            ((true, true, false), (true, true, false))
        );
        assert_eq!(
            flags(&[
                ("highway", "residential"),
                ("motor_vehicle", "no"),
                ("motorcar", "yes")
            ]),
            (ALL, ALL)
        );
    }

    #[test]
    fn oneway_closes_the_other_direction_to_vehicles_only() {
        for v in ["yes", "true", "1"] {
            let (f, b) = flags(&[("highway", "residential"), ("oneway", v)]);
            assert_eq!((f, b), (ALL, FOOT), "oneway={v}");
        }
        assert!(
            rules(&[("highway", "residential"), ("oneway", "yes")])
                .unwrap()
                .oneway
        );
        assert!(!rules(&[("highway", "residential")]).unwrap().oneway);
        assert!(
            !rules(&[("highway", "residential"), ("oneway", "no")])
                .unwrap()
                .oneway
        );
    }

    #[test]
    fn oneway_minus_one_runs_against_the_digitised_direction() {
        // F-18: cars and bikes may only travel last node to first.
        for v in ["-1", "reverse"] {
            let (f, b) = flags(&[("highway", "residential"), ("oneway", v)]);
            assert_eq!((f, b), (FOOT, ALL), "oneway={v}");
        }
        assert!(
            rules(&[("highway", "residential"), ("oneway", "-1")])
                .unwrap()
                .oneway
        );
    }

    #[test]
    fn bicycles_may_be_exempt_from_a_oneway() {
        let contra = ((true, true, true), (true, true, false));
        assert_eq!(
            flags(&[
                ("highway", "residential"),
                ("oneway", "yes"),
                ("oneway:bicycle", "no")
            ]),
            contra
        );
        for (k, v) in [
            ("cycleway", "opposite"),
            ("cycleway", "opposite_lane"),
            ("cycleway:left", "opposite_track"),
        ] {
            assert_eq!(
                flags(&[("highway", "residential"), ("oneway", "yes"), (k, v)]),
                contra,
                "{k}={v}"
            );
        }
        // The exemption cannot give bicycles a way they may not use.
        assert_eq!(
            flags(&[
                ("highway", "residential"),
                ("oneway", "yes"),
                ("bicycle", "no"),
                ("oneway:bicycle", "no")
            ]),
            ((true, false, true), (true, false, false))
        );
        // And it works against a reversed one-way too.
        assert_eq!(
            flags(&[
                ("highway", "residential"),
                ("oneway", "-1"),
                ("oneway:bicycle", "no")
            ]),
            ((true, true, false), (true, true, true))
        );
        // A one-way for bicycles only.
        assert_eq!(
            flags(&[("highway", "cycleway"), ("oneway:bicycle", "yes")]),
            ((true, true, false), (true, false, false))
        );
    }

    #[test]
    fn roundabouts_and_motorways_imply_oneway() {
        let r = rules(&[("highway", "tertiary"), ("junction", "roundabout")]).unwrap();
        assert!(r.oneway);
        assert_eq!(r.forward, Access::ALL);
        assert!(r.backward.foot && !r.backward.car && !r.backward.bike);

        let m = rules(&[("highway", "motorway")]).unwrap();
        assert!(m.oneway);
        assert_eq!(
            (
                (m.forward.foot, m.forward.bike, m.forward.car),
                (m.backward.foot, m.backward.bike, m.backward.car)
            ),
            (CAR, NONE)
        );
        // ... unless the way says otherwise.
        let two = rules(&[("highway", "motorway"), ("oneway", "no")]).unwrap();
        assert!(!two.oneway);
        assert!(two.backward.car);
        let rb = rules(&[
            ("highway", "tertiary"),
            ("junction", "roundabout"),
            ("oneway", "no"),
        ])
        .unwrap();
        assert!(rb.backward.car);
        // A motorway ramp is not one-way by implication.
        assert!(!rules(&[("highway", "motorway_link")]).unwrap().oneway);
    }

    #[test]
    fn only_roads_are_routable() {
        for h in [
            "construction",
            "proposed",
            "platform",
            "bus_stop",
            "rest_area",
            "corridor",
            "busway",
        ] {
            assert_eq!(rules(&[("highway", h)]), None, "{h}");
        }
        assert_eq!(rules(&[("building", "yes")]), None);
        assert_eq!(rules(&[("highway", "pedestrian"), ("area", "yes")]), None);
    }

    #[test]
    fn the_network_selects_ways_by_who_may_use_them() {
        let sel = |tags: &[(&str, &str)], n: Network| {
            WayAttrs::select(&WayTags::read(tags.iter().copied()), n).is_some()
        };
        let footway = [("highway", "footway")];
        let motorway = [("highway", "motorway")];
        let street = [("highway", "residential")];
        let no_cars = [("highway", "residential"), ("motor_vehicle", "no")];
        assert!(sel(&street, Network::Drive) && sel(&street, Network::Walk));
        assert!(sel(&motorway, Network::Drive));
        assert!(!sel(&motorway, Network::Walk) && !sel(&motorway, Network::Bike));
        assert!(!sel(&footway, Network::Drive) && !sel(&footway, Network::Bike));
        assert!(sel(&footway, Network::Walk) && sel(&footway, Network::All));
        assert!(!sel(&no_cars, Network::Drive) && sel(&no_cars, Network::Bike));
        // The attributes ride along.
        let t = [
            ("highway", "primary_link"),
            ("maxspeed", "30 mph"),
            ("name", "Ramp"),
        ];
        let a = WayAttrs::select(&WayTags::read(t.iter().copied()), Network::All).unwrap();
        assert_eq!(a.highway, "primary_link");
        assert_eq!(a.name.as_deref(), Some("Ramp"));
        assert!((a.maxspeed_kph.unwrap() - 48.28).abs() < 0.01);
        assert!(Network::parse("fly").is_err());
    }

    /// A table over `ways`, every node needed and located on a lattice
    /// (node `id` at `(-122.7 + id/1000, 45.5)`), minus `absent`.
    fn table(ways: &[&[i64]], absent: &[i64], all_junctions: bool) -> NodeTable {
        let mut b = NodeTableBuilder::new();
        for w in ways {
            b.add_way(&clean_refs(w), true);
        }
        let mut t = b.finish(all_junctions);
        for w in ways {
            for id in *w {
                if !absent.contains(id) {
                    t.locate(*id, -1_227_000_000 + (*id as i32) * 10_000, 455_000_000);
                }
            }
        }
        t
    }

    fn junctions(t: &NodeTable) -> Vec<i64> {
        (0..t.len())
            .filter(|i| t.is_junction(*i))
            .map(|i| t.id(i))
            .collect()
    }

    #[test]
    fn junctions_are_way_ends_and_shared_nodes() {
        // Way A passes through 3; way B ends there (a T-intersection).
        let t = table(&[&[1, 2, 3, 4, 5], &[9, 8, 3]], &[], false);
        assert_eq!(junctions(&t), vec![1, 3, 5, 9]);
        assert_eq!(t.junction_count(), 4);
        assert_eq!(t.len(), 7);
    }

    #[test]
    fn a_crossing_of_two_through_ways_is_a_junction() {
        let t = table(&[&[1, 2, 3], &[4, 2, 5]], &[], false);
        assert_eq!(junctions(&t), vec![1, 2, 3, 4, 5]);
    }

    #[test]
    fn a_node_one_way_visits_twice_is_a_junction() {
        // A lollipop: 1-2-3-4-2.
        let t = table(&[&[1, 2, 3, 4, 2]], &[], false);
        assert_eq!(junctions(&t), vec![1, 2]);
        // A closed way: its start is a junction, nothing else.
        let t = table(&[&[1, 2, 3, 1]], &[], false);
        assert_eq!(junctions(&t), vec![1]);
    }

    #[test]
    fn junctions_do_not_depend_on_the_window() {
        // The same two ways, with only the second in the window: the
        // junction set is the same; only "needed" differs.
        let mut b = NodeTableBuilder::new();
        b.add_way(&[1, 2, 3, 4, 5], false);
        b.add_way(&[9, 8, 3], true);
        let t = b.finish(false);
        assert_eq!(junctions(&t), vec![1, 3, 5, 9]);
        assert_eq!(t.needed_count(), 3);
        // Coordinates are kept for needed nodes only.
        let mut t = t;
        assert!(t.locate(8, 1, 1));
        assert!(!t.locate(2, 1, 1), "node 2 is outside the window");
        assert!(!t.locate(77, 1, 1), "node 77 is on no selected way");
    }

    #[test]
    fn repeated_references_and_stubs_are_ignored() {
        assert_eq!(clean_refs(&[1, 1, 2, 2, 2, 3]), vec![1, 2, 3]);
        let mut b = NodeTableBuilder::new();
        b.add_way(&clean_refs(&[7, 7]), true);
        b.add_way(&[], true);
        assert!(b.finish(false).is_empty());
    }

    #[test]
    fn negative_ids_keep_their_order() {
        let t = table(&[&[-5, -3, 2], &[-3, 9]], &[], false);
        assert_eq!(junctions(&t), vec![-5, -3, 2, 9]);
        assert!(t.find(-3).is_some());
    }

    fn piece_ids(split: &Split, t: &NodeTable) -> Vec<Vec<i64>> {
        split
            .pieces
            .iter()
            .map(|p| p.nodes.iter().map(|i| t.id(*i)).collect())
            .collect()
    }

    #[test]
    fn a_way_splits_at_the_junctions_it_passes_through() {
        let mut t = table(&[&[1, 2, 3, 4, 5], &[9, 8, 3]], &[], false);
        let split = split_way(&[1, 2, 3, 4, 5], &mut t);
        assert_eq!(piece_ids(&split, &t), vec![vec![1, 2, 3], vec![3, 4, 5]]);
        assert_eq!(split.pieces[1].ordinal, 1);
        assert_eq!(split.missing, 0);
        // The way that ends at the T is one piece, shape point included.
        let split = split_way(&[9, 8, 3], &mut t);
        assert_eq!(piece_ids(&split, &t), vec![vec![9, 8, 3]]);
    }

    #[test]
    fn no_simplify_splits_at_every_node() {
        let mut t = table(&[&[1, 2, 3, 4, 5], &[9, 8, 3]], &[], true);
        assert_eq!(junctions(&t), vec![1, 2, 3, 4, 5, 8, 9]);
        let split = split_way(&[1, 2, 3, 4, 5], &mut t);
        assert_eq!(split.pieces.len(), 4);
        // Simplifying never removes a junction: the simplified set is a
        // subset of the unsimplified one.
        let simple = table(&[&[1, 2, 3, 4, 5], &[9, 8, 3]], &[], false);
        for id in junctions(&simple) {
            assert!(junctions(&t).contains(&id));
        }
    }

    #[test]
    fn a_missing_node_cuts_the_way_and_makes_new_ends() {
        // Node 3 is not in the file: 1-2 and 4-5 survive, and 2 and 4
        // become junctions.
        let mut t = table(&[&[1, 2, 3, 4, 5]], &[3], false);
        let split = split_way(&[1, 2, 3, 4, 5], &mut t);
        assert_eq!(piece_ids(&split, &t), vec![vec![1, 2], vec![4, 5]]);
        assert_eq!(split.missing, 1);
        assert!(t.is_junction(t.find(2).unwrap()));
        assert!(t.is_junction(t.find(4).unwrap()));
        // A lone survivor between two gaps is dropped.
        let mut t = table(&[&[1, 2, 3]], &[1, 3], false);
        assert!(split_way(&[1, 2, 3], &mut t).pieces.is_empty());
    }

    fn attrs(tags: &[(&str, &str)]) -> WayAttrs {
        WayAttrs::select(&WayTags::read(tags.iter().copied()), Network::All).unwrap()
    }

    #[test]
    fn rows_follow_the_contract() {
        let mut t = table(&[&[1, 2, 3, 4, 5], &[9, 8, 3]], &[], false);
        let a = attrs(&[
            ("highway", "residential"),
            ("name", "Main Street"),
            ("maxspeed", "DE:urban"),
        ]);
        let rows = way_rows(100, &[1, 2, 3, 4, 5], &a, &mut t).unwrap();
        // Two pieces, two directions each.
        let keys: Vec<&str> = rows
            .arcs
            .iter()
            .map(|r| r["key"].as_str().unwrap())
            .collect();
        assert_eq!(keys, ["w100/0/f", "w100/0/r", "w100/1/f", "w100/1/r"]);
        let f = &rows.arcs[0];
        assert_eq!((&f["from"], &f["to"]), (&json!("n1"), &json!("n3")));
        let p = &f["props"];
        assert_eq!(p["sourceKey"], "w100");
        assert_eq!(p["class"], "residential");
        assert_eq!(p["highway"], "residential");
        assert_eq!(p["subtype"], "road");
        assert_eq!(p["name"], "Main Street");
        assert_eq!(p["maxspeedKph"], 50.0);
        assert_eq!(p["oneway"], false);
        assert_eq!(
            (&p["foot"], &p["bike"], &p["car"]),
            (&json!(true), &json!(true), &json!(true))
        );
        // The shape point stays in the geometry.
        assert_eq!(
            p["geom"],
            "LINESTRING(-122.699 45.5,-122.698 45.5,-122.697 45.5)"
        );
        assert!(p["lengthM"].as_f64().unwrap() > 100.0);
        assert_eq!(p["bbox"].as_array().unwrap().len(), 4);
        // The reverse arc runs the other way, geometry included.
        let r = &rows.arcs[1];
        assert_eq!((&r["from"], &r["to"]), (&json!("n3"), &json!("n1")));
        assert_eq!(
            r["props"]["geom"],
            "LINESTRING(-122.697 45.5,-122.698 45.5,-122.699 45.5)"
        );

        // Junction rows carry the whole geometry convention (F-57), once.
        let keys: Vec<&str> = rows
            .junctions
            .iter()
            .map(|r| r["key"].as_str().unwrap())
            .collect();
        assert_eq!(keys, ["n1", "n3", "n5"]);
        let j = &rows.junctions[0];
        assert_eq!(j["geomType"], "Point");
        assert_eq!(j["geom"], "POINT(-122.699 45.5)");
        assert_eq!(j["lon"], -122.699);
        assert_eq!(j["bbox"], json!([-122.699, 45.5, -122.699, 45.5]));
        // The second way touches junction 3 again: it is not re-sent.
        let again = way_rows(101, &[9, 8, 3], &attrs(&[("highway", "service")]), &mut t).unwrap();
        let keys: Vec<&str> = again
            .junctions
            .iter()
            .map(|r| r["key"].as_str().unwrap())
            .collect();
        assert_eq!(keys, ["n9"]);
    }

    #[test]
    fn a_reversed_oneway_has_its_car_arc_on_the_reverse_key() {
        let mut t = table(&[&[1, 2]], &[], false);
        let a = attrs(&[("highway", "residential"), ("oneway", "-1")]);
        let rows = way_rows(7, &[1, 2], &a, &mut t).unwrap();
        assert_eq!(rows.arcs.len(), 2);
        let (f, r) = (&rows.arcs[0], &rows.arcs[1]);
        assert_eq!(f["key"], "w7/0/f");
        assert_eq!(f["props"]["car"], false);
        assert_eq!(f["props"]["foot"], true);
        // Traffic runs node 2 to node 1.
        assert_eq!(r["key"], "w7/0/r");
        assert_eq!((&r["from"], &r["to"]), (&json!("n2"), &json!("n1")));
        assert_eq!(r["props"]["car"], true);
        assert_eq!(r["props"]["oneway"], true);
    }

    #[test]
    fn a_motorway_has_no_reverse_arc() {
        let mut t = table(&[&[1, 2]], &[], false);
        let rows = way_rows(7, &[1, 2], &attrs(&[("highway", "motorway")]), &mut t).unwrap();
        assert_eq!(rows.arcs.len(), 1);
        assert_eq!(rows.arcs[0]["props"]["class"], "motorway");
        assert_eq!(rows.arcs[0]["props"]["foot"], false);
    }

    #[test]
    fn places_are_nodes_with_one_of_the_keys() {
        let at = Coord {
            x: -122.68,
            y: 45.52,
        };
        let defaults: Vec<String> = DEFAULT_PLACE_KEYS.iter().map(|s| s.to_string()).collect();
        let cafe = [("amenity", "cafe"), ("name", "Corner"), ("key", "x")];
        let row = place_row(40, at, cafe.iter().copied(), &defaults)
            .unwrap()
            .unwrap();
        assert_eq!(row["key"], "n40");
        assert_eq!(row["geomType"], "Point");
        assert_eq!(row["props"]["amenity"], "cafe");
        assert_eq!(row["props"]["name"], "Corner");
        // A tag named like the merge key cannot replace it (F-02).
        assert_eq!(row["props"]["src_key"], "x");
        assert!(row["props"].get("key").is_none());

        let memorial = [("historic", "memorial")];
        assert!(place_row(43, at, memorial.iter().copied(), &defaults).is_none());
        let historic = vec!["historic".to_string()];
        assert!(place_row(43, at, memorial.iter().copied(), &historic).is_some());
        assert!(place_row(40, at, cafe.iter().copied(), &historic).is_none());
    }

    const W: MemberType = MemberType::Way;
    const N: MemberType = MemberType::Node;

    fn restriction(
        tags: &[(&str, &str)],
        members: &[(MemberType, i64, &str)],
    ) -> Result<Option<Restriction>, RestrictionSkip> {
        read_restriction(900, tags.iter().copied(), members.iter().copied())
    }

    #[test]
    fn restrictions_are_read_or_refused_with_a_reason() {
        let members = [(W, 101, "from"), (N, 3, "via"), (W, 100, "to")];
        let r = restriction(
            &[("type", "restriction"), ("restriction", "no_left_turn")],
            &members,
        )
        .unwrap()
        .unwrap();
        assert_eq!((r.from_way, r.via_node, r.to_way), (101, 3, 100));
        assert!(!r.is_only());
        let r = restriction(
            &[("type", "restriction"), ("restriction", "only_straight_on")],
            &members,
        )
        .unwrap()
        .unwrap();
        assert!(r.is_only());

        // Not a restriction at all.
        assert_eq!(restriction(&[("type", "route")], &members), Ok(None));

        let skip = |tags: &[(&str, &str)], members: &[(MemberType, i64, &str)]| {
            restriction(tags, members).unwrap_err()
        };
        assert_eq!(
            skip(
                &[
                    ("type", "restriction"),
                    ("restriction:conditional", "no_right_turn @ (07:00-09:00)")
                ],
                &members
            ),
            RestrictionSkip::Conditional
        );
        // An unconditional value with a conditional override is skipped
        // too: storing half of it would be wrong part of the day.
        assert_eq!(
            skip(
                &[
                    ("type", "restriction"),
                    ("restriction", "no_left_turn"),
                    ("restriction:conditional", "none @ (22:00-06:00)")
                ],
                &members
            ),
            RestrictionSkip::Conditional
        );
        assert_eq!(
            skip(
                &[
                    ("type", "restriction"),
                    ("restriction", "no_left_turn"),
                    ("except", "psv;bicycle")
                ],
                &members
            ),
            RestrictionSkip::ModeSpecific
        );
        // An exemption for a vehicle class the graph does not route
        // leaves the restriction whole.
        assert!(restriction(
            &[
                ("type", "restriction"),
                ("restriction", "no_left_turn"),
                ("except", "psv;taxi")
            ],
            &members
        )
        .unwrap()
        .is_some());
        assert_eq!(
            skip(
                &[("type", "restriction"), ("restriction:hgv", "no_left_turn")],
                &members
            ),
            RestrictionSkip::ModeSpecific
        );
        assert_eq!(
            skip(
                &[("type", "restriction"), ("restriction", "no_u_turn")],
                &[(W, 100, "from"), (W, 110, "via"), (W, 100, "to")]
            ),
            RestrictionSkip::ViaWay
        );
        assert_eq!(
            skip(
                &[("type", "restriction"), ("restriction", "no_left_turn")],
                &[(W, 100, "from"), (N, 3, "via")]
            ),
            RestrictionSkip::Malformed
        );
        assert_eq!(
            skip(
                &[("type", "restriction"), ("restriction", "give_way")],
                &members
            ),
            RestrictionSkip::Malformed
        );
    }

    #[test]
    fn a_restriction_joins_the_junctions_either_side_of_via() {
        // Way 100: 1-2-3 (2 is a shape point). Way 101: 8-3. Way 110: 3-4-5
        // with 4 a junction (way 102 ends there).
        let ways: [&[i64]; 4] = [&[1, 2, 3], &[8, 3], &[3, 4, 5], &[4, 9]];
        let t = table(&ways, &[], false);
        let member: HashMap<i64, Vec<i64>> = [(100, ways[0]), (101, ways[1]), (110, ways[2])]
            .into_iter()
            .map(|(id, refs)| (id, refs.to_vec()))
            .collect();
        let r = Restriction {
            id: 900,
            from_way: 101,
            via_node: 3,
            to_way: 100,
            kind: "no_left_turn".into(),
        };
        let row = restriction_row(&r, &member, &t).unwrap();
        assert_eq!(
            row,
            json!({
                "key": "r900", "from": "n8", "to": "n1", "via": "n3",
                "fromWay": "w101", "toWay": "w100", "kind": "no_left_turn",
            })
        );
        // Towards way 110 the next junction is 4, not the far end.
        let r = Restriction {
            id: 901,
            from_way: 100,
            via_node: 3,
            to_way: 110,
            kind: "only_straight_on".into(),
        };
        let row = restriction_row(&r, &member, &t).unwrap();
        assert_eq!((&row["from"], &row["to"]), (&json!("n1"), &json!("n4")));

        // A member way that was not imported.
        let r = Restriction {
            id: 1,
            from_way: 555,
            via_node: 3,
            to_way: 100,
            kind: "no_left_turn".into(),
        };
        assert_eq!(
            restriction_row(&r, &member, &t),
            Err(RestrictionSkip::OutsideNetwork)
        );
        // Via in the middle of the to-way: which arm is meant is unknown.
        let r = Restriction {
            id: 2,
            from_way: 101,
            via_node: 4,
            to_way: 110,
            kind: "no_left_turn".into(),
        };
        assert_eq!(
            restriction_row(&r, &member, &t),
            Err(RestrictionSkip::Ambiguous)
        );
    }
}
