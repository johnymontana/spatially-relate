//! The named DE-9IM predicates (plan §5 `predicate`) with a bbox
//! short-circuit, plus the optional relationship measures of §3.2:
//! `overlapAreaM2`, `overlapFraction`, `sharedBoundaryM`.

use geo::{BoundingRect, Coord, Geometry, Line, MultiPolygon, Polygon, Rect, Relate};
use std::str::FromStr;

use crate::error::{Error, Result};
use crate::simplify::LocalFrame;
use crate::space::Space;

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
    CoveredBy,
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
            Self::CoveredBy => "COVERED_BY",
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
        "coveredBy",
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
            "coveredBy" => Self::CoveredBy,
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
        Predicate::Within | Predicate::CoveredBy => rect_contains(&bb, &ba),
        Predicate::Contains | Predicate::Covers => rect_contains(&ba, &bb),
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
        Predicate::CoveredBy => matrix.is_coveredby(),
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

/// The default tolerance, in metres, within which two boundaries count
/// as the same line for `sharedBoundaryM` (and for tolerant `touches`).
/// Stored coordinates are rounded to 7 decimals (about a centimetre), so
/// two datasets digitised from one boundary differ by up to that; five
/// centimetres absorbs it without joining walls that are merely close.
pub const DEFAULT_TOLERANCE_M: f64 = 0.05;

/// Whether the predicate is symmetric: `a P b` exactly when `b P a`. A
/// self-join evaluates a symmetric predicate once per unordered pair; an
/// asymmetric one (`within`, `contains`, `covers`, `coveredBy`) must be evaluated in
/// both orders and written in the direction that holds.
pub fn is_symmetric(pred: Predicate) -> bool {
    !matches!(
        pred,
        Predicate::Within | Predicate::Contains | Predicate::Covers | Predicate::CoveredBy
    )
}

/// `touches` with a tolerance: exact DE-9IM first; failing that, two
/// polygons touch when their boundaries run within `tol_m` of each other
/// and whatever overlap they have is a sliver no wider than `tol_m`.
/// This is what makes adjacency robust between independently rounded or
/// independently digitised layers. Non-polygonal pairs are exact.
pub fn touches_within(a: &Geometry<f64>, b: &Geometry<f64>, tol_m: f64) -> bool {
    touches_within_in(a, b, tol_m, Space::Geographic)
}

/// [`touches_within`] in `space`: a local frame's coordinates are metres
/// already and are compared as they are.
pub fn touches_within_in(a: &Geometry<f64>, b: &Geometry<f64>, tol_m: f64, space: Space) -> bool {
    if eval(Predicate::Touches, a, b) {
        return true;
    }
    if tol_m <= 0.0 {
        return false;
    }
    let (Some(pa), Some(pb)) = (as_multi_polygon(a), as_multi_polygon(b)) else {
        return false;
    };
    let Some((ma, mb)) = metric_pair(a, b, &pa, &pb, space) else {
        return false;
    };
    use geo::{Area, BooleanOps, Distance, Euclidean};
    let near =
        shared_boundary_metric(&ma, &mb, tol_m) > 0.0 || Euclidean.distance(&ma, &mb) <= tol_m;
    if !near {
        return false;
    }
    let overlap = ma.intersection(&mb).unsigned_area();
    let reach = perimeter_metric(&ma).min(perimeter_metric(&mb));
    overlap <= tol_m * reach
}

/// The overlap measures of §3.2, computable for polygonal pairs.
pub struct Overlap {
    pub area_m2: Option<f64>,
    /// Overlap area as a fraction of `a`'s area.
    pub fraction: Option<f64>,
    pub shared_boundary_m: Option<f64>,
}

/// Compute the overlap measures between two geometries with the default
/// boundary tolerance. Non-polygonal pairs yield `None`s; the caller
/// simply omits the properties.
pub fn overlap(a: &Geometry<f64>, b: &Geometry<f64>) -> Overlap {
    overlap_with(a, b, DEFAULT_TOLERANCE_M)
}

/// [`overlap`] with an explicit boundary tolerance in metres.
pub fn overlap_with(a: &Geometry<f64>, b: &Geometry<f64>, tol_m: f64) -> Overlap {
    overlap_in(a, b, tol_m, Space::Geographic)
}

/// [`overlap_with`] in `space`: geodesic areas in WGS 84, the plane's
/// own in a local frame.
pub fn overlap_in(a: &Geometry<f64>, b: &Geometry<f64>, tol_m: f64, space: Space) -> Overlap {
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
    let area: f64 = inter.0.iter().map(|p| space.area_m2(p)).sum();
    let area_a: f64 = pa.0.iter().map(|p| space.area_m2(p)).sum();
    let shared = metric_pair(a, b, &pa, &pb, space)
        .map(|(ma, mb)| shared_boundary_metric(&ma, &mb, tol_m.max(0.0)));
    Overlap {
        area_m2: Some(area),
        fraction: (area_a > 0.0).then_some(area / area_a),
        shared_boundary_m: shared,
    }
}

pub(crate) fn as_multi_polygon(g: &Geometry<f64>) -> Option<MultiPolygon<f64>> {
    match g {
        Geometry::Polygon(p) => Some(MultiPolygon(vec![p.clone()])),
        Geometry::MultiPolygon(mp) => Some(mp.clone()),
        Geometry::Rect(r) => Some(MultiPolygon(vec![r.to_polygon()])),
        Geometry::Triangle(t) => Some(MultiPolygon(vec![t.to_polygon()])),
        _ => None,
    }
}

/// A pair of polygon sets in metres on one plane: projected to a local
/// metric frame centred between them, or — in a local frame — as they
/// are. `None` when either is empty.
fn metric_pair(
    a: &Geometry<f64>,
    b: &Geometry<f64>,
    pa: &MultiPolygon<f64>,
    pb: &MultiPolygon<f64>,
    space: Space,
) -> Option<(MultiPolygon<f64>, MultiPolygon<f64>)> {
    match space {
        Space::Geographic => {
            let frame = pair_frame(a, b)?;
            Some((to_metric(pa, &frame), to_metric(pb, &frame)))
        }
        Space::Planar => {
            bbox(a)?;
            bbox(b)?;
            Some((pa.clone(), pb.clone()))
        }
    }
}

/// One local metric frame for a pair, centred between them.
fn pair_frame(a: &Geometry<f64>, b: &Geometry<f64>) -> Option<LocalFrame> {
    let (ra, rb) = (bbox(a)?, bbox(b)?);
    let lon = (ra.min().x.min(rb.min().x) + ra.max().x.max(rb.max().x)) / 2.0;
    let lat = (ra.min().y.min(rb.min().y) + ra.max().y.max(rb.max().y)) / 2.0;
    Some(LocalFrame::at(lon, lat))
}

fn to_metric(mp: &MultiPolygon<f64>, frame: &LocalFrame) -> MultiPolygon<f64> {
    let ring =
        |r: &geo::LineString<f64>| geo::LineString(r.0.iter().map(|c| frame.forward(*c)).collect());
    MultiPolygon(
        mp.0.iter()
            .map(|p| Polygon::new(ring(p.exterior()), p.interiors().iter().map(ring).collect()))
            .collect(),
    )
}

pub(crate) fn rings(mp: &MultiPolygon<f64>) -> impl Iterator<Item = &geo::LineString<f64>> {
    mp.0.iter()
        .flat_map(|p: &Polygon<f64>| std::iter::once(p.exterior()).chain(p.interiors().iter()))
}

fn perimeter_metric(mp: &MultiPolygon<f64>) -> f64 {
    rings(mp)
        .flat_map(|r| r.lines())
        .map(|l| ((l.end.x - l.start.x).powi(2) + (l.end.y - l.start.y).powi(2)).sqrt())
        .sum()
}

/// The length of boundary two polygons share, in a metric frame: for
/// every pair of ring segments that run within `tol` of each other, the
/// length of the stretch where they do. Vertices need not match — a long
/// edge on one side against several short ones on the other sums to the
/// same length — and parallel edges farther apart than `tol` share
/// nothing.
fn shared_boundary_metric(a: &MultiPolygon<f64>, b: &MultiPolygon<f64>, tol: f64) -> f64 {
    let segs_b: Vec<(Line<f64>, Rect<f64>)> = rings(b)
        .flat_map(|r| r.lines())
        .map(|l| (l, segment_bbox(&l, tol)))
        .collect();
    let mut total = 0.0;
    for sa in rings(a).flat_map(|r| r.lines()) {
        let ba = segment_bbox(&sa, tol);
        for (sb, bb) in &segs_b {
            if rects_intersect(&ba, bb) {
                total += segment_overlap(&sa, sb, tol);
            }
        }
    }
    total
}

fn segment_bbox(l: &Line<f64>, pad: f64) -> Rect<f64> {
    Rect::new(
        Coord {
            x: l.start.x.min(l.end.x) - pad,
            y: l.start.y.min(l.end.y) - pad,
        },
        Coord {
            x: l.start.x.max(l.end.x) + pad,
            y: l.start.y.max(l.end.y) + pad,
        },
    )
}

/// The length along `a` over which `b` runs within `tol` of it (metric
/// coordinates). `b`'s endpoints are projected onto `a`'s line; the part
/// of `b` inside `a`'s extent must stay within `tol` of the line at both
/// ends of the shared interval.
pub(crate) fn segment_overlap(a: &Line<f64>, b: &Line<f64>, tol: f64) -> f64 {
    let da = (a.end.x - a.start.x, a.end.y - a.start.y);
    let len_a = (da.0 * da.0 + da.1 * da.1).sqrt();
    if len_a == 0.0 {
        return 0.0;
    }
    let ua = (da.0 / len_a, da.1 / len_a);
    // Along-line position (metres from a.start) and signed offset.
    let along = |p: Coord<f64>| (p.x - a.start.x) * ua.0 + (p.y - a.start.y) * ua.1;
    let offset = |p: Coord<f64>| (p.x - a.start.x) * ua.1 - (p.y - a.start.y) * ua.0;
    let (t1, t2) = (along(b.start), along(b.end));
    let (o1, o2) = (offset(b.start), offset(b.end));
    let lo = t1.min(t2).max(0.0);
    let hi = t1.max(t2).min(len_a);
    if hi - lo <= 1e-9 {
        return 0.0;
    }
    // b's offset from a's line at the two ends of the shared interval.
    let at = |t: f64| {
        if (t2 - t1).abs() < 1e-12 {
            o1
        } else {
            o1 + (o2 - o1) * ((t - t1) / (t2 - t1))
        }
    };
    if at(lo).abs() > tol.max(1e-9) || at(hi).abs() > tol.max(1e-9) {
        return 0.0;
    }
    hi - lo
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

    /// Build a polygon from local metres around Portland.
    fn metric_poly(pts: &[(f64, f64)]) -> Geometry<f64> {
        let f = LocalFrame::at(-122.6765, 45.5231);
        Geometry::Polygon(Polygon::new(
            geo::LineString(
                pts.iter()
                    .map(|(x, y)| f.inverse(Coord { x: *x, y: *y }))
                    .collect(),
            ),
            vec![],
        ))
    }

    /// The review's F-23, first half: walls 0.4 m apart share nothing.
    #[test]
    fn parallel_walls_share_no_boundary() {
        let a = metric_poly(&[
            (0.0, 0.0),
            (10.0, 0.0),
            (10.0, 10.0),
            (0.0, 10.0),
            (0.0, 0.0),
        ]);
        let b = metric_poly(&[
            (10.4, 0.0),
            (20.0, 0.0),
            (20.0, 10.0),
            (10.4, 10.0),
            (10.4, 0.0),
        ]);
        assert_eq!(overlap(&a, &b).shared_boundary_m.unwrap(), 0.0);
        assert!(!touches_within(&a, &b, DEFAULT_TOLERANCE_M));
        // Ask for half a metre of tolerance and they are neighbours.
        assert!(touches_within(&a, &b, 0.5));
        let wide = overlap_with(&a, &b, 0.5).shared_boundary_m.unwrap();
        assert!((wide - 10.0).abs() < 0.05, "{wide}");
    }

    /// The review's F-23, second half: a long shared edge whose vertices
    /// do not line up still measures its full length.
    #[test]
    fn a_shared_edge_with_unmatched_vertices_measures_whole() {
        let a = metric_poly(&[
            (0.0, 0.0),
            (10.0, 0.0),
            (10.0, 30.0),
            (0.0, 30.0),
            (0.0, 0.0),
        ]);
        // b's west wall has extra vertices at 7 and 19 m, and runs 2 cm
        // off a's east wall (independent digitising).
        let b = metric_poly(&[
            (10.02, 0.0),
            (20.0, 0.0),
            (20.0, 30.0),
            (10.02, 30.0),
            (10.02, 19.0),
            (10.02, 7.0),
            (10.02, 0.0),
        ]);
        let shared = overlap(&a, &b).shared_boundary_m.unwrap();
        assert!((shared - 30.0).abs() < 0.1, "{shared}");
        assert!(touches_within(&a, &b, DEFAULT_TOLERANCE_M));
        // Exact DE-9IM says they do not touch at all.
        assert!(!eval(Predicate::Touches, &a, &b));
    }

    #[test]
    fn overlapping_polygons_do_not_touch() {
        let a = metric_poly(&[
            (0.0, 0.0),
            (10.0, 0.0),
            (10.0, 10.0),
            (0.0, 10.0),
            (0.0, 0.0),
        ]);
        let b = metric_poly(&[
            (5.0, 0.0),
            (15.0, 0.0),
            (15.0, 10.0),
            (5.0, 10.0),
            (5.0, 0.0),
        ]);
        assert!(!touches_within(&a, &b, 0.5));
    }

    #[test]
    fn symmetry_table() {
        assert!(is_symmetric(Predicate::Touches));
        assert!(is_symmetric(Predicate::Intersects));
        assert!(is_symmetric(Predicate::Equals));
        assert!(!is_symmetric(Predicate::Within));
        assert!(!is_symmetric(Predicate::Contains));
        assert!(!is_symmetric(Predicate::Covers));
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
    fn coverage_is_exactly_directional() {
        let area = g("MULTIPOLYGON(((0 0,10 0,10 10,0 10,0 0),(2 2,2 4,4 4,4 2,2 2)),((12 0,14 0,14 2,12 2,12 0)))");
        for (wkt, expected) in [
            ("POINT(0 3)", true),
            ("POINT(3 3)", false),
            ("POINT(2 3)", true),
            ("POINT(13 1)", true),
            ("LINESTRING(0 0,10 0)", true),
            ("LINESTRING(1 3,5 3)", false),
            ("POLYGON((0 0,1 0,1 1,0 1,0 0))", true),
            ("POLYGON((10 0,11 0,11 1,10 1,10 0))", false),
        ] {
            let item = g(wkt);
            assert_eq!(eval(Predicate::CoveredBy, &item, &area), expected, "{wkt}");
            assert_eq!(eval(Predicate::Covers, &area, &item), expected, "{wkt}");
            assert!(!eval(Predicate::CoveredBy, &area, &item));
        }
        assert!(!is_symmetric(Predicate::CoveredBy));
        assert_eq!(
            Predicate::from_str("coveredBy").unwrap().default_rel_type(),
            "COVERED_BY"
        );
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
