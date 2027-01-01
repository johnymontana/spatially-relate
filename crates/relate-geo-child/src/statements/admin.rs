//! Statements for the read-only inspection package (`geo-describe`).
//! All are reads; none takes user text except a label, which is quoted.

use crate::ident::ident;

/// Every label with its node count and how many of its nodes carry the
/// convention's `key`, `loc` and `geom`.
pub fn label_summary() -> &'static str {
    "MATCH (n) UNWIND labels(n) AS label \
     RETURN label, count(*) AS nodes, count(n.key) AS withKey, count(n.loc) AS withLoc, \
            count(n.geom) AS withGeom \
     ORDER BY nodes DESC, label"
}

/// One label's geometry types and extent (from each node's `bbox`, or
/// its `loc` when it has no `bbox`), with the local frame its features
/// are in (null for WGS 84). The extent is in the features' own
/// coordinates: degrees, or a frame's metres. Boxes that cross the
/// antimeridian (west greater than east) are summed up apart from the
/// others, in `crossWest` and `crossEast`.
pub fn label_geometry(label: &str) -> Result<String, relate_geo::Error> {
    let l = ident(label)?;
    Ok(format!(
        "MATCH (n:{l}) WHERE n.loc IS NOT NULL \
         RETURN coalesce(n.geomType, 'Point (loc only)') AS geomType, count(*) AS nodes, \
                n.frame AS frame, \
                min(CASE WHEN n.bbox[0] > n.bbox[2] THEN null \
                    ELSE coalesce(n.bbox[0], n.loc.x) END) AS west, \
                min(coalesce(n.bbox[1], n.loc.y)) AS south, \
                max(CASE WHEN n.bbox[0] > n.bbox[2] THEN null \
                    ELSE coalesce(n.bbox[2], n.loc.x) END) AS east, \
                min(CASE WHEN n.bbox[0] > n.bbox[2] THEN n.bbox[0] END) AS crossWest, \
                max(CASE WHEN n.bbox[0] > n.bbox[2] THEN n.bbox[2] END) AS crossEast, \
                max(coalesce(n.bbox[3], n.loc.y)) AS north \
         ORDER BY nodes DESC"
    ))
}

/// The local frames the store records (`docs/conventions.md`, "Local
/// frames"), with their georeference when they have one.
pub fn frames() -> &'static str {
    "MATCH (f:Frame) \
     RETURN f.key AS key, f.name AS name, f.unit AS unit, f.origin AS origin, \
            f.bearingDeg AS bearingDeg ORDER BY key"
}

/// A sample of one label's property names (from its first nodes).
pub fn label_properties(label: &str) -> Result<String, relate_geo::Error> {
    let l = ident(label)?;
    Ok(format!(
        "MATCH (n:{l}) WITH n LIMIT 200 UNWIND keys(n) AS k \
         RETURN k AS property, count(*) AS present ORDER BY present DESC, property"
    ))
}

/// Relationship types with their endpoint labels and counts.
pub fn relationship_summary() -> &'static str {
    "MATCH (a)-[r]->(b) \
     RETURN labels(a)[0] AS fromLabel, type(r) AS type, labels(b)[0] AS toLabel, count(*) AS relationships \
     ORDER BY relationships DESC, type"
}

/// The most recent run records.
pub fn recent_runs() -> &'static str {
    "MATCH (r:`GeoImportRun`) \
     RETURN r.key AS run, r.tool AS tool, r.toolVersion AS toolVersion, r.status AS status, \
            r.source AS source, r.window AS window, r.written AS written, \
            r.nodesCreated AS nodesCreated, r.relationshipsCreated AS relationshipsCreated, \
            r.skipped AS skipped, r.nextOffset AS nextOffset, r.continuation AS continuation, \
            r.message AS message, r.startedAtMs AS startedAtMs, r.elapsedMs AS elapsedMs \
     ORDER BY r.startedAtMs DESC LIMIT $limit"
}

/// How many run records there are, by status.
pub fn run_statuses() -> &'static str {
    "MATCH (r:`GeoImportRun`) RETURN coalesce(r.status, 'pre-0.2') AS status, count(*) AS runs \
     ORDER BY runs DESC"
}

/// The optional coverage scan returns just the requested properties and
/// the evidence needed to combine opposite directions of a physical piece.
pub fn coverage(
    label: &str,
    relationships: bool,
    fields: &[String],
    inferred: &str,
    weighted: bool,
) -> Result<String, relate_geo::Error> {
    let name = ident(label)?;
    let pattern = if relationships {
        format!("()-[x:{name}]->()")
    } else {
        format!("(x:{name})")
    };
    let mut columns = vec!["id(x) AS id".to_owned()];
    for (i, property) in fields.iter().enumerate() {
        columns.push(format!("x.{} AS f{i}", ident(property)?));
    }
    if !inferred.is_empty() {
        columns.push(format!("x.{} AS inferred", ident(inferred)?));
    }
    if weighted {
        columns.push("x.key AS key, x.sourceKey AS sourceKey, x.lengthM AS lengthM".into());
    }
    if relationships {
        columns.push("x.roadIntervals AS roadIntervals".into());
    }
    Ok(format!(
        "MATCH {pattern} WHERE id(x) > $after RETURN {} ORDER BY id(x) LIMIT $limit",
        columns.join(", ")
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_are_quoted() {
        let s = label_geometry("Building").unwrap();
        assert!(s.contains("MATCH (n:`Building`)"), "{s}");
        assert!(label_geometry("B` DETACH DELETE n //").is_err());
        assert!(label_properties("a b").is_err());
    }
}
