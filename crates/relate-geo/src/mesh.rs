//! Delaunay and Voronoi meshes over point sets (plan §5 `mesh`), via
//! `spade`. `geo-enrich --predicate delaunay|voronoi` materialises the
//! adjacency as `ADJACENT {distanceM}` edges (§3.2).

use geo::Coord;
use spade::{DelaunayTriangulation, Point2, Triangulation};

use crate::error::{Error, Result};
use crate::space::Space;

/// One adjacency: indexes into the caller's point array plus the geodesic
/// distance between the sites.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Adjacency {
    pub a: usize,
    pub b: usize,
    pub distance_m: f64,
}

/// Delaunay adjacency: every edge of the triangulation of `points`
/// (lon/lat degrees), triangulated in a local metric frame so the mesh is
/// not stretched east-west at high latitudes. Points with identical
/// coordinates share one site: the first of them takes the site's mesh
/// edges and each duplicate is joined to it by a zero-length adjacency,
/// so no input point is left out of the graph.
pub fn delaunay(points: &[Coord<f64>]) -> Result<Vec<Adjacency>> {
    delaunay_in(points, Space::Geographic)
}

/// [`delaunay`] in `space`: points in a local frame are triangulated on
/// their own plane and the distances are straight lines.
pub fn delaunay_in(points: &[Coord<f64>], space: Space) -> Result<Vec<Adjacency>> {
    if points.is_empty() {
        return Ok(Vec::new());
    }
    let planar = space == Space::Planar;
    // Centre the frame on the mean position, unwrapping longitudes so a
    // set that straddles the antimeridian stays contiguous.
    let lon0 = points[0].x;
    let unwrap = |lon: f64| lon0 + (lon - lon0 + 180.0).rem_euclid(360.0) - 180.0;
    let n = points.len() as f64;
    let mean_lon = points.iter().map(|p| unwrap(p.x)).sum::<f64>() / n;
    let mean_lat = points.iter().map(|p| p.y).sum::<f64>() / n;
    let frame = crate::simplify::LocalFrame::at(mean_lon, mean_lat);

    let mut tri = DelaunayTriangulation::<Point2<f64>>::new();
    // site handle index -> the first input index inserted there.
    let mut site_point: Vec<usize> = Vec::new();
    let mut out = Vec::new();
    for (i, p) in points.iter().enumerate() {
        let m = if planar {
            *p
        } else {
            frame.forward(Coord {
                x: unwrap(p.x),
                y: p.y,
            })
        };
        let handle = tri
            .insert(Point2::new(m.x, m.y))
            .map_err(|e| Error::msg(format!("delaunay: {e}")))?;
        let site = handle.index();
        if site == site_point.len() {
            site_point.push(i);
        } else {
            // A duplicate of an earlier point: coincident, zero metres.
            out.push(Adjacency {
                a: site_point[site],
                b: i,
                distance_m: 0.0,
            });
        }
    }
    for edge in tri.undirected_edges() {
        let [va, vb] = edge.vertices();
        let (ia, ib) = (site_point[va.fix().index()], site_point[vb.fix().index()]);
        if ia == ib {
            continue;
        }
        out.push(Adjacency {
            a: ia.min(ib),
            b: ia.max(ib),
            distance_m: space.distance_m(points[ia], points[ib]),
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

/// [`voronoi`] in `space`.
pub fn voronoi_in(points: &[Coord<f64>], space: Space) -> Result<Vec<Adjacency>> {
    delaunay_in(points, space)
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
        assert!((e.distance_m - 111_319.0).abs() / 111_319.0 < 0.01);
    }

    #[test]
    fn duplicates_stay_in_the_graph() {
        let p = pts(&[(0.0, 0.0), (1.0, 0.0), (0.0, 0.0), (0.0, 1.0)]);
        let adj = delaunay(&p).unwrap();
        // The triangle's three edges, plus the coincident pair (0, 2).
        assert_eq!(adj.len(), 4, "{adj:?}");
        let dup = adj.iter().find(|e| e.a == 0 && e.b == 2).unwrap();
        assert_eq!(dup.distance_m, 0.0);
        // Every input point appears in some adjacency.
        for i in 0..p.len() {
            assert!(
                adj.iter().any(|e| e.a == i || e.b == i),
                "point {i} dropped"
            );
        }
    }

    #[test]
    fn a_large_set_is_fast_and_planar() {
        // 20,000 points: the earlier O(n²) lookup took minutes here.
        let mut p = Vec::new();
        let mut seed = 7u64;
        let mut next = || {
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (seed >> 11) as f64 / (1u64 << 53) as f64
        };
        for _ in 0..20_000 {
            p.push(Coord {
                x: -122.7 + next() * 0.1,
                y: 45.5 + next() * 0.1,
            });
        }
        let adj = delaunay(&p).unwrap();
        // A planar triangulation has fewer than 3n edges.
        assert!(
            adj.len() > p.len() && adj.len() < 3 * p.len(),
            "{}",
            adj.len()
        );
    }

    #[test]
    fn the_mesh_crosses_the_antimeridian() {
        let p = pts(&[(179.9, 0.0), (-179.9, 0.0), (179.9, 0.2), (-179.9, 0.2)]);
        let adj = delaunay(&p).unwrap();
        let e = adj.iter().find(|e| e.a == 0 && e.b == 1).unwrap();
        // 0.2° of longitude at the equator, not 359.8°.
        assert!((e.distance_m - 22_264.0).abs() < 200.0, "{e:?}");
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
