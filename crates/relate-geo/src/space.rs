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
