//! `overture-to-graph`'s statements (local; hoisting note as osm-to-graph).

/// Connectors: `(:Connector {key: gersId, loc})`.
pub fn merge_connector() -> &'static str {
    "UNWIND $rows AS row \
     MERGE (n:`Connector` {key: row.key}) \
     SET n.loc = point({longitude: row.lon, latitude: row.lat})"
}

/// Segment nodes with the §3.1 set.
pub fn merge_segment_node() -> &'static str {
    "UNWIND $rows AS row \
     MERGE (n:`Segment` {key: row.key}) \
     SET n.loc = point({longitude: row.lon, latitude: row.lat}), \
         n.geom = row.geom, n.geomType = row.geomType, n.bbox = row.bbox, \
         n.srid = 4326, n.lengthM = row.lengthM, n.sourceSrid = row.sourceSrid, \
         n += row.props"
}

/// `(:Connector)-[:ENDPOINT {at}]->(:Segment)` membership.
pub fn merge_endpoint() -> &'static str {
    "UNWIND $rows AS row \
     MATCH (c:`Connector` {key: row.c}) MATCH (s:`Segment` {key: row.s}) \
     MERGE (c)-[r:`ENDPOINT` {at: row.at}]->(s)"
}

/// The derived routable edge between two connectors.
pub fn merge_routable_segment() -> &'static str {
    "UNWIND $rows AS row \
     MATCH (a:`Connector` {key: row.from}) MATCH (b:`Connector` {key: row.to}) \
     MERGE (a)-[r:`SEGMENT` {key: row.key}]->(b) \
     SET r += row.props"
}

/// Places (the theme runner passes StoredGeometry rows).
pub fn merge_place() -> &'static str {
    "UNWIND $rows AS row \
     MERGE (n:`Place` {key: row.key}) \
     SET n.loc = point({longitude: row.lon, latitude: row.lat}), \
         n.geom = row.geom, n.geomType = row.geomType, n.bbox = row.bbox, \
         n.srid = 4326, n.lengthM = row.lengthM, n.areaM2 = row.areaM2, \
         n.sourceSrid = row.sourceSrid, n += row.props"
}

/// Buildings.
pub fn merge_building() -> &'static str {
    "UNWIND $rows AS row \
     MERGE (n:`Building` {key: row.key}) \
     SET n.loc = point({longitude: row.lon, latitude: row.lat}), \
         n.geom = row.geom, n.geomType = row.geomType, n.bbox = row.bbox, \
         n.srid = 4326, n.areaM2 = row.areaM2, n.perimeterM = row.perimeterM, \
         n.sourceSrid = row.sourceSrid, n += row.props"
}

/// Divisions.
pub fn merge_division() -> &'static str {
    "UNWIND $rows AS row \
     MERGE (n:`Division` {key: row.key}) \
     SET n.loc = point({longitude: row.lon, latitude: row.lat}), \
         n.geom = row.geom, n.geomType = row.geomType, n.bbox = row.bbox, \
         n.srid = 4326, n.areaM2 = row.areaM2, n += row.props"
}

/// `(:Division)-[:PART_OF]->(:Division)`.
pub fn merge_part_of() -> &'static str {
    "UNWIND $rows AS row \
     MATCH (a:`Division` {key: row.a}) MATCH (b:`Division` {key: row.b}) \
     MERGE (a)-[:`PART_OF`]->(b)"
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_derived_graph_statements_merge_on_keys() {
        assert!(merge_routable_segment().contains("MERGE (a)-[r:`SEGMENT` {key: row.key}]->(b)"));
        assert!(merge_endpoint().contains("`ENDPOINT`"));
        assert!(merge_part_of().contains("`PART_OF`"));
    }
}
