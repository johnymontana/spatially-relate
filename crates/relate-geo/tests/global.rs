//! Features that reach the antimeridian, a pole, or every longitude: the
//! stored box has to contain them, and the topology check has to accept
//! the ways such regions are written without accepting broken ones.

use geo::{
    BoundingRect, Contains, Coord, CoordsIter, Geometry, LineString, MultiPolygon, Point, Polygon,
};
use proptest::prelude::*;
use relate_geo::index::SpatialIndex;
use relate_geo::longitude::join_bboxes;
use relate_geo::predicate::Predicate;
use relate_geo::rejections::{fault, Fault};
use relate_geo::wide::{eval, overlap, Shape};
use relate_geo::wkt_io::parse;
use relate_geo::{Space, StoredGeometry};
use serde_json::Value;
use std::collections::BTreeSet;
use std::str::FromStr;

const WGS: Space = Space::Geographic;

fn bbox(wkt: &str) -> [f64; 4] {
    StoredGeometry::encode(&parse(wkt).unwrap()).unwrap().bbox
}

fn check(wkt: &str) -> Option<Fault> {
    fault(&parse(wkt).unwrap(), WGS)
}

/// The documented test of a position against a stored box. Both signs of
/// 180 are one meridian.
fn in_box(b: [f64; 4], x: f64, y: f64) -> bool {
    let lon = |x: f64| {
        if b[0] <= b[2] {
            b[0] <= x && x <= b[2]
        } else {
            x >= b[0] || x <= b[2]
        }
    };
    b[1] <= y && y <= b[3] && (lon(x) || (x.abs() == 180. && lon(-x)))
}

fn regions() -> Vec<(String, Geometry<f64>)> {
    let raw: Value = serde_json::from_str(include_str!(
        "../../../fixtures/geometry/global-regions.geojson"
    ))
    .unwrap();
    let ring = |v: &Value| -> LineString<f64> {
        let at = |c: &Value, i: usize| c[i].as_f64().unwrap();
        let points = v.as_array().unwrap().iter();
        points.map(|c| (at(c, 0), at(c, 1))).collect()
    };
    let polygon = |v: &Value| Polygon::new(ring(&v[0]), vec![]);
    let features = raw["features"].as_array().unwrap().iter();
    features
        .map(|f| {
            let coords = &f["geometry"]["coordinates"];
            let g = match f["geometry"]["type"].as_str().unwrap() {
                "Polygon" => Geometry::Polygon(polygon(coords)),
                _ => {
                    Geometry::MultiPolygon(coords.as_array().unwrap().iter().map(polygon).collect())
                }
            };
            (f["properties"]["name"].as_str().unwrap().into(), g)
        })
        .collect()
}

#[test]
fn global_regions_are_valid_and_their_boxes_hold_every_longitude_they_cover() {
    let expected = [
        ("south-cap", [-180., -90., 180., -66.]),
        ("south-cap-sparse", [-180., -90., 180., -66.]),
        ("north-cap", [-180., 72., 180., 90.]),
        ("ocean-ring", [-180., -60., 180., -40.]),
        ("world", [-180., -90., 180., 90.]),
        ("arctic-coast", [40., 65., -168., 75.]),
        ("north-pacific", [132., 10., -92., 60.]),
        ("west-of-line", [130., 40., 180., 65.]),
        ("east-of-line", [-180., -80., -56., -65.]),
        ("across-line", [179., -18., -179., -16.]),
    ];
    let regions = regions();
    assert_eq!(regions.len(), expected.len());
    for ((name, g), (wanted, b)) in regions.iter().zip(expected) {
        assert_eq!(name, wanted);
        assert_eq!(fault(g, WGS), None, "{name}");
        let stored = StoredGeometry::encode(g).unwrap();
        assert_eq!(stored.bbox, b, "{name}");
        assert!(g.coords_iter().all(|c| in_box(b, c.x, c.y)), "{name}");
        assert!(in_box(b, stored.lon, stored.lat), "{name}");
        // Sample the inside. Only the last region is not drawn as written.
        if name != "across-line" {
            let mut inside = 0;
            for x in (-179..180).step_by(2) {
                for y in (-89..90).step_by(2) {
                    let p = Point::new(f64::from(x) + 0.13, f64::from(y) + 0.17);
                    if g.contains(&p) {
                        inside += 1;
                        assert!(in_box(b, p.x(), p.y()), "{name} {p:?}");
                    }
                }
            }
            assert!(inside > 50, "{name}");
        }
    }
}

#[test]
fn a_box_never_leaves_out_part_of_an_edge() {
    // The widest space between vertices is at 0, where an edge crosses it.
    assert_eq!(
        bbox("LINESTRING(-179 0,-60 0,60 0,179 0)"),
        [-179., 0., 179., 0.]
    );
    // Over the antimeridian and over 0: the gap left is between -100 and -20.
    let line = "LINESTRING(-20 0,60 1,150 2,-150 3,-100 4)";
    assert_eq!(bbox(line), [-20., 0., -100., 4.]);
    // The same with a vertex on 0, and shorter.
    assert_eq!(
        bbox("LINESTRING(0 0,90 0,170 0,-170 0)"),
        [0., 0., -170., 0.]
    );
    assert_eq!(
        bbox("LINESTRING(-170 0,170 0,90 0,0 0,-10 0)"),
        [-10., 0., -170., 0.]
    );
    // All the way round and on, and the equator as two points.
    let spiral = "LINESTRING(0 0,90 1,180 2,-90 3,0 4,90 5)";
    assert_eq!(bbox(spiral), [-180., 0., 180., 5.]);
    assert_eq!(bbox("LINESTRING(-180 0,180 0)"), [-180., 0., 180., 0.]);
    // Points have no edges, so the narrower of two readings still holds.
    assert_eq!(bbox("MULTIPOINT((170 0),(-170 1))"), [170., 0., -170., 1.]);
    assert_eq!(
        bbox("MULTIPOINT((-100 0),(0 1),(100 0))"),
        [-100., 0., 100., 1.]
    );
}

#[test]
fn a_ring_round_a_pole_covers_the_pole() {
    for (ring, b) in [
        (
            "0 -60,90 -62,180 -60,-90 -62,0 -60",
            [-180., -90., 180., -60.],
        ),
        ("0 60,-90 62,180 60,90 62,0 60", [-180., 60., 180., 90.]),
        // The antimeridian written twice.
        (
            "0 60,90 62,180 60,-180 60,-90 62,0 60",
            [-180., 60., 180., 90.],
        ),
    ] {
        let wkt = format!("POLYGON(({ring}))");
        assert_eq!(bbox(&wkt), b, "{wkt}");
        assert_eq!(check(&wkt), Some(Fault::GoesRound), "{wkt}");
    }
    // A hole round the same pole leaves it out.
    let belt = "POLYGON((0 60,90 62,180 60,-90 62,0 60),(0 80,90 82,180 80,-90 82,0 80))";
    assert_eq!(bbox(belt), [-180., 60., 180., 82.]);
}

#[test]
fn valid_ways_to_cross_the_antimeridian_pass() {
    for wkt in [
        // Both signs of 180 as vertices of one crossing ring.
        "POLYGON((170 0,180 0,-180 0,-170 0,-170 5,-180 5,180 5,170 5,170 0))",
        // A small sector at the pole.
        "POLYGON((170 85,-170 85,-170 90,170 90,170 85))",
        // The crossing ring has a hole beyond the line.
        "POLYGON((170 0,-160 0,-160 9,170 9,170 0),(-175 2,-175 5,-170 5,-170 2,-175 2))",
        // One part crosses, and another region is cut at the line.
        "MULTIPOLYGON(((170 0,-170 0,-170 5,170 5,170 0)),((170 10,180 10,180 15,170 15,170 10)),((-180 10,-170 10,-170 15,-180 15,-180 10)))",
        // Parts that meet at one point east of the line.
        "MULTIPOLYGON(((170 0,-170 0,-170 5,170 5,170 0)),((-170 5,-160 5,-160 9,-170 9,-170 5)))",
        // A belt that starts and ends at 10 and not at the line.
        "POLYGON((10 0,100 0,-170 0,-80 0,10 0,10 9,-80 9,-170 9,100 9,10 9,10 0))",
        // A belt that narrows to one corner at -180, with a notch at 180.
        "POLYGON((-180 40,180 10,170 20,180 30,-180 40))",
        "LINESTRING(179 0,-179 1)",
        "GEOMETRYCOLLECTION(POLYGON((179 0,-179 0,-179 1,179 1,179 0)),POINT(0 0))",
    ] {
        assert_eq!(check(wkt), None, "{wkt}");
    }
    // The pair of seam vertices does not widen the box.
    assert_eq!(
        bbox("POLYGON((170 0,180 0,-180 0,-170 0,-170 5,-180 5,180 5,170 5,170 0))"),
        [170., 0., -170., 5.]
    );
}

#[test]
fn broken_geometry_is_refused_by_rule_near_the_line_as_elsewhere() {
    // Each shape is drawn round longitude 0, then moved onto the line.
    let cases = [
        (
            "POLYGON((-5 0,5 5,5 0,-5 5,-5 0))",
            Fault::RingCrossesItself,
        ),
        (
            "POLYGON((-5 0,5 0,5 9,-5 9,-5 0),(6 2,6 4,8 4,8 2,6 2))",
            Fault::HoleOutside,
        ),
        (
            "POLYGON((-5 0,5 0,5 9,-5 9,-5 0),(-4 2,-4 5,1 5,1 2,-4 2),(0 3,0 6,4 6,4 3,0 3))",
            Fault::HolesOverlap,
        ),
        (
            "MULTIPOLYGON(((-5 0,5 0,5 9,-5 9,-5 0)),((2 2,8 2,8 4,2 4,2 2)))",
            Fault::PartsOverlap,
        ),
        (
            "MULTIPOLYGON(((-5 0,5 0,5 9,-5 9,-5 0)),((5 2,8 2,8 4,5 4,5 2)))",
            Fault::PartsShareAnEdge,
        ),
    ];
    for (wkt, rule) in cases {
        let here = parse(wkt).unwrap();
        assert_eq!(fault(&here, WGS), Some(rule), "{wkt}");
        let there = on_the_line(&here);
        assert_eq!(fault(&there, WGS), Some(rule), "{wkt} at 180");
    }
    // Regions as wide as the globe get no exemption.
    for (wkt, rule) in [
        (
            "POLYGON((-180 -90,0 -90,180 -90,180 -60,20 -40,60 -40,60 -60,-90 -60,-180 -60,-180 -90))",
            Fault::RingCrossesItself,
        ),
        (
            "MULTIPOLYGON(((-180 -90,0 -90,180 -90,180 -60,0 -60,-180 -60,-180 -90)),((-180 -70,180 -70,180 -40,0 -40,-180 -40,-180 -70)))",
            Fault::PartsOverlap,
        ),
        // The equator and back encloses nothing.
        ("POLYGON((-180 0,0 0,180 0,0 0,-180 0))", Fault::RingCrossesItself),
    ] {
        assert_eq!(check(wkt), Some(rule), "{wkt}");
    }
    assert_eq!(check("POLYGON EMPTY"), Some(Fault::Empty));
    assert_eq!(check("LINESTRING(1 1,1 1)"), Some(Fault::TooFewPoints));
}

#[test]
fn a_local_frame_has_no_antimeridian() {
    let wide = parse("POLYGON((-200 0,200 0,200 5,-200 5,-200 0))").unwrap();
    let stored = StoredGeometry::encode_in(&wide, Space::Planar).unwrap();
    assert_eq!(stored.bbox, [-200., 0., 200., 5.]);
    assert_eq!(fault(&wide, Space::Planar), None);
}

#[test]
fn joined_boxes_hold_both() {
    let plain = join_bboxes([1., 2., 3., 4.], [-5., 0., 2., 3.]);
    assert_eq!(plain, [-5., 0., 3., 4.]);
    let fiji = [177., -20., -178., -12.];
    for (other, joined) in [
        ([178., -19., 179.5, -18.], [177., -20., -178., -12.]),
        ([170., -19., 175., -18.], [170., -20., -178., -12.]),
        ([-175., -19., -170., -18.], [177., -20., -170., -12.]),
        ([179., -30., -160., -18.], [177., -30., -160., -12.]),
        ([-180., -1., 180., 1.], [-180., -20., 180., 1.]),
        ([1., 0., -1., 1.], [1., -20., -1., 1.]),
        ([-179., 0., 177.5, 1.], [-180., -20., 180., 1.]),
    ] {
        assert_eq!(join_bboxes(fiji, other), joined);
        assert_eq!(join_bboxes(other, fiji), joined);
    }
}

fn on_the_line(g: &Geometry<f64>) -> Geometry<f64> {
    use geo::MapCoords;
    g.map_coords(|c| Coord {
        x: if c.x < 0. { c.x + 180. } else { c.x - 180. },
        y: c.y,
    })
}

fn wrap(x: f64) -> f64 {
    let w = (x + 180.).rem_euclid(360.) - 180.;
    (w * 1e6).round() / 1e6
}

/// The rule the encoder had before: the narrower of two ways to cut the
/// circle, from the vertices alone.
fn from_vertices(g: &Geometry<f64>) -> [f64; 4] {
    let r = g.bounding_rect().unwrap();
    let (mut w, mut e) = (r.min().x, r.max().x);
    if r.width() > 180. {
        let moved = |c: Coord<f64>| if c.x < 0. { c.x + 360. } else { c.x };
        let xs: Vec<f64> = g.coords_iter().map(moved).collect();
        let lo = xs.iter().copied().fold(f64::INFINITY, f64::min);
        let hi = xs.iter().copied().fold(f64::NEG_INFINITY, f64::max);
        if hi - lo < r.width() {
            (w, e) = (lo, hi - 360.);
        }
    }
    [w, r.min().y, e, r.max().y].map(|v| WGS.round(v))
}

/// A band between two lines, as x positions that only grow (and may pass
/// 180) with a bottom and a top at each.
fn band() -> impl Strategy<Value = Vec<(f64, f64, f64)>> {
    let steps = prop::collection::vec((0.5f64..120., -60.0f64..-1., 1.0f64..60.), 2..14);
    (-180.0f64..180., steps).prop_map(|(west, steps)| {
        let mut x = west;
        let mut out = Vec::new();
        for (dx, low, high) in steps {
            out.push((x, low, high));
            x += dx;
            if x - west >= 359. {
                break;
            }
        }
        out
    })
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(600))]

    /// Crossing anything or nothing, a box holds the vertices and the
    /// inside, and it is the exact range while that leaves a gap.
    #[test]
    fn a_stored_box_holds_the_feature(band in band(), at in prop::collection::vec((0.0f64..1., 0.0f64..1.), 30)) {
        prop_assume!(band.len() > 1);
        let (west, east) = (band[0].0, band[band.len() - 1].0);
        let bottom = band.iter().map(|b| (wrap(b.0), b.1));
        let top = band.iter().rev().map(|b| (wrap(b.0), b.2));
        let g = Geometry::Polygon(Polygon::new(bottom.chain(top).collect(), vec![]));
        prop_assert_eq!(fault(&g, WGS), None);
        let b = StoredGeometry::encode(&g).unwrap().bbox;
        for c in g.coords_iter() {
            prop_assert!(in_box(b, WGS.round(c.x), WGS.round(c.y)), "{:?} {:?}", b, c);
        }
        for (along, up) in at {
            let x = west + along * (east - west);
            let i = band.iter().rposition(|p| p.0 <= x).unwrap().min(band.len() - 2);
            let (p, q) = (band[i], band[i + 1]);
            let t = (x - p.0) / (q.0 - p.0);
            let (low, high) = (p.1 + t * (q.1 - p.1), p.2 + t * (q.2 - p.2));
            let y = low + (0.001 + 0.998 * up) * (high - low);
            // Six decimals in the source: stay that far from the sides.
            let x = x.clamp(west + 2e-6, east - 2e-6);
            prop_assert!(in_box(b, wrap(x), y), "{:?} {} {}", b, x, y);
        }
        let width = if b[0] <= b[2] { b[2] - b[0] } else { b[2] + 360. - b[0] };
        if !(west..=east).contains(&180.) || !(west..=east).contains(&360.) {
            prop_assert!((width - (east - west)).abs() < 1e-5, "{:?} {} {}", b, west, east);
        }
        // Nothing changes for a regional feature.
        if east - west < 180. {
            prop_assert_eq!(b, from_vertices(&g));
        }
    }

    /// Cut in two at the line, a region keeps its box and stays valid.
    #[test]
    fn a_split_region_has_the_box_of_the_whole(w in 1.0f64..90., e in 1.0f64..89., s in -80.0f64..0., h in 1.0f64..80.) {
        let (w, e, s, n) = (WGS.round(180. - w), WGS.round(e - 180.), WGS.round(s), WGS.round(s + h));
        let rect = |a: f64, b: f64| Polygon::new(
            LineString::from(vec![(a, s), (b, s), (b, n), (a, n), (a, s)]), vec![]);
        let split = Geometry::MultiPolygon(MultiPolygon(vec![rect(w, 180.), rect(-180., e)]));
        prop_assert_eq!(fault(&split, WGS), None);
        prop_assert_eq!(StoredGeometry::encode(&split).unwrap().bbox, [w, s, e, n]);
        prop_assert_eq!(from_vertices(&split), [w, s, e, n]);
    }
}

fn loc(wkt: &str) -> (f64, f64) {
    let s = StoredGeometry::encode(&parse(wkt).unwrap()).unwrap();
    (s.lon, s.lat)
}

#[test]
fn the_representative_point_follows_the_part_across_the_line() {
    // Each covers every longitude, and its largest part crosses the line.
    for (wkt, point) in [
        (
            "MULTIPOLYGON(((170 -30,-170 -30,-170 30,170 30,170 -30)),((-170 40,-50 40,-50 41,-170 41,-170 40)),((-50 43,70 43,70 44,-50 44,-50 43)),((70 40,170 40,170 41,70 41,70 40)))",
            (180., 0.),
        ),
        (
            "MULTIPOLYGON(((170 0,-170 0,-170 30,170 30,170 0)),((-180 -90,180 -90,180 -89,0 -89,-180 -89,-180 -90)))",
            (180., 15.),
        ),
        // A cap as a bare ring, then one with a larger region beside it.
        ("POLYGON((0 -60,90 -60,180 -60,-90 -60,0 -60))", (180., -75.)),
        (
            "MULTIPOLYGON(((0 89,90 89,180 89,-90 89,0 89)),((160 0,-170 0,-170 30,160 30,160 0)))",
            (175., 15.),
        ),
        // Half the way round and on: the midpoint is on the crossing edge.
        ("LINESTRING(0 0,90 0,170 0,-150 0,-60 0,20 0)", (-170., 0.)),
    ] {
        let (x, y) = loc(wkt);
        assert!((x - point.0).abs() < 1e-6 && (y - point.1).abs() < 1e-6, "{wkt} {x} {y}");
    }
    // A belt between two such rings, whichever is the hole and wherever
    // each starts.
    let at = |y: i32| format!("(0 {y},90 {y},180 {y},-90 {y},0 {y})");
    let from_west = |y: i32| format!("(-90 {y},0 {y},90 {y},180 {y},-90 {y})");
    for (a, b) in [(60, 80), (80, 60), (-50, 60), (-80, -60)] {
        for hole in [at(b), from_west(b)] {
            let wkt = format!("POLYGON({},{hole})", at(a));
            let (x, y) = loc(&wkt);
            assert!(x.abs() <= 180., "{wkt} {x}");
            assert!(
                y > f64::from(a.min(b)) && y < f64::from(a.max(b)),
                "{wkt} {y}"
            );
        }
    }
}

/// A belt with a detailed southern edge, and a northern side that is one
/// edge from 180 to -180 or has `top` in between.
fn belt(n: usize, top: &[(f64, f64)]) -> Geometry<f64> {
    let south = (0..=n).map(|i| {
        let t = i as f64 / n as f64;
        (-180. + 360. * t, -60. + (40. * t).sin())
    });
    let ring = south.chain([(180., -40.)]).chain(top.iter().copied());
    Geometry::Polygon(Polygon::new(ring.chain([(-180., -40.)]).collect(), vec![]))
}

#[test]
fn a_belt_with_a_detailed_side_encodes_in_linear_time() {
    let time = |g: &Geometry<f64>| {
        let start = std::time::Instant::now();
        let b = StoredGeometry::encode(g).unwrap().bbox;
        assert_eq!((b[0], b[2], b[3]), (-180., 180., -40.));
        start.elapsed()
    };
    // The control has no edge that needs a choice. Checking the ring for
    // validity at this size takes over a hundred times as long.
    let control = time(&belt(20_000, &[(0., -40.)]));
    let taken = time(&belt(20_000, &[]));
    assert!(
        taken < control * 10 + std::time::Duration::from_secs(1),
        "{taken:?} {control:?}"
    );
    assert_eq!(fault(&belt(200, &[]), WGS), None);
}

#[test]
fn a_broken_belt_is_named_for_what_is_broken() {
    for (ring, south, north) in [
        // It touches itself, and its northern edge dips below the southern.
        (
            "-180 -60,180 -60,180 -40,0 -60,-180 -40,-180 -60",
            -60.,
            -40.,
        ),
        (
            "-180 -60,180 -60,180 -40,0 -70,-180 -40,-180 -60",
            -70.,
            -40.,
        ),
        // The direct edge is the northern one, and the ring starts inside it.
        ("0 -30,180 -60,180 -40,-180 -40,-180 -60,0 -30", -60., -30.),
        // Two direct edges that cross each other.
        ("-180 -60,180 -40,180 -60,-180 -40,-180 -60", -60., -40.),
    ] {
        let wkt = format!("POLYGON(({ring}))");
        assert_eq!(check(&wkt), Some(Fault::RingCrossesItself), "{wkt}");
        assert_eq!(bbox(&wkt), [-180., south, 180., north], "{wkt}");
    }
    // One side along the meridian, or none, when one edge closes the belt.
    for ring in [
        "-180 -60,180 -60,180 -40,-180 -60",
        "-180 -60,180 -60,0 -40,-180 -60",
    ] {
        let wkt = format!("POLYGON(({ring}))");
        assert_eq!(check(&wkt), None, "{wkt}");
        assert_eq!(bbox(&wkt), [-180., -60., 180., -40.], "{wkt}");
    }
    // A step at the antimeridian in a ring round the pole is not a side.
    let step = "POLYGON((0 64,90 62,180 60,180 65,-180 65,-180 70,-90 62,0 64))";
    assert_eq!(check(step), Some(Fault::GoesRound));
}

fn holds(name: &str, a: &Shape, b: &Shape) -> bool {
    eval(Predicate::from_str(name).unwrap(), a, b, WGS).unwrap()
}

fn pin(x: f64, y: f64) -> Shape {
    Shape::prepare(Geometry::Point(Point::new(x, y)), WGS).unwrap()
}

/// Import and join read the same edges, each with its own purpose. What
/// one stores and accepts, the other must place in the same region.
#[test]
fn a_join_reads_global_regions_as_their_boxes_do() {
    for (name, g) in regions() {
        let stored = StoredGeometry::encode(&g).unwrap();
        let shape = Shape::prepare(parse(&stored.geom).unwrap(), WGS).unwrap();
        assert!(
            holds("within", &pin(stored.lon, stored.lat), &shape),
            "{name}"
        );
        let mut inside = 0;
        for x in (-1799..1800).step_by(if name == "across-line" { 2 } else { 60 }) {
            for y in (-89..90).step_by(4) {
                let (x, y) = (f64::from(x) / 10., f64::from(y));
                let within = holds("within", &pin(x, y), &shape);
                if name != "across-line" {
                    assert_eq!(within, g.contains(&Point::new(x, y)), "{name} {x} {y}");
                }
                inside += usize::from(within);
                assert!(!within || in_box(stored.bbox, x, y), "{name} {x} {y}");
            }
        }
        assert!(inside > 9, "{name} {inside}");
    }
}

/// Long steep edges leave the two sides of these rings close in size.
#[test]
fn a_join_takes_the_side_of_a_polar_ring_that_its_box_takes() {
    for (ring, pole) in [
        ("0 -89,120 45,-120 45,0 -89", -90.),
        ("0 89,120 -45,-120 -45,0 89", 90.),
        ("-65 89.5,55 -30,175 -31,-65 89.5", 90.),
        ("-178 42,110 -21,38 -35,-34 -22,-106 40,-178 42", 90.),
        ("0 -60,90 -62,180 -60,-90 -62,0 -60", -90.),
    ] {
        let g = parse(&format!("POLYGON(({ring}))")).unwrap();
        let stored = StoredGeometry::encode(&g).unwrap();
        let [_, south, _, north] = stored.bbox;
        assert_eq!((south == -90., north == 90.), (pole < 0., pole > 0.));
        let shape = Shape::prepare(parse(&stored.geom).unwrap(), WGS).unwrap();
        assert!(holds("within", &pin(7., pole), &shape), "{ring}");
        assert!(!holds("intersects", &pin(7., -pole), &shape), "{ring}");
        let loc = pin(stored.lon, stored.lat);
        assert!(holds("within", &loc, &shape), "{ring}");
    }
}

/// The edge from the pole crosses 180° at latitude 75° in each hemisphere.
#[test]
fn a_join_keeps_the_short_edge_to_a_pole_in_a_ring_around_the_globe() {
    for (ring, sign) in [
        ("-100 -90,100 -60,0 -50,-100 -60,-100 -90", -1.),
        ("-100 -90,-100 -60,0 -50,100 -60,-100 -90", -1.),
        ("-100 90,100 60,0 50,-100 60,-100 90", 1.),
        ("-100 90,-100 60,0 50,100 60,-100 90", 1.),
    ] {
        let g = parse(&format!("POLYGON(({ring}))")).unwrap();
        assert_eq!(fault(&g, WGS), Some(Fault::GoesRound), "{ring}");
        let stored = StoredGeometry::encode(&g).unwrap();
        let (south, north) = if sign < 0. { (-90., -50.) } else { (50., 90.) };
        assert_eq!(stored.bbox, [-180., south, 180., north], "{ring}");
        assert_eq!(
            (stored.lon, stored.lat),
            (39.1489362, sign * 74.3262411),
            "{ring}"
        );
        // Storage normalises winding. Check both the original and the stored ring.
        for polygon in [g, parse(&stored.geom).unwrap()] {
            let shape = Shape::prepare(polygon, WGS).unwrap();
            assert!(
                holds("within", &pin(stored.lon, stored.lat), &shape),
                "{ring}"
            );
            assert!(holds("within", &pin(180., sign * 80.), &shape), "{ring}");
            assert!(!holds("within", &pin(180., sign * 70.), &shape), "{ring}");
        }
    }
}

/// A belt with one edge from 180 to -180 is stored with a full box, while
/// a join names that edge. Vertices along it settle the matter.
#[test]
fn a_join_asks_for_vertices_on_a_belt_that_import_accepts() {
    for (wkt, joins) in [
        ("POLYGON((-180 10,180 10,180 20,-180 20,-180 10))", false),
        (
            "POLYGON((-180 10,0 10,180 10,180 20,0 20,-180 20,-180 10))",
            true,
        ),
    ] {
        assert_eq!(check(wkt), None, "{wkt}");
        assert_eq!(bbox(wkt), [-180., 10., 180., 20.], "{wkt}");
        match Shape::prepare(parse(wkt).unwrap(), WGS) {
            Ok(belt) => assert!(joins && holds("within", &pin(180., 15.), &belt), "{wkt}"),
            Err(why) => assert!(!joins && why.contains("one edge joins 180°"), "{why}"),
        }
    }
}

/// The same ring started, and so closed, on another meridian.
fn turned(wkt: &str, by: i32) -> String {
    let turn = |x: f64| {
        let x = x + f64::from(by);
        if x > 180. {
            x - 360.
        } else if x < -180. {
            x + 360.
        } else {
            x
        }
    };
    let ring = wkt.split(',').map(|c| {
        let (x, y) = c.split_once(' ').unwrap();
        format!("{} {y}", turn(x.parse().unwrap()))
    });
    format!("POLYGON(({}))", ring.collect::<Vec<_>>().join(","))
}

/// A region that covers every longitude has to close somewhere. Wherever
/// that is, and whichever vertex comes first, the sides that only close it
/// are no boundary.
#[test]
fn a_region_may_close_on_any_meridian() {
    let rings = [
        // Belt, belt with steps where it closes, north cap, south cap.
        (
            "0 10,90 10,180 10,-90 10,0 10,0 20,-90 20,180 20,90 20,0 20",
            10.,
            20.,
        ),
        (
            "0 10,120 10,-120 10,0 10,0 14,0 20,-120 20,120 20,0 20,0 13",
            10.,
            20.,
        ),
        (
            "0 60,120 60,-120 60,0 60,0 90,-120 90,120 90,0 90",
            60.,
            90.,
        ),
        (
            "0 -60,90 -60,180 -60,-90 -60,0 -60,0 -90,-90 -90,180 -90,90 -90,0 -90",
            -90.,
            -60.,
        ),
    ];
    for (ring, south, north) in rings {
        let vertices: Vec<&str> = ring.split(',').collect();
        let middle = (south + north) / 2.;
        for at in (-150..180).step_by(30).chain([1, -77]) {
            for first in 0..vertices.len() {
                let mut c = vertices.clone();
                c.rotate_left(first);
                c.push(c[0]);
                let wkt = turned(&c.join(","), at);
                let g = parse(&wkt).unwrap();
                assert_eq!(fault(&g, WGS), None, "{wkt}");
                let stored = StoredGeometry::encode(&g).unwrap();
                assert_eq!(stored.bbox, [-180., south, 180., north], "{wkt}");
                let shape = Shape::prepare(parse(&stored.geom).unwrap(), WGS)
                    .unwrap_or_else(|e| panic!("{wkt}: {e}"));
                let here = f64::from(at);
                for x in [here, here + 1., here + 100.] {
                    let x = if x > 180. { x - 360. } else { x };
                    assert!(holds("within", &pin(x, middle), &shape), "{wkt} {x}");
                    assert!(!holds("touches", &pin(x, middle), &shape), "{wkt} {x}");
                    for edge in [south, north] {
                        let pole = edge.abs() == 90.;
                        assert_eq!(holds("within", &pin(x, edge), &shape), pole, "{wkt} {x}");
                        assert_eq!(holds("touches", &pin(x, edge), &shape), !pole, "{wkt} {x}");
                    }
                }
                let (w, e) = (here - 1., here + 1.);
                let (w, e) = (if w < -180. { w + 360. } else { w }, e);
                let (s, n) = (middle - 2., middle + 2.);
                let across = [
                    format!("LINESTRING({w} {s},{e} {n})"),
                    format!("LINESTRING({at} {s},{at} {n})"),
                    format!("POLYGON(({w} {s},{e} {s},{e} {n},{w} {n},{w} {s}))"),
                    format!("POLYGON(({at} {s},{e} {s},{e} {n},{at} {n},{at} {s}))"),
                ];
                for other in across {
                    let other = Shape::prepare(parse(&other).unwrap(), WGS).unwrap();
                    assert!(holds("within", &other, &shape), "{wkt}");
                    assert!(!holds("crosses", &other, &shape), "{wkt}");
                    assert!(!holds("overlaps", &other, &shape), "{wkt}");
                    let shared = overlap(&other, &shape, 0.05, WGS).unwrap();
                    assert!(shared.shared_boundary_m.unwrap_or(0.) == 0., "{wkt}");
                }
                // One region, wherever it closes.
                let home = parse(&turned(&format!("{ring},{}", vertices[0]), 50)).unwrap();
                let home = Shape::prepare(home, WGS).unwrap();
                assert!(holds("equals", &shape, &home), "{wkt}");
            }
        }
    }
    // Where only part of the closing sides meet, the rest is a boundary.
    let step = "POLYGON((0 10,120 10,-120 10,0 15,0 25,-120 20,120 20,0 20,0 10))";
    assert_eq!(check(step), None);
    let step = Shape::prepare(parse(step).unwrap(), WGS).unwrap();
    for (y, within) in [(12., false), (17., true), (22., false)] {
        assert_eq!(holds("within", &pin(0., y), &step), within, "{y}");
        assert_eq!(holds("touches", &pin(0., y), &step), !within, "{y}");
    }
}

/// An edge between the two signs of 180 has two readings. Where the stored
/// box takes it for a step along the antimeridian, so does a join.
#[test]
fn a_join_reads_an_edge_between_both_signs_of_180_as_the_box_does() {
    let prepare = |wkt: &str| Shape::prepare(parse(wkt).unwrap(), WGS);
    for (signs, plain) in [
        (
            "POLYGON((0 10,90 10,180 10,-180 20,90 20,0 20,0 10))",
            "POLYGON((0 10,90 10,180 10,180 20,90 20,0 20,0 10))",
        ),
        (
            "LINESTRING(0 0,90 0,180 5,-180 6,-90 0)",
            "LINESTRING(0 0,90 0,180 5,180 6,-90 0)",
        ),
        (
            "LINESTRING(0 0,90 0,180 5,-180 5,-90 0)",
            "LINESTRING(0 0,90 0,180 5,-90 0)",
        ),
        (
            "POLYGON((0 60,90 62,180 60,-180 60,-90 62,0 60))",
            "POLYGON((0 60,90 62,180 60,-90 62,0 60))",
        ),
    ] {
        assert_eq!(check(signs), check(plain), "{signs}");
        let (a, b) = (prepare(signs).unwrap(), prepare(plain).unwrap());
        assert!(holds("equals", &a, &b), "{signs}");
    }
    // Along the pole as well: the ring closes without the turn at the top.
    let star = "POLYGON((0 60,-180 -90,60 30,180 90,-180 90,0 60))";
    assert_eq!(check(star), None);
    let star = prepare(star).unwrap();
    for (x, y, within) in [
        (-90.5, 44.7, true),
        (-150.5, -45.3, true),
        (-30.5, 14.7, false),
        (30.5, 74.7, false),
    ] {
        assert_eq!(holds("within", &pin(x, y), &star), within, "{x} {y}");
    }
    // Read as running all the way round, at one latitude or at two.
    for wkt in [
        "LINESTRING(-180 0,180 0)",
        "LINESTRING(-180 0,180 10)",
        "POLYGON((-180 40,180 10,170 20,180 30,-180 40))",
        "POLYGON((-180 60,0 60,180 60,-180 90,-180 60))",
    ] {
        assert_eq!(check(wkt), None, "{wkt}");
        let why = prepare(wkt).unwrap_err();
        assert!(why.contains("one edge joins 180°"), "{wkt}: {why}");
    }
}

/// The belt between two sides, given as (longitude, south, north) going
/// east once round the globe, with its ring closed at `first`. Every
/// choice has the same vertices. Away from the closing sides 180° is one
/// vertex, and on them it has both signs, as RFC 7946 files write it.
fn closed(sides: &[(f64, f64, f64)], first: usize) -> Geometry<f64> {
    let n = sides.len();
    let at = |i: usize| {
        let (x, south, north) = sides[(first + i) % n];
        let x = if x.abs() != 180. {
            x
        } else if i == 0 {
            -180.
        } else {
            180.
        };
        (x, south, north)
    };
    let south = (0..=n).map(at).map(|(x, y, _)| (x, y));
    let north = (0..=n).rev().map(at).map(|(x, _, y)| (x, y));
    let ring = south.chain(north).chain([(at(0).0, at(0).1)]);
    Geometry::Polygon(Polygon::new(ring.collect(), vec![]))
}

/// A belt between two parallels with `n` vertices along each, closed at
/// the longitude `at`.
fn parallels(n: i32, at: f64, south: f64, north: f64) -> Geometry<f64> {
    let sides: Vec<_> = (0..n)
        .map(|i| (-180. + 360. / f64::from(n) * f64::from(i), south, north))
        .collect();
    let first = sides.iter().position(|s| s.0 == at).unwrap();
    closed(&sides, first)
}

/// What an import stores, as a join reads it back.
fn joined(g: &Geometry<f64>) -> Shape {
    let stored = StoredGeometry::encode(g).unwrap();
    Shape::prepare(parse(&stored.geom).unwrap(), WGS).unwrap_or_else(|e| panic!("{e}: {g:?}"))
}

/// The names of the predicates that hold from `a` to `b`.
fn relations(a: &Shape, b: &Shape) -> Vec<&'static str> {
    let all = Predicate::ALL.iter().copied();
    all.filter(|name| holds(name, a, b)).collect()
}

/// Shared length, overlap and its fraction, in both directions.
fn measures(a: &Shape, b: &Shape) -> [Option<f64>; 6] {
    let there = overlap(a, b, 0.05, WGS).unwrap();
    let back = overlap(b, a, 0.05, WGS).unwrap();
    [
        there.shared_boundary_m,
        there.area_m2,
        there.fraction,
        back.shared_boundary_m,
        back.area_m2,
        back.fraction,
    ]
}

/// The tolerance on measured numbers in `tests/parity/README.md`.
fn assert_same_measures(found: [Option<f64>; 6], wanted: [Option<f64>; 6], what: &str) {
    for pair in found.into_iter().zip(wanted) {
        match pair {
            (Some(a), Some(b)) => {
                assert!((a - b).abs() <= 1e-8 * b.abs().max(1.), "{what}: {a} {b}")
            }
            (a, b) => assert_eq!(a, b, "{what}"),
        }
    }
}

const CLOSED_AT: [f64; 4] = [-180., 0., 37.5, -120.];

/// 60°S to 50°S, closed on four meridians, against everything that a join
/// can meet there. The expected predicates are written out, so four forms
/// that are wrong in the same way fail too.
#[test]
fn a_belt_joins_the_same_wherever_it_closes() {
    let forms = CLOSED_AT.map(|at| {
        let g = parallels(48, at, -60., -50.);
        assert_eq!(fault(&g, WGS), None, "{at}");
        let stored = StoredGeometry::encode(&g).unwrap();
        assert_eq!(stored.bbox, [-180., -60., 180., -50.], "{at}");
        joined(&g)
    });
    let touches: &[&str] = &["intersects", "touches"];
    let overlaps: &[&str] = &["intersects", "overlaps"];
    let holds_it: &[&str] = &["intersects", "contains", "covers"];
    let edge: &[&str] = &["intersects", "touches", "covers"];
    let inside: &[&str] = &["intersects", "within", "coveredBy"];
    let equal: &[&str] = &[
        "intersects",
        "within",
        "contains",
        "covers",
        "coveredBy",
        "equals",
    ];
    let crosses: &[&str] = &["intersects", "crosses"];
    let mut others: Vec<(String, Geometry<f64>, &[&str])> = Vec::new();
    let mut add = |name: String, wkt: String, expected| {
        others.push((name, parse(&wkt).unwrap(), expected));
    };
    // A region, a pin and a line of every kind at each closing meridian,
    // and at one where no form closes.
    for at in [180., 0., 37.5, -120., 99.] {
        let (w, e) = (at - 5., if at == 180. { -175. } else { at + 5. });
        let rect = |w: f64, s: f64, e: f64, n: f64| {
            format!("POLYGON(({w} {s},{e} {s},{e} {n},{w} {n},{w} {s}))")
        };
        for (name, wkt, expected) in [
            ("north", rect(w, -50., e, -40.), touches),
            ("south", rect(w, -70., e, -60.), touches),
            ("beside", rect(w, -50., at, -40.), touches),
            ("through", rect(w, -55., e, -40.), overlaps),
            ("inside", rect(w, -57., e, -53.), holds_it),
            ("up to", rect(w, -60., at, -50.), holds_it),
            ("apart", rect(w, -49., e, -40.), &[]),
            ("pin", format!("POINT({at} -55)"), holds_it),
            ("pin on the edge", format!("POINT({at} -50)"), edge),
            ("pin outside", format!("POINT({at} -49)"), &[]),
            (
                "on the meridian",
                format!("LINESTRING({at} -60,{at} -50)"),
                holds_it,
            ),
            (
                "over the meridian",
                format!("LINESTRING({w} -58,{e} -52)"),
                holds_it,
            ),
            (
                "across the belt",
                format!("LINESTRING({w} -65,{e} -45)"),
                crosses,
            ),
            (
                "along the edge",
                format!("LINESTRING({w} -50,{e} -50)"),
                edge,
            ),
        ] {
            add(format!("{name} {at}"), wkt, expected);
        }
    }
    add(
        "wide box".into(),
        "POLYGON((-100 -50,0 -50,100 -50,100 -40,0 -40,-100 -40,-100 -50))".into(),
        touches,
    );
    add(
        "world".into(),
        "POLYGON((-180 -90,180 -90,180 90,-180 90,-180 -90))".into(),
        inside,
    );
    // Other belts, each closed on a meridian of its own as well.
    for at in CLOSED_AT.into_iter().chain([-37.5]) {
        others.push((
            format!("same belt closed on {at}"),
            parallels(48, at, -60., -50.),
            equal,
        ));
    }
    for at in [0., -30.] {
        for (south, north, expected) in [
            (-50., -40., touches),
            (-70., -60., touches),
            (-55., -45., overlaps),
            (-57., -53., holds_it),
            (-65., -45., inside),
            (-45., -40., &[]),
        ] {
            let name = format!("belt {south} {north} closed on {at}");
            others.push((name, parallels(12, at, south, north), expected));
        }
    }
    let shapes: Vec<Shape> = others.iter().map(|(_, g, _)| joined(g)).collect();
    let index = SpatialIndex::bulk_load_shapes(&shapes, WGS);
    let first: Vec<_> = shapes.iter().map(|s| measures(&forms[0], s)).collect();
    let mut seen = BTreeSet::new();
    for (at, form) in CLOSED_AT.iter().zip(&forms) {
        let found = index.candidates_for(form, None, WGS);
        for (i, (name, _, expected)) in others.iter().enumerate() {
            let what = format!("closed on {at}, {name}");
            let other = &shapes[i];
            assert_eq!(relations(form, other), *expected, "{what}");
            let back = relations(other, form);
            for name in Predicate::ALL {
                let turned = match *name {
                    "within" => "contains",
                    "contains" => "within",
                    "covers" => "coveredBy",
                    "coveredBy" => "covers",
                    same => same,
                };
                assert_eq!(back.contains(name), expected.contains(&turned), "{what}");
            }
            assert!(expected.is_empty() || found.contains(&i), "{what}");
            assert_same_measures(measures(form, other), first[i], &what);
            seen.extend(expected.iter().copied());
        }
    }
    assert_eq!(seen.len(), Predicate::ALL.len());

    // The numbers are right, and not only the same. 10° of the parallel
    // at 50°S on the WGS 84 ellipsoid, and the whole of it.
    let phi = 50f64.to_radians();
    let radius = 6_378_137. * phi.cos() / (1. - 0.006_694_379_990_14 * phi.sin().powi(2)).sqrt();
    for (name, degrees) in [("north 0", 10f64), ("belt -50 -40 closed on -30", 360.)] {
        let i = others.iter().position(|o| o.0 == name).unwrap();
        for form in &forms {
            let shared = overlap(form, &shapes[i], 0.05, WGS).unwrap();
            let ratio = shared.shared_boundary_m.unwrap() / (radius * degrees.to_radians());
            assert!((ratio - 1.).abs() < 1e-4, "{name} {ratio}");
        }
    }
}

/// A belt with uneven sides once round the globe, and the indexes of the
/// vertices that it is to close on. The steps of [`band`] repeat until
/// they are all the way round.
fn round_belt() -> impl Strategy<Value = (Vec<(f64, f64, f64)>, Vec<usize>)> {
    let step = (0.5f64..120., -60.0f64..-1., 1.0f64..60.);
    let cut = (0.0f64..360., -60.0f64..-1., 1.0f64..60.);
    (
        -180.0f64..180.,
        prop::collection::vec(step, 2..14),
        prop::collection::vec(cut, 3),
    )
        .prop_map(|(west, steps, cuts)| {
            // Random closing meridians first, so that they stay.
            let mut round = cuts;
            let mut x = 0.;
            for (dx, low, high) in steps.into_iter().cycle() {
                round.push((x, low, high));
                x += dx;
                if x >= 359.5 {
                    break;
                }
            }
            let mut sides: Vec<(f64, f64, f64, bool)> = Vec::new();
            for (i, (x, low, high)) in round.into_iter().enumerate() {
                let apart = |s: &(f64, f64, f64, bool)| {
                    let d = (s.0 - x).abs();
                    d.min(360. - d) > 0.01
                };
                if sides.iter().all(apart) {
                    sides.push((x, low, high, i < 3));
                }
            }
            sides.sort_by(|a, b| a.0.total_cmp(&b.0));
            let close = (0..sides.len()).filter(|i| sides[*i].3).collect();
            let sides = sides.iter().map(|s| (wrap(west + s.0), s.1, s.2)).collect();
            (sides, close)
        })
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(24))]

    /// The pairs of a belt do not depend on the meridian it closes on.
    #[test]
    fn a_belt_keeps_its_pairs_when_its_closing_meridian_moves(
        (sides, close) in round_belt(),
        from in 0usize..1000,
        pins in prop::collection::vec((-180.0f64..180., -70.0f64..70.), 8),
    ) {
        let n = sides.len();
        let from = from % n;
        let to = (from + 1) % n;
        let (a, b) = (sides[from], sides[to]);
        let polygon = |ring: Vec<(f64, f64)>| Geometry::Polygon(Polygon::new(ring.into(), vec![]));
        let lifted = |low: bool| -> Vec<_> {
            let side = |s: &(f64, f64, f64)| if low { (s.0, -75., s.1) } else { (s.0, s.2, 75.) };
            sides.iter().map(side).collect()
        };
        // Each with a predicate that has to hold, when there is one.
        let mut others = vec![
            // Between two vertices: the region north of the belt there, one
            // half over its northern side, and one from side to side.
            (polygon(vec![(a.0, a.2), (b.0, b.2), (b.0, 75.), (a.0, 75.), (a.0, a.2)]), Some("touches")),
            (polygon(vec![(a.0, 0.), (b.0, 0.), (b.0, 75.), (a.0, 75.), (a.0, 0.)]), Some("overlaps")),
            (polygon(vec![(a.0, a.1), (b.0, b.1), (b.0, b.2), (a.0, a.2), (a.0, a.1)]), Some("contains")),
            // The rest of the globe to 75°, on both sides, and the belt.
            (closed(&lifted(false), from), Some("touches")),
            (closed(&lifted(true), to), Some("touches")),
            (closed(&sides, from), Some("equals")),
            (parallels(4, 90., -0.5, 0.5), Some("contains")),
            (parallels(3, -60., 0., 75.), Some("overlaps")),
            (parallels(6, -180., -75., 75.), Some("within")),
        ];
        // Small features on each closing meridian, and pins anywhere.
        for i in &close {
            let (x, low, high) = sides[*i];
            let (w, e) = (wrap(x - 0.2), wrap(x + 0.2));
            others.extend([
                (polygon(vec![(w, -0.5), (e, -0.5), (e, 0.5), (w, 0.5), (w, -0.5)]), Some("contains")),
                (Geometry::LineString(vec![(x, low), (x, high)].into()), Some("contains")),
                (Geometry::LineString(vec![(x, 0.), (x, 75.)].into()), Some("crosses")),
                (Point::new(x, 0.3).into(), Some("contains")),
                (Point::new(x, low).into(), Some("touches")),
                (Point::new(x, high).into(), Some("touches")),
            ]);
        }
        others.extend(pins.into_iter().map(|(x, y)| (Point::new(x, y).into(), None)));
        let others: Vec<_> = others.into_iter().map(|(g, name)| (joined(&g), name)).collect();
        let index = {
            let shapes: Vec<Shape> = others.iter().map(|o| o.0.clone()).collect();
            SpatialIndex::bulk_load_shapes(&shapes, WGS)
        };
        let mut first: Option<Vec<_>> = None;
        for i in close {
            let g = closed(&sides, i);
            prop_assert_eq!(fault(&g, WGS), None);
            let b = StoredGeometry::encode(&g).unwrap().bbox;
            prop_assert_eq!((b[0], b[2]), (-180., 180.));
            let form = joined(&g);
            let found = index.candidates_for(&form, None, WGS);
            let mut pairs = Vec::new();
            for (k, (other, wanted)) in others.iter().enumerate() {
                let there = relations(&form, other);
                prop_assert!(wanted.is_none_or(|w| there.contains(&w)), "{} {:?} {:?}", k, wanted, there);
                prop_assert!(there.is_empty() || found.contains(&k), "{}", k);
                prop_assert_eq!(holds("within", other, &form), there.contains(&"contains"), "{}", k);
                // Regions only: the rest has no length or area.
                pairs.push((there, (k < 4).then(|| measures(&form, other))));
            }
            let wanted = first.get_or_insert_with(|| pairs.clone());
            for (k, (found, wanted)) in pairs.iter().zip(wanted).enumerate() {
                prop_assert_eq!(&found.0, &wanted.0, "{}", k);
                if let (Some(found), Some(wanted)) = (found.1, wanted.1) {
                    assert_same_measures(found, wanted, &format!("{k}"));
                }
            }
        }
    }
}

/// Validation finds any crossing. A join finds one where it cuts the
/// shape, and does not repair it.
#[test]
fn a_belt_that_crosses_itself_where_it_is_cut_is_refused() {
    let sides = |dip: f64| -> Vec<(f64, f64, f64)> {
        (-6..6)
            .map(|i| f64::from(i) * 30.)
            .map(|x| (x, -60., if x == 90. { dip } else { -50. }))
            .collect()
    };
    let (valid, crossed) = (sides(-55.), sides(-70.));
    for first in 0..valid.len() {
        let at = valid[first].0;
        let g = closed(&valid, first);
        assert_eq!(fault(&g, WGS), None, "{at}");
        assert!(Shape::prepare(g, WGS).is_ok(), "{at}");
        let g = closed(&crossed, first);
        assert_eq!(fault(&g, WGS), Some(Fault::RingCrossesItself), "{at}");
        let why = Shape::prepare(g, WGS).unwrap_err();
        assert!(why.contains("the rings cross or overlap"), "{at}: {why}");
    }
}

/// Two parts that share a side are one region drawn in two pieces, which
/// is not a valid multipolygon. Validation names it. In a feature at least
/// 180° wide a join takes the shared side for a cut, on any meridian.
#[test]
fn parts_of_a_wide_region_that_share_a_side_join_as_one() {
    let parts = "MULTIPOLYGON(((-100 0,0 0,30 0,30 20,0 20,-100 20,-100 0)),((30 10,100 10,100 30,30 30,30 10)))";
    let whole = "POLYGON((-100 0,0 0,30 0,30 10,100 10,100 30,30 30,30 20,0 20,-100 20,-100 0))";
    let move_by = |wkt: &str, by: f64| {
        use geo::MapCoords;
        parse(wkt).unwrap().map_coords(|c| Coord {
            x: wrap(c.x + by),
            y: c.y,
        })
    };
    // Shared on 30°, on 120° with the eastern part over ±180°, on -100°.
    for by in [0., 90., -130.] {
        let (g, one) = (move_by(parts, by), move_by(whole, by));
        assert_eq!(fault(&g, WGS), Some(Fault::PartsShareAnEdge), "{by}");
        assert_eq!(fault(&one, WGS), None, "{by}");
        let (g, one) = (joined(&g), joined(&one));
        assert!(matches!(g, Shape::Wide(_)));
        assert!(holds("equals", &g, &one), "{by}");
        let x = wrap(30. + by);
        // Shared from 10° to 20°, a side of one part beyond.
        for (y, name) in [(15., "within"), (5., "touches"), (25., "touches")] {
            let found = relations(&pin(x, y), &g);
            assert!(found.contains(&name), "{by} {y} {found:?}");
            assert_eq!(found, relations(&pin(x, y), &one), "{by} {y}");
        }
        let across = "POLYGON((29 12,31 12,31 18,29 18,29 12))";
        let across = joined(&move_by(across, by));
        assert!(holds("within", &across, &g), "{by}");
        let wanted = measures(&one, &across);
        assert_same_measures(measures(&g, &across), wanted, "over the shared side");
        // The shared side is no boundary, so nothing runs along it.
        let beside = joined(&move_by("POLYGON((30 10,40 10,40 20,30 20,30 10))", by));
        let length = overlap(&beside, &g, 0.05, WGS).unwrap().shared_boundary_m;
        let bottom = joined(&move_by("POLYGON((30 0,40 0,40 10,30 10,30 0))", by));
        let under = overlap(&bottom, &g, 0.05, WGS).unwrap().shared_boundary_m;
        let (length, under) = (length.unwrap(), under.unwrap());
        // 10° of the parallel at 10° is 1,096 km. Of the meridian below it
        // is 1,106 km more.
        assert!((length / 1_096_000. - 1.).abs() < 2e-3, "{by} {length}");
        assert!((under / 2_202_000. - 1.).abs() < 2e-3, "{by} {under}");
    }
}
