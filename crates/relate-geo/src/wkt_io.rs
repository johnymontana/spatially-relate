//! The one WKT codec (plan §3.1: "There is one encoding, so no package has
//! to detect which it is reading"). The writer rounds coordinates to 7
//! decimals (~1 cm) and writes lon/lat order; the parser is the `wkt`
//! crate's, converted into `geo::Geometry`.

use geo::{Coord, Geometry, LineString, MultiLineString, MultiPoint, MultiPolygon, Point, Polygon};
use std::fmt::Write as _;
use std::str::FromStr;

use crate::error::{Error, Result};

/// The stored coordinate precision (plan §3.1: 7 decimals, about 1 cm).
pub const WKT_DECIMALS: usize = 7;

/// Round a coordinate to the stored precision.
pub fn round(v: f64) -> f64 {
    let p = 10f64.powi(WKT_DECIMALS as i32);
    (v * p).round() / p
}

/// Parse WKT into a `geo::Geometry<f64>`.
pub fn parse(text: &str) -> Result<Geometry<f64>> {
    let wkt = wkt::Wkt::<f64>::from_str(text).map_err(|e| Error::Wkt(e.to_string()))?;
    Geometry::try_from(wkt).map_err(|e| Error::Wkt(e.to_string()))
}

/// Serialize a geometry to WKT at the stored precision.
pub fn to_wkt(geom: &Geometry<f64>) -> String {
    let mut s = String::new();
    write_geometry(&mut s, geom);
    s
}

fn write_coord(s: &mut String, c: &Coord<f64>) {
    write_num(s, round(c.x));
    s.push(' ');
    write_num(s, round(c.y));
}

/// Render a float without trailing `.0` noise: 7-decimal fixed form is the
/// worst case; trimming keeps small WKT small (the per-run byte cap).
fn write_num(s: &mut String, v: f64) {
    if v == v.trunc() && v.abs() < 1e15 {
        write!(s, "{}", v as i64).expect("write to String");
    } else {
        let mut buf = format!("{:.7}", v);
        while buf.ends_with('0') {
            buf.pop();
        }
        if buf.ends_with('.') {
            buf.pop();
        }
        s.push_str(&buf);
    }
}

fn write_point_body(s: &mut String, p: &Point<f64>) {
    write_coord(s, &p.0);
}

fn write_line_body(s: &mut String, ls: &LineString<f64>) {
    s.push('(');
    for (i, c) in ls.0.iter().enumerate() {
        if i > 0 {
            s.push(',');
        }
        write_coord(s, c);
    }
    s.push(')');
}

fn write_ring_body(s: &mut String, ring: &LineString<f64>) {
    write_line_body(s, ring);
}

fn write_polygon_body(s: &mut String, poly: &Polygon<f64>) {
    s.push('(');
    write_ring_body(s, poly.exterior());
    for ring in poly.interiors() {
        s.push(',');
        write_ring_body(s, ring);
    }
    s.push(')');
}

fn write_geometry(s: &mut String, geom: &Geometry<f64>) {
    match geom {
        Geometry::Point(p) => {
            s.push_str("POINT(");
            write_point_body(s, p);
            s.push(')');
        }
        Geometry::LineString(ls) => {
            s.push_str("LINESTRING");
            write_line_body(s, ls);
        }
        Geometry::Polygon(p) => {
            s.push_str("POLYGON");
            write_polygon_body(s, p);
        }
        Geometry::MultiPoint(mp) => {
            s.push_str("MULTIPOINT(");
            for (i, p) in mp.0.iter().enumerate() {
                if i > 0 {
                    s.push(',');
                }
                s.push('(');
                write_point_body(s, p);
                s.push(')');
            }
            s.push(')');
        }
        Geometry::MultiLineString(mls) => {
            s.push_str("MULTILINESTRING(");
            for (i, ls) in mls.0.iter().enumerate() {
                if i > 0 {
                    s.push(',');
                }
                write_line_body(s, ls);
            }
            s.push(')');
        }
        Geometry::MultiPolygon(mp) => {
            s.push_str("MULTIPOLYGON(");
            for (i, p) in mp.0.iter().enumerate() {
                if i > 0 {
                    s.push(',');
                }
                write_polygon_body(s, p);
            }
            s.push(')');
        }
        Geometry::GeometryCollection(gc) => {
            s.push_str("GEOMETRYCOLLECTION(");
            for (i, g) in gc.0.iter().enumerate() {
                if i > 0 {
                    s.push(',');
                }
                write_geometry(s, g);
            }
            s.push(')');
        }
        // Rect and Triangle and Line are geometry-construction helpers, not
        // stored shapes: lower them to their polygon / line forms.
        Geometry::Rect(r) => {
            let poly = r.to_polygon();
            s.push_str("POLYGON");
            write_polygon_body(s, &poly);
        }
        Geometry::Triangle(t) => {
            let poly = t.to_polygon();
            s.push_str("POLYGON");
            write_polygon_body(s, &poly);
        }
        Geometry::Line(l) => {
            let ls: LineString<f64> = LineString(vec![l.start, l.end]);
            s.push_str("LINESTRING");
            write_line_body(s, &ls);
        }
    }
}

/// The `geomType` property value (plan §3.1).
pub fn geom_type_name(geom: &Geometry<f64>) -> &'static str {
    match geom {
        Geometry::Point(_) => "Point",
        Geometry::LineString(_) | Geometry::Line(_) => "LineString",
        Geometry::Polygon(_) => "Polygon",
        Geometry::MultiPoint(_) => "MultiPoint",
        Geometry::MultiLineString(_) => "MultiLineString",
        Geometry::MultiPolygon(_) | Geometry::Rect(_) | Geometry::Triangle(_) => "MultiPolygon",
        Geometry::GeometryCollection(_) => "GeometryCollection",
    }
}

/// Total vertex count, for the `--max-vertices` cap.
pub fn vertex_count(geom: &Geometry<f64>) -> usize {
    match geom {
        Geometry::Point(_) => 1,
        Geometry::LineString(ls) => ls.0.len(),
        Geometry::Line(_) => 2,
        Geometry::Polygon(p) => {
            p.exterior().0.len() + p.interiors().iter().map(|r| r.0.len()).sum::<usize>()
        }
        Geometry::MultiPoint(mp) => mp.0.len(),
        Geometry::MultiLineString(mls) => mls.0.iter().map(|l| l.0.len()).sum(),
        Geometry::MultiPolygon(mp) => {
            mp.0.iter()
                .map(|p| vertex_count(&Geometry::Polygon(p.clone())))
                .sum()
        }
        Geometry::GeometryCollection(gc) => gc.0.iter().map(vertex_count).sum(),
        Geometry::Rect(r) => vertex_count(&Geometry::Polygon(r.to_polygon())),
        Geometry::Triangle(t) => vertex_count(&Geometry::Polygon(t.to_polygon())),
    }
}

/// A polygon helper re-exported so callers don't need `geo`'s full prelude.
pub fn polygon_from(exterior: Vec<Coord<f64>>, interiors: Vec<Vec<Coord<f64>>>) -> Polygon<f64> {
    Polygon::new(
        LineString(exterior),
        interiors.into_iter().map(LineString).collect(),
    )
}

/// Silence unused-import lint for geometry aliases used only in signatures.
#[allow(unused)]
fn _types(_: Option<(MultiLineString<f64>, MultiPoint<f64>, MultiPolygon<f64>)>) {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wkt_round_trip_at_stored_precision() {
        let g = parse("POINT(-122.67648365 45.52306419)").unwrap();
        assert_eq!(to_wkt(&g), "POINT(-122.6764837 45.5230642)");
    }

    #[test]
    fn polygon_with_hole_round_trips() {
        let w = "POLYGON((0 0,10 0,10 10,0 10,0 0),(2 2,4 2,4 4,2 4,2 2))";
        let g = parse(w).unwrap();
        assert_eq!(to_wkt(&g), w);
        assert_eq!(geom_type_name(&g), "Polygon");
        assert_eq!(vertex_count(&g), 10);
    }

    #[test]
    fn integers_write_without_decimals() {
        let g = parse("LINESTRING(0 0,1.5 0,3 4)").unwrap();
        assert_eq!(to_wkt(&g), "LINESTRING(0 0,1.5 0,3 4)");
    }

    #[test]
    fn rejects_garbage() {
        assert!(parse("NOT A GEOMETRY").is_err());
    }
}
