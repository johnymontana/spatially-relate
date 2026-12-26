//! `osm-to-graph`'s own statements beyond the shared network ones
//! (`statements::network`): places, and turn restrictions.

/// Tagged OSM nodes as `(:Place)`, with the full geometry convention.
/// The label is fixed vocabulary, so no identifier is taken.
pub fn merge_place() -> Result<String, relate_geo::Error> {
    super::merge_feature("Place", false)
}

fn merge_turn(rel_type: &str) -> String {
    format!(
        "UNWIND $rows AS row \
         MATCH (a:`Junction` {{key: row.from}}) MATCH (b:`Junction` {{key: row.to}}) \
         MERGE (a)-[r:`{rel_type}` {{key: row.key}}]->(b) \
         SET r.via = row.via, r.fromWay = row.fromWay, r.toWay = row.toWay, r.kind = row.kind, r.exceptModes = row.exceptModes"
    )
}

/// A prohibited turn (`restriction=no_*`):
/// `(a)-[:NO_TURN {key, via, fromWay, toWay, kind}]->(b)`: arriving at
/// junction `via` from `a` along `fromWay`, one may not leave towards
/// `b` along `toWay`. Merged on the relation's key.
pub fn merge_no_turn() -> String {
    merge_turn("NO_TURN")
}

/// A mandatory turn (`restriction=only_*`): arriving at `via` from `a`
/// along `fromWay`, one must leave towards `b` along `toWay`.
pub fn merge_only_turn() -> String {
    merge_turn("ONLY_TURN")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn places_use_the_feature_statement() {
        let s = merge_place().unwrap();
        assert!(s.contains("MERGE (n:`Place` {key: row.key})"), "{s}");
        assert!(s.contains("n.geomType = row.geomType"), "{s}");
    }

    #[test]
    fn prohibitions_and_mandatory_turns_are_different_types() {
        let no = merge_no_turn();
        assert!(
            no.contains("MERGE (a)-[r:`NO_TURN` {key: row.key}]->(b)"),
            "{no}"
        );
        assert!(no.contains("r.fromWay = row.fromWay"), "{no}");
        let only = merge_only_turn();
        assert!(only.contains("-[r:`ONLY_TURN` {key: row.key}]->"), "{only}");
        assert!(!only.contains("NO_TURN"));
    }
}
