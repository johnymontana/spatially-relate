//! The named DE-9IM predicates (plan §5 `predicate`) with a bbox
//! short-circuit, plus the optional relationship measures of §3.2:
//! `overlapAreaM2`, `overlapFraction`, `sharedBoundaryM`.

use geo::{BoundingRect, Coord, Geometry, Line, MultiPolygon, Polygon, Rect, Relate};
use std::str::FromStr;

use crate::error::{Error, Result};
use crate::measure;

/// The predicates `geo-enrich --predicate` accepts (§6.2); `DWithin`,
/// `Knn`, `Delaunay`, `Voronoi` and `H3` are distance/lattice modes, not
/// DE-9IM, and live on the package side.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Predicate {
    Intersects,
    Touches,
    Within,
    Contains,
    Overlaps,
    Crosses,
    Covers,
    Equals,
}

impl Predicate {
    /// The default relationship type (§3.2).
    pub fn default_rel_type(self) -> &'static str {
        match self {
            Self::Intersects => "INTERSECTS",
            Self::Touches => "TOUCHES",
            Self::Within => "WITHIN",
            Self::Contains => "CONTAINS",
            Self::Overlaps => "OVERLAPS",
            Self::Crosses => "CROSSES",
            Self::Covers => "COVERS",
            Self::Equals => "EQUALS",
        }
    }

    /// All spellings, for `--help` text.
    pub const ALL: &'static [&'static str] = &[
        "intersects",
        "touches",
        "within",
        "contains",
        "overlaps",
        "crosses",
        "covers",
        "equals",
    ];
}

impl FromStr for Predicate {
    type Err = Error;
    fn from_str(s: &str) -> Result<Self> {
        Ok(match s {
            "intersects" => Self::Intersects,
            "touches" => Self::Touches,
            "within" => Self::Within,
            "contains" => Self::Contains,
            "overlaps" => Self::Overlaps,
            "crosses" => Self::Crosses,
            "covers" => Self::Covers,
            "equals" => Self::Equals,
            other => {
                return Err(Error::msg(format!(
                    "unknown predicate '{other}' (one of: {})",
                    Self::ALL.join(", ")
                )))
            }
        })
    }
}

/// The bbox of a geometry, `None` for empty geometries.
fn bbox(geom: &Geometry<f64>) -> Option<Rect<f64>> {
    geom.bounding_rect()
}

/// Evaluate `a <pred> b` with a bbox short-circuit. `Within`/`Contains`
/// flip the bbox test direction: `a WITHIN b` needs a's bbox inside b's,
/// `a CONTAINS b` the reverse; the rest need bboxes to intersect.
pub fn eval(pred: Predicate, a: &Geometry<f64>, b: &Geometry<f64>) -> bool {
    let (Some(ba), Some(bb)) = (bbox(a), bbox(b)) else {
        return false;
    };
    let possible = match pred {
        Predicate::Within => rect_contains(&bb, &ba),
        Predicate::Contains => rect_contains(&ba, &bb),
        Predicate::Equals => ba == bb,
        _ => rects_intersect(&ba, &bb),
    };
    if !possible {
        return false;
    }
    let matrix = a.relate(b);
    match pred {
        Predicate::Intersects => matrix.is_intersects(),
        Predicate::Touches => matrix.is_touches(),
        Predicate::Within => matrix.is_within(),
        Predicate::Contains => matrix.is_contains(),
        Predicate::Overlaps => matrix.is_overlaps(),
        Predicate::Crosses => matrix.is_crosses(),
        Predicate::Covers => matrix.is_covers(),
        Predicate::Equals => matrix.is_equal_topo(),
    }
}

fn rects_intersect(a: &Rect<f64>, b: &Rect<f64>) -> bool {
    a.min().x <= b.max().x
        && a.max().x >= b.min().x
        && a.min().y <= b.max().y
        && a.max().y >= b.min().y
}

fn rect_contains(outer: &Rect<f64>, inner: &Rect<f64>) -> bool {
    outer.min().x <= inner.min().x
        && outer.min().y <= inner.min().y
        && outer.max().x >= inner.max().x
        && outer.max().y >= inner.max().y
}

/// The overlap measures of §3.2, computable for polygonal pairs.
pub struct Overlap {
    pub area_m2: Option<f64>,
    /// Overlap area as a fraction of `a`'s area.
    pub fraction: Option<f64>,
    pub shared_boundary_m: Option<f64>,
}

/// Compute the overlap measures between two geometries. Non-polygonal
/// pairs yield `None`s; the caller simply omits the properties.
pub fn overlap(a: &Geometry<f64>, b: &Geometry<f64>) -> Overlap {
    let (pa, pb) = (as_multi_polygon(a), as_multi_polygon(b));
    let (Some(pa), Some(pb)) = (pa, pb) else {
        return Overlap {
            area_m2: None,
            fraction: None,
            shared_boundary_m: None,
        };
    };
    use geo::BooleanOps;
    let inter = pa.intersection(&pb);
    let area: f64 = inter.0.iter().map(measure::geodesic_area_m2).sum();
    let area_a: f64 = pa.0.iter().map(measure::geodesic_area_m2).sum();
    Overlap {
        area_m2: Some(area),
        fraction: (area_a > 0.0).then_some(area / area_a),
        shared_boundary_m: Some(shared_boundary_m(&pa, &pb)),
    }
}

fn as_multi_polygon(g: &Geometry<f64>) -> Option<MultiPolygon<f64>> {
    match g {
        Geometry::Polygon(p) => Some(MultiPolygon(vec![p.clone()])),
        Geometry::MultiPolygon(mp) => Some(mp.clone()),
        Geometry::Rect(r) => Some(MultiPolygon(vec![r.to_polygon()])),
        Geometry::Triangle(t) => Some(MultiPolygon(vec![t.to_polygon()])),
        _ => None,
    }
}

/// The length of boundary two polygons share: collinear overlapping
/// segments of their rings. Exact for boundaries that share vertices (the
/// administrative-boundary case this measure exists for); other partial
/// overlaps are approximated by segment intersection length.
fn shared_boundary_m(a: &MultiPolygon<f64>, b: &MultiPolygon<f64>) -> f64 {
    fn rings(mp: &MultiPolygon<f64>) -> Vec<&geo::LineString<f64>> {
        mp.0.iter()
            .flat_map(|p: &Polygon<f64>| std::iter::once(p.exterior()).chain(p.interiors().iter()))
            .collect()
    }
    let mut total = 0.0;
    for ra in rings(a) {
        for rb in rings(b) {
            for sa in ra.lines() {
                let ba = segment_bbox(&sa);
                for sb in rb.lines() {
                    if !rects_intersect(&ba, &segment_bbox(&sb)) {
                        continue;
                    }
                    total += segment_overlap_m(&sa, &sb);
                }
            }
        }
    }
    total
}

fn segment_bbox(l: &Line<f64>) -> Rect<f64> {
    Rect::new(
        Coord {
            x: l.start.x.min(l.end.x),
            y: l.start.y.min(l.end.y),
        },
        Coord {
            x: l.start.x.max(l.end.x),
            y: l.start.y.max(l.end.y),
        },
    )
}

/// Length in metres of the overlap of two segments: non-zero only when
/// collinear, in which case it is the shared interval's geodesic length.
fn segment_overlap_m(a: &Line<f64>, b: &Line<f64>) -> f64 {
    let da = (a.end.x - a.start.x, a.end.y - a.start.y);
    let db = (b.end.x - b.start.x, b.end.y - b.start.y);
    let cross = da.0 * db.1 - da.1 * db.0;
    let len_a = (da.0 * da.0 + da.1 * da.1).sqrt();
    if len_a == 0.0 {
        return 0.0;
    }
    // Collinearity: parallel, and b's start lies on a's line.
    let rel = (b.start.x - a.start.x, b.start.y - a.start.y);
    let off = da.0 * rel.1 - da.1 * rel.0;
    let scale = len_a * (db.0 * db.0 + db.1 * db.1).sqrt().max(len_a);
    if cross.abs() > 1e-12 * scale.max(1.0) || off.abs() > 1e-9 * len_a.max(1.0) {
        return 0.0;
    }
    // Project b's endpoints onto a's parameter interval [0, 1]; the shared
    // interval of [0,1] and [t1,t2] is the overlap.
    let t = |p: Coord<f64>| ((p.x - a.start.x) * da.0 + (p.y - a.start.y) * da.1) / (len_a * len_a);
    let (t1, t2) = (t(b.start), t(b.end));
    let lo = t1.min(t2).max(0.0);
    let hi = t1.max(t2).min(1.0);
    if hi <= lo {
        return 0.0;
    }
    let p1 = a.start + (a.end - a.start) * lo;
    let p2 = a.start + (a.end - a.start) * hi;
    measure::geodesic_distance_m(p1, p2)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wkt_io::parse;

    fn g(wkt: &str) -> Geometry<f64> {
        parse(wkt).unwrap()
    }

    #[test]
    fn touching_squares() {
        let a = g("POLYGON((0 0,1 0,1 1,0 1,0 0))");
        let b = g("POLYGON((1 0,2 0,2 1,1 1,1 0))");
        assert!(eval(Predicate::Touches, &a, &b));
        assert!(eval(Predicate::Intersects, &a, &b));
        assert!(!eval(Predicate::Overlaps, &a, &b));
        assert!(!eval(Predicate::Within, &a, &b));
        let o = overlap(&a, &b);
        assert_eq!(o.area_m2.unwrap(), 0.0);
        // One degree of shared edge at the equator ≈ 111 km.
        let shared = o.shared_boundary_m.unwrap();
        assert!((shared - 110_574.0).abs() / shared < 0.01, "{shared}");
    }

    #[test]
    fn containment_direction() {
        let outer = g("POLYGON((0 0,10 0,10 10,0 10,0 0))");
        let inner = g("POLYGON((2 2,4 2,4 4,2 4,2 2))");
        assert!(eval(Predicate::Contains, &outer, &inner));
        assert!(eval(Predicate::Within, &inner, &outer));
        assert!(!eval(Predicate::Within, &outer, &inner));
        // DE-9IM within admits full containment including identical
        // geometries (interiors intersect); the interesting contrast is a
        // polygon sharing only a boundary point, which is NOT within.
        let flush = g("POLYGON((0 0,10 0,10 10,0 10,0 0))");
        assert!(eval(Predicate::Within, &flush, &outer));
        assert!(eval(Predicate::Covers, &outer, &flush));
        let corner = g("POLYGON((10 10,11 10,11 11,10 11,10 10))");
        assert!(eval(Predicate::Touches, &corner, &outer));
        assert!(!eval(Predicate::Within, &corner, &outer));
        let o = overlap(&outer, &inner);
        let frac = o.fraction.unwrap();
        assert!((frac - 0.04).abs() < 0.005, "{frac}");
    }

    #[test]
    fn disjoint_is_fast() {
        let a = g("POLYGON((0 0,1 0,1 1,0 1,0 0))");
        let b = g("POINT(5 5)");
        assert!(!eval(Predicate::Intersects, &a, &b));
    }

    #[test]
    fn crossing_lines() {
        let a = g("LINESTRING(0 0,2 2)");
        let b = g("LINESTRING(0 2,2 0)");
        assert!(eval(Predicate::Crosses, &a, &b));
        assert!(eval(Predicate::Intersects, &a, &b));
    }

    #[test]
    fn equal_geometries() {
        let a = g("POLYGON((0 0,1 0,1 1,0 1,0 0))");
        let b = g("POLYGON((0 0,0 1,1 1,1 0,0 0))");
        assert!(eval(Predicate::Equals, &a, &b));
    }

    #[test]
    fn predicate_spellings() {
        assert_eq!(
            Predicate::from_str("touches").unwrap().default_rel_type(),
            "TOUCHES"
        );
        assert!(Predicate::from_str("nope").is_err());
    }
}
