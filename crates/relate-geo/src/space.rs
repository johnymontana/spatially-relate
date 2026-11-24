//! The space a geometry's coordinates live in.
//!
//! The convention's default is WGS 84: longitude and latitude in degrees,
//! measured along the ellipsoid. A feature may instead live in a **local
//! frame** (`docs/conventions.md`, "Local frames"): x and y in metres from
//! an origin of the data's own, measured on a plane — a floor plan, a
//! robot's map. Everything that turns coordinates into metres, or metres
//! into a search window, asks the space how.
//!
//! The two never mix: a spatial operation takes one space for both sides.

use geo::{Coord, Geometry, LineString, Polygon};

use crate::measure::{self, Measures};

/// Geographic (WGS 84 degrees) or planar (a local frame, in metres).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Hash)]
pub enum Space {
    #[default]
    Geographic,
    Planar,
}

impl Space {
    /// Decimals a stored coordinate keeps: 7 of a degree (about a
    /// centimetre), or 3 of a metre (a millimetre).
    pub fn decimals(self) -> i32 {
        match self {
            Self::Geographic => 7,
            Self::Planar => 3,
        }
    }

    /// Round a coordinate to the stored precision.
    pub fn round(self, v: f64) -> f64 {
        let p = 10f64.powi(self.decimals());
        (v * p).round() / p
    }

    /// The exact distance in metres between two positions: the geodesic,
    /// or the straight line.
    pub fn distance_m(self, a: Coord<f64>, b: Coord<f64>) -> f64 {
        match self {
            Self::Geographic => measure::geodesic_distance_m(a, b),
            Self::Planar => measure::planar_distance_m(a, b),
        }
    }

    /// A cheap distance for pruning and heuristics: haversine, or the
    /// straight line (which is already exact).
    pub fn fast_distance_m(self, a: Coord<f64>, b: Coord<f64>) -> f64 {
        match self {
            Self::Geographic => measure::haversine_m(a, b),
            Self::Planar => measure::planar_distance_m(a, b),
        }
    }

    /// The share of [`Self::fast_distance_m`] that is surely no more than
    /// the exact distance: the haversine can overshoot the geodesic by a
    /// fraction of a percent; a straight line cannot overshoot itself.
    pub fn fast_lower_bound(self) -> f64 {
        match self {
            Self::Geographic => 0.995,
            Self::Planar => 1.0,
        }
    }

    pub fn length_m(self, ls: &LineString<f64>) -> f64 {
        match self {
            Self::Geographic => measure::geodesic_length_m(ls),
            Self::Planar => measure::planar_length_m(ls),
        }
    }

    pub fn area_m2(self, poly: &Polygon<f64>) -> f64 {
        match self {
            Self::Geographic => measure::geodesic_area_m2(poly),
            Self::Planar => measure::planar_area_m2(poly),
        }
    }

    pub fn perimeter_m(self, poly: &Polygon<f64>) -> f64 {
        match self {
            Self::Geographic => measure::geodesic_perimeter_m(poly),
            Self::Planar => measure::planar_perimeter_m(poly),
        }
    }

    /// The stored measures for a geometry: `lengthM` for lines, `areaM2`
    /// and `perimeterM` for polygons, nothing for points.
    pub fn measures(self, geom: &Geometry<f64>) -> Measures {
        measure::measures_in(geom, self)
    }

    /// The box that surely contains everything within `radius_m` of
    /// `rect`, as `(west, south, east, north)` in the space's own units.
    pub fn expand_rect_m(self, rect: &geo::Rect<f64>, radius_m: f64) -> (f64, f64, f64, f64) {
        match self {
            Self::Geographic => measure::expand_rect_m(rect, radius_m),
            Self::Planar => (
                rect.min().x - radius_m,
                rect.min().y - radius_m,
                rect.max().x + radius_m,
                rect.max().y + radius_m,
            ),
        }
    }

    /// A geometry as WKT at the stored precision.
    pub fn to_wkt(self, geom: &Geometry<f64>) -> String {
        match self {
            Self::Geographic => crate::wkt_io::to_wkt(geom),
            Self::Planar => {
                // Round to the millimetre first; the writer's own 7-decimal
                // rounding then has nothing left to do.
                let mut rounded = geom.clone();
                let _ = crate::crs::map_coords(&mut rounded, &mut |c| {
                    Ok(Coord {
                        x: self.round(c.x),
                        y: self.round(c.y),
                    })
                });
                crate::wkt_io::to_wkt(&rounded)
            }
        }
    }

    /// How the space is named in messages.
    pub fn name(self) -> &'static str {
        match self {
            Self::Geographic => "WGS 84",
            Self::Planar => "a local frame",
        }
    }
}

/// Where a local frame sits on the globe: the WGS 84 position of its
/// origin and the compass bearing of its +y axis (clockwise from north).
/// With it a frame's metres convert to longitude and latitude and back;
/// without it they cannot.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Georeference {
    /// Longitude (`x`) and latitude (`y`) of the frame's `(0, 0)`.
    pub origin: Coord<f64>,
    /// The direction the frame's +y axis points, in degrees clockwise
    /// from true north; +x is a quarter turn clockwise of it.
    pub bearing_deg: f64,
}

impl Georeference {
    pub fn new(origin: Coord<f64>, bearing_deg: f64) -> Self {
        Self {
            origin,
            bearing_deg,
        }
    }

    /// A position in the frame's metres as longitude and latitude: the
    /// point reached from the origin along the geodesic of the same
    /// length and (rotated) direction. Exact at any size of frame; a
    /// building is far inside the range where the plane and the
    /// ellipsoid agree to a millimetre.
    pub fn to_wgs84(&self, c: Coord<f64>) -> Coord<f64> {
        use geographiclib_rs::{DirectGeodesic, Geodesic};
        let distance = c.x.hypot(c.y);
        if distance == 0.0 {
            return self.origin;
        }
        // The bearing of the offset: +y is `bearing_deg`, +x a quarter
        // turn clockwise of it.
        let azimuth = self.bearing_deg + c.x.atan2(c.y).to_degrees();
        let (lat, lon): (f64, f64) =
            Geodesic::wgs84().direct(self.origin.y, self.origin.x, azimuth, distance);
        Coord { x: lon, y: lat }
    }

    /// A longitude and latitude as a position in the frame's metres: the
    /// inverse of [`Self::to_wgs84`].
    pub fn from_wgs84(&self, c: Coord<f64>) -> Coord<f64> {
        use geographiclib_rs::{Geodesic, InverseGeodesic};
        let (distance, azimuth, _, _): (f64, f64, f64, f64) =
            Geodesic::wgs84().inverse(self.origin.y, self.origin.x, c.y, c.x);
        let angle = (azimuth - self.bearing_deg).to_radians();
        Coord {
            x: distance * angle.sin(),
            y: distance * angle.cos(),
        }
    }

    /// A whole geometry from the frame's metres to WGS 84.
    pub fn geometry_to_wgs84(&self, geom: &Geometry<f64>) -> Geometry<f64> {
        let mut out = geom.clone();
        let _ = crate::crs::map_coords(&mut out, &mut |c| Ok(self.to_wgs84(c)));
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use geo::{coord, line_string, polygon};

    #[test]
    fn a_planar_distance_is_the_straight_line_and_a_geographic_one_is_not() {
        let (a, b) = (coord! {x: 0.0, y: 0.0}, coord! {x: 3.0, y: 4.0});
        assert_eq!(Space::Planar.distance_m(a, b), 5.0);
        assert_eq!(Space::Planar.fast_distance_m(a, b), 5.0);
        // The same numbers read as degrees are hundreds of kilometres apart.
        assert!(Space::Geographic.distance_m(a, b) > 500_000.0);
    }

    #[test]
    fn planar_measures_are_the_plane_s() {
        let square =
            polygon![(x: 0.0, y: 0.0), (x: 10.0, y: 0.0), (x: 10.0, y: 4.0), (x: 0.0, y: 4.0)];
        assert_eq!(Space::Planar.area_m2(&square), 40.0);
        assert_eq!(Space::Planar.perimeter_m(&square), 28.0);
        let holed = polygon!(
            exterior: [(x: 0.0, y: 0.0), (x: 10.0, y: 0.0), (x: 10.0, y: 4.0), (x: 0.0, y: 4.0)],
            interiors: [[(x: 1.0, y: 1.0), (x: 3.0, y: 1.0), (x: 3.0, y: 2.0), (x: 1.0, y: 2.0)]],
        );
        assert_eq!(Space::Planar.area_m2(&holed), 38.0);
        assert_eq!(Space::Planar.perimeter_m(&holed), 34.0);
        // The winding does not change an area.
        let clockwise =
            polygon![(x: 0.0, y: 4.0), (x: 10.0, y: 4.0), (x: 10.0, y: 0.0), (x: 0.0, y: 0.0)];
        assert_eq!(Space::Planar.area_m2(&clockwise), 40.0);
        let path = line_string![(x: 0.0, y: 0.0), (x: 3.0, y: 4.0), (x: 3.0, y: 10.0)];
        assert_eq!(Space::Planar.length_m(&path), 11.0);
        let m = Space::Planar.measures(&Geometry::Polygon(square));
        assert_eq!(
            (m.area_m2, m.perimeter_m, m.length_m),
            (Some(40.0), Some(28.0), None)
        );
    }

    #[test]
    fn a_frame_keeps_millimetres_and_wgs_84_keeps_seven_decimals() {
        assert_eq!(Space::Planar.round(12.345_678_9), 12.346);
        assert_eq!(Space::Geographic.round(12.345_678_949), 12.345_678_9);
        let p = Geometry::Point(geo::Point::new(12.345_678_9, -0.000_4));
        assert_eq!(Space::Planar.to_wkt(&p), "POINT(12.346 0)");
        assert_eq!(Space::Geographic.to_wkt(&p), "POINT(12.3456789 -0.0004)");
    }

    #[test]
    fn a_search_window_grows_by_metres_in_a_frame_and_by_degrees_on_the_globe() {
        let rect = geo::Rect::new(coord! {x: 10.0, y: 20.0}, coord! {x: 12.0, y: 21.0});
        assert_eq!(
            Space::Planar.expand_rect_m(&rect, 5.0),
            (5.0, 15.0, 17.0, 26.0)
        );
        let (w, s, e, n) = Space::Geographic.expand_rect_m(&rect, 5.0);
        assert!(w > 9.99 && s > 19.99 && e < 12.01 && n < 21.01);
    }

    #[test]
    fn a_georeferenced_frame_converts_to_longitude_and_latitude_and_back() {
        let portland = coord! {x: -122.6765, y: 45.5231};
        // +y points north: 100 m up the y axis is 100 m north.
        let north_up = Georeference::new(portland, 0.0);
        assert_eq!(north_up.to_wgs84(coord! {x: 0.0, y: 0.0}), portland);
        let n = north_up.to_wgs84(coord! {x: 0.0, y: 100.0});
        assert!((n.x - portland.x).abs() < 1e-9 && n.y > portland.y, "{n:?}");
        assert!((measure::geodesic_distance_m(portland, n) - 100.0).abs() < 1e-6);
        let e = north_up.to_wgs84(coord! {x: 100.0, y: 0.0});
        assert!(e.x > portland.x && (e.y - portland.y).abs() < 1e-6, "{e:?}");
        // Turned a quarter: +y points east, so +x points south.
        let turned = Georeference::new(portland, 90.0);
        let y = turned.to_wgs84(coord! {x: 0.0, y: 100.0});
        assert!(y.x > portland.x && (y.y - portland.y).abs() < 1e-6, "{y:?}");
        let x = turned.to_wgs84(coord! {x: 100.0, y: 0.0});
        assert!(x.y < portland.y && (x.x - portland.x).abs() < 1e-9, "{x:?}");
        // Distances survive the conversion, and it inverts.
        let frame = Georeference::new(portland, 37.0);
        let (a, b) = (coord! {x: 12.5, y: -3.0}, coord! {x: 56.0, y: 36.0});
        let (ga, gb) = (frame.to_wgs84(a), frame.to_wgs84(b));
        let planar = Space::Planar.distance_m(a, b);
        assert!((measure::geodesic_distance_m(ga, gb) - planar).abs() < 1e-3);
        let back = frame.from_wgs84(gb);
        assert!(
            (back.x - b.x).abs() < 1e-6 && (back.y - b.y).abs() < 1e-6,
            "{back:?}"
        );
        let room = Geometry::Polygon(
            polygon![(x: 0.0, y: 0.0), (x: 56.0, y: 0.0), (x: 56.0, y: 36.0), (x: 0.0, y: 36.0)],
        );
        let on_globe = frame.geometry_to_wgs84(&room);
        let area = measure::measures(&on_globe).area_m2.unwrap();
        assert!((area - 2016.0).abs() < 0.5, "{area}");
    }

    #[test]
    fn geographic_is_the_default_and_its_results_are_the_existing_ones() {
        assert_eq!(Space::default(), Space::Geographic);
        let (a, b) = (coord! {x: -122.68, y: 45.52}, coord! {x: -122.67, y: 45.53});
        assert_eq!(
            Space::Geographic.distance_m(a, b),
            measure::geodesic_distance_m(a, b)
        );
        assert_eq!(
            Space::Geographic.fast_distance_m(a, b),
            measure::haversine_m(a, b)
        );
        let ls = line_string![(x: -122.68, y: 45.52), (x: -122.67, y: 45.53)];
        assert_eq!(
            Space::Geographic.length_m(&ls),
            measure::geodesic_length_m(&ls)
        );
    }
}
