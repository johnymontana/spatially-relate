//! `geo-route`'s statements. Local to the package (the gtfs and osm
//! packages landed templates concurrently); the next refactor hoists all
//! three sets into `relate-geo-child::statements` (AGENTS.md hard rule).

use relate_geo_child::ident;

/// A paged read over relationships (keyed on `id(r)`, the same stability
/// argument as node paging): endpoint keys, weight, and the segment key.
pub fn paged_segments(
    node_label: &str,
    edge_type: &str,
    weight_prop: &str,
) -> Result<String, relate_geo::Error> {
    let (n, e) = (ident(node_label)?, ident(edge_type)?);
    let w = ident(weight_prop)?;
    Ok(format!(
        "MATCH (a:{n})-[r:{e}]->(b:{n}) WHERE id(r) > $after \
         RETURN id(r) AS id, a.key AS a, b.key AS b, r.{w} AS w, r.key AS key \
         ORDER BY id(r) LIMIT $limit"
    ))
}

/// A route result node (§6.6): renderable line plus cost properties.
pub fn merge_route() -> &'static str {
    "UNWIND $rows AS row \
     MERGE (r:`Route` {key: row.key}) \
     SET r.loc = point({longitude: row.lon, latitude: row.lat}), r += row.props"
}

/// `(:Route)-[:ROUTE_STEP {seq}]->(:Junction)` so the path is traversable.
pub fn merge_route_step() -> &'static str {
    "UNWIND $rows AS row \
     MATCH (r:`Route` {key: row.route}) MATCH (j:`Junction` {key: row.node}) \
     MERGE (r)-[s:`ROUTE_STEP` {seq: row.seq}]->(j)"
}

/// An isochrone band polygon.
pub fn merge_isochrone() -> &'static str {
    "UNWIND $rows AS row \
     MERGE (i:`Isochrone` {key: row.key}) \
     SET i.loc = point({longitude: row.lon, latitude: row.lat}), i += row.props"
}

/// `(:Junction)-[:REACHABLE {costS}]->(:Isochrone)` membership edges.
pub fn merge_reachable() -> &'static str {
    "UNWIND $rows AS row \
     MATCH (j:`Junction` {key: row.node}) \
     MERGE (i:`Isochrone` {key: row.iso}) \
     MERGE (j)-[r:`REACHABLE`]->(i) SET r.costS = row.cost"
}

/// A typed key-merge relationship between two labels (snap, matrix,
/// nearest-facility).
pub fn merge_typed_rel(
    from_label: &str,
    to_label: &str,
    rel_type: &str,
) -> Result<String, relate_geo::Error> {
    let (f, t, r) = (ident(from_label)?, ident(to_label)?, ident(rel_type)?);
    Ok(format!(
        "UNWIND $rows AS row \
         MATCH (a:{f} {{key: row.a}}) MATCH (b:{t} {{key: row.b}}) \
         MERGE (a)-[rel:{r}]->(b) \
         SET rel += row.props"
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn segment_reads_page_relationships() {
        let s = paged_segments("Junction", "SEGMENT", "lengthM").unwrap();
        assert!(s.contains("WHERE id(r) > $after"), "{s}");
        assert!(s.contains("ORDER BY id(r) LIMIT $limit"), "{s}");
        assert!(s.contains("r.`lengthM` AS w"), "{s}");
    }

    #[test]
    fn hostile_identifiers_refuse() {
        assert!(paged_segments("Junction", "SEGMENT", "lengthM; DETACH DELETE n").is_err());
        assert!(merge_typed_rel("Place` DETACH DELETE n //", "Junction", "NEAREST_NODE").is_err());
    }
}
