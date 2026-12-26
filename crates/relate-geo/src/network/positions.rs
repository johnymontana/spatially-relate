//! A query-local vertex needs no copy of the graph. Its incident directed
//! edges are the two possible suffixes at the start, or prefixes at the end.
//! Also consider direct travel on the same arc before routing via junctions.

use super::{Heuristic, Network, Snapper};
use crate::{
    linear::{valid_point, LineIndex},
    Result,
};
use geo::{Coord, LineString};
use std::collections::{BTreeMap, HashSet, VecDeque};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Position {
    Junction(usize),
    /// Arc index and fraction in traversal order. Both endpoints are
    /// represented by their junctions.
    Interior(usize, f64),
}

#[derive(Clone, Copy, Debug)]
pub struct Pin {
    pub position: Position,
    pub at: Coord,
    pub approach_m: Option<f64>,
}

#[derive(Clone, Copy, Debug)]
pub struct Candidate {
    pub pin: Pin,
    pub arc: usize,
    pub fraction: f64,
    pub heading_deg: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Span {
    pub arc: usize,
    pub start: f64,
    pub end: f64,
}

#[derive(Clone, Debug)]
pub struct Leg {
    pub spans: Vec<Span>,
    /// Includes only junctions actually visited. May be empty.
    pub nodes: Vec<usize>,
    pub cost: f64,
    pub length_m: f64,
}

impl Span {
    fn full(arc: usize) -> Self {
        Self {
            arc,
            start: 0.,
            end: 1.,
        }
    }
    pub fn cost(&self, net: &Network) -> f64 {
        (self.end - self.start) * net.arc(self.arc).cost
    }
    pub fn length_m(&self, net: &Network) -> f64 {
        (self.end - self.start) * net.road_length(self.arc)
    }
}

impl Network {
    pub(super) fn road_length(&self, id: usize) -> f64 {
        let length = self.arc(id).length_m;
        if length.is_finite() && length > 0. {
            length
        } else {
            self.space.length_m(&LineString(self.arc_line(id)))
        }
    }

    /// OSM and Overture use key/piece/{f,r}. On other networks, pair only
    /// unambiguous opposite arcs with exactly reversed geometry.
    pub fn opposite(&self, id: usize) -> Option<usize> {
        let a = self.arc(id);
        fn base(key: Option<&str>) -> Option<&str> {
            key.and_then(|s| s.strip_suffix("/f").or_else(|| s.strip_suffix("/r")))
        }
        let identity = base(a.key.as_deref());
        let matches = |other: usize| {
            let b = self.arc(other);
            b.to == a.from
                && b.from == a.to
                && base(b.key.as_deref()) == identity
                && self
                    .arc_line(id)
                    .iter()
                    .rev()
                    .eq(self.arc_line(other).iter())
        };
        let mut ids = self.out[a.to]
            .iter()
            .copied()
            .map(|j| j as usize)
            .filter(|&j| matches(j));
        let reverse = ids.next()?;
        if ids.next().is_some() {
            return None;
        }
        if self.out[a.from].iter().copied().any(|j| {
            let j = j as usize;
            j != id
                && self.arc(j).to == a.to
                && base(self.arc(j).key.as_deref()) == identity
                && self.arc_line(id) == self.arc_line(j)
        }) {
            return None;
        }
        Some(reverse)
    }

    pub fn physical_arc(&self, id: usize) -> usize {
        self.opposite(id).map_or(id, |j| {
            // Choose the same representative when a store is rebuilt
            // or read in a different relationship order.
            if self.arc(j).key < self.arc(id).key {
                j
            } else if self.arc(j).key == self.arc(id).key {
                id.min(j)
            } else {
                id
            }
        })
    }

    pub fn junction_pin(&self, node: usize) -> Pin {
        Pin {
            position: Position::Junction(node),
            at: self.coord(node),
            approach_m: None,
        }
    }

    pub(super) fn ends(&self, pos: Position, start: bool) -> Vec<(usize, Option<Span>)> {
        match pos {
            Position::Junction(node) => vec![(node, None)],
            Position::Interior(id, f) => {
                let edge = |arc, t| {
                    let a = self.arc(arc);
                    if start {
                        (
                            a.to,
                            Some(Span {
                                arc,
                                start: t,
                                end: 1.,
                            }),
                        )
                    } else {
                        (
                            a.from,
                            Some(Span {
                                arc,
                                start: 0.,
                                end: t,
                            }),
                        )
                    }
                };
                let mut ends = vec![edge(id, f)];
                if let Some(rev) = self.opposite(id) {
                    ends.push(edge(rev, 1. - f));
                }
                ends
            }
        }
    }

    /// A restricted shortest path, with each disabled direction specified
    /// explicitly. Start/end partial edges obey the same restriction.
    pub fn leg(
        &self,
        from: Position,
        to: Position,
        h: Option<&Heuristic>,
        blocked: &[usize],
    ) -> Option<Leg> {
        self.leg_with(from, to, blocked, |a, b| {
            self.search(a, b, h, None, blocked)
        })
    }

    pub(super) fn leg_with(
        &self,
        from: Position,
        to: Position,
        blocked: &[usize],
        middle: impl Fn(usize, usize) -> Option<super::Path>,
    ) -> Option<Leg> {
        if from == to {
            let nodes = match from {
                Position::Junction(n) => vec![n],
                _ => vec![],
            };
            return Some(Leg {
                spans: vec![],
                nodes,
                cost: 0.,
                length_m: 0.,
            });
        }
        let mut best: Option<Leg> = None;
        let mut consider = |spans: Vec<Span>, nodes: Vec<usize>| {
            let cost = spans.iter().map(|s| s.cost(self)).sum();
            if best.as_ref().is_none_or(|p| cost < p.cost) {
                let length_m = spans.iter().map(|s| s.length_m(self)).sum();
                best = Some(Leg {
                    spans,
                    nodes,
                    cost,
                    length_m,
                });
            }
        };
        let entries = self.ends(to, false);
        for (a, first) in self.ends(from, true) {
            if first.is_some_and(|s| blocked.contains(&s.arc)) {
                continue;
            }
            for &(b, last) in &entries {
                if last.is_some_and(|s| blocked.contains(&s.arc)) {
                    continue;
                }
                if let (Some(x), Some(y)) = (first, last) {
                    if x.arc == y.arc && x.start <= y.end {
                        consider(
                            vec![Span {
                                arc: x.arc,
                                start: x.start,
                                end: y.end,
                            }],
                            vec![],
                        );
                        continue;
                    }
                }
                if let Some(path) = middle(a, b) {
                    let spans = first
                        .into_iter()
                        .chain(path.arcs.into_iter().map(Span::full))
                        .chain(last)
                        .collect();
                    consider(spans, path.nodes);
                }
            }
        }
        best
    }

    /// Clip partial arcs in their own stored geometry. Small differences
    /// between a connector and a rounded line end share one boundary.
    pub fn leg_line(&self, leg: &Leg, from: &Pin, to: &Pin) -> Result<LineString> {
        let mut result = vec![from.at];
        for span in &leg.spans {
            let line = LineString(self.arc_line(span.arc));
            let clip = if span.start == 0. && span.end == 1. {
                line
            } else {
                let index = LineIndex::new(&line, self.space)?;
                index.substring(span.start * index.length_m(), span.end * index.length_m())?
            };
            result.extend(clip.0.into_iter().skip(1));
        }
        *result.last_mut().unwrap() = to.at;
        result.dedup();
        Ok(LineString(result))
    }
}

impl Snapper<'_> {
    pub fn candidates(&self, point: Coord) -> Vec<Candidate> {
        self.candidates_where(point, |_| true)
    }

    // Filter before coalescing incident arcs at a junction.
    pub(super) fn candidates_where(
        &self,
        point: Coord,
        accept: impl Fn(usize) -> bool,
    ) -> Vec<Candidate> {
        let net = self.net;
        if !valid_point(point, net.space) {
            return vec![];
        }
        let mut candidates = vec![];
        let rect = geo::Rect::new(point, point);
        for slot in self
            .boxes
            .candidates_near(&rect, self.max_snap_m, net.space)
        {
            let arc = self.arcs[slot] as usize;
            if !accept(arc) {
                continue;
            }
            let a = net.arc(arc);
            let Ok(index) = LineIndex::new(&LineString(net.arc_line(arc)), net.space) else {
                continue;
            };
            for p in index.local_minima(point) {
                if p.residual_m > self.max_snap_m {
                    continue;
                }
                let position = if p.fraction == 0. {
                    Position::Junction(a.from)
                } else if p.fraction == 1. {
                    Position::Junction(a.to)
                } else {
                    Position::Interior(arc, p.fraction)
                };
                let at = if let Position::Junction(n) = position {
                    net.coord(n)
                } else {
                    p.at
                };
                let pin = Pin {
                    position,
                    at,
                    approach_m: Some(p.residual_m),
                };
                candidates.push(Candidate {
                    pin,
                    arc,
                    fraction: p.fraction,
                    heading_deg: p.heading_deg,
                });
            }
        }
        candidates.sort_by(|a, b| {
            a.pin
                .approach_m
                .unwrap()
                .total_cmp(&b.pin.approach_m.unwrap())
                .then_with(|| net.arc(a.arc).key.cmp(&net.arc(b.arc).key))
                .then(a.arc.cmp(&b.arc))
        });
        let mut junctions = HashSet::new();
        candidates.retain(|c| match c.pin.position {
            Position::Junction(n) => junctions.insert(n),
            _ => true,
        });
        candidates
    }

    pub fn pin(&self, point: Coord, edge: bool) -> Option<Pin> {
        if !valid_point(point, self.net.space) {
            return None;
        }
        if edge {
            return self.candidates(point).first().map(|c| c.pin);
        }
        let s = self.snap(point)?;
        Some(Pin {
            approach_m: Some(s.offset_m + s.along_m),
            ..self.net.junction_pin(s.node)
        })
    }
}

/// A journey always contains every requested leg or an error identifying
/// the first unreachable one.
pub type Journey = Vec<Leg>;

pub fn route(
    net: &Network,
    pins: &[Pin],
    h: Option<&Heuristic>,
    blocked: &[usize],
) -> std::result::Result<Journey, usize> {
    if net.turn_policy().is_some() {
        return net.ordered_turns(pins, blocked);
    }
    pins.windows(2)
        .enumerate()
        .map(|(i, p)| net.leg(p[0].position, p[1].position, h, blocked).ok_or(i))
        .collect()
}

type Intervals = BTreeMap<usize, Vec<(f64, f64)>>;

fn coverage(net: &Network, path: &Journey) -> Intervals {
    let mut out = Intervals::new();
    for s in path.iter().flat_map(|l| &l.spans) {
        let id = net.physical_arc(s.arc);
        let m = net.road_length(id);
        let (a, b) = if s.arc == id {
            (s.start, s.end)
        } else {
            (1. - s.end, 1. - s.start)
        };
        out.entry(id).or_default().push((a * m, b * m));
    }
    for spans in out.values_mut() {
        spans.sort_by(|a, b| a.0.total_cmp(&b.0));
        for (a, b) in std::mem::take(spans) {
            if let Some(last) = spans.last_mut().filter(|p| p.1 >= a) {
                last.1 = last.1.max(b);
            } else {
                spans.push((a, b));
            }
        }
    }
    out
}

fn overlap(a: &Intervals, b: &Intervals) -> f64 {
    let length = |map: &Intervals| map.values().flatten().map(|(a, b)| b - a).sum::<f64>();
    let shorter = length(a).min(length(b));
    if shorter == 0. {
        return if a == b { 1. } else { 0. };
    }
    let mut shared = 0.;
    for (id, first) in a {
        if let Some(second) = b.get(id) {
            for &(x, y) in first {
                for &(u, v) in second {
                    shared += (y.min(v) - x.max(u)).max(0.);
                }
            }
        }
    }
    (shared / shorter).min(1.)
}

/// One shortest journey per attempt, starting unrestricted, then disabling
/// one more physical piece of a previous journey. Bounded breadth-first
/// search, intentionally not exhaustive k-shortest path enumeration.
pub struct Alternatives {
    queue: VecDeque<Vec<usize>>,
    seen: HashSet<Vec<usize>>,
    accepted: Vec<Intervals>,
    pub attempted: usize,
    pub rejected: usize,
    pub budget: usize,
    pub max_overlap: f64,
}

impl Alternatives {
    pub fn new(budget: usize, max_overlap: f64) -> Self {
        Self {
            queue: VecDeque::from([vec![]]),
            seen: HashSet::new(),
            accepted: vec![],
            attempted: 0,
            rejected: 0,
            budget,
            max_overlap,
        }
    }
    pub fn exhausted(&self) -> bool {
        self.attempted >= self.budget || self.queue.is_empty()
    }
    pub fn step(
        &mut self,
        net: &Network,
        pins: &[Pin],
        h: Option<&Heuristic>,
    ) -> std::result::Result<Option<(Journey, f64)>, usize> {
        if self.exhausted() {
            return Ok(None);
        }
        let banned = self.queue.pop_front().unwrap();
        let blocked = banned
            .iter()
            .flat_map(|&id| std::iter::once(id).chain(net.opposite(id)))
            .collect::<Vec<_>>();
        self.attempted += 1;
        let path = match route(net, pins, h, &blocked) {
            Ok(p) => p,
            Err(i) if self.attempted == 1 => return Err(i),
            Err(_) => return Ok(None),
        };
        let pieces = coverage(net, &path);
        for &arc in pieces.keys() {
            if self.attempted + self.queue.len() >= self.budget {
                break;
            }
            let mut exclude = banned.clone();
            exclude.push(arc);
            exclude.sort_unstable();
            if self.seen.insert(exclude.clone()) {
                self.queue.push_back(exclude);
            }
        }
        let shared = self
            .accepted
            .iter()
            .map(|prev| overlap(prev, &pieces))
            .fold(0., f64::max);
        if shared > self.max_overlap || self.accepted.contains(&pieces) {
            self.rejected += 1;
            Ok(None)
        } else {
            self.accepted.push(pieces);
            Ok(Some((path, shared)))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        network::{
            matching::{MatchOptions, Matcher},
            ArcInput,
        },
        Space,
    };

    fn graph(nodes: &[(&str, f64, f64)], arcs: &[(&str, &str, &str, f64)]) -> Network {
        Network::build(
            nodes
                .iter()
                .map(|&(key, x, y)| (key.to_owned(), Coord { x, y })),
            arcs.iter().map(|&(from, to, key, m)| ArcInput {
                from: from.to_owned(),
                to: to.to_owned(),
                key: Some(key.to_owned()),
                cost: m / 10.,
                length_m: m,
                geom: None,
            }),
        )
        .in_space(Space::Planar)
    }

    #[test]
    fn partial_positions_keep_cost_geometry_direction_and_off_network_approach() {
        let points = &[("a", 0., 0.), ("b", 1000., 0.), ("d", 500., 500.)];
        let both = graph(
            points,
            &[("a", "b", "road/0/f", 1000.), ("b", "a", "road/0/r", 1000.)],
        );
        let snap = Snapper::for_positions(&both, None, 5.);
        let pin = |x| snap.pin(Coord { x, y: 4. }, true).unwrap();
        let a = pin(250.);
        let b = pin(750.);
        assert_eq!(a.approach_m, Some(4.));
        let trip = route(&both, &[a, b, a, pin(300.), pin(300.), pin(0.)], None, &[]).unwrap();
        assert_eq!(trip[0].cost, 50.);
        assert_eq!(trip[0].length_m, 500.);
        assert_eq!(both.leg_line(&trip[0], &a, &b).unwrap().0, vec![a.at, b.at]);
        assert_eq!(trip[1].spans[0].arc, 1);
        assert_eq!(trip[2].length_m.round(), 50.);
        assert!(trip[3].spans.is_empty());
        assert_eq!(trip[4].nodes, [0]);
        assert!(snap.pin(Coord { x: 10., y: 6. }, true).is_none());
        assert_eq!(both.arc_count(), 2);
        assert_eq!(both.node_count(), 3);
        let one = graph(points, &[("a", "b", "road/0/f", 1000.)]);
        assert_eq!(route(&one, &[a, b, a], None, &[]).unwrap_err(), 1);
        let detour = graph(
            points,
            &[
                ("a", "b", "road/0/f", 1000.),
                ("b", "d", "down", 800.),
                ("d", "a", "up", 800.),
            ],
        );
        let trip = route(&detour, &[b, a], None, &[]).unwrap();
        assert_eq!(trip[0].length_m, 2100.);
        assert_eq!(trip[0].nodes, [1, 2, 0]);
        assert_eq!(route(&detour, &[b, a], None, &[1]).unwrap_err(), 0);
    }

    #[test]
    fn intervals_compare_only_common_metres_even_in_reverse() {
        let net = graph(
            &[("a", 0., 0.), ("b", 1000., 0.)],
            &[("a", "b", "x/f", 1000.), ("b", "a", "x/r", 1000.)],
        );
        let s = Snapper::for_positions(&net, None, 5.);
        let pin = |x| s.pin(Coord { x, y: 0. }, true).unwrap();
        let pieces = |a, b| coverage(&net, &route(&net, &[pin(a), pin(b)], None, &[]).unwrap());
        assert_eq!(overlap(&pieces(0., 500.), &pieces(750., 250.)), 0.5);
        assert_eq!(overlap(&pieces(100., 100.), &pieces(100., 100.)), 1.);
    }

    #[test]
    fn alternative_search_rejects_a_spur_but_keeps_the_fork() {
        let net = graph(
            &[
                ("a", 0., 0.),
                ("b", 10., 0.),
                ("c", 100., 0.),
                ("d", 50., 40.),
                ("e", 5., 1.),
            ],
            &[
                ("a", "b", "common", 10.),
                ("b", "c", "direct", 90.),
                ("b", "d", "via", 75.),
                ("d", "c", "other", 75.),
                ("a", "e", "spur", 6.),
                ("e", "b", "return", 6.),
            ],
        );
        let a = net.junction_pin(0);
        let c = net.junction_pin(2);
        let via = net.junction_pin(3);
        let trip = route(&net, &[a, via, c], None, &[]).unwrap();
        assert_eq!(trip.iter().map(|l| l.cost).sum::<f64>(), 16.);
        let mut search = Alternatives::new(8, 0.8);
        let mut costs = vec![];
        while !search.exhausted() {
            if let Some((path, _)) = search.step(&net, &[a, c], None).unwrap() {
                costs.push(path[0].cost);
            }
        }
        assert_eq!(costs, [10., 16.]);
        assert!(search.attempted <= 8 && search.rejected >= 1);
        let mut tree = Alternatives::new(20, 1.);
        assert!(tree.step(&net, &[via, c], None).unwrap().is_some());
        assert!(tree.step(&net, &[via, c], None).unwrap().is_none() && tree.exhausted());
    }

    #[test]
    fn noisy_track_stays_on_the_legal_side_and_breaks_at_an_impossible_jump() {
        let net = graph(
            &[
                ("a", 0., 0.),
                ("b", 100., 0.),
                ("c", 100., 10.),
                ("d", 0., 10.),
            ],
            &[
                ("a", "b", "up", 100.),
                ("b", "c", "turn", 10.),
                ("c", "d", "down", 100.),
            ],
        )
        .for_matching();
        let mut matcher = Matcher::new(
            Snapper::for_positions(&net, None, 12.),
            MatchOptions {
                max_jump_m: 55.,
                ..MatchOptions::default()
            },
        )
        .unwrap();
        for (x, y) in [
            (10., 1.),
            (40., 8.),
            (75., 0.),
            (100., 4.),
            (75., 10.),
            (35., 10.),
            (100., 0.),
            (500., 0.),
        ] {
            matcher.push(Coord { x, y }, None).unwrap();
        }
        let matched = matcher.finish();
        assert_eq!(matched.observations[1].selected.arc, 0);
        assert_eq!(matched.observations[4].selected.arc, 2);
        assert_eq!(matched.gaps[0].sample, 6);
        assert_eq!(matched.gaps[1].sample, 7);
        assert!(matched.observations[6].incoming.is_none());
        let total: f64 = matched
            .observations
            .iter()
            .filter_map(|s| s.incoming.as_ref().map(|l| l.length_m))
            .sum();
        assert!((total - 165.).abs() < 1e-7);
    }

    #[test]
    fn a_folded_single_arc_keeps_both_legs_of_the_switchback() {
        let mut net = graph(
            &[("a", 0., 0.), ("b", 0., 10.)],
            &[("a", "b", "turn", 210.)],
        );
        net.arcs[0].geom = Some(
            LineString::from(vec![(0., 0.), (100., 0.), (100., 10.), (0., 10.)])
                .0
                .into_boxed_slice(),
        );
        let net = net.for_matching();
        let snapper = Snapper::for_positions(&net, None, 12.);
        assert_eq!(snapper.candidates(Coord { x: 40., y: 8. }).len(), 2);
        let mut matcher = Matcher::new(
            snapper,
            MatchOptions {
                max_jump_m: 55.,
                ..Default::default()
            },
        )
        .unwrap();
        for (x, y) in [(10., 1.), (40., 8.), (75., 0.), (100., 4.), (75., 10.)] {
            matcher.push(Coord { x, y }, None).unwrap();
        }
        let matched = matcher.finish();
        assert!(matched.gaps.is_empty());
        assert_eq!(matched.observations[1].selected.pin.at.y, 0.);
        assert_eq!(matched.observations[4].selected.pin.at.y, 10.);
    }

    #[test]
    fn swapping_two_vias_changes_reachability_without_creating_a_shortcut() {
        let net = graph(
            &[
                ("a", 0., 0.),
                ("b", 10., 0.),
                ("c", 20., 0.),
                ("d", 30., 0.),
            ],
            &[
                ("a", "b", "one", 10.),
                ("b", "c", "two", 10.),
                ("c", "d", "three", 10.),
            ],
        );
        let mut stops = [0, 1, 2, 3].map(|j| net.junction_pin(j));
        assert_eq!(route(&net, &stops, None, &[]).unwrap().len(), 3);
        stops.swap(1, 2);
        assert_eq!(route(&net, &stops, None, &[]).unwrap_err(), 1);
    }

    #[test]
    fn distinct_parallel_pieces_remain_alternatives_with_zero_overlap() {
        let net = graph(
            &[("a", 0., 0.), ("b", 100., 0.)],
            &[
                ("a", "b", "first/0/f", 100.),
                ("a", "b", "second/0/f", 100.),
                ("b", "a", "second/0/r", 100.),
                ("b", "a", "first/0/r", 100.),
            ],
        );
        let stops = [net.junction_pin(0), net.junction_pin(1)];
        let mut search = Alternatives::new(10, 0.);
        for id in [0, 1] {
            let (journey, shared) = search.step(&net, &stops, None).unwrap().unwrap();
            assert_eq!(shared, 0.);
            assert_eq!(journey[0].spans[0].arc, id);
        }
        let snap = Snapper::for_positions(&net, None, 1.);
        assert_eq!(snap.candidates(Coord { x: 50., y: 0. }).len(), 2);
    }

    #[test]
    fn stacked_roads_remain_ambiguous_and_never_become_a_junction() {
        let net = graph(
            &[
                ("a", 0., 0.),
                ("b", 100., 0.),
                ("c", 0., 0.),
                ("d", 100., 0.),
            ],
            &[("a", "b", "deck", 100.), ("c", "d", "lower", 100.)],
        )
        .for_matching();
        let mut matcher = Matcher::new(
            Snapper::for_positions(&net, None, 5.),
            MatchOptions::default(),
        )
        .unwrap();
        for x in [25., 75.] {
            matcher.push(Coord { x, y: 0. }, None).unwrap();
        }
        let result = matcher.finish();
        assert!(result.observations.iter().all(|o| o.ambiguous));
        assert!(net
            .leg(
                Position::Interior(0, 0.2),
                Position::Interior(1, 0.8),
                None,
                &[]
            )
            .is_none());
    }
}
