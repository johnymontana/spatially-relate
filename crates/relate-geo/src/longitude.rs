//! Which longitudes a WGS 84 geometry covers, read from its edges.
//!
//! Longitude is a circle, and a stored `bbox` is the part of it that
//! remains after leaving out one gap. A gap between two vertices is not
//! enough: the edge joining them may run straight through it. So an edge
//! counts as the longitudes it passes over, and an edge with a difference
//! of more than 180° runs the short way, across the antimeridian.
//!
//! Two kinds of edge have no short way worth taking. One from −180° to
//! 180° starts and ends on the same meridian, and one along a pole stays
//! on a single point. Both are usually the closing side of a region that
//! covers every longitude. They are read as written when the ring is
//! built that way ([`reads_long`]).

use crate::rejections::Fault;
use crate::space::Space;
use geo::coordinate_position::CoordPos;
use geo::dimensions::Dimensions;
use geo::line_intersection::{line_intersection, LineIntersection};
use geo::{
    BoundingRect, Coord, CoordsIter, Geometry, Intersects, Line, LineString, LinesIter, MapCoords,
    Polygon, Rect, Relate, Validation,
};

/// Less than the stored precision, which is 1e-7 degrees.
const EPS: f64 = 5e-8;

/// How a geometry lies on the longitude circle.
pub(crate) enum Cover {
    /// West to east in −180..180, as the coordinates are written.
    Written,
    /// Across the antimeridian. The copy is continuous: everything west
    /// of the cut is moved 360° east.
    Shifted(Geometry, Rect),
    /// Every longitude, in a shape whose edges cannot be laid out between
    /// −180 and 180. The latitudes include a pole that it encloses.
    Every(Rect),
}

/// Read the cover of `g`, whose coordinates have the bounding box `rect`.
pub(crate) fn cover(g: &Geometry, rect: Rect) -> Cover {
    // No edge can take the short way across ±180 in half a circle.
    if rect.width() <= 180. {
        return Cover::Written;
    }
    let mut seen = Seen::default();
    seen.geometry(g);
    if seen.goes_round {
        // A hole round the pole can lie beyond its exterior ring, which
        // is all that the bounding box looks at.
        let lats = g.coords_iter().map(|c| c.y).chain(seen.poles);
        let (s, n) = lats.fold((rect.min().y, rect.max().y), |(s, n), y| {
            (s.min(y), n.max(y))
        });
        return Cover::Every(Rect::new((-180., s), (180., n)));
    }
    if !seen.crosses_zero {
        // Nothing passes longitude 0, so the circle can be cut there.
        let (shifted, r) = cut_at(g, 0.);
        return if seen.crosses_seam || r.width() < rect.width() {
            Cover::Shifted(shifted, r)
        } else {
            Cover::Written
        };
    }
    if !seen.crosses_seam {
        return Cover::Written;
    }
    // Longitude 0 and ±180 are both covered. Cut at the widest gap left.
    match widest_gap(seen.arcs) {
        Some(east_side) => {
            let (shifted, r) = cut_at(g, east_side);
            Cover::Shifted(shifted, r)
        }
        None => Cover::Every(Rect::new((-180., rect.min().y), (180., rect.max().y))),
    }
}

fn cut_at(g: &Geometry, west: f64) -> (Geometry, Rect) {
    let shifted = g.map_coords(|mut c| {
        if c.x < west {
            c.x += 360.;
        }
        c
    });
    let r = shifted.bounding_rect().expect("the caller has a box");
    (shifted, r)
}

/// The east side of the widest range of longitude that no arc touches.
/// Some arc crosses ±180, so a gap always has an arc on both sides.
fn widest_gap(mut arcs: Vec<(f64, f64)>) -> Option<f64> {
    arcs.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut widest = None;
    let mut width = EPS;
    let mut reach = arcs.first()?.1;
    for (west, east) in arcs {
        if west - reach > width {
            (widest, width) = (Some(west), west - reach);
        }
        reach = reach.max(east);
    }
    widest
}

#[derive(Default)]
struct Seen {
    /// Covered ranges within −180..180.
    arcs: Vec<(f64, f64)>,
    crosses_zero: bool,
    crosses_seam: bool,
    goes_round: bool,
    poles: Vec<f64>,
}

impl Seen {
    fn geometry(&mut self, g: &Geometry) {
        match g {
            Geometry::Point(p) => self.path(&[p.0], false),
            Geometry::MultiPoint(mp) => mp.iter().for_each(|p| self.path(&[p.0], false)),
            Geometry::Line(l) => self.line(&[l.start, l.end]),
            Geometry::LineString(l) => self.line(&l.0),
            Geometry::MultiLineString(ml) => ml.iter().for_each(|l| self.line(&l.0)),
            Geometry::Polygon(p) => self.polygon(p),
            Geometry::MultiPolygon(mp) => mp.iter().for_each(|p| self.polygon(p)),
            Geometry::Rect(r) => self.polygon(&r.to_polygon()),
            Geometry::Triangle(t) => self.polygon(&t.to_polygon()),
            Geometry::GeometryCollection(gc) => gc.iter().for_each(|g| self.geometry(g)),
        }
    }

    fn line(&mut self, line: &[Coord]) {
        self.path(line, on_seam(line));
    }

    fn polygon(&mut self, p: &Polygon) {
        for ring in std::iter::once(p.exterior()).chain(p.interiors()) {
            self.path(&ring.0, reads_long(ring));
        }
        if let Some(side) = goes_round(p.exterior()) {
            self.goes_round = true;
            if !p.interiors().iter().any(|r| goes_round(r).is_some()) {
                self.poles.push(side);
            }
        } else if p.interiors().iter().any(|r| goes_round(r).is_some()) {
            self.goes_round = true;
        }
    }

    fn path(&mut self, path: &[Coord], long: bool) {
        if let [c] = path {
            self.arcs.push((c.x, c.x));
        }
        for w in path.windows(2) {
            let (lo, hi) = (w[0].x.min(w[1].x), w[0].x.max(w[1].x));
            if step(w[0], w[1], long).1 == 0. {
                self.arcs.push((lo, hi));
                self.crosses_zero |= lo < 0. && hi >= 0.;
            } else {
                self.arcs.extend([(-180., lo), (hi, 180.)]);
                self.crosses_seam = true;
            }
        }
    }
}

/// Whether every vertex is on the antimeridian. Such a path has no width
/// the short way: the equator as two points has nowhere else to go.
fn on_seam(path: &[Coord]) -> bool {
    path.iter().all(|c| c.x.abs() >= 180. - EPS)
}

/// An edge from one side of the map to the other on a single meridian,
/// or along a pole.
fn two_readings(a: Coord, b: Coord) -> bool {
    let dx = (a.x - b.x).abs();
    dx >= 360. - EPS || (dx > 180. && a.y * b.y > 0. && at_pole(a) && at_pole(b))
}

fn at_pole(c: Coord) -> bool {
    c.y.abs() >= 90. - EPS
}

/// The change of longitude along an edge, and the turns of 360° that the
/// short way adds to it.
fn step(a: Coord, b: Coord, long: bool) -> (f64, f64) {
    let dx = b.x - a.x;
    if dx.abs() <= 180. || (long && two_readings(a, b)) {
        (dx, 0.)
    } else {
        (dx - 360. * dx.signum(), -dx.signum())
    }
}

/// The change of longitude along every edge of a line or ring. Joins take
/// it from here, so that they agree with the stored box.
pub(crate) fn steps(path: &LineString, ring: bool) -> Vec<f64> {
    let long = if ring {
        reads_long(path)
    } else {
        on_seam(&path.0)
    };
    let edges = path.0.windows(2);
    edges.map(|w| step(w[0], w[1], long).0).collect()
}

/// Whether the edges of `ring` with [`two_readings`] run the long way.
///
/// This looks at how the ring is built and not at whether it is valid, so
/// a broken belt is still read as a belt, and the cost stays linear. The
/// signs of a region drawn on the flat map are:
///
/// - a pole among the vertices, when the short way does not close the ring;
/// - sides along −180° and 180° at the same latitudes, which would fall
///   on each other the short way, or no vertex off those two meridians;
/// - one edge from −180° to 180° with the rest of the ring on one side of
///   it, when the short way does not close the ring.
///
/// Otherwise the edge only repeats the antimeridian under its other sign.
fn reads_long(ring: &LineString) -> bool {
    if !ring.0.windows(2).any(|w| two_readings(w[0], w[1])) {
        return false;
    }
    let open = winding(ring, false) != 0.;
    if open && ring.0.iter().any(|c| at_pole(*c)) {
        return true;
    }
    if on_seam(&ring.0) {
        return true;
    }
    let mut v = ring.0.clone();
    v.dedup();
    if v.first() == v.last() {
        v.pop();
    }
    let n = v.len();
    let edge = |i: usize| (v[i], v[(i + 1) % n]);
    let across: Vec<usize> = (0..n)
        .filter(|&i| (edge(i).0.x - edge(i).1.x).abs() >= 360. - EPS)
        .collect();
    // The ranges of latitude that the ring runs over on the antimeridian,
    // when its two signs are one.
    let mut runs: Vec<(f64, f64)> = (0..n)
        .map(edge)
        .filter(|(a, b)| on_seam(&[*a, *b]))
        .map(|(a, b)| (a.y.min(b.y), a.y.max(b.y)))
        .collect();
    runs.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut reach = f64::NEG_INFINITY;
    for (south, north) in runs {
        if north.min(reach) - south > EPS {
            return true;
        }
        reach = reach.max(north);
    }
    let (true, [i]) = (open, &across[..]) else {
        return false;
    };
    let (a, b) = edge(*i);
    let above = |c: &Coord| c.y - (a.y + (c.x - a.x) / (b.x - a.x) * (b.y - a.y));
    let mut rest = (2..n).map(|k| above(&v[(i + k) % n]));
    rest.clone().all(|d| d > EPS) || rest.all(|d| d < -EPS)
}

fn winding(ring: &LineString, long: bool) -> f64 {
    let turn: f64 = ring.0.windows(2).map(|w| step(w[0], w[1], long).0).sum();
    (turn / 360.).round()
}

/// The pole a ring encloses when its edges lead all the way round the globe.
fn goes_round(ring: &LineString) -> Option<f64> {
    let long = reads_long(ring);
    let turns = winding(ring, long);
    if turns == 0. {
        return None;
    }
    let edges = ring.0.windows(2);
    let midpoint = mean_sine(edges.map(|w| (step(w[0], w[1], long).0, w[0].y, w[1].y)));
    // Only bare, single-turn rings change. Keep the old interpretation
    // for explicit closing edges and multiple turns, which joins refuse.
    let north = if !long && turns.abs() == 1. {
        polar_side(ring, turns > 0., midpoint).north
    } else {
        midpoint >= 0.
    };
    Some(if north { 90. } else { -90. })
}

pub(crate) struct PolarSide {
    pub north: bool,
    pub ambiguous: bool,
}

/// A single eastward turn has north on the left. Reversing the ring
/// changes both the direction and the sign, leaving the pole unchanged.
/// Keep the midpoint guard and also refuse joins when the two geodesic
/// sides differ by less than one thousandth of the ellipsoid.
pub(crate) fn polar_side(ring: &LineString, east: bool, midpoint: f64) -> PolarSide {
    let mut side = PolarSide {
        north: midpoint >= 0.,
        ambiguous: midpoint.abs() < 1e-3,
    };
    if ring.0.iter().any(|&p| at_pole(p)) {
        return side;
    }
    let earth = geographiclib_rs::Geodesic::wgs84();
    let (signed, _) = crate::measure::signed_ring_area_perimeter(ring, &earth);
    let difference = 1. - 2. * (signed.abs() / earth.area());
    // PolygonArea subtracts half the ellipsoid on a polar crossing.
    // A tiny cap can then have either sign, even a nonzero one. Retain
    // the old side within one ellipsoid-scale rounding unit per edge.
    let roundoff = earth.area() * f64::EPSILON * (ring.0.len() - 1) as f64;
    if signed.abs() > roundoff && difference > 0. {
        side.north = east == (signed > 0.);
    }
    side.ambiguous |= difference < 1e-3;
    side
}

/// Longitude-weighted mean sine of edge midpoints. Retained for the
/// original half-globe guard and for rings without a unique smaller side.
pub(crate) fn mean_sine(edges: impl Iterator<Item = (f64, f64, f64)>) -> f64 {
    let (area, turn) = edges.fold((0., 0.), |(area, turn), (dx, a, b)| {
        (area + dx * ((a + b) * 0.5).to_radians().sin(), turn + dx)
    });
    area / turn
}

/// The ring with every short step taken literally, so that it may run
/// past ±180. Each vertex moves by whole turns, added once, and equal
/// vertices stay equal.
fn unwrap(ring: &LineString, long: bool) -> LineString {
    let mut turns = vec![0.; ring.0.len()];
    for (i, w) in ring.0.windows(2).enumerate() {
        turns[i + 1] = turns[i] + step(w[0], w[1], long).1;
    }
    let west = ring
        .0
        .iter()
        .zip(&turns)
        .map(|(c, t)| c.x + 360. * t)
        .fold(f64::INFINITY, f64::min);
    // Start every ring in −180..180.
    let base = ((west + 180.) / 360.).floor();
    ring.0
        .iter()
        .zip(&turns)
        .map(|(c, t)| Coord {
            x: c.x + 360. * (t - base),
            y: c.y,
        })
        .collect()
}

fn east(p: &Polygon) -> Polygon {
    p.map_coords(|c| Coord {
        x: c.x + 360.,
        y: c.y,
    })
}

/// A line of a feature that covers every longitude, as one continuous
/// path that may run past 180.
pub(crate) fn lay_out_line(line: &LineString) -> LineString {
    unwrap(line, on_seam(&line.0))
}

/// A polygon of a feature that covers every longitude, as one continuous
/// shape that may run past 180, to take a point from. A ring round a pole
/// is closed along that pole. With a hole that goes round as well, both
/// are closed at the far side of the hole, which leaves the belt between
/// them. A hole is repeated in each turn of longitude in which it meets
/// the exterior ring.
pub(crate) fn lay_out(p: &Polygon) -> Polygon {
    let goes = |r: &&LineString| goes_round(r).is_some();
    let belt = Some(p.exterior()).filter(goes).and_then(|shell| {
        let hole = p.interiors().iter().find(goes)?;
        let middle = |r: &LineString| r.0.iter().map(|c| c.y).sum::<f64>() / r.0.len() as f64;
        let lats = hole.0.iter().map(|c| c.y);
        if middle(hole) > middle(shell) {
            lats.reduce(f64::max)
        } else {
            lats.reduce(f64::min)
        }
    });
    let lay = |ring: &LineString| {
        let mut path = unwrap(ring, reads_long(ring));
        if let (Some(pole), Some(&first), Some(&last)) =
            (goes_round(ring), path.0.first(), path.0.last())
        {
            let y = belt.unwrap_or(pole);
            path.0.extend([last.x, first.x].map(|x| Coord { x, y }));
            path.close();
        }
        path
    };
    let shell = lay(p.exterior());
    let Some(rect) = shell.bounding_rect() else {
        return p.clone();
    };
    let holes = p.interiors().iter().map(lay).flat_map(|hole| {
        [-360., 0., 360.].map(|turn| {
            hole.map_coords(|c| Coord {
                x: c.x + turn,
                y: c.y,
            })
        })
    });
    let meets = |hole: &LineString| {
        hole.bounding_rect()
            .is_some_and(|h| h.max().x > rect.min().x && h.min().x < rect.max().x)
    };
    Polygon::new(shell, holes.filter(meets).collect())
}

/// Whether any edge of these polygons crosses the antimeridian, so that
/// their coordinates cannot be checked as they are written.
pub(crate) fn crosses(parts: &[Polygon]) -> bool {
    parts
        .iter()
        .flat_map(|p| std::iter::once(p.exterior()).chain(p.interiors()))
        .any(|ring| {
            let long = reads_long(ring);
            let mut edges = ring.0.windows(2);
            edges.any(|w| step(w[0], w[1], long).1 != 0.)
        })
}

/// Check polygons as continuous shapes across the antimeridian: each on
/// its own, then every pair that comes near in any turn of longitude.
pub(crate) fn check_crossing(parts: &[Polygon]) -> Result<(), Fault> {
    let mut laid_out: Vec<(Polygon, Rect)> = Vec::with_capacity(parts.len());
    for p in parts {
        let lay = |r: &LineString| {
            if goes_round(r).is_some() {
                Err(Fault::GoesRound)
            } else {
                Ok(unwrap(r, reads_long(r)))
            }
        };
        let shell = lay(p.exterior())?;
        let Some(rect) = shell.bounding_rect() else {
            continue;
        };
        if rect.width() > 360. + EPS {
            return Err(Fault::MoreThanATurn);
        }
        let mut holes = Vec::with_capacity(p.interiors().len());
        for hole in p.interiors() {
            let hole = lay(hole)?;
            let fits = hole
                .bounding_rect()
                .is_none_or(|h| h.max().x <= rect.max().x && h.min().x >= rect.min().x);
            holes.push(if fits {
                hole
            } else {
                hole.map_coords(|c| Coord {
                    x: c.x + 360.,
                    y: c.y,
                })
            });
        }
        let p = Polygon::new(shell, holes);
        p.check_validation().map_err(Fault::from)?;
        laid_out.push((p, rect));
    }
    for (i, (a, ra)) in laid_out.iter().enumerate() {
        for (b, rb) in &laid_out[i + 1..] {
            let moved =
                |r: &Rect| Rect::new((r.min().x + 360., r.min().y), (r.max().x + 360., r.max().y));
            if ra.intersects(rb) {
                apart(a, b)?;
            }
            if ra.intersects(&moved(rb)) {
                apart(a, &east(b))?;
            }
            if moved(ra).intersects(rb) {
                apart(&east(a), b)?;
            }
        }
    }
    Ok(())
}

/// Two parts may meet at points, and along the antimeridian where one
/// region was cut in two.
fn apart(a: &Polygon, b: &Polygon) -> Result<(), Fault> {
    let m = a.relate(b);
    if m.get(CoordPos::Inside, CoordPos::Inside) == Dimensions::TwoDimensional {
        return Err(Fault::PartsOverlap);
    }
    if m.get(CoordPos::OnBoundary, CoordPos::OnBoundary) != Dimensions::OneDimensional {
        return Ok(());
    }
    let on_seam = |l: &Line| l.start.x == l.end.x && l.start.x.rem_euclid(360.) == 180.;
    let shared = a.lines_iter().filter(|l| !on_seam(l)).any(|la| {
        b.lines_iter().any(|lb| {
            matches!(line_intersection(la, lb),
                Some(LineIntersection::Collinear { intersection: i }) if i.start != i.end)
        })
    });
    if shared {
        Err(Fault::PartsShareAnEdge)
    } else {
        Ok(())
    }
}

/// One `[west, south, east, north]` box around two. West greater than
/// east crosses the antimeridian, in the arguments and in the result.
/// Two boxes that do not cross give the plain minimum and maximum.
pub fn join_bboxes(a: [f64; 4], b: [f64; 4]) -> [f64; 4] {
    let (s, n) = (a[1].min(b[1]), a[3].max(b[3]));
    let crosses = |x: &[f64; 4]| x[0] > x[2];
    if !crosses(&a) && !crosses(&b) {
        return [a[0].min(b[0]), s, a[2].max(b[2]), n];
    }
    let (a, b) = if crosses(&a) { (a, b) } else { (b, a) };
    let b_east = if crosses(&b) { b[2] + 360. } else { b[2] };
    let (w, e) = [0., 360.]
        .map(|d| (a[0].min(b[0] + d), (a[2] + 360.).max(b_east + d)))
        .into_iter()
        .min_by(|x, y| (x.1 - x.0).total_cmp(&(y.1 - y.0)))
        .expect("two choices");
    if e - w >= 360. {
        [-180., s, 180., n]
    } else {
        [w, s, Space::Geographic.round(e - 360.), n]
    }
}
