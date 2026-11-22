//! Property tests for the kernel: the invariants the adversarial review
//! found broken (winding, nearest neighbours, simplification), checked
//! on generated inputs rather than four hand-drawn squares in Portland.

use geo::{Coord, Geometry, LineString, Polygon};
use proptest::prelude::*;
use relate_geo::index::PointIndex;
use relate_geo::measure;
use relate_geo::model::{normalize, Feature, StoredGeometry};
use relate_geo::simplify::{simplify_m, LocalFrame, MAX_AREA_CHANGE};

/// A star-shaped (hence simple) polygon ring around a centre, counter
/// clockwise, closed: `n` vertices at increasing angles with the given
/// radii in metres.
fn star(center: (f64, f64), radii_m: &[f64]) -> Vec<Coord<f64>> {
    let frame = LocalFrame::at(center.0, center.1);
    let n = radii_m.len();
    let mut ring: Vec<Coord<f64>> = radii_m
        .iter()
        .enumerate()
        .map(|(i, r)| {
            let a = std::f64::consts::TAU * i as f64 / n as f64;
            frame.inverse(Coord {
                x: r * a.cos(),
                y: r * a.sin(),
            })
        })
        .collect();
    ring.push(ring[0]);
    ring
}

fn center() -> impl Strategy<Value = (f64, f64)> {
    // Anywhere people map, away from the poles and the antimeridian.
    (-170.0f64..170.0, -70.0f64..70.0)
}

fn radii() -> impl Strategy<Value = Vec<f64>> {
    prop::collection::vec(20.0f64..2_000.0, 4..40)
}

fn polygon(ring: Vec<Coord<f64>>) -> Geometry<f64> {
    Geometry::Polygon(Polygon::new(LineString(ring), vec![]))
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(200))]

    /// Area, perimeter and the stored WKT do not depend on which way a
    /// ring is wound or which vertex it starts at.
    #[test]
    fn winding_and_ring_start_do_not_matter(c in center(), r in radii(), shift in 0usize..40) {
        let ring = star(c, &r);
        let open = &ring[..ring.len() - 1];
        let k = shift % open.len();
        let mut rotated: Vec<Coord<f64>> = open[k..].iter().chain(&open[..k]).copied().collect();
        rotated.push(rotated[0]);
        let mut reversed = ring.clone();
        reversed.reverse();

        let base = StoredGeometry::encode(&polygon(ring.clone())).unwrap();
        let rev = StoredGeometry::encode(&polygon(reversed.clone())).unwrap();
        let rot = StoredGeometry::encode(&polygon(rotated.clone())).unwrap();
        let area = base.area_m2.unwrap();
        prop_assert!(area > 0.0);
        // Not the rest of the planet.
        prop_assert!(area < 4.0 * std::f64::consts::PI * 2_000.0 * 2_000.0);
        prop_assert!((rev.area_m2.unwrap() - area).abs() <= area * 1e-9);
        prop_assert!((rot.area_m2.unwrap() - area).abs() <= area * 1e-9);
        prop_assert!((rev.perimeter_m.unwrap() - base.perimeter_m.unwrap()).abs() < 1e-6);
        // One content key for all three.
        let key = Feature::content_key(&polygon(ring));
        prop_assert_eq!(&key, &Feature::content_key(&polygon(reversed)));
        prop_assert_eq!(&key, &Feature::content_key(&polygon(rotated)));
    }

    /// A hole subtracts exactly its own area, whichever way either ring
    /// is wound.
    #[test]
    fn holes_subtract_under_any_winding(c in center(), flip_outer in any::<bool>(), flip_hole in any::<bool>()) {
        let outer_r = vec![1_000.0; 16];
        let hole_r = vec![300.0; 12];
        let (mut outer, mut hole) = (star(c, &outer_r), star(c, &hole_r));
        let solid = measure::measures(&polygon(outer.clone())).area_m2.unwrap();
        let hole_area = measure::measures(&polygon(hole.clone())).area_m2.unwrap();
        if flip_outer { outer.reverse(); }
        if flip_hole { hole.reverse(); }
        let holed = Geometry::Polygon(Polygon::new(LineString(outer), vec![LineString(hole)]));
        let got = measure::measures(&holed).area_m2.unwrap();
        let want = solid - hole_area;
        prop_assert!((got - want).abs() <= want * 1e-9, "{} vs {}", got, want);
    }

    /// The index's k nearest are exactly the brute-force geodesic k
    /// nearest, at any latitude.
    #[test]
    fn knn_matches_brute_force(
        lat0 in -80.0f64..80.0,
        lon0 in -179.0f64..179.0,
        offsets in prop::collection::vec((-0.2f64..0.2, -0.2f64..0.2), 8..120),
        k in 1usize..6,
    ) {
        let wrap = |lon: f64| (lon + 180.0).rem_euclid(360.0) - 180.0;
        let pts: Vec<Coord<f64>> = offsets
            .iter()
            .map(|(dx, dy)| Coord { x: wrap(lon0 + dx), y: (lat0 + dy).clamp(-89.9, 89.9) })
            .collect();
        let index = PointIndex::bulk_load(&pts);
        let q = Coord { x: lon0, y: lat0 };
        let got = index.nearest(q, k, |_| false);
        let mut brute: Vec<(usize, f64)> = pts
            .iter()
            .enumerate()
            .map(|(i, p)| (i, measure::geodesic_distance_m(q, *p)))
            .collect();
        brute.sort_by(|a, b| a.1.total_cmp(&b.1).then(a.0.cmp(&b.0)));
        brute.truncate(k);
        prop_assert_eq!(got.len(), brute.len());
        for (g, b) in got.iter().zip(&brute) {
            // Equal distances may tie in either order; distances must agree.
            prop_assert!((g.1 - b.1).abs() < 1e-6, "{:?} vs {:?}", got, brute);
        }
    }

    /// A radius query returns exactly the points within the radius.
    #[test]
    fn radius_matches_brute_force(
        lat0 in -80.0f64..80.0,
        lon0 in -179.0f64..179.0,
        offsets in prop::collection::vec((-0.05f64..0.05, -0.05f64..0.05), 8..120),
        radius in 50.0f64..4_000.0,
    ) {
        let wrap = |lon: f64| (lon + 180.0).rem_euclid(360.0) - 180.0;
        let pts: Vec<Coord<f64>> = offsets
            .iter()
            .map(|(dx, dy)| Coord { x: wrap(lon0 + dx), y: (lat0 + dy).clamp(-89.9, 89.9) })
            .collect();
        let index = PointIndex::bulk_load(&pts);
        let q = Coord { x: lon0, y: lat0 };
        let got: Vec<usize> = index.within_m(q, radius).into_iter().map(|(i, _)| i).collect();
        let want: Vec<usize> = pts
            .iter()
            .enumerate()
            .filter(|(_, p)| measure::geodesic_distance_m(q, **p) <= radius)
            .map(|(i, _)| i)
            .collect();
        prop_assert_eq!(got, want);
    }

    /// Simplification never changes a polygon's area by more than the
    /// guard allows, never adds vertices, and leaves a valid ring.
    #[test]
    fn simplification_respects_the_area_guard(c in center(), r in radii(), tol in 0.5f64..200.0) {
        let g = normalize(&polygon(star(c, &r))).unwrap();
        let before = measure::measures(&g).area_m2.unwrap();
        let s = simplify_m(&g, tol);
        let after = measure::measures(&s).area_m2.unwrap();
        // The guard is evaluated in the local planar frame; allow a hair
        // for the difference between planar and geodesic area.
        prop_assert!(
            (after - before).abs() <= before * (MAX_AREA_CHANGE + 0.005),
            "area {} -> {} at tol {}", before, after, tol
        );
        prop_assert!(relate_geo::wkt_io::vertex_count(&s) <= relate_geo::wkt_io::vertex_count(&g));
        let Geometry::Polygon(p) = &s else { panic!("still a polygon") };
        prop_assert!(p.exterior().0.len() >= 4);
        prop_assert_eq!(p.exterior().0.first(), p.exterior().0.last());
    }

    /// Whatever is stored can be parsed back to the same stored form.
    #[test]
    fn stored_wkt_round_trips(c in center(), r in radii()) {
        let stored = StoredGeometry::encode(&polygon(star(c, &r))).unwrap();
        let parsed = relate_geo::wkt_io::parse(&stored.geom).unwrap();
        let again = StoredGeometry::encode(&parsed).unwrap();
        prop_assert_eq!(stored.geom, again.geom);
        prop_assert_eq!(stored.bbox, again.bbox);
    }
}
