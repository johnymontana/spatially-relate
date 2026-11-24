//! Simplification with metre tolerances and vertex caps: Douglas-Peucker
//! on coordinates projected to a local metric frame, so `--simplify-m 1`
//! means "no vertex moves the outline by more than about a metre".
//!
//! The earlier implementation passed the metre tolerance to Visvalingam,
//! whose threshold is an *area* (in square degrees after conversion), and
//! halved the total area of a building layer at one metre. The guards
//! below make that class of error impossible to ship silently: a polygon
//! whose simplified form is degenerate, invalid, or more than 5 % off in
//! area is kept as it was.

use geo::algorithm::validation::Validation;
use geo::{Area, BoundingRect, Coord, Geometry, LineString, Polygon, Simplify};

use crate::error::{Error, Result};
use crate::space::Space;
use crate::wkt_io::vertex_count;

/// The largest relative area change a polygon may suffer from
/// simplification before the original is kept instead.
pub const MAX_AREA_CHANGE: f64 = 0.05;

/// A local equirectangular frame: metres east and north of an origin,
/// with the length of a degree taken on the WGS 84 ellipsoid at the
/// origin's latitude. Over a feature or a pair of neighbours (a few
/// kilometres) a length measured in it agrees with the geodesic to a few
/// parts in a hundred thousand, which is what `sharedBoundaryM` and the
/// edge-to-edge `distanceM` are measured in.
#[derive(Debug, Clone, Copy)]
pub struct LocalFrame {
    lon0: f64,
    lat0: f64,
    m_per_deg_lon: f64,
    m_per_deg_lat: f64,
}

/// The length of a degree of longitude and of latitude, in metres, on the
/// WGS 84 ellipsoid at a latitude (the standard series). A degree of
/// latitude is 110,574 m at the equator and 111,694 m at the poles: one
/// fixed value is half a percent wrong somewhere.
fn metres_per_degree(lat: f64) -> (f64, f64) {
    let phi = lat.to_radians();
    let lat_m = 111_132.92 - 559.82 * (2.0 * phi).cos() + 1.175 * (4.0 * phi).cos()
        - 0.0023 * (6.0 * phi).cos();
    let lon_m = 111_412.84 * phi.cos() - 93.5 * (3.0 * phi).cos() + 0.118 * (5.0 * phi).cos();
    (lon_m.abs().max(1e-6), lat_m)
}

impl LocalFrame {
    /// A frame centred on `(lon0, lat0)`.
    pub fn at(lon0: f64, lat0: f64) -> Self {
        let (m_per_deg_lon, m_per_deg_lat) = metres_per_degree(lat0);
        Self {
            lon0,
            lat0,
            m_per_deg_lon,
            m_per_deg_lat,
        }
    }

    /// A frame centred on a geometry's bounding box (`None` when empty).
    pub fn of(geom: &Geometry<f64>) -> Option<Self> {
        let r = geom.bounding_rect()?;
        let c = r.center();
        Some(Self::at(c.x, c.y))
    }

    /// Degrees to local metres.
    pub fn forward(&self, c: Coord<f64>) -> Coord<f64> {
        Coord {
            x: (c.x - self.lon0) * self.m_per_deg_lon,
            y: (c.y - self.lat0) * self.m_per_deg_lat,
        }
    }

    /// Local metres back to degrees.
    pub fn inverse(&self, c: Coord<f64>) -> Coord<f64> {
        Coord {
            x: c.x / self.m_per_deg_lon + self.lon0,
            y: c.y / self.m_per_deg_lat + self.lat0,
        }
    }

    fn line(&self, ls: &LineString<f64>) -> LineString<f64> {
        LineString(ls.0.iter().map(|c| self.forward(*c)).collect())
    }

    fn line_back(&self, ls: &LineString<f64>) -> LineString<f64> {
        LineString(ls.0.iter().map(|c| self.inverse(*c)).collect())
    }
}

/// How a geometry's coordinates become metres on a plane and back: a
/// local equirectangular frame for WGS 84, nothing at all for a geometry
/// that is in a local frame's metres already.
#[derive(Debug, Clone, Copy)]
enum Plane {
    Projected(LocalFrame),
    Native,
}

impl Plane {
    fn of(geom: &Geometry<f64>, space: Space) -> Option<Self> {
        match space {
            Space::Geographic => LocalFrame::of(geom).map(Self::Projected),
            Space::Planar => geom.bounding_rect().map(|_| Self::Native),
        }
    }

    fn line(&self, ls: &LineString<f64>) -> LineString<f64> {
        match self {
            Self::Projected(f) => f.line(ls),
            Self::Native => ls.clone(),
        }
    }

    fn line_back(&self, ls: &LineString<f64>) -> LineString<f64> {
        match self {
            Self::Projected(f) => f.line_back(ls),
            Self::Native => ls.clone(),
        }
    }
}

fn simplify_line(ls: &LineString<f64>, frame: &Plane, tol_m: f64) -> LineString<f64> {
    let s = frame.line(ls).simplify(tol_m);
    if s.0.len() < 2 {
        return ls.clone();
    }
    frame.line_back(&s)
}

/// Simplify one polygon under the guards; the original comes back when
/// any guard trips.
fn simplify_polygon(p: &Polygon<f64>, frame: &Plane, tol_m: f64) -> Polygon<f64> {
    let metric = Polygon::new(
        frame.line(p.exterior()),
        p.interiors().iter().map(|r| frame.line(r)).collect(),
    );
    let simple = metric.simplify(tol_m);
    let rings_ok =
        simple.exterior().0.len() >= 4 && simple.interiors().iter().all(|r| r.0.len() >= 4);
    if !rings_ok || !simple.is_valid() {
        return p.clone();
    }
    let before = metric.unsigned_area();
    let after = simple.unsigned_area();
    if before <= 0.0 || ((after - before).abs() / before) > MAX_AREA_CHANGE {
        return p.clone();
    }
    Polygon::new(
        frame.line_back(simple.exterior()),
        simple
            .interiors()
            .iter()
            .map(|r| frame.line_back(r))
            .collect(),
    )
}

/// Simplify a geometry with a metre tolerance. `0.0` is a no-op. Points
/// and collections pass through unchanged.
pub fn simplify_m(geom: &Geometry<f64>, tol_m: f64) -> Geometry<f64> {
    simplify_in(geom, tol_m, Space::Geographic)
}

/// [`simplify_m`] in `space`: a geometry in a local frame is simplified
/// on its own plane, with the same guards.
pub fn simplify_in(geom: &Geometry<f64>, tol_m: f64, space: Space) -> Geometry<f64> {
    if tol_m <= 0.0 {
        return geom.clone();
    }
    let Some(frame) = Plane::of(geom, space) else {
        return geom.clone();
    };
    match geom {
        Geometry::LineString(g) => Geometry::LineString(simplify_line(g, &frame, tol_m)),
        Geometry::MultiLineString(g) => Geometry::MultiLineString(geo::MultiLineString(
            g.0.iter()
                .map(|l| simplify_line(l, &frame, tol_m))
                .collect(),
        )),
        Geometry::Polygon(g) => Geometry::Polygon(simplify_polygon(g, &frame, tol_m)),
        Geometry::MultiPolygon(g) => Geometry::MultiPolygon(geo::MultiPolygon(
            g.0.iter()
                .map(|p| simplify_polygon(p, &frame, tol_m))
                .collect(),
        )),
        other => other.clone(),
    }
}

/// Enforce the vertex cap: if over, escalate the tolerance from one
/// metre, doubling up to about 65 km, until the geometry fits; refuse the
/// feature by name if nothing does. Never silently truncates. The same
/// guards as [`simplify_m`] apply at every step, so a polygon that
/// cannot be reduced without changing its area by more than 5 % refuses
/// rather than being stored distorted.
pub fn enforce_vertex_cap(geom: &Geometry<f64>, key: &str, cap: usize) -> Result<Geometry<f64>> {
    enforce_vertex_cap_in(geom, key, cap, Space::Geographic)
}

/// [`enforce_vertex_cap`] in `space`. A local frame holds things the
/// size of a room, so its escalation starts at a centimetre, not a metre.
pub fn enforce_vertex_cap_in(
    geom: &Geometry<f64>,
    key: &str,
    cap: usize,
    space: Space,
) -> Result<Geometry<f64>> {
    if cap == 0 || vertex_count(geom) <= cap {
        return Ok(geom.clone());
    }
    let (mut tol_m, steps) = match space {
        Space::Geographic => (1.0, 17),
        Space::Planar => (0.01, 24),
    };
    for _ in 0..steps {
        let s = simplify_in(geom, tol_m, space);
        if vertex_count(&s) <= cap {
            return Ok(s);
        }
        tol_m *= 2.0;
    }
    Err(Error::VertexCap {
        key: key.to_string(),
        vertices: vertex_count(geom),
        cap,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::measure;
    use crate::wkt_io::parse;

    #[test]
    fn zero_tolerance_is_identity() {
        let g = parse("LINESTRING(0 0,0.0001 0.0001,1 0)").unwrap();
        assert_eq!(simplify_m(&g, 0.0), g);
    }

    #[test]
    fn collinear_middle_points_drop() {
        // The middle point is ~1.1 m off the chord: a 10 m tolerance
        // drops it, a 0.5 m tolerance keeps it.
        let g = parse("LINESTRING(0 0,0.5 0.00001,1 0)").unwrap();
        assert_eq!(vertex_count(&simplify_m(&g, 10.0)), 2);
        assert_eq!(vertex_count(&simplify_m(&g, 0.5)), 3);
    }

    /// The review's F-05: a one-metre tolerance must not eat buildings.
    #[test]
    fn a_metre_does_not_change_a_buildings_area() {
        // A 20 m x 12 m L-shaped footprint in Portland with a redundant
        // vertex on one wall.
        let f = LocalFrame::at(-122.6765, 45.5231);
        let ring_m = [
            (0.0, 0.0),
            (10.0, 0.02), // 2 cm off the wall: redundant
            (20.0, 0.0),
            (20.0, 6.0),
            (8.0, 6.0),
            (8.0, 12.0),
            (0.0, 12.0),
            (0.0, 0.0),
        ];
        let ring: Vec<Coord<f64>> = ring_m
            .iter()
            .map(|(x, y)| f.inverse(Coord { x: *x, y: *y }))
            .collect();
        let g = Geometry::Polygon(Polygon::new(LineString(ring), vec![]));
        let before = measure::measures(&g).area_m2.unwrap();
        let s = simplify_m(&g, 1.0);
        let after = measure::measures(&s).area_m2.unwrap();
        assert!((before - 168.0).abs() < 2.0, "{before}");
        assert!(
            (after - before).abs() / before < 0.01,
            "{before} -> {after}"
        );
        assert_eq!(vertex_count(&s), 7, "only the redundant vertex goes");
    }

    #[test]
    fn a_polygon_that_would_collapse_is_kept() {
        // A 2 m square under a 50 m tolerance: anything simpler is
        // degenerate, so the original stays.
        let f = LocalFrame::at(10.0, 50.0);
        let ring: Vec<Coord<f64>> = [(0.0, 0.0), (2.0, 0.0), (2.0, 2.0), (0.0, 2.0), (0.0, 0.0)]
            .iter()
            .map(|(x, y)| f.inverse(Coord { x: *x, y: *y }))
            .collect();
        let g = Geometry::Polygon(Polygon::new(LineString(ring), vec![]));
        assert_eq!(simplify_m(&g, 50.0), g);
    }

    /// In a local frame the tolerance is the frame's metres: 2 cm of
    /// wobble on a 20 m wall goes at 0.1 m and stays at 0.01 m, and the
    /// area of the room does not move.
    #[test]
    fn a_floor_plan_is_simplified_on_its_own_plane() {
        let room = parse("POLYGON((0 0,10 0.02,20 0,20 6,8 6,8 12,0 12,0 0))").unwrap();
        let s = simplify_in(&room, 0.1, Space::Planar);
        assert_eq!(vertex_count(&s), 7, "only the redundant vertex goes");
        assert_eq!(vertex_count(&simplify_in(&room, 0.01, Space::Planar)), 8);
        let (before, after) = (
            Space::Planar.measures(&room).area_m2.unwrap(),
            Space::Planar.measures(&s).area_m2.unwrap(),
        );
        assert!(
            (after - before).abs() / before < 0.01,
            "{before} -> {after}"
        );
        // Read as degrees, a tenth of a metre moves nothing in a shape
        // that would be two thousand kilometres across.
        assert_eq!(vertex_count(&simplify_m(&room, 0.1)), 8);
        // A lane with a kink smaller than the tolerance straightens.
        let lane = parse("LINESTRING(0 0,5 0.004,10 0)").unwrap();
        assert_eq!(vertex_count(&simplify_in(&lane, 0.05, Space::Planar)), 2);
        // A room that would collapse is kept.
        let closet = parse("POLYGON((0 0,2 0,2 2,0 2,0 0))").unwrap();
        assert_eq!(simplify_in(&closet, 50.0, Space::Planar), closet);
    }

    /// A length measured in the frame is the geodesic's, at any latitude:
    /// the fixed 110,574 m a degree of latitude this used to assume was
    /// half a percent short at mid-latitudes.
    #[test]
    fn a_length_in_the_frame_is_the_geodesic_length() {
        for lat in [0.0, 30.0, 45.5, 60.0, 75.0] {
            let f = LocalFrame::at(-122.6, lat);
            for (dx, dy) in [(0.01, 0.0), (0.0, 0.01), (0.008, 0.006)] {
                let (a, b) = (
                    Coord { x: -122.6, y: lat },
                    Coord {
                        x: -122.6 + dx,
                        y: lat + dy,
                    },
                );
                let (pa, pb) = (f.forward(a), f.forward(b));
                let in_frame = ((pb.x - pa.x).powi(2) + (pb.y - pa.y).powi(2)).sqrt();
                let geodesic = measure::geodesic_distance_m(a, b);
                assert!(
                    (in_frame - geodesic).abs() / geodesic < 2e-4,
                    "at {lat}: {in_frame} in the frame, {geodesic} on the ellipsoid"
                );
            }
        }
    }

    #[test]
    fn the_frame_round_trips() {
        let f = LocalFrame::at(-122.6765, 60.0);
        let c = Coord {
            x: -122.66,
            y: 60.01,
        };
        let back = f.inverse(f.forward(c));
        assert!((back.x - c.x).abs() < 1e-12 && (back.y - c.y).abs() < 1e-12);
        // At 60°N a degree of longitude is about half a degree of latitude:
        // 55,800 m on the ellipsoid.
        let east = f
            .forward(Coord {
                x: -121.6765,
                y: 60.0,
            })
            .x;
        assert!((east - 55_800.0).abs() < 10.0, "{east}");
    }

    #[test]
    fn vertex_cap_escalates_or_refuses() {
        // A zigzag with 1002 vertices, 1 m amplitude: a few metres of
        // tolerance clears it.
        let mut w = String::from("LINESTRING(0 0");
        for i in 1..=1001 {
            let x = i as f64 * 0.001;
            let y = if i % 2 == 0 { 0.0 } else { 0.00001 };
            w.push_str(&format!(",{x} {y}"));
        }
        w.push(')');
        let g = parse(&w).unwrap();
        let capped = enforce_vertex_cap(&g, "zig", 500).unwrap();
        assert!(vertex_count(&capped) <= 500);
        // An impossible cap refuses by name.
        let err = enforce_vertex_cap(&g, "zig", 1).unwrap_err();
        assert!(err.to_string().contains("zig"), "{err}");
    }
}
