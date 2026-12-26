//! The modes that relate a label's features through the network:
//! `snap` (`NEAREST_NODE`), `matrix` (`NETWORK_DISTANCE` to the k
//! nearest others) and `nearest-facility` (`NEAREST_FACILITY`).

use relate_geo::network::{Snap, Snapper};
use relate_geo_child::run::now_ms;
use relate_geo_child::{statements, Session};
use serde_json::{json, Map, Value};

use crate::load::{read_places, Place};
use crate::{exec_keyed, Opts, Outcome, Street, Unsnapped};

/// Snap every place; the unsnapped are tallied, not kept.
fn snap_all(
    session: &mut impl Session,
    street: &Street,
    snapper: &Snapper<'_>,
    places: &[Place],
    unsnapped: &mut Unsnapped,
) -> Vec<(usize, Snap)> {
    let mut out = Vec::with_capacity(places.len());
    for (i, p) in places.iter().enumerate() {
        match snapper.snap(p.at) {
            Some(s) => out.push((i, s)),
            None => unsnapped.add(&p.key),
        }
    }
    if let Some(d) = session.run().details_mut().get_mut("diagnostics") {
        let outside = places
            .iter()
            .filter(|p| crate::diagnostics::outside(street, p.at.x, p.at.y))
            .count();
        d["outsideExtent"] = json!(d["outsideExtent"].as_u64().unwrap_or(0) + outside as u64);
        for (_, s) in &out {
            crate::diagnostics::add_approach(d, s.offset_m + s.along_m)
        }
    }
    out
}

fn keys_of(places: &[Place]) -> Vec<String> {
    places.iter().map(|p| p.key.clone()).collect()
}

fn none_snapped(label: &str, opts: &Opts) -> String {
    format!(
        "no :{label} feature is within {} m of the network{}",
        crate::fmt_num(opts.max_snap_m),
        if opts.any_component {
            ""
        } else {
            "'s largest connected component (pass --any-component to allow islands)"
        }
    )
}

fn profile_param(opts: &Opts) -> Map<String, Value> {
    let mut m = Map::new();
    m.insert("profile".into(), json!(opts.costing.profile.as_str()));
    m
}

fn costing_params(opts: &Opts) -> Map<String, Value> {
    let mut m = profile_param(opts);
    m.insert("weight".into(), json!(opts.costing.weight_name()));
    m
}

/// `--mode snap`: each feature to the nearest place on the network.
///
/// The snap is to the nearest point on an arc's geometry; the
/// relationship goes to the nearer end of that arc. `distanceM` is the
/// offset from the feature to the network, `alongM` the distance from
/// there along the arc to the junction.
pub fn snap(
    session: &mut impl Session,
    opts: &Opts,
    street: &Street,
    label: &str,
) -> Result<Outcome, String> {
    let net = &street.net;
    let places = read_places(session, label, None)?;
    let started = now_ms();
    let snapper = street.snapper(opts);
    let mut unsnapped = Unsnapped::default();
    let snapped = snap_all(session, street, &snapper, &places, &mut unsnapped);
    session
        .run()
        .detail("snapMs", now_ms().saturating_sub(started));
    let profile = opts.costing.profile.as_str();
    let rows: Vec<Value> = snapped
        .iter()
        .map(|(i, s)| {
            let mut props = Map::new();
            props.insert("distanceM".into(), json!(s.offset_m));
            props.insert("alongM".into(), json!(s.along_m));
            if let Some(k) = &net.arc(s.arc).key {
                props.insert("segmentKey".into(), json!(k));
            }
            json!({"a": places[*i].key, "b": net.key(s.node), "profile": profile, "props": props})
        })
        .collect();

    // Every feature considered loses its earlier snap for this profile,
    // including the ones that no longer snap.
    let delete = statements::route::delete_nearest_node(label, &opts.node_label)
        .map_err(|e| e.to_string())?;
    exec_keyed(session, &delete, &keys_of(&places), &profile_param(opts))?;
    let stmt = statements::route::merge_nearest_node(label, &opts.node_label)
        .map_err(|e| e.to_string())?;
    let report = session
        .write("nearest-node", &stmt, rows.into_iter())
        .map_err(String::from)?;
    unsnapped.report(
        session,
        &format!(":{label} features"),
        places.len() as u64,
        opts,
    );
    session.run().detail("features", places.len() as u64);
    let n = &opts.node_label;
    Ok((
        format!(
            "merged {} NEAREST_NODE relationships ({} created) from {} :{label} features to :{n} \
             ({profile} network, within {} m){}",
            report.rows_sent,
            report.counts.relationships_created,
            places.len(),
            crate::fmt_num(opts.max_snap_m),
            if unsnapped.count > 0 {
                format!(", {} not snapped", unsnapped.count)
            } else {
                String::new()
            }
        ),
        vec![format!(
            "MATCH (p:`{label}`)-[r:NEAREST_NODE]->(j:`{n}`) RETURN p.key, j.key, round(r.distanceM) AS m ORDER BY m DESC LIMIT 25"
        )],
    ))
}

/// `--mode matrix`: from each place, the network cost to its `k` nearest
/// other places (never all pairs).
pub fn matrix(
    session: &mut impl Session,
    opts: &Opts,
    street: &Street,
    label: &str,
    k: usize,
) -> Result<Outcome, String> {
    let net = &street.net;
    let places = read_places(session, label, None)?;
    let snapper = street.snapper(opts);
    let mut unsnapped = Unsnapped::default();
    let snapped = snap_all(session, street, &snapper, &places, &mut unsnapped);
    if snapped.is_empty() && !places.is_empty() {
        return Err(none_snapped(label, opts));
    }
    // One search for everyone: the k+1 nearest places from every
    // junction (a place is always its own nearest).
    let targets: Vec<usize> = snapped.iter().map(|(_, s)| s.node).collect();
    let nearest = net.nearest_targets(&targets, k + 1);
    let mut rows = Vec::new();
    for (slot, (i, s)) in snapped.iter().enumerate() {
        let others = nearest[s.node].iter().filter(|(t, _)| *t != slot).take(k);
        for (rank, (t, cost)) in others.enumerate() {
            let mut props = opts.costing.props(*cost);
            props.insert("rank".into(), json!(rank as i64 + 1));
            rows.push(json!({
                "a": places[*i].key,
                "b": places[snapped[*t].0].key,
                "profile": opts.costing.profile.as_str(),
                "weight": opts.costing.weight_name(),
                "props": props,
            }));
        }
    }
    let delete = statements::route::delete_cost_rels(label, label, "NETWORK_DISTANCE")
        .map_err(|e| e.to_string())?;
    exec_keyed(session, &delete, &keys_of(&places), &costing_params(opts))?;
    let stmt = statements::route::merge_cost_rel(label, label, "NETWORK_DISTANCE")
        .map_err(|e| e.to_string())?;
    let report = session
        .write("network-distance", &stmt, rows.into_iter())
        .map_err(String::from)?;
    unsnapped.report(
        session,
        &format!(":{label} features"),
        places.len() as u64,
        opts,
    );
    session.run().detail("features", places.len() as u64);
    session.run().detail("k", k as u64);
    Ok((
        format!(
            "merged {} NETWORK_DISTANCE relationships ({} created) among {} :{label} features \
             (k={k}, {} by {})",
            report.rows_sent,
            report.counts.relationships_created,
            snapped.len(),
            opts.costing.profile.as_str(),
            opts.costing.weight_name()
        ),
        vec![format!(
            "MATCH (a:`{label}`)-[r:NETWORK_DISTANCE]->(b:`{label}`) RETURN a.key, b.key, r.rank, round(r.cost) AS cost, r.unit ORDER BY a.key, r.rank LIMIT 25"
        )],
    ))
}

/// `--mode nearest-facility`: from each place, the `k` facilities that
/// are cheapest to travel *to* (the direction of the relationship
/// written), searched on the reversed graph from the facilities.
pub fn nearest_facility(
    session: &mut impl Session,
    opts: &Opts,
    street: &Street,
    places_label: &str,
    facilities_label: &str,
    k: usize,
) -> Result<Outcome, String> {
    let net = &street.net;
    let places = read_places(session, places_label, None)?;
    let facilities = read_places(session, facilities_label, None)?;
    if facilities.is_empty() {
        return Err(format!(
            "no :{facilities_label} nodes with a key and a loc found"
        ));
    }
    let snapper = street.snapper(opts);
    let mut far_facilities = Unsnapped::default();
    let on_net = snap_all(session, street, &snapper, &facilities, &mut far_facilities);
    if on_net.is_empty() {
        return Err(none_snapped(facilities_label, opts));
    }
    let mut unsnapped = Unsnapped::default();
    let snapped = snap_all(session, street, &snapper, &places, &mut unsnapped);
    let targets: Vec<usize> = on_net.iter().map(|(_, s)| s.node).collect();
    let nearest = net.nearest_targets(&targets, k);
    let mut rows = Vec::new();
    let mut unreachable = 0u64;
    for (i, s) in &snapped {
        let found = &nearest[s.node];
        if found.is_empty() {
            unreachable += 1;
        }
        for (rank, (t, cost)) in found.iter().enumerate() {
            let mut props = opts.costing.props(*cost);
            props.insert("rank".into(), json!(rank as i64 + 1));
            rows.push(json!({
                "a": places[*i].key,
                "b": facilities[on_net[*t].0].key,
                "profile": opts.costing.profile.as_str(),
                "weight": opts.costing.weight_name(),
                "props": props,
            }));
        }
    }
    let delete =
        statements::route::delete_cost_rels(places_label, facilities_label, "NEAREST_FACILITY")
            .map_err(|e| e.to_string())?;
    exec_keyed(session, &delete, &keys_of(&places), &costing_params(opts))?;
    let stmt =
        statements::route::merge_cost_rel(places_label, facilities_label, "NEAREST_FACILITY")
            .map_err(|e| e.to_string())?;
    let report = session
        .write("nearest-facility", &stmt, rows.into_iter())
        .map_err(String::from)?;
    unsnapped.report(
        session,
        &format!(":{places_label} features"),
        places.len() as u64,
        opts,
    );
    if far_facilities.count > 0 {
        session.run().warn(format!(
            "{} of {} :{facilities_label} facilities are off the network and were not candidates \
             (first: {})",
            far_facilities.count,
            facilities.len(),
            far_facilities.first.join(", ")
        ));
    }
    if unreachable > 0 {
        session.run().warn(format!(
            "{unreachable} :{places_label} features cannot reach any :{facilities_label} by {}",
            opts.costing.profile.as_str()
        ));
    }
    session.run().detail("places", places.len() as u64);
    session.run().detail("facilities", on_net.len() as u64);
    session.run().detail("unreachable", unreachable);
    session.run().detail("k", k as u64);
    Ok((
        format!(
            "merged {} NEAREST_FACILITY relationships ({} created) from {} :{places_label} \
             features to {} :{facilities_label} facilities (k={k}, {} by {}, cost from place \
             to facility)",
            report.rows_sent,
            report.counts.relationships_created,
            snapped.len(),
            on_net.len(),
            opts.costing.profile.as_str(),
            opts.costing.weight_name()
        ),
        vec![format!(
            "MATCH (p:`{places_label}`)-[r:NEAREST_FACILITY]->(f:`{facilities_label}`) RETURN p.key, f.key, r.rank, round(r.cost) AS cost, r.unit ORDER BY cost DESC LIMIT 25"
        )],
    ))
}
