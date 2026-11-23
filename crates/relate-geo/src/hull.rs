//! Isochrone bands as polygons (plan §5 `hull`): the concave hull of the
//! junctions a band reaches, with the convex hull as the degenerate
//! fallback (two points can't concave-hull).

use geo::{ConcaveHull, ConvexHull, Coord, MultiPoint, Polygon};

use crate::space::Space;

/// The concave hull of `points` (lon/lat); geo 0.33's concave hull picks
/// its own parameter. Fewer than 3 distinct points yields a tiny buffer
/// square around the points instead (hulls need area).
pub fn band_polygon(points: &[Coord<f64>], concavity: f64) -> Option<Polygon<f64>> {
    band_polygon_in(points, concavity, Space::Geographic)
}

/// How far a band with no area of its own is widened, in the space's
/// units: about 20 m of a degree, or half a metre of a floor plan.
fn pad(space: Space) -> f64 {
    match space {
        Space::Geographic => 0.0002,
        Space::Planar => 0.5,
    }
}

/// [`band_polygon`] in a space: the pad around a degenerate band is in
/// the space's own units.
pub fn band_polygon_in(
    points: &[Coord<f64>],
    _concavity: f64,
    space: Space,
) -> Option<Polygon<f64>> {
    let distinct: Vec<Coord<f64>> = {
        let mut v = points.to_vec();
        v.sort_by(|a, b| a.x.total_cmp(&b.x).then(a.y.total_cmp(&b.y)));
        v.dedup();
        v
    };
    match distinct.len() {
        0 => None,
        1 | 2 => {
            // A ~20 m square pad around the segment/point so the band is
            // still a polygon.
            let eps = pad(space);
            let xs: Vec<f64> = distinct.iter().map(|c| c.x).collect();
            let ys: Vec<f64> = distinct.iter().map(|c| c.y).collect();
            let (minx, maxx) = (
                xs.iter().cloned().fold(f64::INFINITY, f64::min) - eps,
                xs.iter().cloned().fold(f64::NEG_INFINITY, f64::max) + eps,
            );
            let (miny, maxy) = (
                ys.iter().cloned().fold(f64::INFINITY, f64::min) - eps,
                ys.iter().cloned().fold(f64::NEG_INFINITY, f64::max) + eps,
            );
            Some(Polygon::new(
                vec![
                    Coord { x: minx, y: miny },
                    Coord { x: maxx, y: miny },
                    Coord { x: maxx, y: maxy },
                    Coord { x: minx, y: maxy },
                    Coord { x: minx, y: miny },
                ]
                .into(),
                vec![],
            ))
        }
        _ => {
            let mp = MultiPoint(distinct.iter().map(|c| geo::Point(*c)).collect());
            let hull = mp.concave_hull();
            let hull = if hull.exterior().0.len() >= 4 {
                hull
            } else {
                mp.convex_hull()
            };
            // Three or more points on one straight street hull to a line:
            // a ring with no area. Widen it to a corridor about 20 m
            // either side so the band is still a polygon things can be
            // tested against.
            use geo::{Area, Buffer};
            let r = hull.exterior().0.iter().fold(
                (
                    f64::INFINITY,
                    f64::INFINITY,
                    f64::NEG_INFINITY,
                    f64::NEG_INFINITY,
                ),
                |b, c| (b.0.min(c.x), b.1.min(c.y), b.2.max(c.x), b.3.max(c.y)),
            );
            let span = (r.2 - r.0).max(r.3 - r.1);
            if hull.unsigned_area() > span * 1e-7 {
                return Some(hull);
            }
            let line = geo::LineString(distinct.clone());
            line.buffer(pad(space))
                .0
                .into_iter()
                .max_by(|a, b| a.unsigned_area().total_cmp(&b.unsigned_area()))
        }
    }
}

/// Bands from a bounded-Dijkstra result: for each ascending band limit,
/// the hull of the points at or under it. Callers assert nestedness on
/// the result (the acceptance test's monotone-bands check).
pub fn bands(
    reached: &[(Coord<f64>, f64)],
    limits: &[f64],
    concavity: f64,
) -> Vec<(f64, Option<Polygon<f64>>)> {
    bands_in(reached, limits, concavity, Space::Geographic)
}

/// [`bands`] in a space.
pub fn bands_in(
    reached: &[(Coord<f64>, f64)],
    limits: &[f64],
    concavity: f64,
    space: Space,
) -> Vec<(f64, Option<Polygon<f64>>)> {
    let mut sorted = limits.to_vec();
    sorted.sort_by(|a, b| a.total_cmp(b));
    sorted
        .into_iter()
        .map(|limit| {
            let pts: Vec<Coord<f64>> = reached
                .iter()
                .filter(|(_, c)| *c <= limit)
                .map(|(p, _)| *p)
                .collect();
            (limit, band_polygon_in(&pts, concavity, space))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use geo::{Contains, Distance, Point};

    #[test]
    fn the_hull_contains_its_points() {
        let pts = vec![
            Coord { x: 0.0, y: 0.0 },
            Coord { x: 1.0, y: 0.0 },
            Coord { x: 0.0, y: 1.0 },
            Coord { x: 1.0, y: 1.0 },
            Coord { x: 0.5, y: 0.5 },
        ];
        let hull = band_polygon(&pts, 2.0).unwrap();
        for p in &pts {
            // Interior containment or on the hull's boundary.
            assert!(
                hull.contains(&Point(*p))
                    || hull
                        .exterior()
                        .lines()
                        .any(|l| geo::Euclidean.distance(&l, &Point(*p)) < 1e-9),
                "hull must cover {p:?}"
            );
        }
    }

    #[test]
    fn degenerate_bands_still_polygon() {
        let one = band_polygon(&[Coord { x: 1.0, y: 1.0 }], 2.0).unwrap();
        assert!(one.exterior().0.len() >= 4);
    }

    #[test]
    fn collinear_points_get_a_corridor() {
        // Five junctions along one straight street.
        let pts: Vec<Coord<f64>> = (0..5)
            .map(|i| Coord {
                x: -122.68 + i as f64 * 0.001,
                y: 45.52 + i as f64 * 0.0005,
            })
            .collect();
        let band = band_polygon(&pts, 2.0).unwrap();
        use geo::Area;
        assert!(band.unsigned_area() > 1e-7, "{}", band.unsigned_area());
        for p in &pts {
            assert!(band.contains(&Point(*p)), "the corridor covers {p:?}");
        }
    }

    #[test]
    fn bands_nest() {
        let reached: Vec<(Coord<f64>, f64)> = (0..10)
            .map(|i| {
                (
                    Coord {
                        x: i as f64 * 0.001,
                        y: 0.0,
                    },
                    i as f64 * 100.0,
                )
            })
            .collect();
        let bs = bands(&reached, &[300.0, 900.0], 2.0);
        assert_eq!(bs.len(), 2);
        let (Some(small), Some(big)) = (&bs[0].1, &bs[1].1) else {
            panic!()
        };
        // Monotone: the smaller band's hull area ≤ the larger's.
        use geo::Area;
        assert!(small.unsigned_area() <= big.unsigned_area() * 1.0001);
    }
}
