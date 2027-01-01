//! The Cypher templates (plan §7.1): functions taking validated,
//! backtick-quoted identifiers; values always travel as `$rows`
//! parameters. These are the only statements the packages issue: this
//! module holds the ones several packages share, and each submodule
//! holds one package's own.

pub mod admin;
pub mod columns;
pub mod derived;
pub mod export;
pub mod network;
pub mod osm;
pub mod overture;
pub mod parcels;
pub mod route;
pub mod transit;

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
/// property set, measures, and the caller's extra properties. The
/// convention's own properties are set after `n += row.props`, so a
/// source column can never overwrite the merge key or the geometry (the
/// row builder also renames such columns `src_<name>`). Rows omit
/// absent measures (a missing key reads as null, and `SET n.x = null`
/// removes — harmless under a stable key). `with_h3` adds the
/// `n += row.h3` rider only when the run requested H3 cells, so the
/// common case never evaluates `row.h3`.
pub fn merge_feature(label: &str, with_h3: bool) -> Result<String, relate_geo::Error> {
    merge_feature_labelled(label, &[], with_h3)
}

/// Which of `$keys` name a node of `label` (the attach step's match).
pub fn keys_present(label: &str) -> Result<String, relate_geo::Error> {
    let l = ident(label)?;
    Ok(format!(
        "UNWIND $keys AS k MATCH (n:{l} {{key: k}}) RETURN DISTINCT k AS key"
    ))
}

/// Set a table row's properties on the node it names. Nothing is created:
/// a row whose key matches no node writes nothing. The row builder renames
/// convention names, so a column cannot overwrite the key or the geometry.
pub fn attach_props(label: &str) -> Result<String, relate_geo::Error> {
    let l = ident(label)?;
    Ok(format!(
        "UNWIND $rows AS row MATCH (n:{l} {{key: row.key}}) SET n += row.props"
    ))
}

/// [`merge_feature`] that also sets extra labels on the node (the merge
/// itself stays on the first label and the key).
pub fn merge_feature_labelled(
    label: &str,
    extra_labels: &[&str],
    with_h3: bool,
) -> Result<String, relate_geo::Error> {
    let l = ident(label)?;
    let h3 = if with_h3 { ", n += row.h3" } else { "" };
    let mut extra = String::new();
    for e in extra_labels {
        extra.push_str(&format!("n:{}, ", ident(e)?));
    }
    Ok(format!(
        "UNWIND $rows AS row \
         MERGE (n:{l} {{key: row.key}}) \
         SET {extra}n += row.props, n.key = row.key, \
             n.loc = point({{longitude: row.lon, latitude: row.lat}}), \
             n.geom = row.geom, n.geomType = row.geomType, n.bbox = row.bbox, \
             n.srid = 4326, \
             n.lengthM = row.lengthM, n.areaM2 = row.areaM2, n.perimeterM = row.perimeterM, \
             n.sourceSrid = row.sourceSrid{h3}"
    ))
}

/// [`merge_feature`] for a feature in a local frame (`docs/conventions.md`,
/// "Local frames"): `loc` is a Cartesian point in the frame's metres
/// (`row.lon`/`row.lat` carry its x and y), `frame` names the frame, and
/// there is no `srid`, since the coordinates are not WGS 84.
pub fn merge_framed_feature(label: &str) -> Result<String, relate_geo::Error> {
    let l = ident(label)?;
    Ok(format!(
        "UNWIND $rows AS row \
         MERGE (n:{l} {{key: row.key}}) \
         SET n += row.props, n.key = row.key, \
             n.loc = point({{x: row.lon, y: row.lat}}), \
             n.geom = row.geom, n.geomType = row.geomType, n.bbox = row.bbox, \
             n.frame = row.frame, \
             n.lengthM = row.lengthM, n.areaM2 = row.areaM2, n.perimeterM = row.perimeterM"
    ))
}

/// The frame a label's features are in, from one of them: `frame` is
/// null for WGS 84. A label is in one space throughout, so one node says
/// it for all (no rows: the label is empty).
pub fn label_frame(label: &str) -> Result<String, relate_geo::Error> {
    let l = ident(label)?;
    Ok(format!("MATCH (n:{l}) RETURN n.frame AS frame LIMIT 1"))
}

/// A float as a Cypher literal: always with a decimal point, never in
/// exponent form.
pub(crate) fn num(v: f64) -> String {
    if v.fract() == 0.0 && v.abs() < 1e15 {
        format!("{v:.1}")
    } else {
        format!("{v}")
    }
}

/// The predicate "`var`'s `loc` lies in `[minX, minY, maxX, maxY]`",
/// built from parsed numbers only, so it is safe to splice. `cartesian`
/// reads the box in a local frame's metres (the label's points are
/// Cartesian there); otherwise it is longitude and latitude. Index-backed
/// where the label has a `POINT INDEX`.
pub fn loc_in_bbox(var: &str, [min_x, min_y, max_x, max_y]: [f64; 4], cartesian: bool) -> String {
    if !cartesian && min_x > max_x {
        let east = loc_in_bbox(var, [min_x, min_y, 180., max_y], false);
        let west = loc_in_bbox(var, [-180., min_y, max_x, max_y], false);
        return format!("({east} OR {west})");
    }
    let (x, y) = if cartesian {
        ("x", "y")
    } else {
        ("longitude", "latitude")
    };
    format!(
        "point.withinBBox({var}.loc, point({{{x}: {}, {y}: {}}}), point({{{x}: {}, {y}: {}}}))",
        num(min_x),
        num(min_y),
        num(max_x),
        num(max_y)
    )
}

/// One frame's georeference, when it has one: `origin` (a WGS 84 point)
/// and `bearingDeg`. Binds `$key`; no rows when the frame is not recorded.
pub fn frame_georeference() -> &'static str {
    "MATCH (f:Frame {key: $key}) RETURN f.origin AS origin, f.bearingDeg AS bearingDeg LIMIT 1"
}

/// Record a local frame: `(:Frame {{key}})` with its unit, and its
/// georeference when the caller has one (binds `$key`, `$name`,
/// `$originLon`, `$originLat`, `$bearingDeg`; a null leaves what is stored).
pub fn merge_frame() -> &'static str {
    "MERGE (f:Frame {key: $key}) \
     SET f.unit = 'm', f.name = coalesce(f.name, $name), \
         f.origin = CASE WHEN $originLon IS NULL THEN f.origin \
                    ELSE point({longitude: $originLon, latitude: $originLat}) END, \
         f.bearingDeg = coalesce($bearingDeg, f.bearingDeg)"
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

/// The enrich statement addressed by node id: `row.a` and `row.b` are
/// the `id(n)` values the session read moments earlier, so the host does
/// two direct lookups instead of two index seeks on 36-character keys,
/// and a row is two integers instead of two strings. Ids are only used
/// within the session that read them.
pub fn merge_rel_by_id(
    from_label: &str,
    to_label: &str,
    rel_type: &str,
) -> Result<String, relate_geo::Error> {
    let (f, t, r) = (ident(from_label)?, ident(to_label)?, ident(rel_type)?);
    Ok(format!(
        "UNWIND $rows AS row \
         MATCH (a:{f}) WHERE id(a) = row.a MATCH (b:{t}) WHERE id(b) = row.b \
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

/// A paged read over a label (plan §5 `read_paged`): keyed on `id(n)`,
/// so pages are stable within a run (spike-verified). Column names are
/// quoted identifiers. `extra_where` is a raw predicate over `n`: pass
/// only text built here or checked by [`crate::check_fragment`].
pub fn paged_read(
    label: &str,
    columns: &[&str],
    extra_where: Option<&str>,
) -> Result<String, relate_geo::Error> {
    paged_read_with_membership(label, columns, extra_where, None)
}

/// Like [`paged_read`], but also test membership in another filtered
/// set without filtering out rows. Both predicates follow the same
/// validation rules. A missing property (null) does not pass a WHERE.
pub fn paged_read_with_membership(
    label: &str,
    columns: &[&str],
    extra_where: Option<&str>,
    membership: Option<&str>,
) -> Result<String, relate_geo::Error> {
    let l = ident(label)?;
    let mut cols = String::from("id(n) AS id, n.key AS key");
    if let Some(filter) = membership {
        cols.push_str(&format!(
            ", CASE WHEN ({filter}) THEN true ELSE false END AS eligible"
        ));
    }
    for c in columns {
        let c = ident(c)?;
        cols.push_str(&format!(", n.{c} AS {c}"));
    }
    let w = match extra_where {
        Some(w) => format!("AND ({w})"),
        None => String::new(),
    };
    Ok(format!(
        "MATCH (n:{l}) WHERE id(n) > $after {w} RETURN {cols} ORDER BY id(n) LIMIT $limit"
    ))
}

/// The run-record write: one `GeoImportRun` node per run, keyed by the
/// run id, carrying the whole summary (see `docs/conventions.md`).
pub fn record_run() -> &'static str {
    "UNWIND $rows AS row MERGE (r:`GeoImportRun` {key: row.key}) \
     SET r += row, r.finishedAt = datetime()"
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
        let s = merge_rel_by_id("Parcel", "FloodZone", "INTERSECTS").unwrap();
        assert!(s.contains("MATCH (a:`Parcel`) WHERE id(a) = row.a"), "{s}");
        assert!(paged_read("Parcel", &["geom; DROP"], None).is_err());
    }

    #[test]
    fn a_bbox_predicate_is_in_the_label_s_own_coordinates() {
        assert_eq!(
            loc_in_bbox("n", [-123.0, 45.0, -122.5, 45.6], false),
            "point.withinBBox(n.loc, point({longitude: -123.0, latitude: 45.0}), \
             point({longitude: -122.5, latitude: 45.6}))"
        );
        assert_eq!(
            loc_in_bbox("a", [0.0, 0.0, 56.0, 36.5], true),
            "point.withinBBox(a.loc, point({x: 0.0, y: 0.0}), point({x: 56.0, y: 36.5}))"
        );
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
}
