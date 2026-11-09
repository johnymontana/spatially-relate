//! Geodesic measures (plan §5 `measure`): Karney geodesics via
//! `geographiclib-rs` for stored `lengthM`/`areaM2`/`perimeterM`, plus a
//! haversine fast path for candidate pruning. All inputs are WGS 84
//! lon/lat degrees (the convention reprojects on import); all outputs are
//! metres / square metres.

use geo::{Coord, Geometry, LineString, Polygon};
use geographiclib_rs::{Geodesic, InverseGeodesic, PolygonArea, Winding};

/// The WGS 84 equatorial radius for the haversine fast path (m).
const MEAN_RADIUS_M: f64 = 6_371_008.8;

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

/// Geodesic length of a line in metres.
pub fn geodesic_length_m(ls: &LineString<f64>) -> f64 {
    ls.lines()
        .map(|l| geodesic_distance_m(l.start, l.end))
        .sum()
}

/// Geodesic area (unsigned, square metres) and perimeter (metres) of one
/// ring, including the closing edge.
fn ring_area_perimeter(ring: &LineString<f64>) -> (f64, f64) {
    if ring.0.len() < 3 {
        return (0.0, 0.0);
    }
    let g = Geodesic::wgs84();
    let mut pa = PolygonArea::new(&g, Winding::CounterClockwise);
    for c in &ring.0 {
        pa.add_point(c.y, c.x);
    }
    let (perimeter, area, _) = pa.compute(false);
    (area.abs(), perimeter)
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
    let mut m = Measures {
        length_m: None,
        area_m2: None,
        perimeter_m: None,
    };
    match geom {
        Geometry::LineString(ls) => m.length_m = Some(geodesic_length_m(ls)),
        Geometry::MultiLineString(mls) => {
            m.length_m = Some(mls.0.iter().map(geodesic_length_m).sum())
        }
        Geometry::Polygon(p) => {
            m.area_m2 = Some(geodesic_area_m2(p));
            m.perimeter_m = Some(geodesic_perimeter_m(p));
        }
        Geometry::MultiPolygon(mp) => {
            m.area_m2 = Some(mp.0.iter().map(geodesic_area_m2).sum());
            m.perimeter_m = Some(mp.0.iter().map(geodesic_perimeter_m).sum());
        }
        _ => {}
    }
    m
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
