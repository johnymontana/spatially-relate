//! `overture-to-graph`'s own statements beyond the shared ones
//! (`statements::merge_feature` for places, buildings and division areas;
//! `statements::network` for connectors and `SEGMENT` arcs): the division
//! hierarchy, and the optional segment feature nodes. Every label and
//! type here is fixed vocabulary, so no identifier is taken.

/// A division from its `type=division` row: `(:Division {key})` with the
/// row's properties and its label point as the geometry — unless the
/// node already carries an area (a polygon written from
/// `type=division_area`, in this run or an earlier one), which a label
/// point never replaces. Rows are `StoredGeometry` rows.
pub fn merge_division_point() -> &'static str {
    "UNWIND $rows AS row \
     MERGE (n:`Division` {key: row.key}) \
     WITH n, row, (n.geomType IS NULL OR n.geomType = 'Point') AS pointed \
     SET n += row.props, n.key = row.key, n.srid = 4326, \
         n.loc = CASE WHEN pointed \
                 THEN point({longitude: row.lon, latitude: row.lat}) ELSE n.loc END, \
         n.geom = CASE WHEN pointed THEN row.geom ELSE n.geom END, \
         n.bbox = CASE WHEN pointed THEN row.bbox ELSE n.bbox END, \
         n.geomType = CASE WHEN pointed THEN row.geomType ELSE n.geomType END"
}

/// A parent the imported data names and does not contain:
/// `(:Division {key, stub: true})`, with the `name` and `subtype` the
/// child's `hierarchies` column gives it. A division that already exists
/// is left exactly as it is.
pub fn merge_division_stub() -> &'static str {
    "UNWIND $rows AS row \
     MERGE (n:`Division` {key: row.key}) \
     ON CREATE SET n.stub = true, n.name = row.name, n.subtype = row.subtype"
}

/// `(child:Division)-[:PART_OF]->(parent:Division)`, one per pair.
pub fn merge_part_of() -> &'static str {
    "UNWIND $rows AS row \
     MATCH (a:`Division` {key: row.a}) MATCH (b:`Division` {key: row.b}) \
     MERGE (a)-[:`PART_OF`]->(b)"
}

/// `--segment-nodes`: `(:Connector)-[:ENDPOINT {at}]->(:Segment)`, the
/// connector's linear reference along the whole segment. Merged on the
/// pair and the reference, so a segment that passes one connector twice
/// keeps both.
pub fn merge_endpoint() -> &'static str {
    "UNWIND $rows AS row \
     MATCH (c:`Junction` {key: row.c}) MATCH (s:`Segment` {key: row.s}) \
     MERGE (c)-[r:`ENDPOINT` {at: row.at}]->(s)"
}

/// Keyset pagination keeps the parent refresh bounded even when parts
/// arrived in previous windows.
pub fn building_parts() -> &'static str {
    "MATCH (p:BuildingPart) WHERE id(p) > $after \
     WITH p ORDER BY id(p) LIMIT $limit \
     OPTIONAL MATCH (b:Building {key: p.buildingId}) \
     OPTIONAL MATCH (p)-[:PART_OF {source: 'overture'}]->(old:Building) \
     RETURN id(p) AS id, p.key AS key, b.key AS parent, old.key AS old ORDER BY id(p)"
}

pub fn link_part() -> &'static str {
    "UNWIND $rows AS row \
     MATCH (p:BuildingPart {key: row.key}) MATCH (b:Building {key: row.parent}) \
     MERGE (p)-[:PART_OF {source: 'overture'}]->(b)"
}

pub fn unlink_part() -> &'static str {
    "UNWIND $rows AS row \
     MATCH (:BuildingPart {key: row.key})-[r:PART_OF {source: 'overture'}]->(:Building {key: row.old}) DELETE r"
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_label_point_never_replaces_an_area() {
        let s = merge_division_point();
        assert!(s.contains("MERGE (n:`Division` {key: row.key})"), "{s}");
        assert!(
            s.contains("(n.geomType IS NULL OR n.geomType = 'Point') AS pointed"),
            "{s}"
        );
        assert!(
            s.contains("n.geom = CASE WHEN pointed THEN row.geom ELSE n.geom END"),
            "{s}"
        );
        // The properties and the key are set whatever the geometry.
        assert!(s.contains("SET n += row.props, n.key = row.key"), "{s}");
    }

    #[test]
    fn a_stub_never_touches_an_existing_division() {
        let s = merge_division_stub();
        assert!(s.contains("ON CREATE SET n.stub = true"), "{s}");
        assert!(!s.contains(" SET n +="), "{s}");
    }

    #[test]
    fn the_hierarchy_and_the_endpoints_match_by_key() {
        let s = merge_part_of();
        assert!(s.contains("MERGE (a)-[:`PART_OF`]->(b)"), "{s}");
        assert!(s.contains("MATCH (b:`Division` {key: row.b})"), "{s}");
        let s = merge_endpoint();
        assert!(s.contains("MATCH (c:`Junction` {key: row.c})"), "{s}");
        assert!(
            s.contains("MERGE (c)-[r:`ENDPOINT` {at: row.at}]->(s)"),
            "{s}"
        );
    }
}
