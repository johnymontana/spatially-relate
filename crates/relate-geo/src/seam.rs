//! Choose a common longitude interval without changing stored WKT or
//! treating a local frame's x coordinate as an angle.

use crate::Space;
use geo::orient::{Direction, Orient};
use geo::{BoundingRect, Geometry, MapCoords, Rect};
use std::borrow::Cow;

/// The encoder's narrow-box rule. Only allocate for a possible crossing.
/// The returned geometry lives in [0,360] and its box is in that interval.
pub(crate) fn narrower(g: &Geometry, rect: Rect) -> Option<(Geometry, Rect)> {
    if rect.width() <= 180. {
        return None;
    }
    let shifted = g.map_coords(|mut c| {
        if c.x < 0. {
            c.x += 360.;
        }
        c
    });
    let r = shifted.bounding_rect()?;
    (r.width() < rect.width()).then_some((shifted, r))
}

/// Prepare a feature once before indexing or querying. An RFC 7946 cut
/// introduces a synthetic boundary along 180°. Dissolve that boundary so
/// points there remain interior and do not inflate shared lengths.
/// Refuses a feature at least 180° wide. [`crate::wide::Shape::prepare`]
/// takes those too.
pub fn prepare(g: Geometry, space: Space) -> Result<Geometry, &'static str> {
    narrow(g, space)?.map_err(|_| {
        "at least 180° wide, which full-geometry distances do not cover. Split into smaller features or use representative points"
    })
}

/// The planar geometry of a feature narrower than 180°, or the feature
/// as stored when it is at least that wide in both intervals.
pub(crate) fn narrow(
    g: Geometry,
    space: Space,
) -> Result<Result<Geometry, Geometry>, &'static str> {
    if space == Space::Planar {
        return Ok(Ok(g));
    }
    let r = g.bounding_rect().ok_or("empty geometry")?;
    let shifted = narrower(&g, r);
    // Adding 360° folds a box or a parallel drawn from -180° to 180° onto
    // one meridian, where nothing of it is left.
    let area = matches!(g, Geometry::Polygon(_) | Geometry::MultiPolygon(_));
    let line = matches!(g, Geometry::LineString(_) | Geometry::MultiLineString(_));
    let folded = |r: &Rect| r.width() == 0. && (area || line && r.height() == 0.);
    if shifted
        .as_ref()
        .map_or(r.width() >= 180., |(_, r)| r.width() >= 180. || folded(r))
    {
        return Ok(Err(g));
    }
    let (g, r) = shifted.unwrap_or((g, r));
    if let Geometry::MultiPolygon(mp) = &g {
        // An unsplit multipart need not pay for a union, which can
        // introduce rounding at vertices away from the cut.
        if r.max().x > 180.
            && mp
                .iter()
                .any(|p| p.bounding_rect().is_some_and(|b| b.max().x == 180.))
        {
            let oriented = mp.orient(Direction::Default);
            let joined = geo::algorithm::bool_ops::unary_union(&oriented);
            return Ok(Ok(Geometry::MultiPolygon(joined)));
        }
    }
    Ok(Ok(g))
}

pub(crate) fn offsets(ra: Rect, rb: Rect) -> (f64, f64) {
    let delta = ra.center().x - rb.center().x;
    (
        if delta < -180. { 360. } else { 0. },
        if delta > 180. { 360. } else { 0. },
    )
}

/// Align two prepared shapes. Move the western one east, independent of
/// operand order, so a vertex shared with a shifted ring stays identical.
pub fn align<'a>(
    a: &'a Geometry,
    b: &'a Geometry,
    space: Space,
) -> (Cow<'a, Geometry>, Cow<'a, Geometry>) {
    let east = |g: &Geometry| {
        Cow::Owned(g.map_coords(|mut c| {
            c.x += 360.;
            c
        }))
    };
    if space == Space::Geographic {
        if let (Some(ra), Some(rb)) = (a.bounding_rect(), b.bounding_rect()) {
            let (da, db) = offsets(ra, rb);
            if db != 0. {
                return (Cow::Borrowed(a), east(b));
            }
            if da != 0. {
                return (east(a), Cow::Borrowed(b));
            }
        }
    }
    (Cow::Borrowed(a), Cow::Borrowed(b))
}

/// RFC 7946 §3.1.9. Split only shapes with an actual longitude jump.
/// Keep the source key and attributes on a single multipart feature.
pub fn for_geojson(g: &Geometry) -> Cow<'_, Geometry> {
    use geo::{BooleanOps, LineString, MultiLineString, MultiPolygon, Polygon};
    let Some(r) = g.bounding_rect() else {
        return Cow::Borrowed(g);
    };
    if r.width() <= 180. {
        return Cow::Borrowed(g);
    }
    let jumps = |line: &LineString| line.lines().any(|l| (l.start.x - l.end.x).abs() > 180.);
    let crossing = |p: &Polygon| jumps(p.exterior()) || p.interiors().iter().any(jumps);
    let Some((shifted, r)) = narrower(g, r) else {
        return Cow::Borrowed(g);
    };
    if r.width() >= 180. {
        return Cow::Borrowed(g);
    }
    let polygons = |mp: MultiPolygon| {
        let mut pieces = vec![];
        for (min, max, offset) in [(r.min().x, 180., 0.), (180., r.max().x, 360.)] {
            if min >= max {
                continue;
            }
            let clip = Rect::new((min, r.min().y), (max, r.max().y)).to_polygon();
            let part = mp.intersection(&clip).map_coords(|mut c| {
                c.x = Space::Geographic.round(c.x - offset).clamp(-180., 180.);
                c.y = Space::Geographic.round(c.y);
                c
            });
            pieces.extend(part.0);
        }
        Geometry::MultiPolygon(MultiPolygon(pieces).orient(Direction::Default))
    };
    let result = match (g, shifted) {
        (Geometry::Polygon(p), Geometry::Polygon(s)) if crossing(p) => {
            polygons(MultiPolygon(vec![s]))
        }
        (Geometry::MultiPolygon(mp), Geometry::MultiPolygon(s)) if mp.iter().any(crossing) => {
            polygons(s)
        }
        (Geometry::LineString(l), Geometry::LineString(s)) if jumps(l) => {
            Geometry::MultiLineString(MultiLineString(cut_line(&s)))
        }
        (Geometry::MultiLineString(ml), Geometry::MultiLineString(s)) if ml.iter().any(jumps) => {
            Geometry::MultiLineString(MultiLineString(s.iter().flat_map(cut_line).collect()))
        }
        (Geometry::GeometryCollection(gc), _) => {
            Geometry::GeometryCollection(geo::GeometryCollection(
                gc.iter()
                    .map(|part| for_geojson(part).into_owned())
                    .collect(),
            ))
        }
        _ => return Cow::Borrowed(g),
    };
    Cow::Owned(result)
}

// Preserve the order and direction of segments. At an existing vertex
// on the seam, choose the representation on the side of the next segment.
fn cut_line(line: &geo::LineString) -> Vec<geo::LineString> {
    use geo::{Coord, LineString};
    let mut parts: Vec<LineString> = Vec::new();
    let mut append = |mut a: Coord, mut b: Coord| {
        if a.x > 180. || b.x > 180. {
            a.x -= 360.;
            b.x -= 360.;
        }
        if let Some(last) = parts.last_mut().filter(|l| l.0.last() == Some(&a)) {
            last.0.push(b);
        } else {
            parts.push(LineString(vec![a, b]));
        }
    };
    for edge in line.lines() {
        let (a, b) = (edge.start, edge.end);
        if (a.x - 180.) * (b.x - 180.) < 0. {
            let t = (180. - a.x) / (b.x - a.x);
            let cut = Coord {
                x: 180.,
                y: Space::Geographic.round(a.y + t * (b.y - a.y)),
            };
            append(a, cut);
            append(cut, b);
        } else {
            append(a, b);
        }
    }
    parts
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        index::SpatialIndex,
        measure,
        model::StoredGeometry,
        predicate::{eval, Predicate},
        wkt_io::parse,
    };
    use geo::{Area, CoordsIter, Point};

    const WGS: Space = Space::Geographic;

    #[test]
    fn holes_and_boundary_points_survive_a_cut() {
        let raw = parse("POLYGON((179 -1,-179 -1,-179 1,179 1,179 -1),(179.75 -0.5,-179.75 -0.5,-179.75 0.5,179.75 0.5,179.75 -0.5))").unwrap();
        let encoded = StoredGeometry::encode(&raw).unwrap();
        assert_eq!(encoded.bbox, [179., -1., -179., 1.]);
        let control = parse("POLYGON((-1 -1,1 -1,1 1,-1 1,-1 -1),(-0.25 -0.5,0.25 -0.5,0.25 0.5,-0.25 0.5,-0.25 -0.5))").unwrap();
        let control_area = StoredGeometry::encode(&control).unwrap().area_m2.unwrap();
        assert!((control_area - encoded.area_m2.unwrap()).abs() < 0.01);
        let cut = for_geojson(&raw).into_owned();
        assert!(cut.coords_iter().all(|c| c.x.abs() <= 180.));
        for g in [raw, cut] {
            let prepared = prepare(g, WGS).unwrap();
            assert!((prepared.unsigned_area() - control.unsigned_area()).abs() < 1e-7);
            let index = SpatialIndex::bulk_load_in(std::slice::from_ref(&prepared), WGS);
            for x in [
                0., 179., 179.5, 179.75, 180., -180., -179.99, -179.75, -179.5, -179.,
            ] {
                let p = Geometry::Point(Point::new(x, 0.));
                let (a, b) = align(&p, &prepared, WGS);
                let translation =
                    Geometry::Point(Point::new(if x < 0. { x + 180. } else { x - 180. }, 0.));
                let found = index.candidates_wrapping(x, 0., x, 0.);
                assert_eq!(found.len(), usize::from(x != 0.));
                for pred in [Predicate::Within, Predicate::Touches, Predicate::Intersects] {
                    assert_eq!(
                        eval(pred, &a, &b),
                        eval(pred, &translation, &control),
                        "{x} {pred:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn line_cuts_keep_traversal_order_in_both_directions() {
        let line = parse("LINESTRING(179 0,-179 2,180 3,179 4)").unwrap();
        let expected =
            parse("MULTILINESTRING((179 0,180 1),(-180 1,-179 2,-180 3),(180 3,179 4))").unwrap();
        assert_eq!(*for_geojson(&line), expected);
        assert_eq!(*for_geojson(&expected), expected);
    }

    #[test]
    fn candidate_and_metric_checks_agree_with_geodesic_controls() {
        for y in [0., -60., 80., 84.] {
            for (x, other) in [(179.9999, -179.9999), (-0.0001, 0.0001)] {
                let point = Point::new(other, y);
                let pin = Geometry::Point(point);
                let reference = measure::geodesic_distance_m(point.0, Point::new(x, y).0);
                let (s, n) = (y - 0.0005, y + 0.0005);
                let w = x - 0.0001;
                for shape in [
                    format!("LINESTRING({x} {s},{x} {n})"),
                    format!("POLYGON(({w} {s},{x} {s},{x} {n},{w} {n},{w} {s}))"),
                ] {
                    let shape = parse(&shape).unwrap();
                    for (a, b) in [(&pin, &shape), (&shape, &pin)] {
                        let d = measure::geometry_distance_m(a, b).unwrap();
                        assert!((reference - d).abs() < 0.001, "{y} {x} {reference} {d}");
                        let tree = SpatialIndex::bulk_load_in(std::slice::from_ref(b), WGS);
                        assert_eq!(
                            tree.candidates_near(&a.bounding_rect().unwrap(), d, WGS),
                            [0]
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn unsupported_extents_are_explicit_and_local_frames_do_not_wrap() {
        let large = parse("POLYGON((-170 0,0 0,170 0,0 1,-170 0))").unwrap();
        assert!(prepare(large.clone(), WGS).is_err());
        assert_eq!(prepare(large.clone(), Space::Planar).unwrap(), large);
        let line = parse("LINESTRING(180 0,180 1)").unwrap();
        let point = parse("POINT(-180 0.5)").unwrap();
        assert_eq!(
            measure::geometry_distance_in(&point, &line, Space::Planar),
            Some(360.)
        );
        assert_eq!(measure::geometry_distance_m(&point, &line), Some(0.));
        let world = parse("LINESTRING(1 0,1 3)").unwrap();
        assert!(measure::geometry_distance_m(&point, &world).is_none());
    }
}
