//! Which side of a bare polar ring the stored properties and joins use.

use geo::{Geometry, Point, Polygon};
use geographiclib_rs::{Geodesic, PolygonArea, Winding};
use relate_geo::predicate::Predicate;
use relate_geo::wide::{eval, Shape};
use relate_geo::wkt_io::parse;
use relate_geo::{Space, StoredGeometry};

const WGS: Space = Space::Geographic;
const SEED: u64 = 317;
const RINGS: usize = 100_000;

// Every step goes east by less than 180°, including the closing step.
// This gives one turn and no crossings. Sample latitude independently
// on the 0.0001° grid from −89° to 89°, including both endpoints.
fn ring(vertices: usize, state: &mut u64) -> Geometry {
    let points = (0..vertices).map(|i| {
        *state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        let y = ((*state >> 32) % 1_780_001) as f64 - 890_000.;
        let x = -179. + 360. * i as f64 / vertices as f64;
        (WGS.round(x), y / 10_000.)
    });
    Geometry::Polygon(Polygon::new(points.collect(), vec![]))
}

// The encoder can reverse the ring. Compute the signed geodesic area
// from the stored coordinates and take the first short step's direction
// into account. Going east, the north pole is on the left.
fn reference(earth: &Geodesic, geometry: &Geometry) -> (f64, bool) {
    let Geometry::Polygon(p) = geometry else {
        unreachable!()
    };
    let points = &p.exterior().0;
    let mut area = PolygonArea::new(earth, Winding::CounterClockwise);
    for c in points {
        area.add_point(c.y, c.x);
    }
    let (_, signed, _) = area.compute(true);
    let east = (points[1].x - points[0].x).rem_euclid(360.) < 180.;
    (signed.abs(), east == (signed > 0.))
}

// Keep the previous midpoint estimate here so the frequency of the
// disagreement can be measured again even after the rule changes.
fn mean_sine(geometry: &Geometry) -> f64 {
    let Geometry::Polygon(p) = geometry else {
        unreachable!()
    };
    let sum: f64 = p
        .exterior()
        .lines()
        .map(|line| {
            let middle = (line.start.y + line.end.y) * 0.5;
            let dx = (line.dx() + 180.).rem_euclid(360.) - 180.;
            dx.abs() * middle.to_radians().sin()
        })
        .sum();
    sum / 360.
}

fn pin(x: f64, y: f64) -> Shape {
    Shape::prepare(Geometry::Point(Point::new(x, y)), WGS).unwrap()
}

#[test]
fn polar_area_box_and_join_take_the_same_side() {
    let earth = Geodesic::wgs84();
    let mut state = SEED;
    let mut disagreements = 0;
    let mut midpoint_disagreements = 0;
    let mut smallest = 1.0f64;
    let mut refused = 0;
    let mut midpoint_refused = 0;
    let pins = [pin(7., -89.5), pin(7., 89.5)];
    for i in 0..RINGS {
        let stored = StoredGeometry::encode(&ring(3 + i % 10, &mut state)).unwrap();
        let geometry = parse(&stored.geom).unwrap();
        let (area, north) = reference(&earth, &geometry);
        assert_eq!(stored.area_m2, Some(area), "{}", stored.geom);
        let share = area / earth.area();
        let midpoint = mean_sine(&geometry);
        if (midpoint >= 0.) != north {
            midpoint_disagreements += 1;
            smallest = smallest.min(share);
        }

        let [west, south, east, top] = stored.bbox;
        assert_eq!((west, east), (-180., 180.));
        let box_north = top == 90.;
        assert_ne!(box_north, south == -90., "{}", stored.geom);
        if box_north != north {
            disagreements += 1;
        }
        // Keep every old ambiguity refusal and check the corresponding
        // threshold on the geodesic side difference as well.
        let old_ambiguous = midpoint.abs() < 1e-3;
        midpoint_refused += usize::from(old_ambiguous);
        let ambiguous = old_ambiguous || 1. - 2. * share < 1e-3;
        let shape = match Shape::prepare(geometry, WGS) {
            Ok(s) => s,
            Err(reason) if reason.contains("about half") => {
                assert!(ambiguous, "{}", stored.geom);
                refused += 1;
                continue;
            }
            Err(reason) => panic!("{}: {reason}", stored.geom),
        };
        assert!(!ambiguous, "{}", stored.geom);
        let inside = |point| eval(Predicate::Within, point, &shape, WGS).unwrap();
        assert!(inside(&pins[usize::from(box_north)]), "{}", stored.geom);
        assert!(!inside(&pins[usize::from(!box_north)]), "{}", stored.geom);
        assert!(inside(&pin(stored.lon, stored.lat)), "{}", stored.geom);
    }
    eprintln!(
        "seed {SEED}, {RINGS} rings, {midpoint_disagreements} midpoint disagreements, \
         smallest geodesic share {:.8}%, {disagreements} box disagreements, \
         {refused} half-globe refusals ({midpoint_refused} under the old rule)",
        100. * smallest
    );
    // Reproduce the measurements under the previous rule.
    assert_eq!(midpoint_disagreements, 5_855);
    assert_eq!(format!("{:.8}%", 100. * smallest), "31.96948817%");
    assert_eq!(midpoint_refused, 260);
    assert_eq!(refused, 464);
    assert_eq!(disagreements, 0);
}

#[test]
fn a_tiny_cap_stays_at_its_pole_even_if_the_area_loses_its_sign() {
    for north in [true, false] {
        let pole: f64 = if north { 90. } else { -90. };
        let y = 89.9999999_f64.copysign(pole);
        let mut points = [-173., -71., 3., 117., 143.].map(|x| (x, y));
        for _ in 0..2 {
            let polygon = Geometry::Polygon(Polygon::new(points.to_vec().into(), vec![]));
            let stored = StoredGeometry::encode(&polygon).unwrap();
            let [_, south, _, top] = stored.bbox;
            assert_eq!(
                (top == 90., south == -90.),
                (north, !north),
                "{}",
                stored.geom
            );
            assert_eq!(stored.lat.signum(), pole.signum());
            let shape = Shape::prepare(polygon, WGS).unwrap();
            assert!(
                eval(Predicate::Within, &pin(stored.lon, stored.lat), &shape, WGS).unwrap(),
                "cap location {} {}",
                stored.lon,
                stored.lat
            );
            assert!(eval(Predicate::Within, &pin(0., pole), &shape, WGS).unwrap());
            assert!(!eval(Predicate::Within, &pin(0., -pole), &shape, WGS).unwrap());
            points.reverse();
        }
    }
}

#[test]
fn long_steps_that_double_back_use_the_signed_area() {
    // All vertices are north of the equator, but the long westward
    // geodesic doubles back and the signed area selects the south.
    let p = parse("POLYGON((-85 0.1,85 0.1,-85 30,0 17,90 0.1,175 0.1,-85 0.1))").unwrap();
    let stored = StoredGeometry::encode(&p).unwrap();
    let (_, north) = reference(&Geodesic::wgs84(), &parse(&stored.geom).unwrap());
    let shape = Shape::prepare(parse(&stored.geom).unwrap(), WGS).unwrap();
    assert!(!north);
    assert_eq!(stored.bbox[1], -90.);
    assert!(eval(Predicate::Within, &pin(7., -89.5), &shape, WGS).unwrap());
    assert!(eval(Predicate::Within, &pin(stored.lon, stored.lat), &shape, WGS).unwrap());
}

#[test]
fn a_tiny_cap_with_a_narrow_tongue_stays_at_its_pole() {
    // The tongue crosses the equator and the measured area can still
    // be a single rounding unit at the scale of half the ellipsoid.
    let p = parse("POLYGON((-173 89.9999999,-71 89.9999999,2.9999999 89.9999999,3 -0.1,3.0000001 89.9999999,117 89.9999999,143 89.9999999,-173 89.9999999))").unwrap();
    let stored = StoredGeometry::encode(&p).unwrap();
    let shape = Shape::prepare(parse(&stored.geom).unwrap(), WGS).unwrap();
    assert_eq!(stored.bbox[3], 90.);
    assert!(eval(Predicate::Within, &pin(7., 90.), &shape, WGS).unwrap());
}
