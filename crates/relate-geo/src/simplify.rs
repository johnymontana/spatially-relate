//! Simplification with metre tolerances and vertex caps (plan §5
//! `simplify`): lines get Visvalingam, polygons get topology-preserving
//! Visvalingam; the `--max-vertices` cap escalates tolerance and refuses
//! the feature, never silently truncates (§3.1).

use geo::{Geometry, SimplifyVw, SimplifyVwPreserve};

use crate::error::{Error, Result};
use crate::wkt_io::vertex_count;

/// Metres → degrees, conservative at any latitude (one degree of latitude
/// is ~110.6 km; longitude degrees shrink with latitude, so this
/// underestimates the lon tolerance and keeps more vertices — safe).
pub fn metres_to_degrees(m: f64) -> f64 {
    m / 110_574.0
}

/// Simplify a geometry with a metre tolerance. `0.0` is a no-op.
pub fn simplify_m(geom: &Geometry<f64>, tol_m: f64) -> Geometry<f64> {
    if tol_m <= 0.0 {
        return geom.clone();
    }
    let eps = metres_to_degrees(tol_m);
    match geom {
        Geometry::LineString(g) => Geometry::LineString(g.simplify_vw(eps)),
        Geometry::MultiLineString(g) => Geometry::MultiLineString(geo::MultiLineString(
            g.0.iter().map(|l| l.simplify_vw(eps)).collect(),
        )),
        Geometry::Polygon(g) => Geometry::Polygon(g.simplify_vw_preserve(eps)),
        Geometry::MultiPolygon(g) => Geometry::MultiPolygon(geo::MultiPolygon(
            g.0.iter().map(|p| p.simplify_vw_preserve(eps)).collect(),
        )),
        other => other.clone(),
    }
}

/// Enforce the vertex cap: if over, escalate the tolerance (1 m, 10 m,
/// 100 m, 1 km, 10 km) until under; refuse the feature by name if even
/// that fails (plan §3.1: "refused with a message naming the feature,
/// never silently truncated").
pub fn enforce_vertex_cap(geom: &Geometry<f64>, key: &str, cap: usize) -> Result<Geometry<f64>> {
    if cap == 0 || vertex_count(geom) <= cap {
        return Ok(geom.clone());
    }
    for tol_m in [1.0, 10.0, 100.0, 1_000.0, 10_000.0] {
        let s = simplify_m(geom, tol_m);
        if vertex_count(&s) <= cap {
            return Ok(s);
        }
    }
    Err(Error::VertexCap {
        key: key.to_string(),
        vertices: vertex_count(geom),
        cap,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wkt_io::parse;

    #[test]
    fn zero_tolerance_is_identity() {
        let g = parse("LINESTRING(0 0,0.0001 0.0001,1 0)").unwrap();
        assert_eq!(simplify_m(&g, 0.0), g);
    }

    #[test]
    fn collinear_middle_points_drop() {
        let g = parse("LINESTRING(0 0,0.5 0.00001,1 0)").unwrap();
        let s = simplify_m(&g, 10.0);
        assert_eq!(vertex_count(&s), 2);
    }

    #[test]
    fn vertex_cap_escalates_or_refuses() {
        // A zigzag with 1002 vertices, 1 m amplitude: a 10 m tolerance
        // clears it.
        let mut w = String::from("LINESTRING(0 0");
        for i in 1..=1001 {
            let x = i as f64 * 0.001;
            let y = if i % 2 == 0 { 0.0 } else { 0.00001 };
            w.push_str(&format!(",{x} {y}"));
        }
        w.push(')');
        let g = parse(&w).unwrap();
        let capped = enforce_vertex_cap(&g, "zig", 500).unwrap();
        assert!(vertex_count(&capped) <= 500);
        // An impossible cap refuses by name.
        let err = enforce_vertex_cap(&g, "zig", 1).unwrap_err();
        assert!(err.to_string().contains("zig"), "{err}");
    }
}
