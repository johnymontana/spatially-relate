//! The OSM graph builder (plan §6.3): session-free — the PBF parse
//! produces raw nodes/ways/relations, and [`build_network`] lowers them
//! into junction nodes and simplified segments. The MCP half
//! (`OsmImporter`) only writes rows.

use std::collections::{BTreeMap, BTreeSet, HashMap};

/// A raw OSM node (id + WGS 84 coordinates + tags).
#[derive(Debug, Clone)]
pub struct RawNode {
    pub id: i64,
    pub lon: f64,
    pub lat: f64,
    pub tags: Vec<(String, String)>,
}

/// A raw OSM way.
#[derive(Debug, Clone)]
pub struct RawWay {
    pub id: i64,
    pub refs: Vec<i64>,
    pub tags: Vec<(String, String)>,
}

/// A `type=restriction` relation, lowered to from/via/to ids.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RawRestriction {
    pub from_way: i64,
    pub via_node: i64,
    pub to_way: i64,
    /// `no_left_turn`, `only_straight_on`, …
    pub kind: String,
}

/// The network profiles (`--network`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Profile {
    Drive,
    Walk,
    Bike,
    All,
}

impl Profile {
    pub fn parse(s: &str) -> Result<Self, String> {
        Ok(match s {
            "drive" => Self::Drive,
            "walk" => Self::Walk,
            "bike" => Self::Bike,
            "all" => Self::All,
            other => return Err(format!("invalid --network '{other}' (drive|walk|bike|all)")),
        })
    }
}

fn tags_get<'a>(tags: &'a [(String, String)], key: &str) -> Option<&'a str> {
    tags.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str())
}

/// Whether a way belongs to the profile's network.
pub fn kept_way(way: &RawWay, profile: Profile) -> bool {
    let Some(highway) = tags_get(&way.tags, "highway") else {
        return false;
    };
    if matches!(profile, Profile::All) {
        return true;
    }
    if tags_get(&way.tags, "area") == Some("yes") {
        return false;
    }
    let drive = [
        "motorway",
        "trunk",
        "primary",
        "secondary",
        "tertiary",
        "unclassified",
        "residential",
        "motorway_link",
        "trunk_link",
        "primary_link",
        "secondary_link",
        "tertiary_link",
        "living_street",
        "service",
    ];
    let walk = [
        "footway",
        "path",
        "pedestrian",
        "steps",
        "residential",
        "living_street",
        "service",
        "unclassified",
        "tertiary",
        "secondary",
        "primary",
        "track",
    ];
    let bike = [
        "cycleway",
        "path",
        "residential",
        "living_street",
        "service",
        "unclassified",
        "tertiary",
        "secondary",
        "primary",
        "track",
    ];
    let allowed = match profile {
        Profile::Drive => &drive[..],
        Profile::Walk => &walk[..],
        Profile::Bike => &bike[..],
        Profile::All => unreachable!(),
    };
    if !allowed.contains(&highway) {
        return false;
    }
    // Access tags narrow the profile further.
    match profile {
        Profile::Drive => {
            tags_get(&way.tags, "motor_vehicle") != Some("no")
                && tags_get(&way.tags, "motorcar") != Some("no")
        }
        Profile::Walk => tags_get(&way.tags, "foot") != Some("no"),
        Profile::Bike => {
            tags_get(&way.tags, "bicycle") != Some("no")
                && tags_get(&way.tags, "bicycle") != Some("dismount")
        }
        Profile::All => true,
    }
}

/// Whether a way is one-way for the profile.
pub fn oneway(way: &RawWay, profile: Profile) -> bool {
    match tags_get(&way.tags, "oneway") {
        Some("yes") | Some("true") | Some("1") => return true,
        Some("-1") => return true, // reversed handled at emission
        _ => {}
    }
    if profile == Profile::Drive {
        if let Some(h) = tags_get(&way.tags, "highway") {
            if h == "motorway" || h == "motorway_link" {
                return true;
            }
        }
        if tags_get(&way.tags, "junction") == Some("roundabout") {
            return true;
        }
    }
    false
}

/// `maxspeed` in kph ("50", "50 mph", "30 mph").
pub fn maxspeed_kph(way: &RawWay) -> Option<f64> {
    let raw = tags_get(&way.tags, "maxspeed")?;
    let (num, mph) = match raw.strip_suffix(" mph") {
        Some(n) => (n, true),
        None => (raw, false),
    };
    let v: f64 = num.trim().parse().ok()?;
    Some(if mph { v * 1.609344 } else { v })
}

/// One simplified segment between two junctions, with its full geometry.
#[derive(Debug, Clone)]
pub struct Segment {
    pub key: String,
    pub way_id: i64,
    pub from: i64,
    pub to: i64,
    /// The polyline, from-junction to to-junction (lon/lat).
    pub coords: Vec<(f64, f64)>,
    pub highway: String,
    pub name: Option<String>,
    pub maxspeed_kph: Option<f64>,
    pub oneway: bool,
    pub reversed: bool,
}

/// A POI row: (node id, lon, lat, kept tags).
pub type PoiRow = (i64, f64, f64, Vec<(String, String)>);

/// The built network: junctions and segments.
pub struct NetworkRows {
    /// Junction node ids (also the row keys).
    pub junctions: BTreeSet<i64>,
    pub segments: Vec<Segment>,
    /// `NO_TURN`/`ONLY_TURN` edges between junctions, with the via node id.
    pub restrictions: Vec<(i64, i64, i64, String)>,
    /// POI nodes: (id, lon, lat, kept tags).
    pub pois: Vec<PoiRow>,
}

/// Build the simplified graph: junctions are endpoints and any node
/// shared by two or more kept ways; each way splits at the junctions it
/// passes through, keeping the full polyline geometry per split piece
/// (OSMnx's "split at intersections" half; cross-way degree-2 merging is
/// a documented deferral). `simplify=false` splits at every node (the
/// raw graph).
pub fn build_network(
    nodes: &HashMap<i64, (f64, f64)>,
    ways: &[RawWay],
    restrictions: &[RawRestriction],
    keep_tags: &[String],
    simplify: bool,
) -> (NetworkRows, Vec<PoiRow>, Vec<RawNode>) {
    let _ = keep_tags;
    // Junctions: way endpoints plus nodes referenced by more than one way.
    let mut use_count: BTreeMap<i64, usize> = BTreeMap::new();
    for w in ways {
        for r in &w.refs {
            *use_count.entry(*r).or_default() += 1;
        }
    }
    let mut junctions: BTreeSet<i64> = BTreeSet::new();
    for w in ways {
        if let (Some(f), Some(l)) = (w.refs.first(), w.refs.last()) {
            junctions.insert(*f);
            junctions.insert(*l);
        }
    }
    for (id, n) in &use_count {
        if *n > 1 || !simplify {
            junctions.insert(*id);
        }
    }

    // Segments: split each way at its junctions.
    let mut segments = Vec::new();
    for w in ways {
        let Some(highway) = tags_get(&w.tags, "highway") else {
            continue;
        };
        let ow = oneway(w, Profile::Drive) || oneway(w, Profile::Walk); // conservative: either profile's oneway
        let reversed = tags_get(&w.tags, "oneway") == Some("-1");
        let ms = maxspeed_kph(w);
        let name = tags_get(&w.tags, "name").map(str::to_string);
        let mut piece_start = 0usize;
        let mut piece_idx = 0usize;
        for i in 1..w.refs.len() {
            let at_junction = junctions.contains(&w.refs[i]);
            let last = i == w.refs.len() - 1;
            if at_junction || last {
                let refs = &w.refs[piece_start..=i];
                let coords: Vec<(f64, f64)> =
                    refs.iter().filter_map(|r| nodes.get(r).copied()).collect();
                if coords.len() >= 2 {
                    segments.push(Segment {
                        key: format!("w{}/s{}", w.id, piece_idx),
                        way_id: w.id,
                        from: refs[0],
                        to: refs[refs.len() - 1],
                        coords,
                        highway: highway.to_string(),
                        name: name.clone(),
                        maxspeed_kph: ms,
                        oneway: ow,
                        reversed,
                    });
                    piece_idx += 1;
                }
                piece_start = i;
            }
        }
    }

    // Restrictions: from-way's junction approaching the via node →
    // to-way's junction leaving it.
    let mut rel_rows = Vec::new();
    for r in restrictions {
        let kind = if r.kind.starts_with("only_") {
            "ONLY_TURN"
        } else {
            "NO_TURN"
        };
        let from_j = junction_adjacent_to(ways, &junctions, r.from_way, r.via_node, true);
        let to_j = junction_adjacent_to(ways, &junctions, r.to_way, r.via_node, false);
        if let (Some(f), Some(t)) = (from_j, to_j) {
            rel_rows.push((f, t, r.via_node, kind.to_string()));
        }
    }

    (
        NetworkRows {
            junctions,
            segments,
            restrictions: rel_rows,
            pois: Vec::new(),
        },
        Vec::new(),
        Vec::new(),
    )
}

/// The junction next to `via` on `way`: the nearest junction before `via`
/// (approaching) or after it (leaving).
fn junction_adjacent_to(
    ways: &[RawWay],
    junctions: &BTreeSet<i64>,
    way_id: i64,
    via: i64,
    approaching: bool,
) -> Option<i64> {
    let w = ways.iter().find(|w| w.id == way_id)?;
    let pos = w.refs.iter().position(|r| *r == via)?;
    if approaching {
        // If the way is one-way towards via, the approach junction is the
        // previous one; otherwise both directions are candidates — take
        // the previous, falling back to the next.
        (0..pos)
            .rev()
            .find(|&i| junctions.contains(&w.refs[i]))
            .map(|i| w.refs[i])
            .or_else(|| {
                ((pos + 1)..w.refs.len())
                    .find(|&i| junctions.contains(&w.refs[i]))
                    .map(|i| w.refs[i])
            })
    } else {
        ((pos + 1)..w.refs.len())
            .find(|&i| junctions.contains(&w.refs[i]))
            .map(|i| w.refs[i])
            .or_else(|| {
                (0..pos)
                    .rev()
                    .find(|&i| junctions.contains(&w.refs[i]))
                    .map(|i| w.refs[i])
            })
    }
}

/// A POI tag set: amenity/shop/tourism present.
pub fn poi_tags(node: &RawNode) -> Option<Vec<(String, String)>> {
    let keep: Vec<(String, String)> = node
        .tags
        .iter()
        .filter(|(k, _)| matches!(k.as_str(), "amenity" | "shop" | "tourism" | "name"))
        .cloned()
        .collect();
    let has_poi = node
        .tags
        .iter()
        .any(|(k, _)| matches!(k.as_str(), "amenity" | "shop" | "tourism"));
    has_poi.then_some(keep)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn node(id: i64, lon: f64, lat: f64) -> (i64, (f64, f64)) {
        (id, (lon, lat))
    }

    fn way(id: i64, refs: &[i64], highway: &str) -> RawWay {
        RawWay {
            id,
            refs: refs.to_vec(),
            tags: vec![("highway".into(), highway.into())],
        }
    }

    /// A cross: two ways meeting at node 5; a stub way hanging off node 2.
    fn crossroads() -> (HashMap<i64, (f64, f64)>, Vec<RawWay>) {
        let nodes: HashMap<i64, (f64, f64)> = [
            node(1, -122.678, 45.518),
            node(2, -122.677, 45.518),
            node(3, -122.676, 45.518),
            node(4, -122.677, 45.519),
            node(5, -122.677, 45.5185),
            node(6, -122.6775, 45.5175),
        ]
        .into_iter()
        .collect();
        let ways = vec![
            way(10, &[1, 2, 3], "residential"), // east-west through 2
            way(11, &[4, 5, 2], "residential"), // north into 2 via 5
            way(12, &[2, 6], "service"),        // stub south
        ];
        (nodes, ways)
    }

    #[test]
    fn junctions_are_shared_nodes_and_endpoints() {
        let (nodes, ways) = crossroads();
        let (net, _, _) = build_network(&nodes, &ways, &[], &[], true);
        // Node 2 is shared by all three ways; endpoints are junctions.
        assert!(net.junctions.contains(&2));
        assert!(net.junctions.contains(&1));
        assert!(net.junctions.contains(&3));
        assert!(net.junctions.contains(&4));
        assert!(net.junctions.contains(&6));
        // Node 5 is degree-2 interior → not a junction; its way splits
        // only at junctions, so way 11 stays one segment 4→2 with the
        // geometry through 5.
        assert!(!net.junctions.contains(&5));
        let seg = net.segments.iter().find(|s| s.way_id == 11).unwrap();
        assert_eq!(seg.from, 4);
        assert_eq!(seg.to, 2);
        assert_eq!(seg.coords.len(), 3, "the polyline keeps node 5");
    }

    #[test]
    fn ways_split_at_junctions() {
        let (nodes, ways) = crossroads();
        let (net, _, _) = build_network(&nodes, &ways, &[], &[], true);
        // Way 10 passes through junction 2 → two segments 1→2 and 2→3.
        let w10: Vec<_> = net.segments.iter().filter(|s| s.way_id == 10).collect();
        assert_eq!(w10.len(), 2);
        assert_eq!(w10[0].to, 2);
        assert_eq!(w10[1].from, 2);
    }

    #[test]
    fn profile_filters() {
        let motorway = RawWay {
            id: 1,
            refs: vec![1, 2],
            tags: vec![("highway".into(), "motorway".into())],
        };
        let path = RawWay {
            id: 2,
            refs: vec![1, 2],
            tags: vec![("highway".into(), "path".into())],
        };
        assert!(kept_way(&motorway, Profile::Drive));
        assert!(!kept_way(&motorway, Profile::Walk));
        assert!(!kept_way(&path, Profile::Drive));
        assert!(kept_way(&path, Profile::Walk));
        assert!(kept_way(&path, Profile::All));
        assert!(oneway(&motorway, Profile::Drive));
        let mph = RawWay {
            id: 3,
            refs: vec![1, 2],
            tags: vec![
                ("highway".into(), "residential".into()),
                ("maxspeed".into(), "30 mph".into()),
            ],
        };
        assert_eq!(maxspeed_kph(&mph).unwrap().round() as i64, 48);
    }

    #[test]
    fn restrictions_map_to_junction_pairs() {
        let (nodes, ways) = crossroads();
        // no_left_turn from way 10 via node 2 onto way 12.
        let r = RawRestriction {
            from_way: 10,
            via_node: 2,
            to_way: 12,
            kind: "no_left_turn".into(),
        };
        let (net, _, _) = build_network(&nodes, &ways, &[r], &[], true);
        assert_eq!(net.restrictions.len(), 1);
        let (from, to, via, kind) = &net.restrictions[0];
        assert_eq!(*kind, "NO_TURN");
        assert_eq!(*via, 2);
        assert!(*from != 2 && *to != 2);
        assert_eq!(*to, 6, "way 12 leaves via towards junction 6");
    }
}
