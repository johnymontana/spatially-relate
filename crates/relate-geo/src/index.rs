//! The child's R-tree (plan §5 `index`): an `rstar` wrapper holding one
//! entry per feature of the `--to` set, with bbox queries, kNN iteration,
//! and radius queries in metres (geodesic bbox expansion + haversine
//! residual). The tree lives in the child for the duration of a run
//! (§2 non-goals: no spatial index inside the engine).

use geo::{BoundingRect, Coord, Geometry, Rect};
use rstar::{PointDistance, RTree, RTreeObject, AABB};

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
        let entries = geoms
            .iter()
            .enumerate()
            .filter_map(|(idx, g)| {
                g.bounding_rect().map(|r| Entry {
                    bbox: rect_to_aabb(&r),
                    idx,
                })
            })
            .collect::<Vec<_>>();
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

    /// The `k` nearest entries to `point` by bbox distance (a lower bound
    /// on the true distance; callers re-rank with exact distances).
    pub fn nearest_candidates(&self, point: Coord<f64>, k: usize) -> Vec<usize> {
        self.tree
            .nearest_neighbor_iter([point.x, point.y])
            .take(k)
            .map(|e| e.idx)
            .collect()
    }

    /// Indexes of entries whose bbox lies within `radius_m` of `center`
    /// (bbox expanded by the metre radius converted to degrees at the
    /// center's latitude). For point sets this is exact after the
    /// caller's haversine residual; for other geometries it is a
    /// candidate set (bbox distance underestimates geometry distance).
    pub fn within_radius_m(&self, center: Coord<f64>, radius_m: f64) -> Vec<usize> {
        let expanded = expand_by_metres(center, radius_m);
        self.tree
            .locate_within_distance([center.x, center.y], expanded * expanded)
            .map(|e| e.idx)
            .collect()
    }
}

fn rect_to_aabb(r: &Rect<f64>) -> AABB<[f64; 2]> {
    AABB::from_corners([r.min().x, r.min().y], [r.max().x, r.max().y])
}

/// The degree box that surely contains `radius_m` around `center`:
/// latitude degrees at 110,574 m/°, longitude degrees shrunk by cos(lat),
/// plus a 10 % margin so the residual check never loses a true candidate.
pub fn expand_by_metres(center: Coord<f64>, radius_m: f64) -> f64 {
    let m = radius_m * 1.1;
    let deg_lat = m / 110_574.0;
    let cos = center.y.to_radians().cos().abs().max(1e-6);
    let deg_lon = m / (111_320.0 * cos);
    deg_lat.max(deg_lon)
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

    #[test]
    fn knn_orders_by_distance() {
        let gs = points(&[(0.0, 0.0), (0.1, 0.0), (0.2, 0.0), (1.0, 0.0)]);
        let tree = SpatialIndex::bulk_load(&gs);
        let got = tree.nearest_candidates(Coord { x: 0.0, y: 0.0 }, 3);
        assert_eq!(got, vec![0, 1, 2]);
    }

    #[test]
    fn radius_finds_the_close_one() {
        // ~111 km apart per degree.
        let gs = points(&[(0.0, 0.0), (0.5, 0.0), (5.0, 0.0)]);
        let tree = SpatialIndex::bulk_load(&gs);
        let found = tree.within_radius_m(Coord { x: 0.0, y: 0.0 }, 60_000.0);
        assert!(found.contains(&0));
        assert!(found.contains(&1));
        assert!(!found.contains(&2));
    }
}
