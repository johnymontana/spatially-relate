//! Reading the network and the features to route between out of the
//! store, through paged reads.

use geo::Coord;
use relate_geo::network::{ArcInput, Network};
use relate_geo::{wire, wkt_io};
use relate_geo::{Georeference, Space};
use relate_geo_child::{statements, Session};
use serde_json::{json, Value};
use std::collections::BTreeSet;

use crate::{Opts, Street, Weight};

/// One feature read for snapping: its node id (the paging cursor), key
/// and location.
#[derive(Debug, Clone)]
pub struct Place {
    pub id: i64,
    pub key: String,
    pub at: Coord<f64>,
}

/// Decode one paged-read row of a label into a [`Place`]; `Err` carries
/// why the node cannot be used.
pub fn decode_place(row: &Value, label: &str) -> Result<Place, String> {
    let id = row.get("id").and_then(Value::as_i64).unwrap_or(-1);
    let key = row
        .get("key")
        .and_then(Value::as_str)
        .ok_or_else(|| format!("a :{label} node (id {id}) has no key"))?;
    let at = row
        .get("loc")
        .and_then(wire::decode_point)
        .ok_or_else(|| format!(":{label} node '{key}' has no loc"))?;
    Ok(Place {
        id,
        key: key.to_string(),
        at,
    })
}

/// Rows asked for per page of nodes (about 100 bytes a row).
const NODE_PAGE: usize = 32_768;
/// Rows asked for per page of arcs (their `geom` makes them heavier).
const ARC_PAGE: usize = 16_384;

/// Read every row of a statement paged on `$after`/`$limit`.
///
/// The host answers each page by scanning and ordering what is left, so
/// the cost of a full read is the number of pages: pages are as large as
/// one response allows. When a page will not fit, the session halves it,
/// and the smaller size is kept for the pages that follow.
pub fn read_all(
    session: &mut impl Session,
    statement: &str,
    page: usize,
    mut each: impl FnMut(&Value),
) -> Result<(), String> {
    let mut after = -1;
    let mut limit = page;
    loop {
        let (rows, next) = session
            .read_page(statement, after, limit)
            .map_err(String::from)?;
        if next.is_some() && rows.len() < limit {
            limit = rows.len().max(1);
        }
        rows.iter().for_each(&mut each);
        match next {
            Some(a) => after = a,
            None => return Ok(()),
        }
    }
}

/// Read every feature of a label that has a key and a location. Nodes
/// without either are skipped and counted.
pub fn read_places(
    session: &mut impl Session,
    label: &str,
    filter: Option<&str>,
) -> Result<Vec<Place>, String> {
    let stmt = statements::paged_read(label, &["loc"], filter).map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    let mut unusable = Vec::new();
    read_all(session, &stmt, NODE_PAGE, |row| {
        match decode_place(row, label) {
            Ok(p) => out.push(p),
            Err(why) => unusable.push(why),
        }
    })?;
    for why in unusable {
        session.run().skip(why);
    }
    Ok(out)
}

/// An arc's `geom` as coordinates, when it is a line.
fn line_coords(wkt: &str) -> Option<Vec<Coord<f64>>> {
    match wkt_io::parse(wkt).ok()? {
        geo::Geometry::LineString(ls) if ls.0.len() >= 2 => Some(ls.0),
        _ => None,
    }
}

/// Read the whole network the profile may use, costed by the weight.
///
/// Fails, rather than routing on nothing, when no node carries the
/// label, when no arc is usable by the profile, or when no arc carries
/// what the weight needs (F-10: `--weight time` used to read a `time`
/// property, find none and build an edgeless network).
pub fn read_network(session: &mut impl Session, opts: &Opts) -> Result<Street, String> {
    let node_stmt = statements::paged_read(&opts.node_label, &["loc", "frame"], None)
        .map_err(|e| e.to_string())?;
    let mut junctions: Vec<(String, Coord<f64>)> = Vec::new();
    let mut unusable_nodes = 0u64;
    // The frames the junctions are in (`None`: WGS 84). One network is in
    // one space; distances between two would mean nothing.
    let mut frames: BTreeSet<Option<String>> = BTreeSet::new();
    read_all(session, &node_stmt, NODE_PAGE, |row| {
        match decode_place(row, &opts.node_label) {
            Ok(p) => {
                junctions.push((p.key, p.at));
                if frames.len() < 3 {
                    frames.insert(row.get("frame").and_then(Value::as_str).map(str::to_string));
                }
            }
            Err(_) => unusable_nodes += 1,
        }
    })?;
    if frames.len() > 1 {
        let named: Vec<String> = frames
            .iter()
            .map(|f| f.clone().unwrap_or_else(|| "WGS 84".into()))
            .collect();
        return Err(format!(
            ":{} nodes are in more than one space ({}): a network is routed in one. Give each \
             frame's network its own --node-label",
            opts.node_label,
            named.join(", ")
        ));
    }
    let frame = frames.into_iter().next().flatten();
    if junctions.is_empty() {
        return Err(format!(
            "no :{} nodes with a key and a loc found: import a street network first \
             (osm-to-graph or overture-to-graph), or name your own with --node-label",
            opts.node_label
        ));
    }
    if unusable_nodes > 0 {
        session.run().warn(format!(
            "{unusable_nodes} :{} nodes have no key or no loc and are not part of the network",
            opts.node_label
        ));
    }

    let flag = opts.costing.profile.flag();
    let custom = match &opts.costing.weight {
        Weight::Custom(p) => Some(p.as_str()),
        _ => None,
    };
    let arc_stmt = statements::route::arcs_with_turns(
        &opts.node_label,
        &opts.edge_type,
        flag,
        custom,
        opts.turns,
    )
    .map_err(|e| e.to_string())?;
    let mut sources = std::collections::HashMap::new();
    let mut policy = relate_geo::network::turns::Policy::default();
    let mut arcs: Vec<ArcInput> = Vec::new();
    let mut read = 0u64;
    let mut unweighted = 0u64;
    read_all(session, &arc_stmt, ARC_PAGE, |row| {
        read += 1;
        let (Some(a), Some(b)) = (
            row.get("a").and_then(Value::as_str),
            row.get("b").and_then(Value::as_str),
        ) else {
            return;
        };
        let length_m = row.get("lengthM").and_then(Value::as_f64);
        let cost = opts.costing.arc_cost(
            length_m,
            row.get("class").and_then(Value::as_str).unwrap_or(""),
            row.get("maxspeedKph").and_then(Value::as_f64),
            row.get("w").and_then(Value::as_f64),
        );
        let Some(cost) = cost else {
            unweighted += 1;
            return;
        };
        if opts.turns {
            if let Some(key) = row.get("key").and_then(Value::as_str) {
                if let Some(src) = row
                    .get("sourceKey")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                {
                    sources.insert(key.into(), src.into());
                }
                if let Some(name) = row.get("roadName").and_then(Value::as_str) {
                    policy.names.insert(key.into(), name.into());
                }
                if row.get("junctionKind").and_then(Value::as_str) == Some("roundabout") {
                    policy.circles.insert(key.into());
                }
            }
        }
        arcs.push(ArcInput {
            from: a.to_string(),
            to: b.to_string(),
            key: row.get("key").and_then(Value::as_str).map(str::to_string),
            cost,
            length_m: length_m.unwrap_or(f64::NAN),
            geom: row
                .get("geom")
                .and_then(Value::as_str)
                .and_then(line_coords),
        });
    })?;
    let extent = junctions.iter().fold(None, |e: Option<[f64; 4]>, (_, c)| {
        Some(match e {
            None => [c.x, c.y, c.x, c.y],
            Some(e) => [e[0].min(c.x), e[1].min(c.y), e[2].max(c.x), e[3].max(c.y)],
        })
    });
    // A georeferenced frame can tell a longitude and latitude from its
    // own metres (`Street::check_position`).
    let georeference = match &frame {
        Some(key) => session
            .read_rows(statements::frame_georeference(), json!({"key": key}))
            .map_err(String::from)?
            .first()
            .and_then(|r| {
                Some(Georeference::new(
                    r.get("origin").and_then(wire::decode_point)?,
                    r.get("bearingDeg").and_then(Value::as_f64)?,
                ))
            }),
        None => None,
    };
    let mut net = Network::build(junctions, arcs).in_space(if frame.is_some() {
        Space::Planar
    } else {
        Space::Geographic
    });

    let needs = match &opts.costing.weight {
        Weight::Distance | Weight::Time => "a positive `lengthM`".to_string(),
        Weight::Custom(p) => format!("a positive numeric `{p}` property"),
    };
    if net.arc_count() == 0 {
        return Err(empty_network(session, opts, read, unweighted, &needs)?);
    }
    if unweighted > 0 {
        session.run().warn(format!(
            "{unweighted} of {read} :{} arcs have no {} and were left out of the network",
            opts.edge_type,
            needs.trim_start_matches("a ")
        ));
    }
    if net.dropped_arcs() > 0 {
        session.run().warn(format!(
            "{} :{} arcs are self-loops or end at a node without a key or loc and were left out",
            net.dropped_arcs(),
            opts.edge_type
        ));
    }
    if opts.turns {
        crate::turns::compile(session, opts, &mut net, policy, &sources)?;
    }
    let comps = net.components();
    session.run().detail("junctions", net.node_count() as u64);
    session.run().detail("arcs", net.arc_count() as u64);
    session.run().detail("components", comps.count() as u64);
    session.run().detail(
        "largestComponentJunctions",
        comps.sizes[comps.largest as usize] as u64,
    );
    Ok(Street {
        net,
        comps,
        frame,
        georeference,
        extent,
    })
}

/// Refuse a label whose features are not in the network's space: snapping
/// a WGS 84 feature to a network in a local frame (or the reverse) would
/// compare degrees with metres.
pub fn same_space(session: &mut impl Session, label: &str, opts: &Opts) -> Result<(), String> {
    let rows = session
        .read_rows(
            &statements::label_frame(label).map_err(|e| e.to_string())?,
            serde_json::json!({}),
        )
        .map_err(String::from)?;
    let Some(row) = rows.first() else {
        return Ok(());
    };
    let theirs = row.get("frame").and_then(Value::as_str);
    if theirs == opts.frame.as_deref() {
        return Ok(());
    }
    let say = |f: Option<&str>| match f {
        Some(k) => format!("the local frame '{k}'"),
        None => "WGS 84".to_string(),
    };
    Err(format!(
        ":{label} features are in {} and the :{} network is in {}: they cannot be routed together",
        say(theirs),
        opts.node_label,
        say(opts.frame.as_deref())
    ))
}

/// Why the network came out with no arcs, as the error to fail with.
fn empty_network(
    session: &mut impl Session,
    opts: &Opts,
    read: u64,
    unweighted: u64,
    needs: &str,
) -> Result<String, String> {
    let profile = opts.costing.profile;
    if read > 0 && unweighted == read {
        let hint = match &opts.costing.weight {
            Weight::Custom(p) => format!(
                " (--weight takes `distance`, `time`, or the name of a numeric relationship \
                 property; `{p}` is not on any arc)"
            ),
            _ => String::new(),
        };
        return Ok(format!(
            "none of the {read} :{} arcs usable by --profile {} has {needs}{hint}",
            opts.edge_type,
            profile.as_str()
        ));
    }
    if read > 0 {
        return Ok(format!(
            "none of the {read} :{} arcs usable by --profile {} joins two :{} nodes that have a \
             key and a loc",
            opts.edge_type,
            profile.as_str(),
            opts.node_label
        ));
    }
    let census = statements::route::arc_census(&opts.node_label, &opts.edge_type, profile.flag())
        .map_err(|e| e.to_string())?;
    let rows = session
        .read_rows(&census, json!({}))
        .map_err(String::from)?;
    let total = rows
        .first()
        .and_then(|r| r.get("arcs"))
        .and_then(Value::as_i64)
        .unwrap_or(0);
    Ok(if total == 0 {
        format!(
            "no :{} relationships between :{} nodes: import a street network first, or name \
             your own with --edge-type and --node-label",
            opts.edge_type, opts.node_label
        )
    } else {
        format!(
            "none of the {total} :{} arcs allows --profile {} (no arc has `{}` = true)",
            opts.edge_type,
            profile.as_str(),
            profile.flag()
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn places_need_a_key_and_a_loc() {
        let ok = json!({"id": 4, "key": "p1",
                        "loc": {"srid": 4326, "longitude": -122.6, "latitude": 45.5}});
        let p = decode_place(&ok, "Place").unwrap();
        assert_eq!(
            (p.id, p.key.as_str(), p.at.x, p.at.y),
            (4, "p1", -122.6, 45.5)
        );
        let e = decode_place(&json!({"id": 4, "key": "p1", "loc": null}), "Place").unwrap_err();
        assert!(e.contains("'p1' has no loc"), "{e}");
        let e = decode_place(&json!({"id": 9, "key": null}), "Place").unwrap_err();
        assert!(e.contains("id 9") && e.contains("no key"), "{e}");
    }

    #[test]
    fn arc_geometry_must_be_a_line() {
        assert_eq!(line_coords("LINESTRING(0 0,1 1)").unwrap().len(), 2);
        assert!(line_coords("POINT(0 0)").is_none());
        assert!(line_coords("not wkt").is_none());
    }
}
