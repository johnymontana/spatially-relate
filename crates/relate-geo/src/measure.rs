//! Geodesic measures (plan §5 `measure`): Karney geodesics via
//! `geographiclib-rs` for stored `lengthM`/`areaM2`/`perimeterM`, plus a
//! haversine fast path for candidate pruning. All inputs are WGS 84
//! lon/lat degrees (the convention reprojects on import); all outputs are
//! metres / square metres.

use geo::{Coord, Geometry, LineString, Polygon};
use geographiclib_rs::{Geodesic, InverseGeodesic, PolygonArea, Winding};

/// The WGS 84 equatorial radius for the haversine fast path (m).
pub const MEAN_RADIUS_M: f64 = 6_371_008.8;

/// Haversine distance in metres between two lon/lat points. Fast path for
/// radius/kNN candidate checks; stored measures use [`geodesic_distance_m`].
pub fn haversine_m(a: Coord<f64>, b: Coord<f64>) -> f64 {
    let (lon1, lat1) = (a.x.to_radians(), a.y.to_radians());
    let (lon2, lat2) = (b.x.to_radians(), b.y.to_radians());
    let dlat = lat2 - lat1;
    let dlon = lon2 - lon1;
    let h = (dlat / 2.0).sin().powi(2) + lat1.cos() * lat2.cos() * (dlon / 2.0).sin().powi(2);
    2.0 * MEAN_RADIUS_M * h.sqrt().asin()
}

/// Geodesic (Karney) distance in metres between two lon/lat points.
pub fn geodesic_distance_m(a: Coord<f64>, b: Coord<f64>) -> f64 {
    let g = Geodesic::wgs84();
    g.inverse(a.y, a.x, b.y, b.x)
}

/// The shortest distance in metres between two geometries of any type
/// (zero when they touch or overlap), measured in a local metric frame
/// centred between them. Two points use [`geodesic_distance_m`] globally.
/// Returns None for empty inputs or outside the local projection's range.
pub fn geometry_distance_m(a: &Geometry<f64>, b: &Geometry<f64>) -> Option<f64> {
    use geo::{BoundingRect, Distance, Euclidean};
    if let (Geometry::Point(pa), Geometry::Point(pb)) = (a, b) {
        return Some(geodesic_distance_m(pa.0, pb.0));
    }
    let (ra, rb) = (a.bounding_rect()?, b.bounding_rect()?);
    let a_shift = crate::seam::narrower(a, ra);
    let b_shift = crate::seam::narrower(b, rb);
    let (a, ra) = a_shift.as_ref().map_or((a, ra), |(g, r)| (g, *r));
    let (b, rb) = b_shift.as_ref().map_or((b, rb), |(g, r)| (g, *r));
    let (da, db) = crate::seam::offsets(ra, rb);
    let w = (ra.min().x + da).min(rb.min().x + db);
    let e = (ra.max().x + da).max(rb.max().x + db);
    let (s, n) = (ra.min().y.min(rb.min().y), ra.max().y.max(rb.max().y));
    let lat = (s + n) * 0.5;
    // Bound both the span and the east-west scale change. A fixed
    // degree limit alone becomes unreliable near the poles.
    let scale = lat.to_radians().cos();
    if e - w > 2.
        || n - s > 2.
        || n > 85.
        || s < -85.
        || [s, n]
            .iter()
            .any(|y| (y.to_radians().cos() / scale - 1.).abs() > 0.009)
    {
        // Intersection is still exact in the shared coordinate interval.
        use geo::Intersects;
        let (a, b) = crate::seam::align(a, b, crate::Space::Geographic);
        return a.intersects(b.as_ref()).then_some(0.);
    }
    let frame = crate::simplify::LocalFrame::at((w + e) * 0.5, lat);
    let to_metric = |g: &Geometry<f64>, offset: f64| {
        let mut m = g.clone();
        crate::crs::map_coords(&mut m, &mut |mut c| {
            c.x += offset;
            Ok(frame.forward(c))
        })
        .ok()?;
        Some(m)
    };
    Some(Euclidean.distance(&to_metric(a, da)?, &to_metric(b, db)?))
}

/// [`geometry_distance_m`] in `space`: in a local frame the coordinates
/// are already metres on a plane, so it is the plain shortest distance.
pub fn geometry_distance_in(
    a: &Geometry<f64>,
    b: &Geometry<f64>,
    space: crate::space::Space,
) -> Option<f64> {
    use geo::{BoundingRect, Distance, Euclidean};
    match space {
        crate::space::Space::Geographic => geometry_distance_m(a, b),
        crate::space::Space::Planar => {
            a.bounding_rect()?;
            b.bounding_rect()?;
            Some(Euclidean.distance(a, b))
        }
    }
}

/// The degree box that surely contains everything within `radius_m` of
/// `rect`: `(west, south, east, north)`, which may run past ±180 (pass
/// it to `SpatialIndex::candidates_wrapping`).
pub fn expand_rect_m(rect: &geo::Rect<f64>, radius_m: f64) -> (f64, f64, f64, f64) {
    let m = radius_m * 1.01 + 0.5;
    let dlat = m / 110_574.0;
    let south = (rect.min().y - dlat).max(-90.0);
    let north = (rect.max().y + dlat).min(90.0);
    let widest_lat = south.abs().max(north.abs());
    let cos = widest_lat.to_radians().cos();
    if cos < 1e-6 {
        return (-180.0, south, 180.0, north);
    }
    let dlon = m / (111_320.0 * cos);
    (rect.min().x - dlon, south, rect.max().x + dlon, north)
}

/// Geodesic length of a line in metres.
pub fn geodesic_length_m(ls: &LineString<f64>) -> f64 {
    ls.lines()
        .map(|l| geodesic_distance_m(l.start, l.end))
        .sum()
}

/// Geodesic area (unsigned, square metres) and perimeter (metres) of one
/// ring, including the closing edge. The area does not depend on the
/// ring's winding: the signed area is taken and its magnitude returned,
/// so a clockwise ring measures its own interior and not the rest of the
/// planet. (RFC 7946 holes and shapefile exteriors are clockwise.) A ring
/// enclosing more than a hemisphere is therefore measured as its
/// complement; that is the documented limit.
fn ring_area_perimeter(ring: &LineString<f64>) -> (f64, f64) {
    let (signed, perimeter) = signed_ring_area_perimeter(ring, &Geodesic::wgs84());
    (signed.abs(), perimeter)
}

/// With counterclockwise winding, a positive area puts the smaller
/// geodesic region on the left. Use this same measurement to pick the
/// pole when a ring winds once around the globe.
pub(crate) fn signed_ring_area_perimeter(ring: &LineString, earth: &Geodesic) -> (f64, f64) {
    if ring.0.len() < 3 {
        return (0.0, 0.0);
    }
    let mut pa = PolygonArea::new(earth, Winding::CounterClockwise);
    for c in &ring.0 {
        pa.add_point(c.y, c.x);
    }
    let (perimeter, area, _) = pa.compute(true);
    (area, perimeter)
}

/// Geodesic area of a polygon in square metres (holes subtract).
pub fn geodesic_area_m2(poly: &Polygon<f64>) -> f64 {
    let (outer, _) = ring_area_perimeter(poly.exterior());
    let holes: f64 = poly
        .interiors()
        .iter()
        .map(|r| ring_area_perimeter(r).0)
        .sum();
    (outer - holes).max(0.0)
}

/// Geodesic perimeter of a polygon in metres (exterior plus holes).
pub fn geodesic_perimeter_m(poly: &Polygon<f64>) -> f64 {
    let (_, outer) = ring_area_perimeter(poly.exterior());
    let holes: f64 = poly
        .interiors()
        .iter()
        .map(|r| ring_area_perimeter(r).1)
        .sum();
    outer + holes
}

/// The stored measures for a geometry (plan §3.1): `lengthM` for lines,
/// `areaM2` + `perimeterM` for polygons, nothing for points.
pub struct Measures {
    pub length_m: Option<f64>,
    pub area_m2: Option<f64>,
    pub perimeter_m: Option<f64>,
}

pub fn measures(geom: &Geometry<f64>) -> Measures {
    measures_in(geom, crate::space::Space::Geographic)
}

/// The stored measures of a geometry in a space: geodesic for WGS 84,
/// planar for a local frame.
pub fn measures_in(geom: &Geometry<f64>, space: crate::space::Space) -> Measures {
    let mut m = Measures {
        length_m: None,
        area_m2: None,
        perimeter_m: None,
    };
    match geom {
        Geometry::LineString(ls) => m.length_m = Some(space.length_m(ls)),
        Geometry::MultiLineString(mls) => {
            m.length_m = Some(mls.0.iter().map(|l| space.length_m(l)).sum())
        }
        Geometry::Polygon(p) => {
            m.area_m2 = Some(space.area_m2(p));
            m.perimeter_m = Some(space.perimeter_m(p));
        }
        Geometry::MultiPolygon(mp) => {
            m.area_m2 = Some(mp.0.iter().map(|p| space.area_m2(p)).sum());
            m.perimeter_m = Some(mp.0.iter().map(|p| space.perimeter_m(p)).sum());
        }
        _ => {}
    }
    m
}

/// The straight-line distance between two positions in a local frame.
pub fn planar_distance_m(a: Coord<f64>, b: Coord<f64>) -> f64 {
    (a.x - b.x).hypot(a.y - b.y)
}

/// The length of a line in a local frame.
pub fn planar_length_m(ls: &LineString<f64>) -> f64 {
    ls.lines().map(|l| planar_distance_m(l.start, l.end)).sum()
}

/// A ring's unsigned area (the shoelace formula; the winding does not
/// matter) and its perimeter, closing edge included.
fn planar_ring(ring: &LineString<f64>) -> (f64, f64) {
    let pts = &ring.0;
    if pts.len() < 3 {
        return (0.0, 0.0);
    }
    let (mut twice, mut perimeter) = (0.0, 0.0);
    for i in 0..pts.len() {
        let (a, b) = (pts[i], pts[(i + 1) % pts.len()]);
        twice += a.x * b.y - b.x * a.y;
        perimeter += planar_distance_m(a, b);
    }
    (twice.abs() / 2.0, perimeter)
}

/// The area of a polygon in a local frame (holes subtract).
pub fn planar_area_m2(poly: &Polygon<f64>) -> f64 {
    let holes: f64 = poly.interiors().iter().map(|r| planar_ring(r).0).sum();
    (planar_ring(poly.exterior()).0 - holes).max(0.0)
}

/// The perimeter of a polygon in a local frame (exterior plus holes).
pub fn planar_perimeter_m(poly: &Polygon<f64>) -> f64 {
    let holes: f64 = poly.interiors().iter().map(|r| planar_ring(r).1).sum();
    planar_ring(poly.exterior()).1 + holes
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wkt_io::parse;

    #[test]
    fn one_degree_of_latitude_is_about_111_km() {
        let d = geodesic_distance_m(Coord { x: 0.0, y: 0.0 }, Coord { x: 0.0, y: 1.0 });
        assert!((d - 110_574.0).abs() < 100.0, "{d}");
        // Haversine with the mean radius lands within 1 % of Karney.
        let h = haversine_m(Coord { x: 0.0, y: 0.0 }, Coord { x: 0.0, y: 1.0 });
        assert!((h - d).abs() / d < 0.01, "{h} vs {d}");
    }

    #[test]
    fn a_one_degree_square_at_the_equator() {
        let g = parse("POLYGON((0 0,1 0,1 1,0 1,0 0))").unwrap();
        let m = measures(&g);
        let area = m.area_m2.unwrap();
        // ~1.2308e10 m² (WGS 84).
        assert!((area - 12_308_000_000.0).abs() / area < 0.01, "{area}");
        let per = m.perimeter_m.unwrap();
        assert!((per - 445_000.0).abs() / per < 0.01, "{per}");
    }

    /// The review's F-04 cases: winding must not change the answer.
    #[test]
    fn area_does_not_depend_on_winding() {
        let ccw = parse("POLYGON((0 0,1 0,1 1,0 1,0 0))").unwrap();
        let cw = parse("POLYGON((0 0,0 1,1 1,1 0,0 0))").unwrap();
        let a = measures(&ccw).area_m2.unwrap();
        let b = measures(&cw).area_m2.unwrap();
        assert!((a - b).abs() / a < 1e-12, "{a} vs {b}");
        assert!(b < 2.0e10, "a clockwise square is not the planet: {b}");
        // RFC 7946: counter-clockwise exterior, clockwise hole.
        let holed = parse("POLYGON((0 0,10 0,10 10,0 10,0 0),(2 2,2 4,4 4,4 2,2 2))").unwrap();
        let outer = parse("POLYGON((0 0,10 0,10 10,0 10,0 0))").unwrap();
        let hole = parse("POLYGON((2 2,4 2,4 4,2 4,2 2))").unwrap();
        let got = measures(&holed).area_m2.unwrap();
        let want = measures(&outer).area_m2.unwrap() - measures(&hole).area_m2.unwrap();
        assert!(got > 0.0);
        assert!((got - want).abs() / want < 1e-9, "{got} vs {want}");
        // Shapefile style: clockwise exterior, counter-clockwise hole.
        let shp = parse("POLYGON((0 0,0 10,10 10,10 0,0 0),(2 2,4 2,4 4,2 4,2 2))").unwrap();
        let got = measures(&shp).area_m2.unwrap();
        assert!((got - want).abs() / want < 1e-9, "{got} vs {want}");
    }

    #[test]
    fn geometry_distance_is_edge_to_edge() {
        // A river (line) 100 m east of a parcel's east wall: the centroid
        // is 150 m away, the geometry 100 m.
        let f = crate::simplify::LocalFrame::at(-122.6765, 45.5231);
        let c = |x: f64, y: f64| f.inverse(Coord { x, y });
        let parcel = Geometry::Polygon(geo::Polygon::new(
            LineString(vec![
                c(0.0, 0.0),
                c(100.0, 0.0),
                c(100.0, 100.0),
                c(0.0, 100.0),
                c(0.0, 0.0),
            ]),
            vec![],
        ));
        let river = Geometry::LineString(LineString(vec![c(200.0, -500.0), c(200.0, 500.0)]));
        let d = geometry_distance_m(&parcel, &river).unwrap();
        assert!((d - 100.0).abs() < 0.5, "{d}");
        // Overlapping geometries are zero apart.
        let inside = Geometry::Point(geo::Point(c(50.0, 50.0)));
        assert_eq!(geometry_distance_m(&parcel, &inside).unwrap(), 0.0);
        // The expansion box really contains the radius.
        let r = geo::BoundingRect::bounding_rect(&parcel).unwrap();
        let (w, s, e, n) = expand_rect_m(&r, 100.0);
        let far = c(200.0, 50.0);
        assert!(w < far.x && far.x < e && s < far.y && far.y < n);
    }

    #[test]
    fn a_hole_subtracts() {
        let g = parse("POLYGON((0 0,10 0,10 10,0 10,0 0),(2 2,4 2,4 4,2 4,2 2))").unwrap();
        let outer = parse("POLYGON((0 0,10 0,10 10,0 10,0 0))").unwrap();
        let hole = parse("POLYGON((2 2,4 2,4 4,2 4,2 2))").unwrap();
        let with = measures(&g).area_m2.unwrap();
        let expect = measures(&outer).area_m2.unwrap() - measures(&hole).area_m2.unwrap();
        assert!((with - expect).abs() / expect < 1e-9, "{with} vs {expect}");
    }
}
