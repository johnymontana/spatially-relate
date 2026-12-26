//! Display-only simplification. Compare each input path to its own
//! simplified path, so a nearby road or hole cannot hide displacement.
use super::*;
use crate::simplify::simplify_in;
use geo::{Distance, Euclidean, LineString, Point};

fn paths(g: &Geometry) -> Vec<&LineString> {
    match g {
        Geometry::LineString(ls) => vec![ls],
        Geometry::MultiLineString(lines) => lines.iter().collect(),
        Geometry::Polygon(p) => p.rings().collect(),
        Geometry::MultiPolygon(polys) => polys.iter().flat_map(|p| p.rings()).collect(),
        _ => vec![],
    }
}

fn deviation(space: Space, original: &Geometry, simplified: &Geometry) -> Option<f64> {
    let left = paths(original);
    let right = paths(simplified);
    if left.len() != right.len() {
        return None;
    }
    let local = LocalFrame::of(original)?;
    let metric = |c| {
        if space == Space::Geographic {
            local.forward(c)
        } else {
            c
        }
    };
    let mut max: f64 = 0.;
    for (a, b) in left.into_iter().zip(right) {
        if a.0.first() != b.0.first() || a.0.last() != b.0.last() {
            return None;
        }
        let path = b.map_coords(metric);
        for c in &a.0 {
            max = max.max(Euclidean.distance(&Point(metric(*c)), &path));
        }
    }
    Some(max)
}

pub(super) fn simplify(
    space: Space,
    item: &Item,
    items: &[Item],
    tol: f64,
    preserve: bool,
) -> Result<(Geometry, Value)> {
    let g = &item.geom;
    if paths(g).is_empty() {
        return Err(Error::msg("simplify requires lines or polygons"));
    }
    let protected = preserve
        || (polygonal(g).is_ok()
            && items.iter().any(|other| {
                item.id != other.id && polygonal(&other.geom).is_ok() && g.intersects(&other.geom)
            }));
    let (output, displacement, reason) = if protected {
        (g.clone(), 0., Some("shared-boundaries-preserved"))
    } else {
        let simplified = simplify_in(g, tol, space);
        match normalized(space, &simplified)
            .ok()
            .and_then(|s| deviation(space, g, &s).map(|d| (s, d)))
        {
            Some((s, d)) if d <= tol && vertex_count(&s) < vertex_count(g) => (s, d, None),
            _ => (g.clone(), 0., Some("no-safe-reduction")),
        }
    };
    Ok((
        output,
        json!({"beforeVertices":vertex_count(g),"beforeBytes":space.to_wkt(g).len(),
        "maxVertexDisplacementM":displacement,"retainedReason":reason}),
    ))
}
