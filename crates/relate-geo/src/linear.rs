//! Horizontal linear referencing within a single coordinate space. Component
//! boundaries remain explicit. Elevation never changes a source fraction.

use crate::{index::SpatialIndex, Error, Georeference, Result, Space};
use geo::{
    orient::{Direction, Orient},
    Buffer, Coord, Geometry, LineString, MapCoords, MultiLineString, MultiPolygon, Rect,
    Validation,
};

pub fn valid_point(p: Coord, space: Space) -> bool {
    p.x.is_finite()
        && p.y.is_finite()
        && (space == Space::Planar || (p.x.abs() <= 180. && p.y.abs() <= 90.))
}

/// Cumulative metres at every vertex, including duplicates. One component.
#[derive(Debug)]
pub struct LineIndex {
    line: LineString,
    space: Space,
    metres: Vec<f64>,
}

impl LineIndex {
    pub fn new(line: &LineString, space: Space) -> Result<Self> {
        if line.0.len() < 2 || !line.0.iter().all(|&p| valid_point(p, space)) {
            return Err(Error::msg(
                "expected at least two finite coordinates in the declared frame",
            ));
        }
        let mut metres = vec![0.];
        for l in line.lines() {
            let next = metres.last().unwrap() + space.distance_m(l.start, l.end);
            if !next.is_finite() {
                return Err(Error::msg("invalid segment length"));
            }
            metres.push(next);
        }
        Ok(Self {
            line: line.clone(),
            space,
            metres,
        })
    }

    pub fn measures(&self) -> &[f64] {
        &self.metres
    }
    pub fn length_m(&self) -> f64 {
        *self.metres.last().unwrap()
    }

    pub fn at(&self, m: f64) -> Result<Coord> {
        if !(0.0..=self.length_m()).contains(&m) {
            return Err(Error::msg("distance outside the line"));
        }
        let end = self.metres.partition_point(|&x| x < m);
        let b = self.line.0[end];
        if self.metres[end] == m {
            return Ok(b);
        }
        let start = end - 1;
        let a = self.line.0[start];
        let t = (m - self.metres[start]) / (self.metres[end] - self.metres[start]);
        Ok(match self.space {
            Space::Planar => a + (b - a) * t,
            Space::Geographic => {
                let frame = Georeference::new(a, 0.);
                frame.to_wgs84(frame.from_wgs84(b) * t)
            }
        })
    }

    /// Descending cuts reverse the line. Equal measures give two identical
    /// coordinates, suitable for retaining a stationary visit.
    pub fn substring(&self, start: f64, end: f64) -> Result<LineString> {
        if start > end {
            let mut line = self.substring(end, start)?;
            line.0.reverse();
            return Ok(line);
        }
        let a = self.at(start)?;
        let b = self.at(end)?;
        let lo = self.metres.partition_point(|&m| m <= start);
        let hi = self.metres.partition_point(|&m| m < end);
        let mut coords = vec![a];
        if lo < hi {
            coords.extend_from_slice(&self.line.0[lo..hi]);
        }
        coords.push(b);
        Ok(LineString(coords))
    }

    fn projection(&self, edge: usize, point: Coord) -> Option<Projection> {
        let a = self.line.0[edge];
        let b = self.line.0[edge + 1];
        let start = self.metres[edge];
        let length = self.metres[edge + 1] - start;
        if length == 0. {
            return None;
        }
        // A local azimuthal-equidistant projection at the start expresses
        // the source geodesic as a straight ray at its true length.
        let frame = Georeference::new(a, 0.);
        let local = |p| match self.space {
            Space::Planar => p - a,
            Space::Geographic => frame.from_wgs84(p),
        };
        let (v, q) = (local(b), local(point));
        let t = ((q.x * v.x + q.y * v.y) / (v.x * v.x + v.y * v.y)).clamp(0., 1.);
        let m = if t == 1. {
            self.metres[edge + 1]
        } else {
            start + t * length
        };
        let at = self.at(m).ok()?;
        let residual_m = self.space.distance_m(point, at);
        let signed_m = (v.x * q.y - v.y * q.x) / v.x.hypot(v.y);
        Some(Projection {
            edge,
            at,
            distance_m: m,
            fraction: m / self.length_m(),
            edge_fraction: t,
            residual_m,
            signed_m,
            heading_deg: v.x.atan2(v.y).to_degrees().rem_euclid(360.),
        })
    }

    /// Every local minimum along this polyline, in traversal order.
    /// A folded road can pass the same observation more than once.
    pub(crate) fn local_minima(&self, point: Coord) -> Vec<Projection> {
        let mut projections = (0..self.metres.len() - 1)
            .filter_map(|edge| self.projection(edge, point))
            .peekable();
        let mut hits = vec![];
        let mut first = true;
        while let Some(p) = projections.next() {
            // At a corner, both sides must project onto the shared vertex.
            // Keep the incoming segment once. Ignore degenerate edges.
            let keep = if p.edge_fraction == 0. {
                first
            } else if p.edge_fraction == 1. {
                projections.peek().is_none_or(|q| q.edge_fraction == 0.)
            } else {
                true
            };
            if keep {
                hits.push(p);
            }
            first = false;
        }
        hits
    }

    pub fn nearest(&self, point: Coord) -> Option<Projection> {
        if !valid_point(point, self.space) {
            return None;
        }
        (0..self.metres.len() - 1)
            .filter_map(|i| self.projection(i, point))
            .min_by(|a, b| a.residual_m.total_cmp(&b.residual_m))
    }

    pub fn segments(&self) -> SegmentIndex<'_> {
        let geoms = self
            .line
            .lines()
            .map(|l| {
                // A geodesic can bow away from the endpoint box. Each point
                // lies within half the edge length of at least one endpoint.
                let r = Rect::new(l.start, l.end);
                if self.space == Space::Planar {
                    return Geometry::Rect(r);
                }
                let (w, s, e, n) = self
                    .space
                    .expand_rect_m(&r, self.space.distance_m(l.start, l.end) * 0.5);
                let (w, e) = if w < -180. || e > 180. {
                    (-180., 180.)
                } else {
                    (w, e)
                };
                Geometry::Rect(Rect::new(Coord { x: w, y: s }, Coord { x: e, y: n }))
            })
            .collect::<Vec<_>>();
        SegmentIndex {
            line: self,
            tree: SpatialIndex::bulk_load(&geoms),
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Projection {
    pub edge: usize,
    pub at: Coord,
    pub distance_m: f64,
    pub fraction: f64,
    pub edge_fraction: f64,
    pub residual_m: f64,
    pub signed_m: f64,
    pub heading_deg: f64,
}

/// Reuse this per line for batch projection.
pub struct SegmentIndex<'a> {
    line: &'a LineIndex,
    tree: SpatialIndex,
}

impl SegmentIndex<'_> {
    pub fn project(&self, point: Coord, radius_m: f64) -> Result<Vec<Projection>> {
        if !valid_point(point, self.line.space) || !radius_m.is_finite() || radius_m < 0. {
            return Err(Error::msg("invalid projection point or search radius"));
        }
        let mut hits = self
            .tree
            .candidates_near(&Rect::new(point, point), radius_m, self.line.space)
            .into_iter()
            .filter_map(|i| self.line.projection(i, point))
            .filter(|p| p.residual_m <= radius_m)
            .collect::<Vec<_>>();
        hits.sort_by(|a, b| {
            a.residual_m
                .total_cmp(&b.residual_m)
                .then(a.edge.cmp(&b.edge))
        });
        Ok(hits)
    }
}

/// Dissolved round buffers in local metres, or an azimuthal-equidistant
/// plane centred on the first vertex. Reject long and wrapped boundaries.
pub fn corridor(lines: &MultiLineString, space: Space, radius_m: f64) -> Result<MultiPolygon> {
    if radius_m <= 0. || !radius_m.is_finite() || lines.0.is_empty() {
        return Err(Error::msg(
            "a corridor needs a positive radius and at least one line",
        ));
    }
    for line in &lines.0 {
        if LineIndex::new(line, space)?.length_m() == 0. {
            return Err(Error::msg("corridor component has zero length"));
        }
    }
    let origin = lines.0[0].0[0];
    let frame = Georeference::new(origin, 0.);
    let projected = match space {
        Space::Planar => lines.clone(),
        Space::Geographic => {
            let plane = lines.map_coords(|c| frame.from_wgs84(c));
            if plane
                .0
                .iter()
                .flat_map(|l| &l.0)
                .any(|p| p.x.hypot(p.y) + radius_m > 50_000.)
            {
                return Err(Error::msg(
                    "unsupported corridor extent: keep within 50 km of the first vertex",
                ));
            }
            plane
        }
    };
    use geo::algorithm::buffer::{BufferStyle, LineCap, LineJoin};
    let angle = std::f64::consts::TAU / 128.;
    let style = BufferStyle::new(radius_m)
        .line_cap(LineCap::Round(angle))
        .line_join(LineJoin::Round(angle));
    let mut polygon = projected.buffer_with_style(style);
    if space == Space::Geographic {
        polygon = polygon.map_coords(|c| frame.to_wgs84(c));
        if polygon
            .0
            .iter()
            .flat_map(|p| &p.exterior().0)
            .any(|p| (p.x - origin.x).abs() > 90.)
        {
            return Err(Error::msg(
                "unsupported corridor extent: crosses the antimeridian or a pole",
            ));
        }
    }
    if polygon.0.is_empty() || !polygon.is_valid() {
        return Err(Error::msg(
            "corridor would be invalid at this radius or extent",
        ));
    }
    Ok(polygon.orient(Direction::Default))
}

#[cfg(test)]
mod tests {
    use super::*;
    use geo::{Area, Contains, Point};

    #[test]
    fn round_caps_dissolve_hairpins_keep_gaps_and_holes() {
        let line = |coords: Vec<(f64, f64)>| LineString::from(coords);
        let straight = line(vec![(0., 0.), (1000., 0.)]);
        let buffer = |parts| corridor(&MultiLineString(parts), Space::Planar, 100.).unwrap();
        let one = buffer(vec![straight.clone()]);
        assert!((one.unsigned_area() - 231_416.).abs() < 20.);
        assert!(!one.contains(&Point::new(1090., 90.)));
        let two = buffer(vec![straight, line(vec![(2000., 0.), (2200., 0.)])]);
        assert_eq!(two.0.len(), 2);
        let turn = buffer(vec![line(vec![
            (0., 0.),
            (1000., 0.),
            (1000., 20.),
            (0., 20.),
        ])]);
        assert!(turn.is_valid() && turn.unsigned_area() < 260_000.);
        let ring = buffer(vec![line(vec![
            (0., 0.),
            (500., 0.),
            (500., 500.),
            (0., 500.),
            (0., 0.),
        ])]);
        assert_eq!(ring.0[0].interiors().len(), 1);
    }

    #[test]
    fn geodesic_cuts_share_boundaries_and_preserve_length() {
        let line = LineString::from(vec![(5., 81.), (5.02, 81.), (5.05, 81.1)]);
        let i = LineIndex::new(&line, Space::Geographic).unwrap();
        let a = i.substring(0., 700.).unwrap();
        let b = i.substring(700., i.length_m()).unwrap();
        assert_eq!(a.0.last(), b.0.first());
        assert!(
            (Space::Geographic.length_m(&a) + Space::Geographic.length_m(&b) - i.length_m()).abs()
                < 1e-6
        );
        let p = corridor(&MultiLineString(vec![line]), Space::Geographic, 20.).unwrap();
        assert!(p.is_valid());
        assert!(corridor(
            &MultiLineString(vec![LineString::from(vec![(179.99, 2.), (-179.99, 2.)])]),
            Space::Geographic,
            100.
        )
        .is_err());
    }

    #[test]
    fn distance_and_side_are_relative_to_traversal() {
        let line = LineString::from(vec![(0., 0.), (500., 0.), (500., 0.), (1000., 0.)]);
        let i = LineIndex::new(&line, Space::Planar).unwrap();
        let cut = i.substring(250., 750.).unwrap();
        assert_eq!(cut.0.len(), 4);
        assert_eq!(Space::Planar.length_m(&cut), 500.);
        assert_eq!(i.substring(750., 250.).unwrap().0[0].x, 750.);
        assert_eq!(
            Space::Planar.length_m(&i.substring(999., 1000.).unwrap()),
            1.
        );
        assert!(i.substring(-1., 0.).is_err() && i.at(1001.).is_err());
        let q = Coord { x: 250., y: 4. };
        let p = i.nearest(q).unwrap();
        assert_eq!((p.distance_m, p.signed_m, p.fraction), (250., 4., 0.25));
        let r = LineIndex::new(&i.substring(1000., 0.).unwrap(), Space::Planar)
            .unwrap()
            .nearest(q)
            .unwrap();
        assert_eq!((r.distance_m, r.signed_m), (750., -4.));
        assert!(i.segments().project(q, 3.).unwrap().is_empty());
        let end = i.nearest(Coord { x: 1002., y: 0. }).unwrap();
        assert_eq!(
            (end.distance_m, end.signed_m, end.residual_m),
            (1000., 0., 2.)
        );
        let stationary = LineIndex::new(&LineString(vec![q, q]), Space::Planar).unwrap();
        assert!(stationary.segments().project(q, 0.).unwrap().is_empty());
        let looped = LineIndex::new(
            &LineString::from(vec![(-1., -1.), (1., 1.), (-1., 1.), (1., -1.)]),
            Space::Planar,
        )
        .unwrap();
        let hits = looped
            .segments()
            .project(Coord { x: 0., y: 0. }, 0.1)
            .unwrap();
        assert_eq!(hits.len(), 2);
        assert!(hits[1].distance_m > hits[0].distance_m);
    }
}
