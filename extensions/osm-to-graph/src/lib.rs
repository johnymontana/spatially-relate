//! The `osm-to-graph` extension (plan §6.3). The PBF parse + graph build
//! live in [`build`] (session-free, unit-tested); this module is the MCP
//! half: envelope, schema, windowed writes, run record, summary.

pub mod build;
pub mod cypher;

use build::{build_network, kept_way, poi_tags, NetworkRows, Profile, RawRestriction, RawWay};
use relate_geo::model::StoredGeometry;
use relate_geo_child::{session::RealSession, statements, RunRecord, WriteStatus};
use relate_geo_io::Window;
use serde::Deserialize;
use serde_json::{json, Map, Value};
use std::collections::HashMap;
use std::path::PathBuf;

/// The request envelope (kebab-case flag names verbatim).
#[derive(Debug, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct Envelope {
    #[serde(rename = "FILE", default)]
    pub file: Option<String>,
    #[serde(default)]
    pub bbox: String,
    #[serde(default = "default_network")]
    pub network: String,
    #[serde(default = "default_true")]
    pub simplify: bool,
    #[serde(default)]
    pub pois: bool,
    #[serde(default)]
    pub boundaries: bool,
    #[serde(default = "default_true")]
    pub turn_restrictions: bool,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub max_ways: i64,
    #[serde(default)]
    pub offset: i64,
}

fn default_network() -> String {
    "drive".into()
}
fn default_true() -> bool {
    true
}

pub struct Opts {
    pub file: PathBuf,
    pub network: String,
    pub window: Window,
    pub profile: Profile,
    pub simplify: bool,
    pub pois: bool,
    pub turn_restrictions: bool,
    pub tags: Vec<String>,
    pub max_ways: Option<usize>,
    pub offset: usize,
}

impl Envelope {
    pub fn opts(&self) -> Result<Opts, String> {
        let file = self
            .file
            .as_ref()
            .ok_or("the FILE positional is required (.osm.pbf)")?;
        let file = PathBuf::from(file);
        if !file.is_file() {
            return Err(format!("not a file: {}", file.display()));
        }
        if self.boundaries {
            return Err(
                "--boundaries (admin polygons with PART_OF hierarchies) is deferred: \
                 relation ring assembly lands in a later release"
                    .into(),
            );
        }
        let bbox = if self.bbox.is_empty() {
            None
        } else {
            Some(Window::parse_bbox(&self.bbox)?)
        };
        Ok(Opts {
            network: self.network.clone(),
            file,
            window: Window {
                bbox,
                offset: self.offset.max(0) as usize,
                limit: (self.max_ways > 0).then_some(self.max_ways as usize),
            },
            profile: Profile::parse(&self.network)?,
            simplify: self.simplify,
            pois: self.pois,
            turn_restrictions: self.turn_restrictions,
            tags: self.tags.clone(),
            max_ways: (self.max_ways > 0).then_some(self.max_ways as usize),
            offset: self.offset.max(0) as usize,
        })
    }
}

/// The parsed PBF: kept ways, needed node coordinates, restrictions, POIs.
struct Parsed {
    nodes: HashMap<i64, (f64, f64)>,
    ways: Vec<RawWay>,
    restrictions: Vec<RawRestriction>,
    pois: Vec<build::RawNode>,
    total_kept_ways: usize,
    windowed: bool,
}

/// Two passes over the PBF: ways + relations first (collecting referenced
/// node ids), then node coordinates for exactly those ids (plus POIs).
fn parse_pbf(opts: &Opts) -> Result<Parsed, String> {
    use osmpbf::{Element, ElementReader};
    let reader = ElementReader::from_path(&opts.file)
        .map_err(|e| format!("cannot open {}: {e}", opts.file.display()))?;

    // Pass 1: ways (profile-filtered, windowed) and restrictions.
    let mut ways = Vec::new();
    let mut needed: std::collections::BTreeSet<i64> = std::collections::BTreeSet::new();
    let mut restrictions = Vec::new();
    let mut kept = 0usize;
    let mut skipped_by_window = 0usize;
    reader
        .for_each(|element| {
            match element {
                Element::Way(w) => {
                    let way = RawWay {
                        id: w.id(),
                        refs: w.refs().collect(),
                        tags: w
                            .tags()
                            .map(|(k, v)| (k.to_string(), v.to_string()))
                            .collect(),
                    };
                    if !kept_way(&way, opts.profile) {
                        return;
                    }
                    kept += 1;
                    // The way window pages by kept-way ordinal, so a
                    // resumed run continues exactly (§3.3).
                    if kept - 1 < opts.offset {
                        skipped_by_window += 1;
                        return;
                    }
                    if let Some(max) = opts.max_ways {
                        if ways.len() >= max {
                            skipped_by_window += 1;
                            return;
                        }
                    }
                    for r in &way.refs {
                        needed.insert(*r);
                    }
                    ways.push(way);
                }
                Element::Relation(r) => {
                    if !opts.turn_restrictions {
                        return;
                    }
                    let tags: Vec<(String, String)> = r
                        .tags()
                        .map(|(k, v)| (k.to_string(), v.to_string()))
                        .collect();
                    let is_restriction =
                        tags.iter().any(|(k, v)| k == "type" && v == "restriction");
                    if !is_restriction {
                        return;
                    }
                    let kind = tags
                        .iter()
                        .find(|(k, _)| k == "restriction")
                        .map(|(_, v)| v.clone())
                        .unwrap_or_default();
                    let mut from_way = None;
                    let mut via_node = None;
                    let mut to_way = None;
                    for m in r.members() {
                        let Ok(role) = m.role() else { continue };
                        match (role, m.member_type) {
                            ("from", osmpbf::RelMemberType::Way) => from_way = Some(m.member_id),
                            ("to", osmpbf::RelMemberType::Way) => to_way = Some(m.member_id),
                            ("via", osmpbf::RelMemberType::Node) => via_node = Some(m.member_id),
                            _ => {}
                        }
                    }
                    if let (Some(f), Some(v), Some(t)) = (from_way, via_node, to_way) {
                        restrictions.push(RawRestriction {
                            from_way: f,
                            via_node: v,
                            to_way: t,
                            kind,
                        });
                    }
                }
                _ => {}
            }
        })
        .map_err(|e| format!("cannot parse {}: {e}", opts.file.display()))?;

    // Pass 2: node coordinates for referenced ids, and POIs.
    let reader = ElementReader::from_path(&opts.file)
        .map_err(|e| format!("cannot open {}: {e}", opts.file.display()))?;
    let mut nodes = HashMap::new();
    let mut pois = Vec::new();
    let clip = opts.window.bbox;
    reader
        .for_each(|element| {
            let (id, lon, lat, tags) = match &element {
                Element::Node(n) => (
                    n.id(),
                    n.lon(),
                    n.lat(),
                    n.tags()
                        .map(|(k, v)| (k.to_string(), v.to_string()))
                        .collect::<Vec<_>>(),
                ),
                Element::DenseNode(n) => (
                    n.id(),
                    n.lon(),
                    n.lat(),
                    n.tags()
                        .map(|(k, v)| (k.to_string(), v.to_string()))
                        .collect::<Vec<_>>(),
                ),
                _ => return,
            };
            let in_clip = clip
                .map(|c| {
                    lon >= c.min().x && lon <= c.max().x && lat >= c.min().y && lat <= c.max().y
                })
                .unwrap_or(true);
            if needed.contains(&id) {
                nodes.insert(id, (lon, lat));
            }
            if opts.pois && in_clip {
                let raw = build::RawNode { id, lon, lat, tags };
                if poi_tags(&raw).is_some() {
                    pois.push(raw);
                }
            }
        })
        .map_err(|e| format!("cannot parse {}: {e}", opts.file.display()))?;

    Ok(Parsed {
        nodes,
        ways,
        restrictions,
        pois,
        total_kept_ways: kept,
        windowed: skipped_by_window > 0,
    })
}

/// One import over the session.
pub fn import(mut session: RealSession, envelope: Envelope) -> Result<(), String> {
    let opts = envelope.opts()?;
    let parsed = parse_pbf(&opts)?;

    session
        .ensure_schema(&[
            statements::range_index("Junction").map_err(|e| e.to_string())?,
            statements::point_index("Junction").map_err(|e| e.to_string())?,
            statements::range_index("Place").map_err(|e| e.to_string())?,
            statements::point_index("Place").map_err(|e| e.to_string())?,
        ])
        .map_err(String::from)?;

    let (net, _, _) = build_network(
        &parsed.nodes,
        &parsed.ways,
        &parsed.restrictions,
        &opts.tags,
        opts.simplify,
    );
    let NetworkRows {
        junctions,
        segments,
        restrictions,
        ..
    } = net;

    // Phase 1: junctions (small rows, no geometry).
    let junction_rows = junctions.iter().filter_map(|id| {
        parsed
            .nodes
            .get(id)
            .map(|(lon, lat)| json!({"key": id.to_string(), "lon": lon, "lat": lat}))
    });
    session
        .write_budgeted(cypher::merge_junction(), junction_rows)
        .map_err(String::from)?;

    // Phase 2: segments with geometry (the budget-heavy phase). One-way
    // streets are one edge; two-way streets are two edges sharing a wayId
    // (§6.3).
    let seg_rows: Vec<Value> = segments
        .iter()
        .flat_map(|s| segment_rows(s, &opts))
        .collect();
    let n_segments = seg_rows.len();
    let status = session
        .write_budgeted(cypher::merge_segment(), seg_rows.into_iter())
        .map_err(String::from)?;
    let (written_segments, exhausted) = match status {
        WriteStatus::Done => (n_segments, false),
        WriteStatus::BudgetExhausted { written } => (written, true),
    };

    // Phase 3: turn restrictions.
    let rel_rows = restrictions.iter().map(|(from, to, via, kind)| {
        json!({"from": from.to_string(), "to": to.to_string(), "via": via.to_string(), "kind": kind})
    });
    session
        .write_budgeted(cypher::merge_turn_restriction(), rel_rows)
        .map_err(String::from)?;

    // Phase 4: POIs.
    let mut n_pois = 0usize;
    if opts.pois && !exhausted {
        let poi_rows = parsed.pois.iter().map(|p| {
            n_pois += 1;
            let mut props = Map::new();
            for (k, v) in &p.tags {
                props.insert(k.clone(), Value::String(v.clone()));
            }
            json!({"key": p.id.to_string(), "lon": p.lon, "lat": p.lat, "props": props})
        });
        session
            .write_budgeted(cypher::merge_place(), poi_rows)
            .map_err(String::from)?;
    }

    let next_offset = exhausted.then_some(
        (opts.offset + opts.max_ways.unwrap_or(usize::MAX).min(written_segments)) as i64,
    );
    session
        .record_run(&RunRecord {
            tool: "osm-to-graph",
            source: opts.file.display().to_string(),
            window: format!("network={} offset={}", opts.network, opts.offset),
            next_offset,
            written: written_segments as u64,
        })
        .map_err(String::from)?;

    let mut text = format!(
        "imported {} junctions, {} segments ({} ways kept, {} restrictions, {} POIs) from {}",
        junctions.len(),
        written_segments,
        parsed.total_kept_ways,
        restrictions.len(),
        n_pois,
        opts.file.display()
    );
    if parsed.windowed || exhausted {
        text.push_str(&format!(
            " — windowed; continue with: relate run osm-to-graph {} --network {} --offset {}",
            opts.file.display(),
            opts.network,
            opts.offset + opts.max_ways.unwrap_or(written_segments.max(1))
        ));
    }
    let starters = vec![
        "MATCH (j:Junction) RETURN count(j) AS junctions".into(),
        "MATCH ()-[s:SEGMENT]->() RETURN s.highway AS highway, count(*) AS n, round(sum(s.lengthM)) AS metres ORDER BY metres DESC".into(),
        "MATCH (a:Junction)-[s:SEGMENT]->(b:Junction) RETURN a.key, b.key, round(s.lengthM) AS m LIMIT 25".into(),
    ];
    session
        .report_output(&text, &starters)
        .map_err(String::from)?;
    Ok(())
}

/// One segment's rows: forward, plus reverse for two-way streets. The
/// §3.1 geometry property set rides on the relationship.
fn segment_rows(s: &build::Segment, opts: &Opts) -> Vec<Value> {
    let mut coords: Vec<geo::Coord<f64>> = s
        .coords
        .iter()
        .map(|(lon, lat)| geo::Coord { x: *lon, y: *lat })
        .collect();
    if s.reversed {
        coords.reverse();
    }
    let mut props = Map::new();
    props.insert("wayId".into(), json!(s.way_id));
    props.insert("highway".into(), json!(s.highway));
    if let Some(n) = &s.name {
        props.insert("name".into(), json!(n));
    }
    if let Some(ms) = s.maxspeed_kph {
        props.insert("maxspeedKph".into(), json!(ms));
    }
    props.insert("oneway".into(), json!(s.oneway));
    let mut out = Vec::new();
    let make = |key: String, from: i64, to: i64, coords: &[geo::Coord<f64>]| -> Option<Value> {
        let geom = geo::Geometry::LineString(geo::LineString(coords.to_vec()));
        let stored = StoredGeometry::encode(&geom).ok()?;
        let mut p = props.clone();
        if let Some(m) = stored.length_m {
            p.insert("lengthM".into(), json!(m));
        }
        p.insert("geom".into(), json!(stored.geom));
        p.insert(
            "bbox".into(),
            Value::Array(stored.bbox.iter().map(|v| json!(v)).collect()),
        );
        Some(json!({
            "key": key,
            "from": from.to_string(),
            "to": to.to_string(),
            "props": p,
        }))
    };
    if let Some(r) = make(format!("{}/f", s.key), s.from, s.to, &coords) {
        out.push(r);
    }
    if !s.oneway {
        let mut rev = coords.clone();
        rev.reverse();
        if let Some(r) = make(format!("{}/r", s.key), s.to, s.from, &rev) {
            out.push(r);
        }
    }
    let _ = opts;
    out
}
