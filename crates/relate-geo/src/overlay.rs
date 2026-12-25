//! Ordered line overlay. Contacts are in source coordinates. The station
//! scale on each segment is its length in the shared linear index.
use crate::{index::SpatialIndex, linear::LineIndex, wkt_io, Error, Result, Space};
use geo::line_intersection::{line_intersection, LineIntersection};
use geo::{
    BoundingRect, Contains, Coord, Geometry, Line, LineString, LinesIter, Point, Validation,
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet, VecDeque};

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Feature {
    pub id: String,
    pub frame: String,
    pub geom: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Overlay {
    pub routes: Vec<Feature>,
    pub targets: Vec<Feature>,
    pub tolerance_m: f64,
    #[serde(default)]
    pub clip: bool,
}

#[derive(Debug, Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Kind {
    Entry,
    Exit,
    Crossing,
    Touch,
    Boundary,
    Inside,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Encounter {
    pub route: String,
    pub part: usize,
    pub target: String,
    pub occurrence: usize,
    pub frame: String,
    pub segment: usize,
    pub end_segment: usize,
    pub length_m: f64,
    pub start_m: f64,
    pub end_m: f64,
    pub start_fraction: f64,
    pub end_fraction: f64,
    pub kind: Kind,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub geom: Option<String>,
}

/// Sum interior coverage without counting overlapping targets twice.
/// Supply a single route part and the desired subset of targets.
pub fn coverage(rows: &[Encounter]) -> Result<f64> {
    if rows
        .iter()
        .any(|r| (r.route.as_str(), r.part) != (rows[0].route.as_str(), rows[0].part))
    {
        return Err(Error::msg("coverage expects one route part"));
    }
    let mut spans: Vec<_> = rows.iter().filter(|r| r.kind == Kind::Inside).collect();
    spans.sort_by(|a, b| a.start_m.total_cmp(&b.start_m));
    let mut covered = 0.;
    let mut end = 0_f64;
    for span in spans {
        covered += (span.end_m - end.max(span.start_m)).max(0.);
        end = end.max(span.end_m);
    }
    Ok(covered)
}

pub fn edges(geom: &Geometry) -> Box<dyn Iterator<Item = Line> + '_> {
    match geom {
        Geometry::LineString(g) => Box::new(g.lines_iter()),
        Geometry::MultiLineString(g) => Box::new(g.lines_iter()),
        Geometry::Polygon(g) => Box::new(g.lines_iter()),
        Geometry::MultiPolygon(g) => Box::new(g.lines_iter()),
        _ => Box::new(std::iter::empty()),
    }
}

/// Validate source coordinates without silently wrapping longitudes.
pub fn validate_frame(frame: &str, geom: &Geometry) -> Result<Space> {
    let space = match frame {
        "WGS84" => Space::Geographic,
        other if other.trim().is_empty() => {
            return Err(Error::msg("expected a frame key or WGS84"))
        }
        _ => Space::Planar,
    };
    for edge in edges(geom) {
        for p in [edge.start, edge.end] {
            if !p.x.is_finite()
                || !p.y.is_finite()
                || space == Space::Geographic && (p.x.abs() > 180. || p.y.abs() > 90.)
            {
                return Err(Error::msg("invalid coordinates for frame"));
            }
        }
        if space == Space::Geographic && edge.dx().abs() >= 180. {
            return Err(Error::msg(
                "split longitude wraps at the antimeridian first",
            ));
        }
    }
    Ok(space)
}

fn read(features: Vec<Feature>, frame: &str) -> Result<Vec<(String, Geometry)>> {
    let mut ids = HashSet::new();
    features
        .into_iter()
        .map(|f| {
            if f.id.trim().is_empty() || !ids.insert(f.id.clone()) {
                return Err(Error::msg("expected unique, non-empty feature IDs"));
            }
            if f.frame != frame {
                return Err(Error::msg("mixed coordinate frames in overlay"));
            }
            let geom = wkt_io::parse(&f.geom)?;
            validate_frame(frame, &geom)?;
            Ok((f.id, geom))
        })
        .collect()
}

struct Part {
    route: String,
    part: usize,
    line: LineString,
    index: LineIndex,
    next: usize,
    // One accumulator per target. A window never closes an open span.
    found: BTreeMap<usize, Hits>,
}

pub struct Cursor {
    parts: VecDeque<Part>,
    ids: Vec<String>,
    targets: Vec<Geometry>,
    tree: SpatialIndex,
    frame: String,
    tolerance_m: f64,
    clip: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Window {
    pub rows: Vec<Encounter>,
    pub segments: usize,
    pub complete: bool,
}

impl Overlay {
    pub fn run(self) -> Result<Vec<Encounter>> {
        Ok(self.cursor()?.advance(usize::MAX)?.rows)
    }

    pub fn cursor(self) -> Result<Cursor> {
        if !self.tolerance_m.is_finite() || self.tolerance_m < 0. {
            return Err(Error::msg("toleranceM must be finite and nonnegative"));
        }
        let frame = self
            .routes
            .first()
            .ok_or_else(|| Error::msg("no routes"))?
            .frame
            .clone();
        let space = if frame == "WGS84" {
            Space::Geographic
        } else {
            Space::Planar
        };
        let mut parts = VecDeque::new();
        for (id, geom) in read(self.routes, &frame)? {
            let lines = match geom {
                Geometry::LineString(ls) => vec![ls],
                Geometry::MultiLineString(ls) if !ls.0.is_empty() => ls.0,
                _ => return Err(Error::msg("expected a line or multiline route")),
            };
            for (part, line) in lines.into_iter().enumerate() {
                let index = LineIndex::new(&line, space)?;
                parts.push_back(Part {
                    route: id.clone(),
                    part,
                    line,
                    index,
                    next: 0,
                    found: BTreeMap::new(),
                });
            }
        }
        let (ids, targets): (Vec<_>, Vec<_>) = read(self.targets, &frame)?.into_iter().unzip();
        for geom in &targets {
            match geom {
                Geometry::Polygon(_) | Geometry::MultiPolygon(_) if geom.is_valid() => (),
                Geometry::LineString(_) | Geometry::MultiLineString(_) => (),
                _ => return Err(Error::msg("expected valid line or polygon targets")),
            }
        }
        Ok(Cursor {
            parts,
            ids,
            tree: SpatialIndex::bulk_load(&targets),
            targets,
            frame,
            tolerance_m: self.tolerance_m,
            clip: self.clip,
        })
    }
}

impl Cursor {
    /// Advance by at most `limit` source segments, emitting only completed
    /// route parts so that a turn at a window boundary is classified once.
    pub fn advance(&mut self, limit: usize) -> Result<Window> {
        if limit == 0 {
            return Err(Error::msg("segment limit must be positive"));
        }
        let mut rows = vec![];
        let mut segments = 0;
        while segments < limit {
            let Some(p) = self.parts.front_mut() else {
                break;
            };
            let i = p.next;
            let line = Line::new(p.line.0[i], p.line.0[i + 1]);
            let m = p.index.measures();
            if m[i] < m[i + 1] {
                for id in self.tree.candidates(&line.bounding_rect()) {
                    p.found
                        .entry(id)
                        .or_default()
                        .scan(line, i, m[i], m[i + 1], &self.targets[id]);
                }
            }
            p.next += 1;
            segments += 1;
            if p.next == p.line.0.len() - 1 {
                let mut p = self.parts.pop_front().unwrap();
                let start = rows.len();
                for (id, hits) in std::mem::take(&mut p.found) {
                    hits.finish(&p, self, id, &mut rows);
                }
                rows[start..].sort_by(|a, b| {
                    a.start_m
                        .total_cmp(&b.start_m)
                        .then(a.target.cmp(&b.target))
                        .then(a.kind.cmp(&b.kind))
                });
            }
        }
        Ok(Window {
            rows,
            segments,
            complete: self.parts.is_empty(),
        })
    }
}

#[derive(Clone, Copy)]
struct Cut {
    segment: usize,
    m: f64,
    at: Coord,
}
struct Span {
    start: Cut,
    end: Cut,
    kind: Kind,
}

#[derive(Default)]
struct Contact {
    // Rays from the contact into incident segments on either path.
    route: Vec<f64>,
    target: Vec<f64>,
}

impl Contact {
    fn add(&mut self, at: Coord, line: Line, other: Line) {
        for (edge, angles) in [(line, &mut self.route), (other, &mut self.target)] {
            for p in [edge.start, edge.end] {
                if at != p {
                    let a = (p.y - at.y).atan2(p.x - at.x);
                    if !angles.contains(&a) {
                        angles.push(a);
                    }
                }
            }
        }
    }
    // At a bend, the route crosses iff target rays alternate with route
    // rays in angular order. A dead end or immediate return only touches.
    fn crosses(&self) -> bool {
        if self.route.len() != 2 {
            return false;
        }
        let [a, b] = [
            self.route[0].min(self.route[1]),
            self.route[0].max(self.route[1]),
        ];
        self.target.iter().any(|&v| v > a && v < b) && self.target.iter().any(|&v| v < a || v > b)
    }
}

fn fraction(line: Line, at: Coord) -> f64 {
    if line.dx().abs() >= line.dy().abs() {
        (at.x - line.start.x) / line.dx()
    } else {
        (at.y - line.start.y) / line.dy()
    }
    .clamp(0., 1.)
}

#[derive(Default)]
struct Hits {
    spans: Vec<Span>,
    points: Vec<(Cut, Contact)>,
}

impl Hits {
    fn scan(&mut self, line: Line, segment: usize, lo: f64, hi: f64, target: &Geometry) {
        let cut = |at| {
            let f = fraction(line, at);
            let m = if f == 1. { hi } else { lo + (hi - lo) * f };
            Cut { segment, m, at }
        };
        let mut cuts = vec![cut(line.start), cut(line.end)];
        let mut boundary = vec![];
        for edge in edges(target).filter(|e| e.start != e.end) {
            match line_intersection(line, edge) {
                Some(LineIntersection::SinglePoint { intersection, .. }) => {
                    let c = cut(intersection);
                    cuts.push(c);
                    let mut contact = Contact::default();
                    contact.add(intersection, line, edge);
                    self.points.push((c, contact));
                }
                Some(LineIntersection::Collinear { intersection }) => {
                    let a = cut(intersection.start);
                    let b = cut(intersection.end);
                    cuts.extend([a, b]);
                    boundary.push((a.m.min(b.m), a.m.max(b.m)));
                }
                None => (),
            }
        }
        cuts.sort_by(|a, b| a.m.total_cmp(&b.m));
        for pair in cuts.windows(2) {
            let (a, b) = (pair[0], pair[1]);
            if a.m == b.m {
                continue;
            }
            let mid = Point::new((a.at.x + b.at.x) * 0.5, (a.at.y + b.at.y) * 0.5);
            let kind = if boundary.iter().any(|&(x, y)| x <= a.m && y >= b.m) {
                Kind::Boundary
            } else if matches!(target, Geometry::Polygon(_) | Geometry::MultiPolygon(_))
                && target.contains(&mid)
            {
                Kind::Inside
            } else {
                continue;
            };
            if let Some(last) = self
                .spans
                .last_mut()
                .filter(|s| s.kind == kind && s.end.m == a.m)
            {
                last.end = b;
            } else {
                self.spans.push(Span {
                    start: a,
                    end: b,
                    kind,
                });
            }
        }
    }

    fn finish(mut self, p: &Part, cursor: &Cursor, id: usize, rows: &mut Vec<Encounter>) {
        self.points.sort_by(|a, b| a.0.m.total_cmp(&b.0.m));
        let mut unique: Vec<(Cut, Contact)> = vec![];
        for (cut, rays) in self.points {
            if let Some((_, old)) = unique.last_mut().filter(|(prev,_)|
                // Tolerance applies only at a shared vertex. It cannot
                // collapse separate visits, even on a tiny switchback.
                cut.m==prev.m || (prev.segment+1==cut.segment && prev.at==cut.at &&
                    cut.m-prev.m<=cursor.tolerance_m))
            {
                for (dest, angles) in [(&mut old.route, rays.route), (&mut old.target, rays.target)]
                {
                    for a in angles {
                        if !dest.contains(&a) {
                            dest.push(a);
                        }
                    }
                }
            } else {
                unique.push((cut, rays));
            }
        }
        let polygon = matches!(
            cursor.targets[id],
            Geometry::Polygon(_) | Geometry::MultiPolygon(_)
        );
        let mut events = vec![];
        let length_m = p.index.length_m();
        for (c, rays) in unique {
            let j = self.spans.partition_point(|s| s.end.m < c.m);
            let spans = self.spans[j..].iter().take_while(|s| s.start.m <= c.m);
            if spans.clone().any(|s| s.kind == Kind::Boundary) {
                continue;
            }
            let kind = if c.m == 0. || c.m == length_m {
                Kind::Touch
            } else if polygon {
                match spans.clone().next() {
                    Some(s) if s.start.m == c.m => Kind::Entry,
                    Some(s) if s.end.m == c.m => Kind::Exit,
                    _ => Kind::Touch,
                }
            } else if rays.crosses() {
                Kind::Crossing
            } else {
                Kind::Touch
            };
            events.push(Span {
                start: c,
                end: c,
                kind,
            });
        }
        self.spans.extend(events);
        self.spans
            .sort_by(|a, b| a.start.m.total_cmp(&b.start.m).then(a.kind.cmp(&b.kind)));
        let space = if cursor.frame == "WGS84" {
            Space::Geographic
        } else {
            Space::Planar
        };
        for (occurrence, Span { start, end, kind }) in self.spans.into_iter().enumerate() {
            let geom = cursor.clip.then(|| {
                if start.m == end.m {
                    return space.to_wkt(&Point(start.at).into());
                }
                let mut coords = vec![start.at];
                for i in (start.segment + 1)..=end.segment {
                    if p.index.measures()[i] > start.m && p.index.measures()[i] < end.m {
                        coords.push(p.line.0[i]);
                    }
                }
                coords.push(end.at);
                space.to_wkt(&LineString(coords).into())
            });
            rows.push(Encounter {
                route: p.route.clone(),
                part: p.part,
                target: cursor.ids[id].clone(),
                occurrence,
                frame: cursor.frame.clone(),
                segment: start.segment,
                end_segment: end.segment,
                length_m,
                start_m: start.m,
                end_m: end.m,
                start_fraction: start.m / length_m,
                end_fraction: end.m / length_m,
                kind,
                geom,
            });
        }
    }
}
