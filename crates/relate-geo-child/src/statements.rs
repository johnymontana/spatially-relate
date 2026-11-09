//! The Cypher templates (plan §7.1): functions taking validated,
//! backtick-quoted identifiers; values always travel as `$rows`
//! parameters. These are the only statements the packages issue.

use crate::ident::ident;

/// `CREATE INDEX <label>_key IF NOT EXISTS FOR (n:<Label>) ON (n.key)`.
pub fn range_index(label: &str) -> Result<String, relate_geo::Error> {
    let l = ident(label)?;
    Ok(format!(
        "CREATE INDEX `{label}_key` IF NOT EXISTS FOR (n:{l}) ON (n.key)"
    ))
}

/// `CREATE POINT INDEX <label>_loc IF NOT EXISTS FOR (n:<Label>) ON (n.loc)`.
pub fn point_index(label: &str) -> Result<String, relate_geo::Error> {
    let l = ident(label)?;
    Ok(format!(
        "CREATE POINT INDEX `{label}_loc` IF NOT EXISTS FOR (n:{l}) ON (n.loc)"
    ))
}

/// The import statement (plan §6.1): one `MERGE` per key, the §3.1
/// property set, measures, and the caller's extra properties. Rows omit
/// absent measures (a missing key reads as null, and `SET n.x = null`
/// removes — harmless under a stable key). `with_h3` adds the
/// `n += row.h3` rider only when the run requested H3 cells, so the
/// common case never evaluates `row.h3`.
pub fn merge_feature(label: &str, with_h3: bool) -> Result<String, relate_geo::Error> {
    let l = ident(label)?;
    let h3 = if with_h3 { ", n += row.h3" } else { "" };
    Ok(format!(
        "UNWIND $rows AS row \
         MERGE (n:{l} {{key: row.key}}) \
         SET n += row.props, \
             n.loc = point({{longitude: row.lon, latitude: row.lat}}), \
             n.geom = row.geom, n.geomType = row.geomType, n.bbox = row.bbox, \
             n.srid = 4326, \
             n.lengthM = row.lengthM, n.areaM2 = row.areaM2, n.perimeterM = row.perimeterM, \
             n.sourceSrid = row.sourceSrid{h3}"
    ))
}

/// The enrich statement (plan §6.2): match both endpoints by key, merge
/// the relationship, set measured properties.
pub fn merge_rel(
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

/// The undirected variant: one edge per unordered pair, written
/// low-key → high-key so re-runs merge onto one relationship.
pub fn merge_rel_undirected(
    from_label: &str,
    to_label: &str,
    rel_type: &str,
) -> Result<String, relate_geo::Error> {
    let (f, t, r) = (ident(from_label)?, ident(to_label)?, ident(rel_type)?);
    Ok(format!(
        "UNWIND $rows AS row \
         MATCH (a:{f} {{key: row.lo}}) MATCH (b:{t} {{key: row.hi}}) \
         MERGE (a)-[rel:{r}]->(b) \
         SET rel += row.props"
    ))
}

/// The H3 lattice statement (§6.2 `h3`): one `H3Cell` node per cell, one
/// `IN_CELL` edge per feature, plus `PARENT` edges between resolutions.
pub fn merge_in_cell(label: &str) -> Result<String, relate_geo::Error> {
    let l = ident(label)?;
    Ok(format!(
        "UNWIND $rows AS row \
         MERGE (c:`H3Cell` {{key: row.cell}}) \
         ON CREATE SET c.res = row.res \
         WITH c, row \
         MATCH (n:{l} {{key: row.key}}) \
         MERGE (n)-[r:`IN_CELL`]->(c) \
         SET r.res = row.res"
    ))
}

/// The `ADJACENT` edges between H3 cells (§3.2), written once per pair.
pub fn merge_cell_adjacent() -> &'static str {
    "UNWIND $rows AS row \
     MATCH (a:`H3Cell` {key: row.a}) MATCH (b:`H3Cell` {key: row.b}) \
     MERGE (a)-[:`ADJACENT`]->(b) MERGE (b)-[:`ADJACENT`]->(a)"
}

/// GTFS `(:Stop {key, loc, name})` from stops.txt (§6.5). The labels are
/// the fixed GTFS vocabulary of §3.2, so no identifiers are taken.
pub fn merge_stop() -> &'static str {
    "UNWIND $rows AS row \
     MERGE (n:`Stop` {key: row.key}) \
     SET n.loc = point({longitude: row.lon, latitude: row.lat}), n.name = row.name"
}

/// GTFS `(:Route {key, shortName, longName, type})` from routes.txt (§6.5).
pub fn merge_route() -> &'static str {
    "UNWIND $rows AS row \
     MERGE (n:`Route` {key: row.key}) \
     SET n.shortName = row.shortName, n.longName = row.longName, n.type = row.type"
}

/// GTFS `(:Trip {key, routeKey})` from trips.txt (§6.5).
pub fn merge_trip() -> &'static str {
    "UNWIND $rows AS row \
     MERGE (n:`Trip` {key: row.key}) \
     SET n.routeKey = row.routeKey"
}

/// GTFS `(:Stop)-[:NEXT_STOP {tripKey, seq, departsS, arrivesS}]->(:Stop)`
/// (§6.5): the pair for one trip's consecutive stops merges on
/// `(tripKey, seq)`, so re-runs and windowed continuations are idempotent.
pub fn merge_next_stop() -> &'static str {
    "UNWIND $rows AS row \
     MATCH (a:`Stop` {key: row.a}) MATCH (b:`Stop` {key: row.b}) \
     MERGE (a)-[r:`NEXT_STOP` {tripKey: row.tripKey, seq: row.seq}]->(b) \
     SET r.departsS = row.departsS, r.arrivesS = row.arrivesS"
}

/// GTFS `(:Stop)-[:TRANSFER {distanceM}]->(:Stop)` (§6.5): one edge per
/// unordered pair, written low-key → high-key like
/// [`merge_rel_undirected`].
pub fn merge_transfer() -> &'static str {
    "UNWIND $rows AS row \
     MATCH (a:`Stop` {key: row.lo}) MATCH (b:`Stop` {key: row.hi}) \
     MERGE (a)-[r:`TRANSFER`]->(b) \
     SET r += row.props"
}

/// GTFS `(:Stop)-[:WALK {distanceM}]->(:<junction label>)` (§6.5): the
/// street-graph label is the `--walk-to` flag, quoted like any user
/// identifier.
pub fn merge_walk(junction_label: &str) -> Result<String, relate_geo::Error> {
    let l = ident(junction_label)?;
    Ok(format!(
        "UNWIND $rows AS row \
         MATCH (a:`Stop` {{key: row.a}}) MATCH (b:{l} {{key: row.b}}) \
         MERGE (a)-[r:`WALK`]->(b) \
         SET r += row.props"
    ))
}

/// GTFS `--time-expanded`: `(:StopTime {key: tripKey:seq, departsS,
/// arrivesS})` nodes for exact departures (§6.5).
pub fn merge_stop_time() -> &'static str {
    "UNWIND $rows AS row \
     MERGE (n:`StopTime` {key: row.key}) \
     SET n.departsS = row.departsS, n.arrivesS = row.arrivesS"
}

/// GTFS `--time-expanded`: `(:StopTime)-[:AT]->(:Stop)` (§6.5).
pub fn merge_stop_time_at() -> &'static str {
    "UNWIND $rows AS row \
     MATCH (st:`StopTime` {key: row.key}) MATCH (s:`Stop` {key: row.stop}) \
     MERGE (st)-[:`AT`]->(s)"
}

/// A paged read over a label (plan §5 `read_paged`): keyed on `id(n)`,
/// so pages are stable within a run (spike-verified).
pub fn paged_read(
    label: &str,
    columns: &[&str],
    extra_where: Option<&str>,
) -> Result<String, relate_geo::Error> {
    let l = ident(label)?;
    let mut cols = String::from("id(n) AS id, n.key AS key");
    for c in columns {
        cols.push_str(&format!(", n.`{c}` AS `{c}`"));
    }
    let w = match extra_where {
        Some(w) => format!("AND ({w})"),
        None => String::new(),
    };
    Ok(format!(
        "MATCH (n:{l}) WHERE id(n) > $after {w} RETURN {cols} ORDER BY id(n) LIMIT $limit"
    ))
}

/// The run-record write (§3.3).
pub fn record_run() -> &'static str {
    "UNWIND $rows AS row CREATE (r:`GeoImportRun` {tool: row.tool, source: row.source, \
     window: row.window, written: row.written, finishedAt: datetime()}) \
     SET r.nextOffset = row.nextOffset"
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn statements_quote_identifiers() {
        let s = merge_feature("Building", false).unwrap();
        assert!(s.contains("MERGE (n:`Building` {key: row.key})"), "{s}");
        assert!(s.contains("point({longitude: row.lon, latitude: row.lat})"));
        let s = merge_rel("Parcel", "FloodZone", "INTERSECTS").unwrap();
        assert!(s.contains("MATCH (a:`Parcel` {key: row.a})"), "{s}");
        assert!(s.contains("MERGE (a)-[rel:`INTERSECTS`]->(b)"), "{s}");
    }

    #[test]
    fn hostile_labels_refuse() {
        assert!(merge_feature("F` DETACH DELETE n //", false).is_err());
        assert!(range_index("a b").is_err());
    }

    #[test]
    fn paged_read_pages_by_id() {
        let s = paged_read("Building", &["geom", "bbox"], None).unwrap();
        assert!(s.contains("WHERE id(n) > $after"), "{s}");
        assert!(s.contains("ORDER BY id(n) LIMIT $limit"), "{s}");
        let s = paged_read("Zoning", &["geom"], Some("n.geomType = 'Polygon'")).unwrap();
        assert!(s.contains("AND (n.geomType = 'Polygon')"), "{s}");
    }

    #[test]
    fn gtfs_templates_merge_on_stable_keys() {
        let s = merge_stop();
        assert!(s.contains("MERGE (n:`Stop` {key: row.key})"), "{s}");
        assert!(
            s.contains("point({longitude: row.lon, latitude: row.lat})"),
            "{s}"
        );
        let s = merge_route();
        assert!(s.contains("MERGE (n:`Route` {key: row.key})"), "{s}");
        assert!(s.contains("n.shortName = row.shortName"), "{s}");
        let s = merge_trip();
        assert!(s.contains("MERGE (n:`Trip` {key: row.key})"), "{s}");
        assert!(s.contains("n.routeKey = row.routeKey"), "{s}");
        let s = merge_next_stop();
        assert!(
            s.contains("MERGE (a)-[r:`NEXT_STOP` {tripKey: row.tripKey, seq: row.seq}]->(b)"),
            "{s}"
        );
        assert!(s.contains("r.departsS = row.departsS"), "{s}");
        let s = merge_transfer();
        assert!(s.contains("MATCH (a:`Stop` {key: row.lo})"), "{s}");
        assert!(s.contains("MERGE (a)-[r:`TRANSFER`]->(b)"), "{s}");
        let s = merge_walk("Junction").unwrap();
        assert!(s.contains("MATCH (b:`Junction` {key: row.b})"), "{s}");
        assert!(s.contains("MERGE (a)-[r:`WALK`]->(b)"), "{s}");
        let s = merge_stop_time();
        assert!(s.contains("MERGE (n:`StopTime` {key: row.key})"), "{s}");
        let s = merge_stop_time_at();
        assert!(s.contains("MATCH (st:`StopTime` {key: row.key})"), "{s}");
        assert!(s.contains("MERGE (st)-[:`AT`]->(s)"), "{s}");
    }

    #[test]
    fn gtfs_walk_label_is_quoted() {
        assert!(merge_walk("F` DETACH DELETE n //").is_err());
        assert!(merge_walk("a b").is_err());
        assert!(merge_walk("WayPoint").unwrap().contains(":`WayPoint`"));
    }
}
