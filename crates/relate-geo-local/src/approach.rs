//! Distance to a finite wall is convex along one route edge. Locate its
//! minimum at a crossing or endpoint projection, then bracket both roots.
//! Interior intervals are split at actual boundaries, including hole rims.
use super::{Item, Result};
use geo::line_intersection::{line_intersection, LineIntersection};
use geo::{BoundingRect, Contains, Coord, Geometry, Line, Point};
use relate_geo::overlay::edges;
use serde_json::{json, Value};

fn project(edge: Line, p: Coord) -> f64 {
    let d = edge.end - edge.start;
    let n = d.x * d.x + d.y * d.y;
    if n == 0. {
        return 0.;
    }
    let v = p - edge.start;
    ((v.x * d.x + v.y * d.y) / n).clamp(0., 1.)
}
fn at(edge: Line, t: f64) -> Coord {
    if t == 1. {
        edge.end
    } else {
        edge.start + (edge.end - edge.start) * t
    }
}
fn norm(d: Coord) -> f64 {
    d.x.hypot(d.y)
}
#[derive(Clone, Copy)]
struct Hit {
    t: f64,
    p: Coord,
    q: Coord,
    d: f64,
}
impl Hit {
    fn better(&self, b: &Self) -> bool {
        self.d
            .total_cmp(&b.d)
            .then(self.p.x.total_cmp(&b.p.x))
            .then(self.p.y.total_cmp(&b.p.y))
            .then(self.q.x.total_cmp(&b.q.x))
            .then(self.q.y.total_cmp(&b.q.y))
            .is_lt()
    }
}
fn wall_span(edge: Line, wall: Line, radius: f64, cuts: &mut Vec<f64>) -> Option<(f64, f64, Hit)> {
    let hit = |t| {
        let p = at(edge, t);
        let q = at(wall, project(wall, p));
        Hit {
            t,
            p,
            q,
            d: norm(p - q),
        }
    };
    let mut best = hit(0.);
    for t in [1., project(edge, wall.start), project(edge, wall.end)] {
        let h = hit(t);
        if h.better(&best) {
            best = h
        }
    }
    if let Some(intersection) = line_intersection(edge, wall) {
        let (a, b) = match intersection {
            LineIntersection::SinglePoint { intersection, .. } => (intersection, intersection),
            LineIntersection::Collinear { intersection } => (intersection.start, intersection.end),
        };
        for p in [a, b] {
            let t = project(edge, p);
            cuts.push(t);
            let h = Hit { p, q: p, t, d: 0. };
            if h.better(&best) {
                best = h
            }
        }
    }
    if best.d > radius {
        return None;
    }
    let bound = |mut outside: f64| {
        if hit(outside).d <= radius {
            return outside;
        }
        let mut inside = best.t;
        for _ in 0..54 {
            let mid = (inside + outside) * 0.5;
            if hit(mid).d <= radius {
                inside = mid
            } else {
                outside = mid
            }
        }
        inside
    };
    Some((bound(0.), bound(1.), best))
}
struct Span {
    start: f64,
    end: f64,
    first: usize,
    last: usize,
    a: f64,
    b: f64,
    closest: f64,
    hit: Hit,
}

pub(super) fn run(
    route: &Item,
    targets: &[Item],
    radius: f64,
    tolerance: f64,
    mut budget: usize,
    mut bytes: usize,
) -> Result<Value> {
    let lines = match &route.geom {
        Geometry::LineString(ls) => std::slice::from_ref(ls),
        Geometry::MultiLineString(ml) => ml.0.as_slice(),
        _ => return Err("expected an ordered line".into()),
    };
    // Bound envelope tests too, including distant targets.
    let edges_count: usize = lines.iter().map(|l| l.0.len().saturating_sub(1)).sum();
    if edges_count.saturating_mul(targets.len()) > budget {
        return Err("edge candidate limit".into());
    }
    let mut output = vec![];
    let mut base = 0.;
    for (component, line) in lines.iter().enumerate() {
        for item in targets {
            let rect = item.geom.bounding_rect().ok_or("empty target")?;
            let mut walls: Vec<_> = edges(&item.geom).collect();
            if let Geometry::Point(p) = item.geom {
                walls.push(Line::new(p.0, p.0))
            }
            let mut spans: Vec<Span> = vec![];
            let mut station = base;
            for (edge, g) in line.lines().enumerate() {
                let length = norm(g.end - g.start);
                let start = station;
                station += length;
                let bbox = g.bounding_rect();
                if length == 0.
                    || bbox.max().x + radius < rect.min().x
                    || bbox.max().y + radius < rect.min().y
                    || bbox.min().x - radius > rect.max().x
                    || bbox.min().y - radius > rect.max().y
                {
                    continue;
                }
                budget = budget
                    .checked_sub(walls.len())
                    .ok_or("wall candidate limit")?;
                let mut cuts = vec![0., 1.];
                let mut parts: Vec<_> = walls
                    .iter()
                    .filter_map(|&wall| wall_span(g, wall, radius, &mut cuts))
                    .collect();
                if matches!(item.geom, Geometry::Polygon(_) | Geometry::MultiPolygon(_)) {
                    cuts.sort_by(f64::total_cmp);
                    cuts.dedup();
                    for pair in cuts.windows(2) {
                        // Classifying each gap also scans the boundary. A
                        // comb-shaped polygon can have many cuts on one edge.
                        budget = budget
                            .checked_sub(walls.len())
                            .ok_or("interior candidate limit")?;
                        let (a, b) = (pair[0], pair[1]);
                        if item.geom.contains(&Point(at(g, (a + b) / 2.))) {
                            let t = if (g.start.x, g.start.y) <= (g.end.x, g.end.y) {
                                a
                            } else {
                                b
                            };
                            let p = at(g, t);
                            parts.push((a, b, Hit { t, p, q: p, d: 0. }));
                        }
                    }
                }
                parts.sort_by(|a, b| a.0.total_cmp(&b.0));
                for (a, b, hit) in parts {
                    let lo = start + length * a;
                    let hi = start + length * b;
                    let closest = start + length * hit.t;
                    if let Some(span) = spans.last_mut().filter(|s| lo <= s.end + tolerance) {
                        if hi > span.end {
                            span.end = hi;
                            span.last = edge;
                            span.b = b
                        }
                        if hit.better(&span.hit) {
                            span.closest = closest;
                            span.hit = hit
                        }
                    } else {
                        if spans.len() >= bytes / 128 {
                            return Err("result byte limit".into());
                        }
                        spans.push(Span {
                            start: lo,
                            end: hi,
                            first: edge,
                            last: edge,
                            a,
                            b,
                            hit,
                            closest,
                        });
                    }
                }
            }
            for (occurrence, s) in spans.into_iter().enumerate() {
                let Hit { p, q, d, .. } = s.hit;
                let row = json!({"target":item.id,"component":component,"occurrence":occurrence,
                    "startM":s.start,"endM":s.end,"edge":s.first,"endEdge":s.last,
                    "startFraction":s.a,"endFraction":s.b,"closestM":s.closest,"distanceM":d,
                    "routePoint":[p.x,p.y],"targetPoint":[q.x,q.y]});
                super::charge(&mut bytes, &row)?;
                output.push(row);
            }
        }
        base += line.lines().map(|g| norm(g.end - g.start)).sum::<f64>();
    }
    output.sort_by(|a, b| {
        a["startM"]
            .as_f64()
            .unwrap()
            .total_cmp(&b["startM"].as_f64().unwrap())
    });
    Ok(Value::Array(output))
}
