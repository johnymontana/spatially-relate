//! `osm-to-graph`'s statements. Local to the package for now (the gtfs
//! package landed its templates concurrently); the next refactor hoists
//! both sets into `relate-geo-child::statements` (AGENTS.md hard rule).

/// Junction nodes: `(:Junction {key, loc})`.
pub fn merge_junction() -> &'static str {
    "UNWIND $rows AS row \
     MERGE (n:`Junction` {key: row.key}) \
     SET n.loc = point({longitude: row.lon, latitude: row.lat})"
}

/// Segments: the relationship carries the §3.1 geometry set.
pub fn merge_segment() -> &'static str {
    "UNWIND $rows AS row \
     MATCH (a:`Junction` {key: row.from}) MATCH (b:`Junction` {key: row.to}) \
     MERGE (a)-[r:`SEGMENT` {key: row.key}]->(b) \
     SET r += row.props"
}

/// Turn restrictions between junctions.
pub fn merge_turn_restriction() -> &'static str {
    "UNWIND $rows AS row \
     MATCH (a:`Junction` {key: row.from}) MATCH (b:`Junction` {key: row.to}) \
     MERGE (a)-[r:`NO_TURN` {via: row.via}]->(b) \
     SET r.kind = row.kind"
}

/// POI nodes.
pub fn merge_place() -> &'static str {
    "UNWIND $rows AS row \
     MERGE (n:`Place` {key: row.key}) \
     SET n.loc = point({longitude: row.lon, latitude: row.lat}), n += row.props"
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn statements_reference_parameters_only() {
        assert!(merge_segment().contains("MERGE (a)-[r:`SEGMENT` {key: row.key}]->(b)"));
        assert!(merge_turn_restriction().contains("`NO_TURN`"));
    }
}
