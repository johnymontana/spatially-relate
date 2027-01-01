//! Statements for `geo-export`. All are reads. Labels and relationship
//! types are quoted identifiers; the bbox predicates are built here from
//! parsed numbers; a `--where` fragment reaches these functions only
//! after [`crate::check_fragment`].
//!
//! The page statements return each node's (or relationship's) whole
//! property map, so the exporter can write every property without knowing
//! the names in advance. They page on `id(..)` like
//! [`super::paged_read`]: bind `$after`/`$limit`, return an `id` column.

use crate::ident::ident;

/// The filters as `AND (..)` riders on the paging `WHERE`.
fn riders(filters: &[&str]) -> String {
    let mut out = String::new();
    for f in filters.iter().filter(|f| !f.trim().is_empty()) {
        out.push_str(&format!(" AND ({f})"));
    }
    out
}

use super::{loc_in_bbox, num};

/// One page of a label: `id` and `props` (the node's property map).
/// `filters` are predicates over `n`.
pub fn node_page(label: &str, filters: &[&str]) -> Result<String, relate_geo::Error> {
    let l = ident(label)?;
    let w = riders(filters);
    Ok(format!(
        "MATCH (n:{l}) WHERE id(n) > $after{w} \
         RETURN id(n) AS id, properties(n) AS props ORDER BY id(n) LIMIT $limit"
    ))
}

/// One page of a relationship type: `id`, `props` (the relationship's
/// property map) and the endpoint keys as `from` and `to`. With
/// `endpoint_locs` the endpoints' `loc` points ride along as `fromLoc`
/// and `toLoc`, for relationships drawn as a straight line. `filters`
/// are predicates over `r` (and the endpoints `a`, `b`).
pub fn rel_page(
    rel_type: &str,
    filters: &[&str],
    endpoint_locs: bool,
) -> Result<String, relate_geo::Error> {
    let r = ident(rel_type)?;
    let w = riders(filters);
    let locs = if endpoint_locs {
        ", a.loc AS fromLoc, b.loc AS toLoc, a.frame AS fromFrame, b.frame AS toFrame"
    } else {
        ""
    };
    Ok(format!(
        "MATCH (a)-[r:{r}]->(b) WHERE id(r) > $after{w} \
         RETURN id(r) AS id, properties(r) AS props, a.key AS `from`, b.key AS `to`{locs} \
         ORDER BY id(r) LIMIT $limit"
    ))
}

/// Every property name the label's (filtered) nodes carry, as `name`:
/// the exact header of a tabular export, known before the rows stream.
pub fn node_property_names(label: &str, filters: &[&str]) -> Result<String, relate_geo::Error> {
    let l = ident(label)?;
    let w = riders(filters);
    Ok(format!(
        "MATCH (n:{l}) WHERE true{w} UNWIND keys(n) AS name RETURN DISTINCT name ORDER BY name"
    ))
}

/// Every property name the (filtered) relationships of a type carry.
pub fn rel_property_names(rel_type: &str, filters: &[&str]) -> Result<String, relate_geo::Error> {
    let r = ident(rel_type)?;
    let w = riders(filters);
    Ok(format!(
        "MATCH (a)-[r:{r}]->(b) WHERE true{w} UNWIND keys(r) AS name \
         RETURN DISTINCT name ORDER BY name"
    ))
}

/// The node `--bbox` predicate: the node's `loc` (its representative
/// point) lies in `[minLon, minLat, maxLon, maxLat]` — or, for a label in
/// a local frame (`cartesian`), in `[minX, minY, maxX, maxY]` metres.
/// Index-backed where the label has a `POINT INDEX`.
pub fn node_in_bbox(bbox: [f64; 4], cartesian: bool) -> String {
    loc_in_bbox("n", bbox, cartesian)
}

/// The space a relationship type's features are in, from one of them: a
/// relationship's own `frame` (a stored route or reach carries one), else
/// its start node's. Null for WGS 84; no rows when there are none.
pub fn rel_frame(rel_type: &str) -> Result<String, relate_geo::Error> {
    let r = ident(rel_type)?;
    Ok(format!(
        "MATCH (a)-[r:{r}]->(b) RETURN coalesce(r.frame, a.frame, b.frame) AS frame LIMIT 1"
    ))
}

/// The relationship `--bbox` predicate: the relationship's own `bbox`
/// property overlaps the box. One that crosses the antimeridian has its
/// west greater than its east, and overlaps on either side of ±180. With `endpoint_locs` a relationship that
/// carries no `bbox` (one drawn as a line between its endpoints) passes
/// when either endpoint's `loc` lies in the box.
pub fn rel_in_bbox(bbox: [f64; 4], endpoint_locs: bool, cartesian: bool) -> String {
    let [min_lon, min_lat, max_lon, max_lat] = bbox;
    let overlaps = format!(
        "((r.bbox[0] <= {east} AND r.bbox[2] >= {west}) OR \
         (r.bbox[0] > r.bbox[2] AND (r.bbox[0] <= {east} OR r.bbox[2] >= {west}))) \
         AND r.bbox[1] <= {north} AND r.bbox[3] >= {south}",
        east = num(max_lon),
        west = num(min_lon),
        north = num(max_lat),
        south = num(min_lat)
    );
    if endpoint_locs {
        format!(
            "({overlaps}) OR (r.bbox IS NULL AND ({} OR {}))",
            loc_in_bbox("a", bbox, cartesian),
            loc_in_bbox("b", bbox, cartesian)
        )
    } else {
        overlaps
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pages_are_keyed_on_id_and_return_the_property_map() {
        let s = node_page("Building", &[]).unwrap();
        assert_eq!(
            s,
            "MATCH (n:`Building`) WHERE id(n) > $after \
             RETURN id(n) AS id, properties(n) AS props ORDER BY id(n) LIMIT $limit"
        );
        let s = node_page("Building", &["n.floors > 10", "", "n.name IS NOT NULL"]).unwrap();
        assert!(
            s.contains("WHERE id(n) > $after AND (n.floors > 10) AND (n.name IS NOT NULL) RETURN"),
            "{s}"
        );
        let s = rel_page("SEGMENT", &["r.car = true"], false).unwrap();
        assert!(s.contains("MATCH (a)-[r:`SEGMENT`]->(b) WHERE id(r) > $after AND (r.car = true)"));
        assert!(s.contains("a.key AS `from`, b.key AS `to` ORDER BY id(r) LIMIT $limit"));
        assert!(!s.contains("fromLoc"));
        let s = rel_page("NEAR", &[], true).unwrap();
        assert!(s.contains("a.loc AS fromLoc, b.loc AS toLoc"), "{s}");
        assert!(
            s.contains("a.frame AS fromFrame, b.frame AS toFrame"),
            "{s}"
        );
    }

    #[test]
    fn identifiers_are_quoted_or_refused() {
        assert!(node_page("B` DETACH DELETE n //", &[]).is_err());
        assert!(rel_page("a b", &[], false).is_err());
        assert!(node_property_names("a;b", &[]).is_err());
        assert!(rel_property_names("a b", &[]).is_err());
    }

    #[test]
    fn property_names_take_the_same_filters() {
        let s = node_property_names("Place", &["n.kind = 'cafe'"]).unwrap();
        assert_eq!(
            s,
            "MATCH (n:`Place`) WHERE true AND (n.kind = 'cafe') UNWIND keys(n) AS name \
             RETURN DISTINCT name ORDER BY name"
        );
        let s = rel_property_names("SEGMENT", &[]).unwrap();
        assert!(s.contains("UNWIND keys(r) AS name"), "{s}");
    }

    #[test]
    fn bbox_predicates_are_built_from_numbers() {
        let s = node_in_bbox([-122.7, 45.0, -122.0, 45.55], false);
        assert_eq!(
            s,
            "point.withinBBox(n.loc, point({longitude: -122.7, latitude: 45.0}), \
             point({longitude: -122.0, latitude: 45.55}))"
        );
        let s = rel_in_bbox([-1.0, -2.0, 3.0, 0.0000001], false, false);
        assert_eq!(
            s,
            "((r.bbox[0] <= 3.0 AND r.bbox[2] >= -1.0) OR (r.bbox[0] > r.bbox[2] AND \
             (r.bbox[0] <= 3.0 OR r.bbox[2] >= -1.0))) AND r.bbox[1] <= 0.0000001 AND r.bbox[3] >= -2.0"
        );
        let s = rel_in_bbox([0.0, 0.0, 1.0, 1.0], true, false);
        assert!(
            s.contains("OR (r.bbox IS NULL AND (point.withinBBox(a.loc"),
            "{s}"
        );
        assert!(s.contains("OR point.withinBBox(b.loc"), "{s}");
        // A label in a local frame is clipped in its own metres.
        assert_eq!(
            node_in_bbox([0.0, 0.0, 56.0, 36.0], true),
            "point.withinBBox(n.loc, point({x: 0.0, y: 0.0}), point({x: 56.0, y: 36.0}))"
        );
        let s = rel_in_bbox([0.0, 0.0, 1.0, 1.0], true, true);
        assert!(
            s.contains("point.withinBBox(a.loc, point({x: 0.0, y: 0.0})"),
            "{s}"
        );
        assert!(rel_frame("LANE")
            .unwrap()
            .contains("coalesce(r.frame, a.frame, b.frame)"));
        assert!(rel_frame("a b").is_err());
    }
}
