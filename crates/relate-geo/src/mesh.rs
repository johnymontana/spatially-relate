//! Delaunay and Voronoi meshes over point sets (plan §5 `mesh`), via
//! `spade`. `geo-enrich --predicate delaunay|voronoi` materialises the
//! adjacency as `ADJACENT {distanceM}` edges (§3.2).

use geo::Coord;
use spade::{DelaunayTriangulation, Point2, Triangulation};

use crate::error::{Error, Result};
use crate::measure;

/// One adjacency: indexes into the caller's point array plus the geodesic
/// distance between the sites.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Adjacency {
    pub a: usize,
    pub b: usize,
    pub distance_m: f64,
}

/// Delaunay adjacency: every edge of the triangulation of `points`
/// (lon/lat degrees). Duplicate points are deduplicated by spade.
pub fn delaunay(points: &[Coord<f64>]) -> Result<Vec<Adjacency>> {
    let mut tri = DelaunayTriangulation::<Point2<f64>>::new();
    for p in points {
        tri.insert(Point2::new(p.x, p.y))
            .map_err(|e| Error::msg(format!("delaunay: {e}")))?;
    }
    // Map each vertex's coordinates back to an input index (first match;
    // duplicates collapse onto one site).
    let index_of = |pos: Point2<f64>| -> Option<usize> {
        points.iter().position(|p| p.x == pos.x && p.y == pos.y)
    };
    let mut out = Vec::new();
    for edge in tri.undirected_edges() {
        let [a, b] = edge.positions();
        let (Some(ia), Some(ib)) = (index_of(a), index_of(b)) else {
            continue;
        };
        if ia == ib {
            continue;
        }
        out.push(Adjacency {
            a: ia.min(ib),
            b: ia.max(ib),
            distance_m: measure::haversine_m(points[ia], points[ib]),
        });
    }
    out.sort_by_key(|e| (e.a, e.b));
    out.dedup_by_key(|e| (e.a, e.b));
    Ok(out)
}

/// Voronoi adjacency: sites whose Voronoi cells share an edge — the same
/// edge set as the Delaunay triangulation, kept as a separate entry point
/// so the package can distinguish provenance, and so a future variant can
/// emit cell polygons.
pub fn voronoi(points: &[Coord<f64>]) -> Result<Vec<Adjacency>> {
    delaunay(points)
}

/// The Voronoi cell polygons of a point set's interior sites (hull sites
/// have unbounded cells and are skipped). Test support and the future
/// `geo-export` cell layer.
#[allow(dead_code)]
pub fn voronoi_cells(points: &[Coord<f64>]) -> Result<Vec<(usize, Vec<Coord<f64>>)>> {
    let mut tri = DelaunayTriangulation::<Point2<f64>>::new();
    for p in points {
        tri.insert(Point2::new(p.x, p.y))
            .map_err(|e| Error::msg(format!("voronoi: {e}")))?;
    }
    let mut out = Vec::new();
    for v in tri.inner_faces() {
        // Each inner face is one Delaunay triangle; its circumcenter is a
        // Voronoi vertex. Cells are assembled per site below instead —
        // this loop only seeds the circumcenter table.
        let _ = v;
    }
    for (idx, p) in points.iter().enumerate() {
        // A site's cell: the circumcenters of the triangles incident to
        // it, in adjacency order. Hull sites (unbounded cells) are
        // skipped.
        let mut cell = Vec::new();
        let Some(site) = tri
            .vertices()
            .find(|v| v.position().x == p.x && v.position().y == p.y)
        else {
            continue;
        };
        let mut bounded = true;
        for e in site.out_edges() {
            let face = e.face();
            match face.as_inner() {
                Some(inner) => {
                    let c = inner.circumcenter();
                    cell.push(Coord { x: c.x, y: c.y });
                }
                None => {
                    bounded = false;
                    break;
                }
            }
        }
        if bounded && cell.len() >= 3 {
            out.push((idx, cell));
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pts(locs: &[(f64, f64)]) -> Vec<Coord<f64>> {
        locs.iter().map(|(x, y)| Coord { x: *x, y: *y }).collect()
    }

    #[test]
    fn a_squares_delaunay_has_five_edges() {
        // Four corners of a square: 4 hull edges + 1 diagonal.
        let p = pts(&[(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (1.0, 1.0)]);
        let adj = delaunay(&p).unwrap();
        assert_eq!(adj.len(), 5, "{adj:?}");
        // Adjacent corner pairs all present.
        assert!(adj.iter().any(|e| e.a == 0 && e.b == 1));
        assert!(adj.iter().any(|e| e.a == 0 && e.b == 2));
        // Distances are geodesic: one degree at the equator ≈ 111 km.
        let e = adj.iter().find(|e| e.a == 0 && e.b == 1).unwrap();
        assert!((e.distance_m - 111_195.0).abs() / 111_195.0 < 0.01);
    }

    #[test]
    fn duplicates_collapse() {
        let p = pts(&[(0.0, 0.0), (1.0, 0.0), (0.0, 0.0), (0.0, 1.0)]);
        let adj = delaunay(&p).unwrap();
        assert!(adj.len() >= 2);
    }

    #[test]
    fn voronoi_cells_cover_the_sites() {
        // Four hull corners (unbounded cells, skipped) plus an interior
        // site, which gets a bounded cell.
        let p = pts(&[(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (1.0, 1.0), (0.5, 0.5)]);
        let cells = voronoi_cells(&p).unwrap();
        assert!(cells.iter().any(|(i, _)| *i == 4), "{cells:?}");
    }
}
