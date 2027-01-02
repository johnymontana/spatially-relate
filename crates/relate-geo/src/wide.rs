//! Pair joins for features at least 180° wide, or around a pole
//! (ADR 0080).
//!
//! No single longitude interval holds such a feature without a cut, and
//! the planar predicates read a cut as a boundary. [`Wide`] therefore
//! keeps the feature as the directed edges of its true boundary on the
//! longitude cylinder, interior to the left. Edges that only close the
//! chart (along a meridian where both sides meet, along a pole) are
//! dropped.
//! Every comparison opens that boundary on a meridian far from the piece
//! it is compared with, so no cut edge ever lies where the other shape
//! is. Vertices are never moved: only points on a cut are computed.

use crate::longitude::{self, mean_sine};
use crate::measure;
use crate::predicate::{self, Overlap, Predicate};
use crate::seam;
use crate::simplify::LocalFrame;
use crate::space::Space;
use geo::coordinate_position::{CoordPos, CoordinatePosition};
use geo::dimensions::{Dimensions, HasDimensions};
use geo::{
    Area, BooleanOps, BoundingRect, Coord, Distance, Euclidean, Geometry, Line, LineString,
    MapCoords, MultiLineString, MultiPoint, MultiPolygon, Point, Polygon, Rect, Relate,
};
use rstar::primitives::GeomWithData;
use rstar::{RTree, AABB};
use std::collections::HashMap;

/// A refusal that names what to change.
type Refusal = &'static str;

const COLLECTION: Refusal =
    "a GeometryCollection at least 180° wide. Split it into features of one geometry type before joining";
const FULL_EDGE: Refusal =
    "one edge joins 180° to -180° and does not follow a pole, so it may run all the way around or stay in place. Add vertices along it if it goes around, or give both ends the same sign if it does not, before joining";
const TURNS: Refusal =
    "a ring goes around the globe more than once. Split into smaller features before joining";
const HEMISPHERE: Refusal =
    "a ring around the globe leaves about half of it on each side. Split into smaller features before joining";
const OUTSIDE: Refusal =
    "a hole around a pole lies outside its polygon. Split into smaller features before joining";
const EMPTY: Refusal =
    "a polygon at least 180° wide that encloses no area. Repair it before joining";
const INVALID: Refusal =
    "the rings cross or overlap, so the shape at least 180° wide cannot be cut. Repair it before joining";

/// Lunes per feature when both sides of a pair are wide, and the turns of
/// the globe it is charted in, each centred on a lune.
const LUNES: usize = 4;
const LUNE: f64 = 360.0 / LUNES as f64;
/// Keep lune edges off the meridians that data is usually cut on.
const LUNE_START: f64 = 0.012_345_678_9;
/// Neighbouring lunes overlap, so no point of a feature is only on a cut.
const LUNE_OVERLAP: f64 = 0.01;
/// How far a window for an area reaches past the piece it is clipped to.
const MARGIN: f64 = 0.5;
/// Edges are measured in pieces this long, in degrees of longitude.
const MEASURED_STEP: f64 = 0.25;
/// Where a window closes when the pole itself is interior.
const BEYOND_POLE: f64 = 91.0;

/// A feature prepared once for the index and the predicates.
#[derive(Debug, Clone)]
pub enum Shape {
    /// Narrower than 180°, or in a local frame: one planar geometry.
    Narrow(Geometry),
    Wide(Box<Wide>),
}

impl Shape {
    /// [`seam::prepare`], except that a wide feature is kept as its
    /// boundary on the cylinder instead of being refused.
    pub fn prepare(g: Geometry, space: Space) -> Result<Self, Refusal> {
        match seam::narrow(g, space)? {
            Ok(g) => Ok(Self::Narrow(g)),
            Err(wide) => Ok(Self::Wide(Box::new(Wide::new(&wide)?))),
        }
    }

    /// The planar geometry, unless the shape is wide.
    pub fn narrow(&self) -> Option<&Geometry> {
        match self {
            Self::Narrow(g) => Some(g),
            Self::Wide(_) => None,
        }
    }

    /// The boxes that cover the shape. A wide shape has several, so that
    /// it does not become a candidate for everything at its latitudes.
    pub fn boxes(&self) -> Vec<Rect> {
        match self {
            Self::Narrow(g) => g.bounding_rect().into_iter().collect(),
            Self::Wide(w) => w.boxes(),
        }
    }
}

/// [`predicate::eval`] for prepared shapes.
pub fn eval(pred: Predicate, a: &Shape, b: &Shape, space: Space) -> Result<bool, Refusal> {
    if let (Shape::Narrow(a), Shape::Narrow(b)) = (a, b) {
        let (a, b) = seam::align(a, b, space);
        return Ok(predicate::eval(pred, &a, &b));
    }
    Ok(relation(a, b, needs_b_in_a(pred)).holds(pred))
}

/// [`predicate::touches_within_in`] for prepared shapes.
pub fn touches_within(a: &Shape, b: &Shape, tol_m: f64, space: Space) -> Result<bool, Refusal> {
    if let (Shape::Narrow(a), Shape::Narrow(b)) = (a, b) {
        let (a, b) = seam::align(a, b, space);
        return Ok(predicate::touches_within_in(&a, &b, tol_m, space));
    }
    let r = relation(a, b, false);
    if r.holds(Predicate::Touches) {
        return Ok(true);
    }
    if tol_m <= 0.0 || (r.a, r.b) != (Dimensions::TwoDimensional, Dimensions::TwoDimensional) {
        return Ok(false);
    }
    if !r.meet {
        return Ok(shared_boundary(a, b, tol_m).1);
    }
    let reach = perimeter_m(a).min(perimeter_m(b));
    Ok(overlap_area(a, b)? <= tol_m * reach)
}

/// [`predicate::overlap_in`] for prepared shapes. A pair with a wide
/// side measures each shared stretch in a frame of its own, since no one
/// frame suits both.
pub fn overlap(a: &Shape, b: &Shape, tol_m: f64, space: Space) -> Result<Overlap, Refusal> {
    if let (Shape::Narrow(a), Shape::Narrow(b)) = (a, b) {
        let (a, b) = seam::align(a, b, space);
        return Ok(predicate::overlap_in(&a, &b, tol_m, space));
    }
    if dimensions(a) != Dimensions::TwoDimensional || dimensions(b) != Dimensions::TwoDimensional {
        return Ok(Overlap {
            area_m2: None,
            fraction: None,
            shared_boundary_m: None,
        });
    }
    let area = overlap_area(a, b)?;
    let whole = match a {
        Shape::Narrow(g) => area_m2(&predicate::as_multi_polygon(g).ok_or(COLLECTION)?),
        Shape::Wide(w) => w.area_m2()?,
    };
    Ok(Overlap {
        area_m2: Some(area),
        fraction: (whole > 0.0).then_some(area / whole),
        shared_boundary_m: Some(shared_boundary(a, b, tol_m.max(0.0)).0),
    })
}

/// [`measure::geometry_distance_in`] for prepared shapes. With a wide
/// side only an intersection has an answer: zero.
pub fn distance_m(a: &Shape, b: &Shape, space: Space) -> Result<Option<f64>, Refusal> {
    if let (Shape::Narrow(a), Shape::Narrow(b)) = (a, b) {
        return Ok(measure::geometry_distance_in(a, b, space));
    }
    Ok(relation(a, b, false).meet.then_some(0.0))
}

fn needs_b_in_a(pred: Predicate) -> bool {
    matches!(
        pred,
        Predicate::Contains
            | Predicate::Covers
            | Predicate::Equals
            | Predicate::Overlaps
            | Predicate::Crosses
    )
}

fn dimensions(s: &Shape) -> Dimensions {
    match s {
        Shape::Narrow(g) => g.dimensions(),
        Shape::Wide(w) => w.dimensions(),
    }
}

/// What the named predicates need to know about a pair. Each field can
/// be combined over pieces: `interiors` and `meet` hold when any piece
/// has them, containment when every piece does.
struct Relation {
    a: Dimensions,
    b: Dimensions,
    /// The dimension of the intersection of the interiors.
    interiors: Dimensions,
    meet: bool,
    a_in_b: bool,
    b_in_a: bool,
}

impl Relation {
    fn holds(&self, pred: Predicate) -> bool {
        use Dimensions::{Empty, OneDimensional, ZeroDimensional};
        let inner = self.interiors != Empty;
        match pred {
            Predicate::Intersects => self.meet,
            Predicate::Touches => self.meet && !inner,
            Predicate::Within => self.a_in_b && inner,
            Predicate::Contains => self.b_in_a && inner,
            Predicate::CoveredBy => self.a_in_b,
            Predicate::Covers => self.b_in_a,
            Predicate::Equals => self.a_in_b && self.b_in_a,
            Predicate::Overlaps => {
                self.a == self.b
                    && inner
                    && (self.a != OneDimensional || self.interiors == OneDimensional)
                    && !self.a_in_b
                    && !self.b_in_a
            }
            Predicate::Crosses if self.a < self.b => inner && !self.a_in_b,
            Predicate::Crosses if self.a > self.b => inner && !self.b_in_a,
            Predicate::Crosses => self.a == OneDimensional && self.interiors == ZeroDimensional,
        }
    }
}

fn relation(a: &Shape, b: &Shape, b_in_a: bool) -> Relation {
    let mut r = Relation {
        a: dimensions(a),
        b: dimensions(b),
        interiors: Dimensions::Empty,
        meet: false,
        a_in_b: false,
        b_in_a: false,
    };
    let contact = match (a, b) {
        (Shape::Narrow(n), Shape::Wide(w)) => {
            r.a_in_b = narrow_in(n, w, &mut r);
            poles_of(n)
                .iter()
                .zip(w.poles)
                .any(|(n, w)| *n && w != Pole::Clear)
        }
        // A feature this wide never fits in a narrower one.
        (Shape::Wide(w), Shape::Narrow(n)) => {
            r.b_in_a = narrow_in(n, w, &mut r);
            poles_of(n)
                .iter()
                .zip(w.poles)
                .any(|(n, w)| *n && w != Pole::Clear)
        }
        (Shape::Wide(x), Shape::Wide(y)) => {
            r.a_in_b = wide_in(x, y, &mut r);
            if b_in_a && r.meet {
                r.b_in_a = wide_in(y, x, &mut r);
            }
            x.poles
                .iter()
                .zip(y.poles)
                .any(|(x, y)| *x != Pole::Clear && y != Pole::Clear)
        }
        (Shape::Narrow(_), Shape::Narrow(_)) => unreachable!("narrow pairs are planar"),
    };
    // Every meridian reaches the pole, so longitudes need not agree there.
    r.meet |= contact;
    r
}

/// Whether each of the two poles, south first, is a point of the shape.
fn poles_of(g: &Geometry) -> [bool; 2] {
    g.bounding_rect()
        .map_or([false; 2], |r| [r.min().y <= -90.0, r.max().y >= 90.0])
}

/// Relate a narrow shape to the wide one around it. True when the wide
/// one covers it.
fn narrow_in(n: &Geometry, w: &Wide, r: &mut Relation) -> bool {
    let Some((n, chart)) = w.charted(n) else {
        return false;
    };
    let m = n.relate(chart);
    r.interiors = r.interiors.max(m.get(CoordPos::Inside, CoordPos::Inside));
    r.meet |= m.is_intersects();
    m.is_coveredby()
}

/// Relate every lune of `a` to the turn of `b` centred on it.
fn wide_in(a: &Wide, b: &Wide, r: &mut Relation) -> bool {
    let mut all = true;
    for (piece, around) in a.lunes.iter().zip(&b.seamed) {
        if piece.is_empty() {
            continue;
        }
        if around.is_empty() {
            all = false;
            continue;
        }
        let m = piece.relate(around);
        r.interiors = r.interiors.max(m.get(CoordPos::Inside, CoordPos::Inside));
        r.meet |= m.is_intersects();
        all &= m.is_coveredby();
    }
    all
}

fn overlap_area(a: &Shape, b: &Shape) -> Result<f64, Refusal> {
    let narrow = |n: &Geometry, w: &Wide| {
        let (n, around) = w.around(n)?;
        Ok(intersection_area(&n, &around))
    };
    match (a, b) {
        (Shape::Narrow(n), Shape::Wide(w)) | (Shape::Wide(w), Shape::Narrow(n)) => narrow(n, w),
        (Shape::Wide(a), Shape::Wide(b)) => {
            let mut total = 0.0;
            for tile in a.tiles()? {
                let Some(r) = tile.bounding_rect() else {
                    continue;
                };
                let around = b.window(r.min().x - MARGIN, r.max().x + MARGIN, &[])?;
                total += intersection_area(&tile, &around);
            }
            Ok(total)
        }
        (Shape::Narrow(_), Shape::Narrow(_)) => unreachable!("narrow pairs are planar"),
    }
}

fn intersection_area(a: &Geometry, b: &Geometry) -> f64 {
    match (
        predicate::as_multi_polygon(a),
        predicate::as_multi_polygon(b),
    ) {
        (Some(a), Some(b)) if !a.is_empty() && !b.is_empty() => area_m2(&a.intersection(&b)),
        _ => 0.0,
    }
}

/// Geodesic area of edges as the chart draws them. An overlay drops the
/// vertices along a straight edge, and the geodesic between what is left
/// of a parallel would bulge toward the pole. The strip a window adds
/// beyond a pole does not count.
fn area_m2(mp: &MultiPolygon) -> f64 {
    let ring = |r: &LineString| {
        let mut points: Vec<Coord> = Vec::with_capacity(r.0.len());
        for l in r.lines() {
            let n = ((l.end.x - l.start.x).abs() / MEASURED_STEP)
                .ceil()
                .max(1.0);
            points.extend((0..n as usize).map(|i| {
                let c = l.start + l.delta() * (i as f64 / n);
                Coord {
                    x: c.x,
                    y: c.y.clamp(-90.0, 90.0),
                }
            }));
        }
        LineString(points)
    };
    mp.iter()
        .map(|p| {
            let holes = p.interiors().iter().map(ring).collect();
            measure::geodesic_area_m2(&Polygon::new(ring(p.exterior()), holes))
        })
        // An empty sum is -0.0.
        .fold(0.0, |total, area| total + area)
}

/// The true boundary of a shape, in degrees.
fn boundary(s: &Shape) -> Vec<Line> {
    match s {
        Shape::Wide(w) => w.edges.iter().map(|e| e.at(0)).collect(),
        Shape::Narrow(g) => predicate::as_multi_polygon(g)
            .iter()
            .flat_map(predicate::rings)
            .flat_map(|r| r.lines())
            .filter(|l| !along_pole(l.start, l.end))
            .collect(),
    }
}

fn perimeter_m(s: &Shape) -> f64 {
    boundary(s)
        .iter()
        .map(|l| measure::geodesic_distance_m(l.start, l.end))
        .sum()
}

/// The shared length, and whether the boundaries come within `tol`.
fn shared_boundary(a: &Shape, b: &Shape, tol: f64) -> (f64, bool) {
    let (other, wide) = match (a, b) {
        (other, Shape::Wide(w)) | (Shape::Wide(w), other) => (other, w),
        _ => unreachable!("narrow pairs are planar"),
    };
    let (mut total, mut near) = (0.0, false);
    for l in boundary(other) {
        let (w, s, e, n) = measure::expand_rect_m(&l.bounding_rect(), tol);
        // Around a pole the box is the whole globe, as one fixed turn of
        // it. Every turn of every edge there then needs a look, because
        // `l` may lie on another one.
        let (w, e) = if e - w >= 360.0 {
            (f64::NEG_INFINITY, f64::INFINITY)
        } else {
            (w, e)
        };
        for turn in [-360.0, 0.0, 360.0] {
            let found = AABB::from_corners([w + turn, s], [e + turn, n]);
            for hit in wide.tree.locate_in_envelope_intersecting(found) {
                let edge = wide.edges[hit.data].at(0);
                let edge = edge.map_coords(|c| Coord {
                    x: c.x - turn,
                    y: c.y,
                });
                // Judge closeness where the two edges actually run together.
                let r = l.bounding_rect();
                let q = edge.bounding_rect();
                let middle = |lo: f64, hi: f64, l2: f64, h2: f64| (lo.max(l2) + hi.min(h2)) / 2.0;
                let frame = LocalFrame::at(
                    middle(r.min().x, r.max().x, q.min().x, q.max().x),
                    middle(r.min().y, r.max().y, q.min().y, q.max().y),
                );
                let metric = |l: &Line| Line::new(frame.forward(l.start), frame.forward(l.end));
                let (x, y) = (metric(&l), metric(&edge));
                total += predicate::segment_overlap(&x, &y, tol);
                near = near || Euclidean.distance(&x, &y) <= tol;
            }
        }
    }
    (total, near || total > 0.0)
}

/// A longitude as a position in [0, 360) and whole turns. Two copies of
/// one vertex give the same bits for the same turn, whether they were
/// stored west of Greenwich or already moved east by [`seam::prepare`].
fn turn(x: f64) -> (f64, i32) {
    if x < 0.0 {
        let east = x + 360.0;
        if east >= 360.0 {
            (0.0, 0)
        } else {
            (east, -1)
        }
    } else if x >= 360.0 {
        (x - 360.0, 1)
    } else {
        // Adding zero turns -0.0 into 0.0.
        (x + 0.0, 0)
    }
}

fn unturn(x: f64, turns: i32) -> f64 {
    if turns == 0 {
        x
    } else {
        x + 360.0 * f64::from(turns)
    }
}

fn along_pole(a: Coord, b: Coord) -> bool {
    a.y == b.y && a.y.abs() >= 90.0
}

/// A directed edge on the cylinder.
#[derive(Debug, Clone, Copy)]
struct Edge {
    a: Coord,
    b: Coord,
    /// Turns from `a` to `b`, besides the step between their positions.
    turns: i32,
}

impl Edge {
    fn at(&self, turns: i32) -> Line {
        Line::new(
            Coord {
                x: unturn(self.a.x, turns),
                y: self.a.y,
            },
            Coord {
                x: unturn(self.b.x, turns + self.turns),
                y: self.b.y,
            },
        )
    }

    fn reversed(&self) -> Self {
        Self {
            a: self.b,
            b: self.a,
            turns: -self.turns,
        }
    }

    /// The latitude at a longitude inside this copy of the edge, the same
    /// in both directions.
    fn lat_at(l: &Line, x: f64) -> f64 {
        let (w, e) = if l.start.x < l.end.x {
            (l.start, l.end)
        } else {
            (l.end, l.start)
        };
        w.y + (x - w.x) / (e.x - w.x) * (e.y - w.y)
    }
}

/// How a shape meets a pole.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Pole {
    Clear,
    Boundary,
    Interior,
}

/// A closed path on the cylinder, as drawn apart from the short way
/// across the seam.
#[derive(Debug, Clone)]
struct Ring {
    edges: Vec<Edge>,
    /// The pole a ring around the globe encloses: south or north.
    cap: Option<bool>,
}

impl Ring {
    fn new(ring: &LineString) -> Result<Self, Refusal> {
        let (edges, net, steps) = path(ring, true)?;
        match net {
            0 => {
                let (mut x, mut lo, mut hi) = (0.0f64, 0.0f64, 0.0f64);
                for s in steps {
                    x += s;
                    lo = lo.min(x);
                    hi = hi.max(x);
                }
                if hi - lo > 360.0 + 1e-9 {
                    return Err(TURNS);
                }
                Ok(Self { edges, cap: None })
            }
            1 | -1 => {
                // The side that the stored box takes as well.
                let sides = edges.iter().zip(&steps);
                let mean = mean_sine(sides.map(|(e, s)| (*s, e.a.y, e.b.y)));
                let side = longitude::polar_side(ring, net > 0, mean);
                if side.ambiguous {
                    return Err(HEMISPHERE);
                }
                Ok(Self {
                    edges,
                    cap: Some(side.north),
                })
            }
            _ => Err(TURNS),
        }
    }

    /// Whether the interior is on the left of the ring as drawn.
    fn interior_left(&self) -> bool {
        match self.cap {
            // Going east, north is on the left.
            Some(north) => {
                let east: f64 = self
                    .edges
                    .iter()
                    .map(|e| unturn(e.b.x, e.turns) - e.a.x)
                    .sum();
                (east > 0.0) == north
            }
            None => {
                let (mut x, mut twice) = (0.0, 0.0);
                for e in &self.edges {
                    let to = x + unturn(e.b.x, e.turns) - e.a.x;
                    twice += x * e.b.y - to * e.a.y;
                    x = to;
                }
                twice > 0.0
            }
        }
    }

    /// Count the ring below a position on a meridian without vertices.
    fn contains(&self, x: f64, y: f64) -> bool {
        let x = turn(x).0;
        let below = self
            .edges
            .iter()
            .flat_map(|e| (-2..=2).map(|t| e.at(t)))
            .filter(|l| (l.start.x < x) != (l.end.x < x) && Edge::lat_at(l, x) < y)
            .count();
        (below % 2 == 1) != (self.cap == Some(false))
    }
}

/// The edges of a path, its net turns around the globe and its steps.
/// Keep the steps of the stored box ([`longitude::steps`]), even when a
/// ring goes around the globe and one of its vertices is on a pole.
fn path(line: &LineString, ring: bool) -> Result<(Vec<Edge>, i32, Vec<f64>), Refusal> {
    let points = &line.0;
    let steps = longitude::steps(line, ring);
    let around = |(w, step): (&[Coord], &f64)| step.abs() == 360.0 && !along_pole(w[0], w[1]);
    if points.windows(2).zip(&steps).any(around) {
        return Err(FULL_EDGE);
    }
    let turns = (steps.iter().sum::<f64>() / 360.0).round() as i32;
    let (edges, steps) = points
        .windows(2)
        .zip(&steps)
        .map(|(w, step)| {
            let (a, b) = (turn(w[0].x).0, turn(w[1].x).0);
            let edge = Edge {
                a: Coord { x: a, y: w[0].y },
                b: Coord { x: b, y: w[1].y },
                turns: ((a + step - b) / 360.0).round() as i32,
            };
            (edge, *step)
        })
        .filter(|(e, _)| e.a != e.b || e.turns != 0)
        .unzip();
    Ok((edges, turns, steps))
}

/// Cancel the stretches of a meridian that both sides of a cut run along.
/// A region around the globe closes on ±180° or wherever its ring starts.
/// What one side alone runs along is a real boundary and stays.
fn dissolve_cuts(edges: Vec<Edge>) -> Vec<Edge> {
    let along = |e: &Edge| e.a.x == e.b.x && e.turns == 0;
    let (mut cuts, mut kept): (Vec<_>, Vec<_>) = edges.into_iter().partition(along);
    cuts.sort_by(|a, b| a.a.x.total_cmp(&b.a.x));
    for cut in cuts.chunk_by(|a, b| a.a.x == b.a.x) {
        let mut stops: Vec<(f64, i32)> = Vec::with_capacity(cut.len() * 2);
        for e in cut {
            let up = if e.b.y > e.a.y { 1 } else { -1 };
            stops.push((e.a.y.min(e.b.y), up));
            stops.push((e.a.y.max(e.b.y), -up));
        }
        stops.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut net = 0i32;
        for pair in stops.windows(2) {
            net += pair[0].1;
            if pair[0].0 == pair[1].0 {
                continue;
            }
            let at = |y| Coord { x: cut[0].a.x, y };
            let up = Edge {
                a: at(pair[0].0),
                b: at(pair[1].0),
                turns: 0,
            };
            let left = if net > 0 { up } else { up.reversed() };
            // More than one is left only where parts overlap.
            kept.extend((0..net.abs()).map(|_| left));
        }
    }
    kept
}

type IndexedEdge = GeomWithData<rstar::primitives::Rectangle<[f64; 2]>, usize>;

/// A feature at least 180° wide. See the module documentation.
#[derive(Debug, Clone)]
pub struct Wide {
    kind: Kind,
    /// South, then north.
    poles: [Pole; 2],
    /// The boundary of a polygon, or every edge of a line.
    edges: Vec<Edge>,
    /// The edges by position, for areas only.
    tree: RTree<IndexedEdge>,
    /// Vertex longitudes in [0, 360), sorted. A cut avoids them.
    meridians: Vec<f64>,
    lunes: Vec<Geometry>,
    /// The whole shape for each lune, opened on the opposite meridian.
    charts: Vec<Geometry>,
    /// The same with a vertex wherever an edge of a lune cuts, so that
    /// the cut edges of an identical shape still coincide.
    seamed: Vec<Geometry>,
}

#[derive(Debug, Clone)]
enum Kind {
    /// Exterior and holes of each part, as drawn.
    Area(Vec<(Ring, Vec<Ring>)>),
    Lines(Vec<Vec<Edge>>),
    Points(Vec<Coord>),
}

impl Wide {
    fn new(g: &Geometry) -> Result<Self, Refusal> {
        let areas = |polygons: &[Polygon]| {
            polygons
                .iter()
                .filter(|p| !p.exterior().0.is_empty())
                .map(|p| {
                    let holes = p.interiors().iter().map(Ring::new);
                    Ok((Ring::new(p.exterior())?, holes.collect::<Result<_, _>>()?))
                })
                .collect::<Result<_, _>>()
                .map(Kind::Area)
        };
        let lines = |lines: &[LineString]| {
            lines
                .iter()
                .map(|l| path(l, false).map(|(edges, ..)| edges))
                .collect::<Result<_, _>>()
                .map(Kind::Lines)
        };
        let kind = match g {
            Geometry::MultiPoint(p) => Kind::Points(
                p.iter()
                    .map(|p| Coord {
                        x: turn(p.x()).0,
                        y: p.y(),
                    })
                    .collect(),
            ),
            Geometry::Line(l) => lines(&[LineString(vec![l.start, l.end])])?,
            Geometry::LineString(l) => lines(std::slice::from_ref(l))?,
            Geometry::MultiLineString(l) => lines(&l.0)?,
            Geometry::Point(_) | Geometry::GeometryCollection(_) => return Err(COLLECTION),
            _ => areas(&predicate::as_multi_polygon(g).ok_or(COLLECTION)?.0)?,
        };
        let edges = match &kind {
            Kind::Area(parts) => {
                let mut edges = Vec::new();
                for (exterior, holes) in parts {
                    for (ring, left) in
                        std::iter::once((exterior, true)).chain(holes.iter().map(|h| (h, false)))
                    {
                        let forward = ring.interior_left() == left;
                        edges.extend(
                            ring.edges
                                .iter()
                                .filter(|e| !along_pole(e.a, e.b))
                                .map(|e| if forward { *e } else { e.reversed() }),
                        );
                    }
                }
                dissolve_cuts(edges)
            }
            Kind::Lines(lines) => lines.concat(),
            Kind::Points(_) => Vec::new(),
        };
        let mut meridians: Vec<f64> = match &kind {
            // Undissolved edges matter too: `contains` counts them.
            Kind::Area(parts) => parts
                .iter()
                .flat_map(|(e, holes)| std::iter::once(e).chain(holes))
                .flat_map(|r| r.edges.iter().map(|e| e.a.x))
                .collect(),
            Kind::Lines(_) => edges.iter().flat_map(|e| [e.a.x, e.b.x]).collect(),
            Kind::Points(p) => p.iter().map(|c| c.x).collect(),
        };
        meridians.sort_by(f64::total_cmp);
        meridians.dedup();
        let tree = match &kind {
            Kind::Area(_) => edges
                .iter()
                .enumerate()
                .map(|(i, e)| {
                    let r = e.at(0).bounding_rect();
                    let corners = ([r.min().x, r.min().y], [r.max().x, r.max().y]);
                    GeomWithData::new(
                        rstar::primitives::Rectangle::from_corners(corners.0, corners.1),
                        i,
                    )
                })
                .collect(),
            _ => Vec::new(),
        };
        let mut wide = Self {
            kind,
            poles: [Pole::Clear; 2],
            edges,
            tree: RTree::bulk_load(tree),
            meridians,
            lunes: Vec::new(),
            charts: Vec::new(),
            seamed: Vec::new(),
        };
        wide.poles = [wide.pole(-90.0), wide.pole(90.0)];
        if let Kind::Area(parts) = &wide.kind {
            let x = wide.free_meridian(LUNE_START);
            for (exterior, holes) in parts {
                for north in holes.iter().filter_map(|h| h.cap) {
                    if !exterior.contains(x, near_pole(north)) {
                        return Err(OUTSIDE);
                    }
                }
            }
        }
        for i in 0..LUNES {
            let w = LUNE_START + LUNE * i as f64;
            let cuts = [w - LUNE_OVERLAP, w + LUNE + LUNE_OVERLAP];
            let middle = w + LUNE / 2.0;
            let turn = (middle - 180.0, middle + 180.0);
            let lune = wide.window(cuts[0], cuts[1], &[])?;
            let chart = wide.window(turn.0, turn.1, &[])?;
            let seamed = wide.window(turn.0, turn.1, &cuts)?;
            wide.lunes.push(lune);
            wide.charts.push(chart);
            wide.seamed.push(seamed);
        }
        if matches!(wide.kind, Kind::Area(_)) && wide.lunes.iter().all(|g| g.is_empty()) {
            return Err(EMPTY);
        }
        Ok(wide)
    }

    fn dimensions(&self) -> Dimensions {
        match self.kind {
            Kind::Area(_) => Dimensions::TwoDimensional,
            Kind::Lines(_) => Dimensions::OneDimensional,
            Kind::Points(_) => Dimensions::ZeroDimensional,
        }
    }

    fn pole(&self, y: f64) -> Pole {
        let at = |c: &Coord| c.y == y;
        let vertex = match &self.kind {
            Kind::Points(p) => p.iter().any(at),
            _ => self.edges.iter().any(|e| at(&e.a) || at(&e.b)),
        };
        if vertex {
            Pole::Boundary
        } else if self.contains(self.free_meridian(LUNE_START), near_pole(y > 0.0)) {
            Pole::Interior
        } else {
            Pole::Clear
        }
    }

    fn contains(&self, x: f64, y: f64) -> bool {
        match &self.kind {
            Kind::Area(parts) => parts.iter().any(|(exterior, holes)| {
                exterior.contains(x, y) && !holes.iter().any(|h| h.contains(x, y))
            }),
            _ => false,
        }
    }

    /// The nearest meridian at or west of `x` that has no vertex.
    fn free_meridian(&self, mut x: f64) -> f64 {
        const CLEAR: f64 = 1e-9;
        loop {
            let at = turn(x).0;
            let i = self.meridians.partition_point(|m| *m < at - CLEAR);
            if self.meridians.get(i).is_none_or(|m| *m > at + CLEAR) {
                return x;
            }
            x -= 3.3e-8;
        }
    }

    fn boxes(&self) -> Vec<Rect> {
        let mut out: Vec<Rect> = self
            .lunes
            .iter()
            .filter_map(|g| g.bounding_rect())
            .map(|r| {
                let at = |c: Coord| Coord {
                    x: c.x,
                    y: c.y.clamp(-90.0, 90.0),
                };
                Rect::new(at(r.min()), at(r.max()))
            })
            .collect();
        for (pole, y) in self.poles.iter().zip([-90.0, 90.0]) {
            if *pole != Pole::Clear {
                out.push(Rect::new((-180.0, y), (180.0, y)));
            }
        }
        out
    }

    /// The feature cut into lunes that meet without overlapping.
    fn tiles(&self) -> Result<Vec<Geometry>, Refusal> {
        let first = self.free_meridian(LUNE_START);
        let cuts: Vec<f64> = (1..LUNES)
            .map(|i| self.free_meridian(LUNE_START + LUNE * i as f64))
            .collect();
        let west = std::iter::once(first).chain(cuts.iter().copied());
        let east = cuts.iter().copied().chain([first + 360.0]);
        west.zip(east)
            .map(|(w, e)| self.window(w, e, &[]))
            .collect()
    }

    fn area_m2(&self) -> Result<f64, Refusal> {
        Ok(self
            .tiles()?
            .iter()
            .filter_map(predicate::as_multi_polygon)
            .map(|mp| area_m2(&mp))
            .sum())
    }

    /// A narrow shape moved onto the chart whose cut is farthest from it.
    fn charted(&self, n: &Geometry) -> Option<(Geometry, &Geometry)> {
        let middle = self.turned(n, 0).bounding_rect()?.center().x;
        let lune = (middle - LUNE_START).rem_euclid(360.0) / LUNE;
        let lune = (lune as usize).min(LUNES - 1);
        let target = LUNE_START + LUNE * (lune as f64 + 0.5);
        let turns = ((target - middle) / 360.0).round() as i32;
        Some((self.turned(n, turns), &self.charts[lune]))
    }

    /// A narrow shape, and this one cut closely around it, for areas.
    fn around(&self, n: &Geometry) -> Result<(Geometry, Geometry), Refusal> {
        let n = self.turned(n, 0);
        let Some(r) = n.bounding_rect() else {
            return Ok((n, Geometry::MultiPolygon(MultiPolygon(vec![]))));
        };
        let around = self.window(r.min().x - MARGIN, r.max().x + MARGIN, &[])?;
        Ok((n, around))
    }

    /// A narrow shape moved by whole turns, with the bits that this
    /// shape's vertices have on the same turn.
    fn turned(&self, n: &Geometry, by: i32) -> Geometry {
        // A point at a pole is there at every longitude. Put it where
        // this shape's boundary arrives.
        let arrival = |c: Coord| {
            let own: &[Coord] = match &self.kind {
                Kind::Points(p) => p,
                _ => &[],
            };
            let ends = self.edges.iter().flat_map(|e| [e.a, e.b]);
            own.iter()
                .copied()
                .chain(ends)
                .find(|v| v.y == c.y)
                .unwrap_or(c)
        };
        let point = matches!(n, Geometry::Point(_) | Geometry::MultiPoint(_));
        n.map_coords(|c| {
            let c = if point && c.y.abs() == 90.0 {
                arrival(c)
            } else {
                c
            };
            let (x, turns) = turn(c.x);
            Coord {
                x: unturn(x, turns + by),
                y: c.y,
            }
        })
    }

    /// This shape between two meridians, at most one turn apart. The cuts
    /// move west by a hair where they would meet a vertex. Edges also get
    /// a vertex on each of the meridians in `splits`.
    fn window(&self, west: f64, east: f64, splits: &[f64]) -> Result<Geometry, Refusal> {
        let (west, east) = (self.free_meridian(west), self.free_meridian(east));
        let copies = || {
            let first = (west / 360.0).floor() as i32 - 2;
            let last = (east / 360.0).floor() as i32 + 1;
            first..=last
        };
        match &self.kind {
            Kind::Points(points) => Ok(Geometry::MultiPoint(MultiPoint(
                points
                    .iter()
                    .flat_map(|c| copies().map(move |t| Point::new(unturn(c.x, t), c.y)))
                    .filter(|p| west < p.x() && p.x() < east)
                    .collect(),
            ))),
            Kind::Lines(lines) => {
                let mut out: Vec<LineString> = Vec::new();
                for line in lines {
                    // A track may go around more than once. Start it on
                    // every turn from which it can reach the window.
                    let (mut at, mut least, mut most) = (0, 0, 0);
                    for e in line {
                        at += e.turns;
                        least = least.min(at);
                        most = most.max(at);
                    }
                    for start in copies().start() - most..=copies().end() - least {
                        let mut turns = start;
                        let mut open = false;
                        for e in line {
                            let whole = e.at(turns);
                            turns += e.turns;
                            let Some(l) = clip(whole, west, east) else {
                                open = false;
                                continue;
                            };
                            for l in split(&whole, l, splits) {
                                match out.last_mut() {
                                    Some(last) if open => last.0.push(l.end),
                                    _ => out.push(LineString(vec![l.start, l.end])),
                                }
                                open = true;
                            }
                            open = l.end == whole.end;
                        }
                    }
                }
                Ok(Geometry::MultiLineString(MultiLineString(out)))
            }
            Kind::Area(_) => {
                let edges = self
                    .edges
                    .iter()
                    .flat_map(|e| copies().map(|t| e.at(t)))
                    .filter_map(|l| Some((l, clip(l, west, east)?)))
                    .flat_map(|(whole, l)| split(&whole, l, splits))
                    .collect();
                let reach = |pole, y: f64| match pole {
                    Pole::Interior => BEYOND_POLE.copysign(y),
                    _ => y,
                };
                let frame = Rect::new(
                    (west, reach(self.poles[0], -90.0)),
                    (east, reach(self.poles[1], 90.0)),
                );
                let filled = || self.contains(west, 0.0);
                close(edges, frame, filled).map(Geometry::MultiPolygon)
            }
        }
    }
}

/// Between a pole and any stored vertex, which has 7 decimals.
fn near_pole(north: bool) -> f64 {
    if north {
        90.0 - 1e-9
    } else {
        -90.0 + 1e-9
    }
}

/// The part of an edge between two meridians that carry no vertex.
fn clip(l: Line, west: f64, east: f64) -> Option<Line> {
    if l.start.x.max(l.end.x) < west || l.start.x.min(l.end.x) > east {
        return None;
    }
    let inside = |c: Coord| {
        let x = c.x.clamp(west, east);
        if x == c.x {
            c
        } else {
            Coord {
                x,
                y: Edge::lat_at(&l, x),
            }
        }
    };
    Some(Line::new(inside(l.start), inside(l.end)))
}

/// Add a vertex to part of an edge at each meridian that crosses it.
fn split(whole: &Line, part: Line, meridians: &[f64]) -> Vec<Line> {
    let (lo, hi) = (part.start.x.min(part.end.x), part.start.x.max(part.end.x));
    let mut stops: Vec<Coord> = meridians
        .iter()
        .filter(|x| lo < **x && **x < hi)
        .map(|x| Coord {
            x: *x,
            y: Edge::lat_at(whole, *x),
        })
        .collect();
    if part.end.x < part.start.x {
        stops.reverse();
    }
    stops.insert(0, part.start);
    stops.push(part.end);
    stops.windows(2).map(|w| Line::new(w[0], w[1])).collect()
}

/// Close directed edges, interior to the left, along the frame they were
/// cut by. Where an edge leaves, the interior continues counter-clockwise
/// along the frame until the next edge enters.
fn close(
    mut edges: Vec<Line>,
    frame: Rect,
    filled: impl Fn() -> bool,
) -> Result<MultiPolygon, Refusal> {
    let (lo, hi) = (frame.min(), frame.max());
    let (width, height) = (hi.x - lo.x, hi.y - lo.y);
    // The distance along the frame from its south-west corner. Two edges
    // can share a point at a pole. They are ordered by where they run
    // just inside, given by `to`.
    let position = |c: Coord, to: Coord| {
        let slope = (to.x - c.x) / (to.y - c.y).abs();
        if c.x == hi.x {
            Some((width + c.y - lo.y, 0.0))
        } else if c.x == lo.x {
            Some((2.0 * width + height + hi.y - c.y, 0.0))
        } else if c.y == lo.y {
            Some((c.x - lo.x, slope))
        } else if c.y == hi.y {
            Some((width + height + hi.x - c.x, -slope))
        } else {
            None
        }
    };
    // (position, whether the edge enters, the point).
    let mut stops: Vec<((f64, f64), bool, Coord)> = Vec::new();
    for l in &edges {
        stops.extend(position(l.start, l.end).map(|p| (p, true, l.start)));
        stops.extend(position(l.end, l.start).map(|p| (p, false, l.end)));
    }
    let corners = [
        (width, Coord { x: hi.x, y: lo.y }),
        (width + height, hi),
        (2.0 * width + height, Coord { x: lo.x, y: hi.y }),
        (2.0 * (width + height), lo),
    ];
    let mut follow = |points: Vec<Coord>| {
        edges.extend(
            points
                .windows(2)
                .filter(|w| w[0] != w[1])
                .map(|w| Line::new(w[0], w[1])),
        )
    };
    if stops.is_empty() {
        if filled() {
            follow(vec![lo, corners[0].1, hi, corners[2].1, lo]);
        }
    } else {
        stops.sort_by(|a, b| {
            let key = a.0 .0.total_cmp(&b.0 .0);
            key.then(a.0 .1.total_cmp(&b.0 .1))
        });
        for (i, (from, enters, start)) in stops.iter().enumerate() {
            let (to, next, end) = stops[(i + 1) % stops.len()];
            if *enters == next {
                return Err(INVALID);
            }
            if *enters {
                continue;
            }
            let wraps = i + 1 == stops.len();
            let limit = if wraps {
                to.0 + 2.0 * (width + height)
            } else {
                to.0
            };
            let mut points = vec![*start];
            for lap in [0.0, 2.0 * (width + height)] {
                for (at, corner) in corners {
                    if from.0 < at + lap && at + lap < limit {
                        points.push(corner);
                    }
                }
            }
            points.push(end);
            follow(points);
        }
    }
    polygons(&edges)
}

fn key(c: Coord) -> (u64, u64) {
    ((c.x + 0.0).to_bits(), (c.y + 0.0).to_bits())
}

/// Join directed edges into simple rings and rings into polygons.
fn polygons(edges: &[Line]) -> Result<MultiPolygon, Refusal> {
    let mut leaving: HashMap<(u64, u64), Vec<usize>> = HashMap::with_capacity(edges.len());
    for (i, l) in edges.iter().enumerate() {
        leaving.entry(key(l.start)).or_default().push(i);
    }
    // The edge that bounds the same interior wedge: the first one
    // clockwise from where this edge came from.
    let next = |i: usize| -> Option<usize> {
        let l = &edges[i];
        let out = leaving.get(&key(l.end))?;
        if let [only] = out[..] {
            return Some(only);
        }
        let angle = |from: Coord, to: Coord| (to.y - from.y).atan2(to.x - from.x);
        let back = angle(l.end, l.start);
        let clockwise = |j: &usize| {
            let a =
                (back - angle(edges[*j].start, edges[*j].end)).rem_euclid(std::f64::consts::TAU);
            if a == 0.0 {
                std::f64::consts::TAU
            } else {
                a
            }
        };
        out.iter()
            .min_by(|a, b| clockwise(a).total_cmp(&clockwise(b)))
            .copied()
    };
    let mut used = vec![false; edges.len()];
    let mut rings: Vec<LineString> = Vec::new();
    for first in 0..edges.len() {
        if used[first] {
            continue;
        }
        let mut points = vec![edges[first].start];
        let mut seen = HashMap::from([(key(edges[first].start), 0)]);
        let mut i = first;
        loop {
            used[i] = true;
            let end = edges[i].end;
            // A ring that meets itself is an exterior and a hole.
            if let Some(&at) = seen.get(&key(end)) {
                let mut ring = points.split_off(at + 1);
                for c in &ring {
                    seen.remove(&key(*c));
                }
                ring.insert(0, points[at]);
                ring.push(points[at]);
                rings.push(LineString(ring));
            } else {
                seen.insert(key(end), points.len());
                points.push(end);
            }
            i = next(i).ok_or(INVALID)?;
            if i == first {
                break;
            }
            if used[i] {
                return Err(INVALID);
            }
        }
        if points.len() != 1 {
            return Err(INVALID);
        }
    }
    let mut exteriors: Vec<(f64, Polygon)> = Vec::new();
    let mut holes: Vec<LineString> = Vec::new();
    for ring in rings {
        let p = Polygon::new(ring, vec![]);
        let area = p.signed_area();
        if area > 0.0 {
            exteriors.push((area, p));
        } else if area < 0.0 {
            holes.push(p.into_inner().0);
        }
    }
    exteriors.sort_by(|a, b| a.0.total_cmp(&b.0));
    let bounds: Vec<Option<Rect>> = exteriors.iter().map(|(_, p)| p.bounding_rect()).collect();
    let mut owned: Vec<Vec<LineString>> = vec![Vec::new(); exteriors.len()];
    for hole in holes {
        let encloses = |p: &Polygon| {
            hole.lines()
                .flat_map(|l| [l.start, (l.start + l.end) / 2.0])
                .map(|c| p.coordinate_position(&c))
                .find(|at| *at != CoordPos::OnBoundary)
                == Some(CoordPos::Inside)
        };
        // Smallest first, so an island inside a hole keeps its own holes.
        let owner = if exteriors.len() == 1 {
            Some(0)
        } else {
            let inner = hole.bounding_rect();
            (0..exteriors.len()).find(|i| {
                let fits = match (bounds[*i], inner) {
                    (Some(o), Some(h)) => {
                        o.min().x <= h.min().x
                            && o.min().y <= h.min().y
                            && o.max().x >= h.max().x
                            && o.max().y >= h.max().y
                    }
                    _ => false,
                };
                fits && encloses(&exteriors[*i].1)
            })
        };
        owned[owner.ok_or(INVALID)?].push(hole);
    }
    Ok(MultiPolygon(
        exteriors
            .into_iter()
            .zip(owned)
            .map(|((_, p), holes)| Polygon::new(p.into_inner().0, holes))
            .collect(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::index::SpatialIndex;
    use crate::model::StoredGeometry;
    use crate::wkt_io::parse;
    use geo::Validation;
    use std::str::FromStr;

    const WGS: Space = Space::Geographic;

    fn stored(wkt: &str) -> Geometry {
        parse(&StoredGeometry::encode(&parse(wkt).unwrap()).unwrap().geom).unwrap()
    }

    fn shape(wkt: &str) -> Shape {
        Shape::prepare(stored(wkt), WGS).unwrap()
    }

    fn holds(pred: &str, a: &Shape, b: &Shape) -> bool {
        eval(Predicate::from_str(pred).unwrap(), a, b, WGS).unwrap()
    }

    /// A box with a vertex every `step` degrees along its parallels.
    fn band(w: i32, s: i32, e: i32, n: i32, step: usize) -> String {
        let mut c: Vec<String> = (w..=e).step_by(step).map(|x| format!("{x} {s}")).collect();
        c.extend((w..=e).rev().step_by(step).map(|x| format!("{x} {n}")));
        c.push(format!("{w} {s}"));
        format!("POLYGON(({}))", c.join(","))
    }

    /// The same cap three ways: closed along the pole as RFC 7946 files
    /// draw it, and as a plain ring around the pole in both windings.
    fn caps() -> Vec<Shape> {
        let ring = |xs: &[i32]| {
            let c: Vec<String> = xs.iter().map(|x| format!("{x} -60")).collect();
            format!("POLYGON(({}))", c.join(","))
        };
        vec![
            shape(&band(-180, -90, 180, -60, 30)),
            shape("POLYGON((-180 -90,180 -90,180 -60,90 -60,0 -60,-90 -60,-180 -60,-180 -90))"),
            shape(&ring(&[-170, -60, 60, 170, -170])),
            shape(&ring(&[170, 60, -60, -170, 170])),
        ]
    }

    #[test]
    fn a_cap_has_no_boundary_at_the_seam_or_the_pole() {
        for (i, cap) in caps().iter().enumerate() {
            let Shape::Wide(w) = cap else { panic!("{i}") };
            assert_eq!(w.poles, [Pole::Interior, Pole::Clear], "{i}");
            for x in ["-180", "180", "179.5", "0", "-0.0000001", "12.3"] {
                for (y, within) in [(-90, true), (-75, true), (-60, false)] {
                    let p = shape(&format!("POINT({x} {y})"));
                    assert_eq!(holds("within", &p, cap), within, "{i} {x} {y}");
                    assert_eq!(holds("contains", cap, &p), within, "{i} {x} {y}");
                    assert_eq!(holds("touches", &p, cap), !within, "{i} {x} {y}");
                    assert!(holds("coveredBy", &p, cap), "{i} {x} {y}");
                    assert!(!holds("covers", &p, cap), "{i} {x} {y}");
                }
                let out = shape(&format!("POINT({x} -59)"));
                assert!(!holds("intersects", &out, cap), "{i} {x}");
            }
            for other in caps() {
                assert!(holds("equals", cap, &other));
                assert!(!holds("overlaps", cap, &other) && !holds("touches", cap, &other));
            }
        }
    }

    #[test]
    fn neighbours_of_a_cap_share_the_whole_parallel() {
        let ring = shape(&band(-180, -60, 180, -50, 10));
        let boxed = shape("POLYGON((170 -60,-170 -60,-170 -50,170 -50,170 -60))");
        // A parallel at 60° south is 360 × 55,800 m long.
        let parallel = 20_088_000.0;
        for cap in caps() {
            for (other, share) in [(&ring, 1.0), (&boxed, 20.0 / 360.0)] {
                for (a, b) in [(&cap, other), (other, &cap)] {
                    assert!(holds("touches", a, b) && !holds("within", a, b));
                    assert!(touches_within(a, b, 0.05, WGS).unwrap());
                    let o = overlap(a, b, 0.05, WGS).unwrap();
                    assert!(o.area_m2.unwrap() < 1.0);
                    let length = o.shared_boundary_m.unwrap();
                    let want = parallel * share;
                    assert!((length / want - 1.0).abs() < 1e-3, "{length} {want}");
                }
            }
        }
    }

    #[test]
    fn a_tolerance_applies_across_a_gap_and_a_sliver() {
        let cap = shape(&band(-180, -90, 180, -60, 10));
        // 1e-7° of latitude is 11 mm.
        for (south, tol, touches) in [
            ("-59.9999999", 0.05, true),
            ("-60.0000001", 0.05, true),
            ("-59.9999999", 0.0, false),
            ("-60.0000001", 0.0, false),
            ("-59.99999", 0.05, false),
            ("-60.00001", 0.05, false),
        ] {
            let b = shape(&format!(
                "POLYGON((170 {south},-170 {south},-170 -50,170 -50,170 {south}))"
            ));
            for (a, b) in [(&cap, &b), (&b, &cap)] {
                assert_eq!(
                    touches_within(a, b, tol, WGS).unwrap(),
                    touches,
                    "{south} {tol}"
                );
            }
        }
    }

    #[test]
    fn measures_match_the_stored_ones() {
        for wkt in [
            band(-180, -90, 180, -60, 1),
            band(-180, -65, 180, -56, 1),
            band(-120, -10, 130, 20, 1),
            band(-180, 60, 180, 90, 1),
        ] {
            let g = stored(&wkt);
            let area = StoredGeometry::encode(&g).unwrap().area_m2.unwrap();
            let Shape::Wide(w) = Shape::prepare(g, WGS).unwrap() else {
                panic!("{wkt}")
            };
            let split = w.area_m2().unwrap();
            // Stored edges of 1° follow geodesics, a little off the parallel.
            assert!((split / area - 1.0).abs() < 1e-4, "{split} {area}");
            let same = Shape::Wide(w);
            let o = overlap(&same, &same, 0.05, WGS).unwrap();
            let ratio = o.area_m2.unwrap() / area;
            assert!((ratio - 1.0).abs() < 1e-4, "{ratio} {wkt:.60}");
            assert!((o.fraction.unwrap() - 1.0).abs() < 1e-6);
        }
    }

    /// Away from ±180° and the poles, the chart a region is drawn on is
    /// right as it stands.
    #[test]
    fn drawn_regions_hold_what_their_chart_holds() {
        let file = include_str!("../../../fixtures/circumpolar.csv");
        let wkt: Vec<&str> = file.split('"').skip(1).step_by(2).collect();
        let mut shapes = Vec::new();
        // The two rings that start at 0 cross ±180°, so the plane draws
        // another region. The suites that import the file expect their pairs.
        for w in wkt.iter().filter(|w| !w.contains("((0 ")) {
            let drawn = stored(w);
            let shape = Shape::prepare(drawn.clone(), WGS).unwrap();
            let mut inside = 0;
            for x in (-179..180).step_by(6) {
                for y in (-89..90).step_by(2) {
                    let p = Geometry::Point(Point::new(f64::from(x), f64::from(y)));
                    let want = predicate::eval(Predicate::Within, &p, &drawn);
                    let pin = Shape::Narrow(p.clone());
                    assert_eq!(holds("within", &pin, &shape), want, "{p:?} {w}");
                    inside += i32::from(want);
                }
            }
            assert!(inside > 0, "{w}");
            shapes.push((drawn, shape));
        }
        assert_eq!(shapes.len(), 7);
        // The regions tile, so no pair overlaps and every one equals itself.
        for (i, (_, a)) in shapes.iter().enumerate() {
            for (j, (_, b)) in shapes.iter().enumerate() {
                assert_eq!(holds("equals", a, b), i == j);
                assert_eq!(holds("covers", a, b), i == j);
                assert!(!holds("overlaps", a, b));
            }
        }
    }

    #[test]
    fn a_sector_meets_others_at_the_pole_it_reaches() {
        let sector = shape("POLYGON((0 60,90 60,180 60,-160 60,-160 90,180 90,90 90,0 90,0 60))");
        let apart = shape(
            "POLYGON((250 60,300 60,300 90,250 90,250 60))"
                .replace("250", "-110")
                .replace("300", "-60")
                .as_str(),
        );
        assert!(holds("touches", &sector, &apart) && holds("touches", &apart, &sector));
        for x in [-100, 50] {
            let pole = shape(&format!("POINT({x} 90)"));
            assert!(holds("touches", &pole, &sector), "{x}");
            assert!(holds("coveredBy", &pole, &sector), "{x}");
        }
        // A cap with a wedge cut out of it, up to the pole.
        let wedge = "POLYGON((-180 90,-180 60,-90 60,0 60,90 60,180 60,180 90,-180 90),(10 70,40 70,20 90,10 70))";
        let cap = shape(wedge);
        assert!(holds("touches", &shape("POINT(-77 90)"), &cap));
        assert!(holds("within", &shape("POINT(-77 89)"), &cap));
        assert!(holds("within", &shape("POINT(25 65)"), &cap));
        assert!(!holds("intersects", &shape("POINT(25 75)"), &cap));
        assert!(holds(
            "touches",
            &shape("POLYGON((10 70,40 70,20 90,10 70))"),
            &cap
        ));
    }

    /// A sector between two latitudes, east from one meridian to another,
    /// stored in -180..180.
    fn sector(w: f64, e: f64, base: &str, top: &str) -> Shape {
        let corner = |i: i32, y: &str| {
            let x = w + (e - w) * f64::from(i) / 4.0;
            format!("{:.7} {y}", if x > 180.0 { x - 360.0 } else { x })
        };
        let south = (0..=4).map(|i| corner(i, base));
        let north = (0..=4).rev().map(|i| corner(i, top));
        let c: Vec<String> = south.chain(north).chain([corner(0, base)]).collect();
        shape(&format!("POLYGON(({}))", c.join(",")))
    }

    /// Every meridian reaches the pole, so a search around it says nothing
    /// about which turn of an edge lies beside the other one.
    #[test]
    fn meridians_shared_up_to_a_pole_count_at_any_longitude() {
        let at = |y| Coord { x: 0.0, y };
        let arc = measure::geodesic_distance_m(at(60.0), at(90.0));
        let shared = |a: &Shape, b: &Shape| {
            let length = |a, b| overlap(a, b, 0.05, WGS).unwrap().shared_boundary_m.unwrap();
            let (there, back) = (length(a, b), length(b, a));
            assert!((there - back).abs() < 1.0, "{there} {back}");
            there / arc
        };
        for start in (-180..180).step_by(10) {
            let w = f64::from(start);
            let wide = sector(w, w + 200.0, "60", "90");
            let rest = sector(w + 200.0, w + 360.0, "60", "90");
            let part = sector(w + 200.0, w + 250.0, "60", "90");
            let halves = [
                sector(w, w + 180.0, "60", "90"),
                sector(w + 180.0, w + 360.0, "60", "90"),
            ];
            assert!(matches!(
                (&wide, &rest, &halves),
                (
                    Shape::Wide(_),
                    Shape::Narrow(_),
                    [Shape::Wide(_), Shape::Wide(_)]
                )
            ));
            for (a, b, meridians) in [
                (&wide, &rest, 2.0),
                (&wide, &part, 1.0),
                (&halves[0], &halves[1], 2.0),
            ] {
                let got = shared(a, b);
                assert!((got - meridians).abs() < 1e-3, "{start} {got} {meridians}");
            }
        }
        // Two features that are wide only because of a distant part.
        let a = shape("MULTIPOLYGON(((-100 60,-70 60,-70 90,-100 90,-100 60)),((100 0,110 0,110 10,100 10,100 0)))");
        let b = shape("MULTIPOLYGON(((-70 60,-40 60,-40 90,-70 90,-70 60)),((100 -30,110 -30,110 -20,100 -20,100 -30)))");
        assert!((shared(&a, &b) - 1.0).abs() < 1e-3);
    }

    /// At 70° north, 1e-7° of longitude is 4 mm and 1e-5° is 38 cm. Only
    /// the side that runs toward the pole is near the other sector.
    #[test]
    fn a_tolerance_applies_beside_a_pole_at_any_longitude() {
        for start in (-180..180).step_by(10) {
            let w = f64::from(start);
            // Near enough to the pole to be searched for at every meridian.
            let narrow = sector(w + 260.0, w + 360.0, "60", "89.99999");
            for (gap, touches) in [(1e-7, true), (1e-5, false)] {
                let wide = sector(w + gap, w + 200.0, "70", "80");
                assert!(!holds("intersects", &narrow, &wide), "{start} {gap}");
                for (a, b) in [(&narrow, &wide), (&wide, &narrow)] {
                    let got = touches_within(a, b, 0.05, WGS).unwrap();
                    assert_eq!(got, touches, "{start} {gap}");
                }
            }
        }
    }

    #[test]
    fn scattered_parts_and_world_tracks_join() {
        let france = shape(
            "MULTIPOLYGON(((0 45,5 45,5 50,0 50,0 45)),((55 -22,56 -22,56 -21,55 -21,55 -22)),((-150 -18,-149 -18,-149 -17,-150 -17,-150 -18)),((165 -22,167 -22,167 -20,165 -20,165 -22)))",
        );
        assert!(matches!(france, Shape::Wide(_)));
        assert!(holds("within", &shape("POINT(166 -21)"), &france));
        assert!(!holds("intersects", &shape("POINT(100 -21)"), &france));
        // The parts inside the other shape must not pass for the whole.
        let paris = shape("POLYGON((-10 40,10 40,10 55,-10 55,-10 40))");
        assert!(holds("overlaps", &paris, &france) && holds("overlaps", &france, &paris));
        assert!(!holds("contains", &paris, &france) && !holds("within", &france, &paris));
        let track = shape("MULTILINESTRING((0 0,90 10,180 0),(-180 0,-90 -10,0 0))");
        assert!(holds("crosses", &track, &paris) == holds("crosses", &paris, &track));
        assert!(!holds("intersects", &track, &paris));
        let gulf = shape("POLYGON((-5 -5,5 -5,5 5,-5 5,-5 -5))");
        assert!(holds("crosses", &track, &gulf) && holds("crosses", &gulf, &track));
        // The track is closed, so the point where it ends is interior.
        assert!(holds("within", &shape("POINT(0 0)"), &track));
        let pins = shape("MULTIPOINT((0 0),(120 0),(-120 0))");
        assert!(holds("intersects", &pins, &gulf) && holds("crosses", &pins, &gulf));
        assert!(holds("intersects", &pins, &track) && !holds("coveredBy", &pins, &track));
    }

    #[test]
    fn what_stays_out_of_reach_is_refused() {
        for (wkt, why) in [
            (
                "POLYGON((-180 -60,180 -60,180 -50,-180 -50,-180 -60))",
                FULL_EDGE,
            ),
            ("LINESTRING(-180 0,180 0)", FULL_EDGE),
            ("POLYGON((0 0,120 0,-120 0,0 0))", HEMISPHERE),
            (
                "GEOMETRYCOLLECTION(POINT(0 0),POINT(120 0),POINT(-120 0))",
                COLLECTION,
            ),
            (
                "POLYGON((0 60,120 60,-120 60,0 60),(0 -60,120 -60,-120 -60,0 -60))",
                OUTSIDE,
            ),
        ] {
            let refused = Shape::prepare(parse(wkt).unwrap(), WGS).unwrap_err();
            assert_eq!(refused, why, "{wkt}");
        }
        // With the closing edges along the poles there is no doubt.
        let world = shape("POLYGON((-180 -90,180 -90,180 90,-180 90,-180 -90))");
        for p in ["POINT(180 0)", "POINT(3 90)", "POINT(-7 -90)", "POINT(3 4)"] {
            assert!(holds("within", &shape(p), &world), "{p}");
        }
        let wide = parse(&band(-180, -65, 180, -56, 10)).unwrap();
        assert!(seam::prepare(wide.clone(), WGS).is_err());
        assert!(matches!(
            Shape::prepare(wide, Space::Planar).unwrap(),
            Shape::Narrow(_)
        ));
    }

    #[test]
    fn the_index_finds_wide_shapes_from_either_side() {
        let shapes = vec![
            shape(&band(-180, -90, 180, -60, 10)),
            shape("POINT(77 -90)"),
            shape("POINT(180 -60)"),
            shape("POINT(77 -59)"),
        ];
        let tree = SpatialIndex::bulk_load_shapes(&shapes, WGS);
        assert_eq!(tree.candidates_for(&shapes[0], None, WGS), [0, 1, 2]);
        assert_eq!(tree.candidates_for(&shapes[1], None, WGS), [0, 1]);
        assert_eq!(tree.candidates_for(&shapes[2], Some(0.05), WGS), [0, 2]);
        assert_eq!(tree.candidates_for(&shapes[3], None, WGS), [3]);
    }

    struct Seed(u64);

    impl Seed {
        fn below(&mut self, n: i64) -> i64 {
            self.0 = self
                .0
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            ((self.0 >> 33) % n as u64) as i64
        }

        /// A valid shape on a coarse grid, so that shared vertices, edges
        /// and overlaps are common.
        /// `square` keeps every edge on a meridian or a parallel.
        fn shape(&mut self, square: bool) -> Geometry {
            loop {
                let n = 3 + self.below(5);
                let mut ring: Vec<Coord> = (0..n)
                    .map(|_| Coord {
                        x: (self.below(9) * 10) as f64,
                        y: (self.below(7) * 10 - 30) as f64,
                    })
                    .collect();
                if square {
                    for i in 1..ring.len() {
                        if i % 2 == 0 {
                            ring[i].x = ring[i - 1].x;
                        } else {
                            ring[i].y = ring[i - 1].y;
                        }
                    }
                }
                let g = match self.below(6) {
                    0 => Geometry::MultiPoint(MultiPoint(
                        ring.into_iter().map(Point::from).collect(),
                    )),
                    1 => Geometry::LineString(LineString(ring)),
                    2 => {
                        let cut = ring.split_off(1 + n as usize / 2);
                        if ring.len() < 2 || cut.len() < 2 {
                            continue;
                        }
                        Geometry::MultiLineString(MultiLineString(vec![
                            LineString(ring),
                            LineString(cut),
                        ]))
                    }
                    k => {
                        ring.push(ring[0]);
                        let p = MultiPolygon(vec![Polygon::new(LineString(ring), vec![])]);
                        let p = if square { self.boxed() } else { p };
                        if !p.is_valid() {
                            continue;
                        }
                        if k == 3 {
                            Geometry::MultiPolygon(p)
                        } else {
                            let q = self.boxed();
                            let mix = if k == 4 {
                                p.union(&q)
                            } else {
                                p.difference(&q)
                            };
                            // Whole degrees again: exact under a shift.
                            let mix = mix.map_coords(|c| Coord {
                                x: c.x.round(),
                                y: c.y.round(),
                            });
                            Geometry::MultiPolygon(mix)
                        }
                    }
                };
                let flat = predicate::as_multi_polygon(&g)
                    .is_some_and(|p| p.iter().any(|p| p.unsigned_area() == 0.0));
                if !flat && g.is_valid() && g.bounding_rect().is_some() {
                    return g;
                }
            }
        }

        fn boxed(&mut self) -> MultiPolygon {
            let (x, y) = (self.below(7) * 10, self.below(5) * 10 - 30);
            let (w, h) = (1 + self.below(3), 1 + self.below(3));
            let r = Rect::new(
                (x as f64, y as f64),
                ((x + 10 * w) as f64, (y + 10 * h) as f64),
            );
            MultiPolygon(vec![r.to_polygon()])
        }
    }

    // Each edge starts in [-180, 180] and reaches at most 180° away.
    // Include neighbouring copies when looking for intersections on the globe.
    fn copies(edge: Line) -> [Line; 3] {
        [-360., 0., 360.].map(|dx| edge.map_coords(|c| Coord { x: c.x + dx, ..c }))
    }

    fn crosses_itself(edges: &[Line]) -> bool {
        use geo::line_intersection::{line_intersection, LineIntersection};

        for (i, &a) in edges.iter().enumerate() {
            for (j, &b) in edges.iter().enumerate().skip(i + 1) {
                for b in copies(b) {
                    match line_intersection(a, b) {
                        None => {}
                        Some(LineIntersection::SinglePoint { .. })
                            if (j == i + 1 && a.end == b.start)
                                || (i == 0 && j + 1 == edges.len() && a.start == b.end) => {}
                        _ => return true,
                    }
                }
            }
        }
        false
    }

    #[test]
    fn rings_with_one_vertex_on_a_pole_join_as_their_boxes_read_them() {
        use crate::rejections::{fault, Fault};
        use geo::Intersects;

        let mut seed = Seed(344);
        let (mut refused, mut crossing, mut checked) = (0, 0, 0);
        for i in 0..20_000 {
            let mut vertices = vec![Coord {
                x: (seed.below(37) * 10 - 180) as f64,
                y: if i % 2 == 0 { -90. } else { 90. },
            }];
            for _ in 0..3 + seed.below(3) {
                vertices.push(Coord {
                    x: (seed.below(37) * 10 - 180) as f64,
                    y: (seed.below(17) * 10 - 80) as f64,
                });
            }
            let polygon = Polygon::new(LineString(vertices), vec![]);
            let ring = polygon.exterior();
            let steps = longitude::steps(ring, true);
            if steps.iter().sum::<f64>() == 0. {
                continue;
            }
            let g = Geometry::Polygon(polygon.clone());
            assert_eq!(fault(&g, WGS), Some(Fault::GoesRound), "{ring:?}");
            let Ok(joined) = Shape::prepare(g, WGS) else {
                refused += 1;
                continue;
            };
            // With just one pole vertex no edge follows the pole. A 360°
            // step between the signs of 180° would have been refused.
            assert!(steps.iter().all(|dx| dx.abs() <= 180.), "{ring:?}");
            let edges: Vec<_> = ring
                .lines()
                .zip(steps)
                .map(|(mut edge, dx)| {
                    edge.end.x = edge.start.x + dx;
                    edge
                })
                .filter(|edge| edge.start != edge.end)
                .collect();
            if crosses_itself(&edges) {
                crossing += 1;
                continue;
            }
            checked += 1;
            // Start outside, at the pole opposite the one the box encloses.
            // Each crossing on the way to the sample changes sides.
            let mean = mean_sine(edges.iter().map(|e| (e.dx(), e.start.y, e.end.y)));
            let outside = if mean > 0. { -90. } else { 90. };
            let lines: Vec<_> = edges.into_iter().flat_map(copies).collect();
            // No vertex lies on a sample meridian. With 10° grid vertices,
            // an edge's latitude there has denominator at most 18.
            for x in [-177., -91., 3., 81., 177.] {
                for y in [-80., -40., 0., 40., 80.] {
                    let sample = Point::new(x, y + 1. / 32.);
                    assert!(!lines.iter().any(|e| e.intersects(&sample)));
                    let ray = Line::new(Point::new(x, outside), sample);
                    let cuts = lines.iter().filter(|e| e.intersects(&ray)).count();
                    let pin = Shape::Narrow(Geometry::Point(sample));
                    assert_eq!(
                        holds("within", &pin, &joined),
                        cuts % 2 == 1,
                        "{sample:?} {ring:?}"
                    );
                }
            }
        }
        eprintln!(
            "Rings around the globe: {refused} refused, {crossing} crossing, {checked} checked"
        );
        assert!(refused > 0 && checked > 3_000);
    }

    /// Shapes under 180° have a planar answer. Cut them as if they were
    /// wide, anywhere on the globe, and compare.
    #[test]
    fn cut_shapes_agree_with_the_planar_predicates() {
        let mut seed = Seed(11);
        let mut positive = HashMap::new();
        for round in 0..3000 {
            // Two wide shapes are both cut into lunes. Interpolating a
            // slanted edge there loses the last bit, and with it exact
            // incidence, unless both have the same edge.
            let same = round % 10 == 0;
            let square = round % 2 == 1;
            let a = seed.shape(square);
            let b = if same { a.clone() } else { seed.shape(square) };
            let shift = (seed.below(36) * 10 - 180) as f64;
            let moved = |g: &Geometry| {
                g.map_coords(|c| {
                    let x = c.x + shift;
                    Coord {
                        x: if x > 180.0 { x - 360.0 } else { x },
                        y: c.y,
                    }
                })
            };
            let wide = |g| Shape::Wide(Box::new(Wide::new(&moved(g)).unwrap()));
            let (wa, wb) = (wide(&a), wide(&b));
            // Undo the seam without the dissolving `prepare` does.
            let narrow = Shape::Narrow(a.map_coords(|c| Coord {
                x: c.x + shift,
                y: c.y,
            }));
            for name in Predicate::ALL {
                let pred = Predicate::from_str(name).unwrap();
                let want = predicate::eval(pred, &a, &b);
                if same || square {
                    let got = eval(pred, &wa, &wb, WGS).unwrap();
                    assert_eq!(got, want, "{round} {shift} {name}\n{a:?}\n{b:?}");
                }
                *positive.entry(*name).or_insert(0) += usize::from(want);
                // A narrow shape is never said to contain a wide one.
                if !needs_b_in_a(pred) {
                    let got = eval(pred, &narrow, &wb, WGS).unwrap();
                    assert_eq!(got, want, "one side {round} {shift} {name}\n{a:?}\n{b:?}");
                }
            }
            if let (Some(pa), Some(pb)) = (
                predicate::as_multi_polygon(&a),
                predicate::as_multi_polygon(&b),
            ) {
                // In degrees, where a vertex added on an edge is neutral.
                let want = pa.intersection(&pb).unsigned_area();
                let Shape::Wide(w) = &wb else { unreachable!() };
                let (n, around) = w.around(narrow.narrow().unwrap()).unwrap();
                let Shape::Wide(v) = &wa else { unreachable!() };
                let tiles = v.tiles().unwrap().into_iter();
                let lunes: Vec<_> = tiles.zip(w.charts.clone()).collect();
                for pairs in [vec![(n, around)], lunes] {
                    let sum: f64 = pairs
                        .iter()
                        .filter_map(|(a, b)| {
                            let a = predicate::as_multi_polygon(a)?;
                            Some(
                                a.intersection(&predicate::as_multi_polygon(b)?)
                                    .unsigned_area(),
                            )
                        })
                        .sum();
                    assert!((sum - want).abs() < 1e-4, "{round} {shift} {sum} {want}");
                }
            }
        }
        assert!(
            Predicate::ALL.iter().all(|p| positive[p] > 0),
            "{positive:?}"
        );
    }
}
