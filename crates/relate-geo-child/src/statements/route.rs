//! `geo-route`'s statements: network reads and result writes
//! (`docs/conventions.md`, "Network", "Routing results" and "Transit").
//!
//! Result nodes (`RoutePath`, `Isochrone`) are written with the shared
//! [`super::merge_feature`], so they carry the full geometry convention;
//! this module holds the relationships around them, the reads, and the
//! deletes that make a re-run replace an earlier answer instead of
//! adding beside it.

use crate::ident::ident;

/// The result label of a computed path (`Route` is a GTFS route).
pub const ROUTE_PATH: &str = "RoutePath";
/// The result label of one reachability band.
pub const ISOCHRONE: &str = "Isochrone";

/// The arcs a profile may use, paged on `id(r)`: endpoint keys, length,
/// class, posted limit, geometry, and the custom weight property when one
/// is named. `flag` is the profile's access property (`foot`, `bike`,
/// `car`). An arc that carries none of the three access properties (a
/// user's own graph, or a store written before the network contract) is
/// usable by every profile.
pub fn arcs(
    node_label: &str,
    edge_type: &str,
    flag: &str,
    weight_prop: Option<&str>,
) -> Result<String, relate_geo::Error> {
    arcs_with_turns(node_label, edge_type, flag, weight_prop, false)
}

/// Only request additional arc metadata when the caller will consume it.
pub fn arcs_with_turns(
    node_label: &str,
    edge_type: &str,
    flag: &str,
    weight_prop: Option<&str>,
    turns: bool,
) -> Result<String, relate_geo::Error> {
    let extras = if turns {
        ", r.sourceKey AS sourceKey, r.name AS roadName, coalesce(r.junction,r.osm_junction) AS junctionKind"
    } else {
        ""
    };
    let (n, e, f) = (ident(node_label)?, ident(edge_type)?, ident(flag)?);
    let w = match weight_prop {
        Some(p) => format!(", r.{} AS w", ident(p)?),
        None => String::new(),
    };
    Ok(format!(
        "MATCH (a:{n})-[r:{e}]->(b:{n}) \
         WHERE id(r) > $after \
           AND (r.{f} = true OR (r.`foot` IS NULL AND r.`bike` IS NULL AND r.`car` IS NULL)) \
         RETURN id(r) AS id, a.key AS a, b.key AS b, r.key AS key, r.lengthM AS lengthM, \
                r.class AS class, r.maxspeedKph AS maxspeedKph, r.geom AS geom{extras}{w} \
         ORDER BY id(r) LIMIT $limit"
    ))
}

/// Directional via-node restrictions are a separate relation family.
pub fn turns(node_label: &str) -> Result<String, relate_geo::Error> {
    let n = ident(node_label)?;
    Ok(format!("MATCH (a:{n})-[r:NO_TURN|ONLY_TURN]->(b:{n}) WHERE id(r) > $after \
        RETURN id(r) AS id, type(r) AS rule, a.key AS a, b.key AS b, r.via AS via, \
        r.fromWay AS fromWay, r.toWay AS toWay, r.exceptModes AS exceptModes ORDER BY id(r) LIMIT $limit"))
}

/// How many arcs of `edge_type` join `node_label` nodes at all, and how
/// many of them `flag` admits: what an "empty network" error needs to
/// say why it is empty.
pub fn arc_census(
    node_label: &str,
    edge_type: &str,
    flag: &str,
) -> Result<String, relate_geo::Error> {
    let (n, e, f) = (ident(node_label)?, ident(edge_type)?, ident(flag)?);
    Ok(format!(
        "MATCH (:{n})-[r:{e}]->(:{n}) \
         RETURN count(r) AS arcs, \
                sum(CASE WHEN r.{f} = true \
                           OR (r.`foot` IS NULL AND r.`bike` IS NULL AND r.`car` IS NULL) \
                         THEN 1 ELSE 0 END) AS usable"
    ))
}

/// `(:RoutePath)-[:ROUTE_STEP {seq}]->(:<node label>)`: the path as a
/// traversable sequence. Merged on `seq`, so a path may call at the same
/// node twice (a transit journey can).
pub fn merge_route_step(node_label: &str) -> Result<String, relate_geo::Error> {
    let n = ident(node_label)?;
    Ok(format!(
        "UNWIND $rows AS row \
         MATCH (p:`RoutePath` {{key: row.path}}) MATCH (j:{n} {{key: row.node}}) \
         MERGE (p)-[s:`ROUTE_STEP` {{seq: row.seq}}]->(j)"
    ))
}

/// The same identity as normal steps, with optional outgoing maneuver details.
pub fn merge_maneuver(node_label: &str) -> Result<String, relate_geo::Error> {
    Ok(format!("{} SET s.incoming = row.incoming, s.outgoing = row.outgoing, s.kind = row.kind, \
        s.roadName = row.roadName, s.travelCost = row.travelCost, s.turnCost = row.turnCost, s.unit = row.unit",merge_route_step(node_label)?))
}

/// Remove the steps of the paths in `$keys` before they are rewritten: a
/// re-run whose path changed must not leave the old one's steps behind.
pub fn delete_route_steps() -> &'static str {
    "UNWIND $keys AS k \
     MATCH (p:`RoutePath` {key: k})-[s:`ROUTE_STEP`]->() \
     DELETE s"
}

/// Remove the paths in `$keys` altogether: a pair that had a path on an
/// earlier run and has none now must not keep the old answer.
pub fn delete_route_paths() -> &'static str {
    "UNWIND $keys AS k \
     MATCH (p:`RoutePath` {key: k}) \
     DETACH DELETE p"
}

/// `(:<node label>)-[:REACHABLE {cost, …}]->(:Isochrone)`: each reached
/// junction to the smallest band that contains it.
pub fn merge_reachable(node_label: &str) -> Result<String, relate_geo::Error> {
    let n = ident(node_label)?;
    Ok(format!(
        "UNWIND $rows AS row \
         MATCH (j:{n} {{key: row.node}}) MATCH (i:`Isochrone` {{key: row.iso}}) \
         MERGE (j)-[r:`REACHABLE`]->(i) \
         SET r += row.props"
    ))
}

/// `(:Isochrone)-[:ISOCHRONE_OF]->(origin)`: the feature or junction the
/// band was computed from.
pub fn merge_isochrone_of(origin_label: &str) -> Result<String, relate_geo::Error> {
    let o = ident(origin_label)?;
    Ok(format!(
        "UNWIND $rows AS row \
         MATCH (i:`Isochrone` {{key: row.iso}}) MATCH (o:{o} {{key: row.origin}}) \
         MERGE (i)-[:`ISOCHRONE_OF`]->(o)"
    ))
}

/// Remove the earlier bands of the origins in `$origins` (for one
/// profile and weight) that the new run does not produce: every
/// `Isochrone` of theirs whose key is not in `$keep`, with its
/// relationships.
pub fn delete_stale_isochrones() -> &'static str {
    "MATCH (i:`Isochrone`) \
     WHERE i.originKey IN $origins AND i.profile = $profile AND i.weight = $weight \
       AND NOT i.key IN $keep \
     DETACH DELETE i"
}

/// Remove the `REACHABLE` relationships into the bands of the origins in
/// `$origins` (for one profile and weight) before they are rewritten: a
/// junction may have moved to another band, or out of reach.
pub fn delete_reachable() -> &'static str {
    "MATCH ()-[r:`REACHABLE`]->(i:`Isochrone`) \
     WHERE i.originKey IN $origins AND i.profile = $profile AND i.weight = $weight \
     DELETE r"
}

/// `(feature)-[:NEAREST_NODE {profile, distanceM, …}]->(:<node label>)`,
/// one per feature and profile.
pub fn merge_nearest_node(from_label: &str, node_label: &str) -> Result<String, relate_geo::Error> {
    let (f, n) = (ident(from_label)?, ident(node_label)?);
    Ok(format!(
        "UNWIND $rows AS row \
         MATCH (a:{f} {{key: row.a}}) MATCH (b:{n} {{key: row.b}}) \
         MERGE (a)-[r:`NEAREST_NODE` {{profile: row.profile}}]->(b) \
         SET r += row.props"
    ))
}

/// Remove the `NEAREST_NODE` relationships of the features in `$keys`
/// for `$profile` (and any written before profiles existed) before they
/// are rewritten: a feature that now snaps elsewhere, or no longer snaps,
/// must not keep its old answer.
pub fn delete_nearest_node(
    from_label: &str,
    node_label: &str,
) -> Result<String, relate_geo::Error> {
    let (f, n) = (ident(from_label)?, ident(node_label)?);
    Ok(format!(
        "UNWIND $keys AS k \
         MATCH (a:{f} {{key: k}})-[r:`NEAREST_NODE`]->(:{n}) \
         WHERE r.profile = $profile OR r.profile IS NULL \
         DELETE r"
    ))
}

/// A cost relationship between two features (`NETWORK_DISTANCE`,
/// `NEAREST_FACILITY`): one per pair, profile and weight.
pub fn merge_cost_rel(
    from_label: &str,
    to_label: &str,
    rel_type: &str,
) -> Result<String, relate_geo::Error> {
    let (f, t, r) = (ident(from_label)?, ident(to_label)?, ident(rel_type)?);
    Ok(format!(
        "UNWIND $rows AS row \
         MATCH (a:{f} {{key: row.a}}) MATCH (b:{t} {{key: row.b}}) \
         MERGE (a)-[rel:{r} {{profile: row.profile, weight: row.weight}}]->(b) \
         SET rel += row.props"
    ))
}

/// Remove the cost relationships of the from-features in `$keys` for
/// `$profile` and `$weight` (and any written before results carried
/// them) before they are rewritten.
pub fn delete_cost_rels(
    from_label: &str,
    to_label: &str,
    rel_type: &str,
) -> Result<String, relate_geo::Error> {
    let (f, t, r) = (ident(from_label)?, ident(to_label)?, ident(rel_type)?);
    Ok(format!(
        "UNWIND $keys AS k \
         MATCH (a:{f} {{key: k}})-[rel:{r}]->(:{t}) \
         WHERE (rel.profile = $profile AND rel.weight = $weight) OR rel.profile IS NULL \
         DELETE rel"
    ))
}

/// The timetable for `--mode transit`: every `StopTime`, paged on
/// `id(n)`.
pub fn stop_times() -> &'static str {
    "MATCH (n:`StopTime`) WHERE id(n) > $after \
     RETURN id(n) AS id, n.tripKey AS tripKey, n.stopKey AS stopKey, n.seq AS seq, \
            n.arrivesS AS arrivesS, n.departsS AS departsS \
     ORDER BY id(n) LIMIT $limit"
}

/// The footpaths for `--mode transit`: every `TRANSFER` between stops,
/// paged on `id(r)`.
pub fn transfers() -> &'static str {
    "MATCH (a:`Stop`)-[r:`TRANSFER`]->(b:`Stop`) WHERE id(r) > $after \
     RETURN id(r) AS id, a.key AS a, b.key AS b, r.minTransferS AS minTransferS, \
            r.distanceM AS distanceM \
     ORDER BY id(r) LIMIT $limit"
}

/// Explicit directed, surveyed links. Do not infer an entrance from a point snap.
pub fn access_links() -> &'static str {
    "MATCH (a:AccessPoint)-[r:ACCESS]->(b:AccessPoint) WHERE id(r) > $after \
     RETURN id(r) AS id, a.key AS a, b.key AS b, r.key AS key, r.source AS source, \
        r.lengthM AS lengthM, r.seconds AS seconds, r.stairs AS stairs, r.barrier AS barrier, \
        r.gradePct AS gradePct, r.curbCm AS curbCm, r.widthM AS widthM, r.walk AS walk, \
        r.wheelchair AS wheelchair, r.kind AS kind ORDER BY id(r) LIMIT $limit"
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arcs_filter_on_the_profile_flag_and_page_by_id() {
        let s = arcs("Junction", "SEGMENT", "car", None).unwrap();
        assert!(
            s.contains("MATCH (a:`Junction`)-[r:`SEGMENT`]->(b:`Junction`)"),
            "{s}"
        );
        assert!(s.contains("WHERE id(r) > $after"), "{s}");
        assert!(s.contains("r.`car` = true OR (r.`foot` IS NULL"), "{s}");
        assert!(s.contains("ORDER BY id(r) LIMIT $limit"), "{s}");
        assert!(!s.contains(" AS w"), "{s}");
        let s = arcs("Junction", "SEGMENT", "foot", Some("toll")).unwrap();
        assert!(s.contains("r.`toll` AS w"), "{s}");
    }

    /// F-13: every statement that touches the network takes the node
    /// label; none hard-codes `Junction`.
    #[test]
    fn the_node_label_reaches_every_statement() {
        for s in [
            arcs("Connector", "ROAD", "foot", None).unwrap(),
            arc_census("Connector", "ROAD", "foot").unwrap(),
            merge_route_step("Connector").unwrap(),
            merge_reachable("Connector").unwrap(),
            merge_isochrone_of("Connector").unwrap(),
            merge_nearest_node("Place", "Connector").unwrap(),
            delete_nearest_node("Place", "Connector").unwrap(),
        ] {
            assert!(s.contains(":`Connector`"), "{s}");
            assert!(!s.contains("Junction"), "{s}");
        }
        assert!(arcs("Connector", "ROAD", "foot", None)
            .unwrap()
            .contains("[r:`ROAD`]"));
    }

    #[test]
    fn hostile_identifiers_refuse() {
        assert!(arcs(
            "Junction",
            "SEGMENT",
            "foot",
            Some("lengthM; DETACH DELETE n")
        )
        .is_err());
        assert!(arcs("J` DETACH DELETE n //", "SEGMENT", "foot", None).is_err());
        assert!(arcs("Junction", "SEG MENT", "foot", None).is_err());
        assert!(arc_census("Junction", "SEGMENT", "foot OR true").is_err());
        assert!(merge_route_step("J-1").is_err());
        assert!(merge_reachable("a b").is_err());
        assert!(merge_isochrone_of("Place` DETACH DELETE n //").is_err());
        assert!(merge_nearest_node("Place` DETACH DELETE n //", "Junction").is_err());
        assert!(delete_nearest_node("Place", "J;").is_err());
        assert!(merge_cost_rel("Place", "Place", "NEAREST FACILITY").is_err());
        assert!(delete_cost_rels("Place", "Fa cility", "NEAREST_FACILITY").is_err());
    }

    #[test]
    fn results_merge_on_what_identifies_them() {
        let s = merge_route_step("Stop").unwrap();
        assert!(
            s.contains("MERGE (p)-[s:`ROUTE_STEP` {seq: row.seq}]->(j)"),
            "{s}"
        );
        let s = merge_reachable("Junction").unwrap();
        assert!(s.contains("MATCH (i:`Isochrone` {key: row.iso})"), "{s}");
        assert!(s.contains("MERGE (j)-[r:`REACHABLE`]->(i)"), "{s}");
        let s = merge_nearest_node("Place", "Junction").unwrap();
        assert!(
            s.contains("[r:`NEAREST_NODE` {profile: row.profile}]"),
            "{s}"
        );
        let s = merge_cost_rel("Place", "Facility", "NEAREST_FACILITY").unwrap();
        assert!(
            s.contains("[rel:`NEAREST_FACILITY` {profile: row.profile, weight: row.weight}]"),
            "{s}"
        );
    }

    #[test]
    fn deletes_are_scoped_to_what_is_being_rewritten() {
        let s = delete_stale_isochrones();
        assert!(s.contains("i.originKey IN $origins"), "{s}");
        assert!(
            s.contains("i.profile = $profile AND i.weight = $weight"),
            "{s}"
        );
        assert!(s.contains("NOT i.key IN $keep"), "{s}");
        let s = delete_reachable();
        assert!(s.contains("i.originKey IN $origins"), "{s}");
        assert!(s.ends_with("DELETE r"), "{s}");
        let s = delete_cost_rels("Place", "Facility", "NEAREST_FACILITY").unwrap();
        assert!(
            s.contains("MATCH (a:`Place` {key: k})-[rel:`NEAREST_FACILITY`]->(:`Facility`)"),
            "{s}"
        );
        assert!(
            s.contains("rel.profile = $profile AND rel.weight = $weight"),
            "{s}"
        );
        assert!(delete_route_steps().contains("MATCH (p:`RoutePath` {key: k})"));
        assert!(delete_route_steps().ends_with("DELETE s"));
        assert!(delete_route_paths().ends_with("DETACH DELETE p"));
    }
}
