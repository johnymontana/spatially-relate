//! The street-network statements both network importers share
//! (`docs/conventions.md`, "Network"): junction nodes and `SEGMENT` arcs.
//! Rows come from `relate_geo::arcs::arc_rows` and
//! `StoredGeometry::row`, so OSM and Overture write the same shapes.

use crate::ident::ident;

/// Junction nodes carrying the full geometry convention. `extra_label`
/// adds a second label (Overture writes `:Connector:Junction`).
pub fn merge_junction(extra_label: Option<&str>) -> Result<String, relate_geo::Error> {
    let extra = match extra_label {
        Some(l) => format!("n:{}, ", ident(l)?),
        None => String::new(),
    };
    Ok(format!(
        "UNWIND $rows AS row \
         MERGE (n:`Junction` {{key: row.key}}) \
         SET {extra}n += row.props, n.key = row.key, \
             n.loc = point({{longitude: row.lon, latitude: row.lat}}), \
             n.geom = row.geom, n.geomType = row.geomType, n.bbox = row.bbox, n.srid = 4326"
    ))
}

/// One `SEGMENT` relationship per arc row, merged on its key. The
/// endpoints are matched by key on `node_label`.
pub fn merge_segment(node_label: &str) -> Result<String, relate_geo::Error> {
    let n = ident(node_label)?;
    Ok(format!(
        "UNWIND $rows AS row \
         MATCH (a:{n} {{key: row.from}}) MATCH (b:{n} {{key: row.to}}) \
         MERGE (a)-[r:`SEGMENT` {{key: row.key}}]->(b) \
         SET r += row.props, r.key = row.key"
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn junctions_take_an_optional_second_label() {
        let s = merge_junction(None).unwrap();
        assert!(s.contains("MERGE (n:`Junction` {key: row.key})"), "{s}");
        assert!(s.contains("n.key = row.key"), "{s}");
        let s = merge_junction(Some("Connector")).unwrap();
        assert!(s.contains("SET n:`Connector`, n += row.props"), "{s}");
        assert!(merge_junction(Some("a b")).is_err());
    }

    #[test]
    fn segments_merge_on_their_key() {
        let s = merge_segment("Junction").unwrap();
        assert!(
            s.contains("MERGE (a)-[r:`SEGMENT` {key: row.key}]->(b)"),
            "{s}"
        );
        assert!(merge_segment("J` DETACH DELETE n //").is_err());
    }
}
