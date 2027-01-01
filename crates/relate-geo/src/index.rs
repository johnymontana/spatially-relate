//! The child's spatial indexes, both `rstar` R-trees that live for the
//! duration of a run (no spatial index inside the engine):
//!
//! - [`SpatialIndex`] holds feature bounding boxes in lon/lat degrees and
//!   answers bbox-intersection candidates for the DE-9IM predicates. A
//!   query box that crosses the antimeridian is split in two.
//! - [`PointIndex`] holds points on the unit sphere (3-D), so nearest
//!   neighbour order and radius queries are correct at any latitude and
//!   across the antimeridian. Degree space is not a metric: a degree of
//!   longitude at 60°N is half a degree of latitude, which is why the
//!   earlier degree-space kNN picked wrong neighbours.

use geo::{BoundingRect, Coord, Geometry, Rect};
use rstar::primitives::GeomWithData;
use rstar::{PointDistance, RTree, RTreeObject, AABB};

use crate::measure;
use crate::space::Space;
use crate::wide::Shape;

/// One indexed feature: its bbox and its position in the caller's table.
#[derive(Debug, Clone, Copy)]
pub struct Entry {
    pub bbox: AABB<[f64; 2]>,
    pub idx: usize,
}

impl RTreeObject for Entry {
    type Envelope = AABB<[f64; 2]>;
    fn envelope(&self) -> Self::Envelope {
        self.bbox
    }
}

impl PointDistance for Entry {
    fn distance_2(&self, point: &[f64; 2]) -> f64 {
        self.bbox.distance_2(point)
    }
}

/// A bulk-loaded R-tree over feature bboxes.
pub struct SpatialIndex {
    tree: RTree<Entry>,
}

impl SpatialIndex {
    /// Build from geometries; empty geometries are skipped.
    pub fn bulk_load(geoms: &[Geometry<f64>]) -> Self {
        Self::bulk_load_in(geoms, Space::Planar)
    }

    /// Index prepared geographic shapes on both sides of a cut. Use
    /// candidates_wrapping or candidates_near to deduplicate the hits.
    pub fn bulk_load_in(geoms: &[Geometry], space: Space) -> Self {
        let rects = geoms.iter().enumerate();
        Self::from_rects(
            rects.filter_map(|(idx, g)| Some((idx, g.bounding_rect()?))),
            space,
        )
    }

    /// [`Self::bulk_load_in`] for shapes that may be wide. Ask with
    /// [`Self::candidates_for`].
    pub fn bulk_load_shapes(shapes: &[Shape], space: Space) -> Self {
        let rects = shapes.iter().enumerate();
        Self::from_rects(
            rects.flat_map(|(idx, s)| s.boxes().into_iter().map(move |r| (idx, r))),
            space,
        )
    }

    fn from_rects(rects: impl Iterator<Item = (usize, Rect)>, space: Space) -> Self {
        let mut entries = Vec::with_capacity(rects.size_hint().0);
        for (idx, r) in rects {
            let mut add = |rect| {
                entries.push(Entry {
                    bbox: rect_to_aabb(&rect),
                    idx,
                })
            };
            if space == Space::Geographic && (r.max().x >= 180. || r.min().x <= -180.) {
                for part in split_antimeridian(r.min().x, r.min().y, r.max().x, r.max().y) {
                    add(part);
                }
                // The two representations of the seam denote the same line.
                for (edge, other) in [(180., -180.), (-180., 180.)] {
                    if r.max().x == edge || r.min().x == edge {
                        add(Rect::new((other, r.min().y), (other, r.max().y)));
                    }
                }
            } else {
                add(r);
            }
        }
        Self {
            tree: RTree::bulk_load(entries),
        }
    }

    pub fn len(&self) -> usize {
        self.tree.size()
    }

    pub fn is_empty(&self) -> bool {
        self.tree.size() == 0
    }

    /// Indexes of entries whose bbox intersects `rect`.
    pub fn candidates(&self, rect: &Rect<f64>) -> impl Iterator<Item = usize> + '_ {
        self.tree
            .locate_in_envelope_intersecting(rect_to_aabb(rect))
            .map(|e| e.idx)
    }

    /// Indexes of entries whose bbox intersects the lon/lat box
    /// `west,south,east,north`, which may cross the antimeridian
    /// (`west > east`). Deduplicated, ascending.
    pub fn candidates_wrapping(&self, west: f64, south: f64, east: f64, north: f64) -> Vec<usize> {
        let mut out: Vec<usize> = split_antimeridian(west, south, east, north)
            .iter()
            .flat_map(|r| self.candidates(r).collect::<Vec<_>>())
            .collect();
        out.sort_unstable();
        out.dedup();
        out
    }
}

impl SpatialIndex {
    /// Indexes of entries whose bbox comes within `radius_m` of `rect`
    /// (a superset: the caller tests the geometry). In WGS 84 the box
    /// grows by degrees and may wrap the antimeridian; in a local frame
    /// it grows by the metres themselves. Deduplicated, ascending.
    pub fn candidates_near(&self, rect: &Rect<f64>, radius_m: f64, space: Space) -> Vec<usize> {
        let (w, s, e, n) = space.expand_rect_m(rect, radius_m);
        match space {
            Space::Geographic => self.candidates_wrapping(w, s, e, n),
            Space::Planar => {
                let grown = Rect::new(Coord { x: w, y: s }, Coord { x: e, y: n });
                let mut out: Vec<usize> = self.candidates(&grown).collect();
                out.sort_unstable();
                out
            }
        }
    }
}

impl SpatialIndex {
    /// Indexes of the shapes whose boxes come within `radius_m` of the
    /// boxes of `shape`, or meet them when there is no radius.
    /// Deduplicated. Ascending, except in a local frame without a radius.
    pub fn candidates_for(&self, shape: &Shape, radius_m: Option<f64>, space: Space) -> Vec<usize> {
        let boxes = shape.boxes();
        let mut out: Vec<usize> = boxes
            .iter()
            .flat_map(|r| match radius_m {
                Some(m) => self.candidates_near(r, m, space),
                None if space == Space::Geographic => {
                    self.candidates_wrapping(r.min().x, r.min().y, r.max().x, r.max().y)
                }
                None => self.candidates(r).collect(),
            })
            .collect();
        if boxes.len() > 1 {
            out.sort_unstable();
            out.dedup();
        }
        out
    }
}

/// Split a lon/lat query box that crosses the antimeridian (its west edge
/// east of its east edge, or either edge outside ±180) into the one or
/// two in-range boxes that cover it.
pub fn split_antimeridian(west: f64, south: f64, east: f64, north: f64) -> Vec<Rect<f64>> {
    let wrap = |lon: f64| {
        // Avoid a round trip through +180 for inclusive bbox tests.
        if (-180.0..=180.0).contains(&lon) {
            return lon;
        }
        let mut l = lon.rem_euclid(360.0);
        if l > 180.0 || (l == 180.0 && lon < 0.0) {
            l -= 360.0;
        }
        l
    };
    if east - west >= 360.0 {
        return vec![Rect::new(
            Coord {
                x: -180.0,
                y: south,
            },
            Coord { x: 180.0, y: north },
        )];
    }
    let (w, e) = (wrap(west), wrap(east));
    if w <= e {
        vec![Rect::new(
            Coord { x: w, y: south },
            Coord { x: e, y: north },
        )]
    } else {
        vec![
            Rect::new(Coord { x: w, y: south }, Coord { x: 180.0, y: north }),
            Rect::new(
                Coord {
                    x: -180.0,
                    y: south,
                },
                Coord { x: e, y: north },
            ),
        ]
    }
}

/// A point on the unit sphere for a lon/lat in degrees.
fn unit_sphere(c: Coord<f64>) -> [f64; 3] {
    let (lon, lat) = (c.x.to_radians(), c.y.to_radians());
    [lat.cos() * lon.cos(), lat.cos() * lon.sin(), lat.sin()]
}

/// The straight-line (chord) distance on the unit sphere that subtends a
/// great-circle distance of `metres`.
fn chord_for_metres(metres: f64) -> f64 {
    let theta = (metres / measure::MEAN_RADIUS_M).min(std::f64::consts::PI);
    2.0 * (theta / 2.0).sin()
}

/// The spherical and ellipsoidal distances between two points differ by
/// at most about 0.56 %; candidates are gathered with this margin and
/// then ranked and filtered by the exact geodesic distance.
const SPHERE_MARGIN: f64 = 1.007;

/// A point set indexed on the unit sphere, or — for a set in a local
/// frame — on its own plane (`z = 0`), where the tree's straight-line
/// distance is already the distance in metres.
pub struct PointIndex {
    tree: RTree<GeomWithData<[f64; 3], usize>>,
    points: Vec<Coord<f64>>,
    space: Space,
}

impl PointIndex {
    /// Build from lon/lat points; the index of each point in `points` is
    /// what queries return.
    pub fn bulk_load(points: &[Coord<f64>]) -> Self {
        Self::bulk_load_in(points, Space::Geographic)
    }

    /// [`Self::bulk_load`] for points in `space`: lon/lat degrees, or a
    /// local frame's metres.
    pub fn bulk_load_in(points: &[Coord<f64>], space: Space) -> Self {
        let entries = points
            .iter()
            .enumerate()
            .filter(|(_, c)| c.x.is_finite() && c.y.is_finite())
            .map(|(i, c)| GeomWithData::new(Self::position(*c, space), i))
            .collect();
        Self {
            tree: RTree::bulk_load(entries),
            points: points.to_vec(),
            space,
        }
    }

    /// Where a point sits in the tree.
    fn position(c: Coord<f64>, space: Space) -> [f64; 3] {
        match space {
            Space::Geographic => unit_sphere(c),
            Space::Planar => [c.x, c.y, 0.0],
        }
    }

    /// How much farther than the k-th candidate, in the tree's own
    /// distance, a point may be and still rank ahead of it exactly.
    fn margin(&self) -> f64 {
        match self.space {
            Space::Geographic => SPHERE_MARGIN,
            Space::Planar => 1.0,
        }
    }

    pub fn len(&self) -> usize {
        self.tree.size()
    }

    pub fn is_empty(&self) -> bool {
        self.tree.size() == 0
    }

    /// The `k` nearest points to `center` by geodesic distance, nearest
    /// first, as `(index, metres)`. `skip` excludes entries (a self-join
    /// skips the query point itself). Exact: candidates come off the
    /// sphere in spherical order until none can still beat the k-th by
    /// the sphere/ellipsoid margin, then are ranked by Karney distance.
    pub fn nearest(
        &self,
        center: Coord<f64>,
        k: usize,
        skip: impl Fn(usize) -> bool,
    ) -> Vec<(usize, f64)> {
        if k == 0 {
            return Vec::new();
        }
        let q = Self::position(center, self.space);
        let mut cand: Vec<(usize, f64)> = Vec::with_capacity(k + 4);
        let mut cutoff_chord2 = f64::INFINITY;
        for (entry, chord2) in self.tree.nearest_neighbor_iter_with_distance_2(q) {
            if chord2 > cutoff_chord2 {
                break;
            }
            let i = entry.data;
            if skip(i) {
                continue;
            }
            cand.push((i, self.space.distance_m(center, self.points[i])));
            if cand.len() == k {
                // Anything farther than the k-th by more than the margin
                // cannot rank ahead of it geodesically.
                let chord = chord2.sqrt() * self.margin() + 1e-12;
                cutoff_chord2 = chord * chord;
            }
        }
        cand.sort_by(|a, b| a.1.total_cmp(&b.1).then(a.0.cmp(&b.0)));
        cand.truncate(k);
        cand
    }

    /// Every point within `radius_m` (geodesic) of `center`, as
    /// `(index, metres)` in index order.
    pub fn within_m(&self, center: Coord<f64>, radius_m: f64) -> Vec<(usize, f64)> {
        let q = Self::position(center, self.space);
        let chord = match self.space {
            Space::Geographic => chord_for_metres(radius_m * SPHERE_MARGIN) + 1e-12,
            Space::Planar => radius_m + 1e-9,
        };
        let mut out: Vec<(usize, f64)> = self
            .tree
            .locate_within_distance(q, chord * chord)
            .filter_map(|entry| {
                let d = self.space.distance_m(center, self.points[entry.data]);
                (d <= radius_m).then_some((entry.data, d))
            })
            .collect();
        out.sort_by_key(|(i, _)| *i);
        out
    }
}

fn rect_to_aabb(r: &Rect<f64>) -> AABB<[f64; 2]> {
    AABB::from_corners([r.min().x, r.min().y], [r.max().x, r.max().y])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wkt_io::parse;

    fn points(locs: &[(f64, f64)]) -> Vec<Geometry<f64>> {
        locs.iter()
            .map(|(x, y)| parse(&format!("POINT({x} {y})")).unwrap())
            .collect()
    }

    #[test]
    fn bbox_candidates() {
        let gs = points(&[(0.0, 0.0), (1.0, 1.0), (5.0, 5.0)]);
        let tree = SpatialIndex::bulk_load(&gs);
        let hit = Rect::new(Coord { x: 0.5, y: 0.5 }, Coord { x: 2.0, y: 2.0 });
        let found: Vec<usize> = tree.candidates(&hit).collect();
        assert_eq!(found, vec![1]);
    }

    fn coords(locs: &[(f64, f64)]) -> Vec<Coord<f64>> {
        locs.iter().map(|(x, y)| Coord { x: *x, y: *y }).collect()
    }

    #[test]
    fn knn_orders_by_distance() {
        let p = coords(&[(0.0, 0.0), (0.1, 0.0), (0.2, 0.0), (1.0, 0.0)]);
        let tree = PointIndex::bulk_load(&p);
        let got: Vec<usize> = tree
            .nearest(Coord { x: 0.0, y: 0.0 }, 3, |_| false)
            .into_iter()
            .map(|(i, _)| i)
            .collect();
        assert_eq!(got, vec![0, 1, 2]);
    }

    /// The review's F-03 case: at 60°N a point 0.012° east (668 m) is
    /// nearer than one 0.008° north (892 m), though farther in degrees.
    #[test]
    fn knn_is_right_at_high_latitude() {
        let origin = Coord { x: 0.0, y: 60.0 };
        let p = coords(&[(0.012, 60.0), (0.0, 60.008), (0.0, 59.992)]);
        let tree = PointIndex::bulk_load(&p);
        let got = tree.nearest(origin, 1, |_| false);
        assert_eq!(got[0].0, 0, "{got:?}");
        assert!((got[0].1 - 668.0).abs() < 5.0, "{got:?}");
        // And the full order is by metres, not degrees.
        let all: Vec<usize> = tree
            .nearest(origin, 3, |_| false)
            .into_iter()
            .map(|(i, _)| i)
            .collect();
        assert_eq!(all[0], 0);
    }

    #[test]
    fn knn_skips_and_matches_brute_force() {
        // A deterministic scatter across latitudes and the antimeridian.
        let mut p = Vec::new();
        let mut seed = 42u64;
        let mut next = || {
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (seed >> 11) as f64 / (1u64 << 53) as f64
        };
        for _ in 0..400 {
            p.push(Coord {
                x: 170.0 + next() * 20.0 - if next() > 0.5 { 360.0 } else { 0.0 },
                y: 50.0 + next() * 35.0,
            });
        }
        for c in p.iter_mut() {
            if c.x < -180.0 {
                c.x += 360.0;
            }
            if c.x > 180.0 {
                c.x -= 360.0;
            }
        }
        let tree = PointIndex::bulk_load(&p);
        for qi in [0usize, 17, 123, 399] {
            let got: Vec<usize> = tree
                .nearest(p[qi], 5, |i| i == qi)
                .into_iter()
                .map(|(i, _)| i)
                .collect();
            let mut brute: Vec<(usize, f64)> = (0..p.len())
                .filter(|i| *i != qi)
                .map(|i| (i, measure::geodesic_distance_m(p[qi], p[i])))
                .collect();
            brute.sort_by(|a, b| a.1.total_cmp(&b.1).then(a.0.cmp(&b.0)));
            let want: Vec<usize> = brute.iter().take(5).map(|(i, _)| *i).collect();
            assert_eq!(got, want, "query {qi}");
        }
    }

    #[test]
    fn radius_is_geodesic_and_crosses_the_antimeridian() {
        // ~111 km apart per degree at the equator.
        let p = coords(&[
            (0.0, 0.0),
            (0.5, 0.0),
            (5.0, 0.0),
            (179.9, 0.0),
            (-179.9, 0.0),
        ]);
        let tree = PointIndex::bulk_load(&p);
        let found: Vec<usize> = tree
            .within_m(Coord { x: 0.0, y: 0.0 }, 60_000.0)
            .into_iter()
            .map(|(i, _)| i)
            .collect();
        assert_eq!(found, vec![0, 1]);
        // 0.2° of longitude across the date line is ~22 km.
        let across: Vec<usize> = tree
            .within_m(Coord { x: 179.9, y: 0.0 }, 30_000.0)
            .into_iter()
            .map(|(i, _)| i)
            .collect();
        assert_eq!(across, vec![3, 4]);
    }

    /// In a local frame the numbers are metres: a point 30 m away is
    /// within 50 m, though read as degrees it would be 3,000 km off.
    #[test]
    fn a_planar_index_measures_in_the_frame_s_metres() {
        let p = coords(&[(0.0, 0.0), (30.0, 0.0), (0.0, 40.0), (200.0, 0.0)]);
        let tree = PointIndex::bulk_load_in(&p, Space::Planar);
        let found = tree.within_m(Coord { x: 0.0, y: 0.0 }, 50.0);
        assert_eq!(found, vec![(0, 0.0), (1, 30.0), (2, 40.0)]);
        // The radius is inclusive, to the metre.
        assert_eq!(tree.within_m(Coord { x: 0.0, y: 0.0 }, 30.0).len(), 2);
        let near = tree.nearest(Coord { x: 30.0, y: 40.0 }, 2, |_| false);
        assert_eq!(
            near,
            vec![(1, 40.0), (2, 30.0)]
                .into_iter()
                .rev()
                .collect::<Vec<_>>()
        );
        // The same numbers as degrees find only the query point itself.
        let globe = PointIndex::bulk_load(&p);
        assert_eq!(globe.within_m(Coord { x: 0.0, y: 0.0 }, 50.0).len(), 1);
    }

    #[test]
    fn a_planar_knn_matches_brute_force() {
        let mut p = Vec::new();
        let mut seed = 7u64;
        let mut next = || {
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (seed >> 11) as f64 / (1u64 << 53) as f64
        };
        for _ in 0..300 {
            p.push(Coord {
                x: next() * 500.0 - 250.0,
                y: next() * 80.0,
            });
        }
        let tree = PointIndex::bulk_load_in(&p, Space::Planar);
        for qi in [0usize, 41, 299] {
            let got: Vec<usize> = tree
                .nearest(p[qi], 6, |i| i == qi)
                .into_iter()
                .map(|(i, _)| i)
                .collect();
            let mut brute: Vec<(usize, f64)> = (0..p.len())
                .filter(|i| *i != qi)
                .map(|i| (i, measure::planar_distance_m(p[qi], p[i])))
                .collect();
            brute.sort_by(|a, b| a.1.total_cmp(&b.1).then(a.0.cmp(&b.0)));
            let want: Vec<usize> = brute.iter().take(6).map(|(i, _)| *i).collect();
            assert_eq!(got, want, "query {qi}");
        }
    }

    #[test]
    fn boxes_near_a_box_grow_by_metres_in_a_frame() {
        let gs = points(&[(0.0, 0.0), (12.0, 0.0), (40.0, 0.0)]);
        let tree = SpatialIndex::bulk_load(&gs);
        let at = Rect::new(Coord { x: 0.0, y: 0.0 }, Coord { x: 1.0, y: 1.0 });
        assert_eq!(tree.candidates_near(&at, 15.0, Space::Planar), vec![0, 1]);
        // As degrees, 15 m reaches nothing but the box itself.
        assert_eq!(tree.candidates_near(&at, 15.0, Space::Geographic), vec![0]);
    }

    #[test]
    fn query_boxes_split_at_the_antimeridian() {
        assert_eq!(split_antimeridian(-10.0, 0.0, 10.0, 1.0).len(), 1);
        let parts = split_antimeridian(170.0, 0.0, -170.0, 1.0);
        assert_eq!(parts.len(), 2);
        assert_eq!(parts[0].min().x, 170.0);
        assert_eq!(parts[1].max().x, -170.0);
        let gs = points(&[(179.5, 0.5), (-179.5, 0.5), (0.0, 0.5)]);
        let tree = SpatialIndex::bulk_load(&gs);
        assert_eq!(
            tree.candidates_wrapping(179.0, 0.0, -179.0, 1.0),
            vec![0, 1]
        );
    }
}
