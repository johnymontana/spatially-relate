//! The routable-network kernel (plan §5 `network`): a petgraph built from
//! `(from, to, weight)` segment rows with junction coordinates, Dijkstra
//! and A* (haversine heuristic over `loc`), bounded Dijkstra for
//! isochrones, and nearest-node snapping. Contraction hierarchies are
//! deliberately deferred (session decision: switch on when a run requests
//! many queries).

use geo::Coord;
use petgraph::algo::{astar, dijkstra};
use petgraph::graph::{DiGraph, NodeIndex};
use petgraph::visit::EdgeRef;
use std::collections::HashMap;

use crate::measure;

/// One segment row as read back from the store: endpoint keys, weight
/// (metres or seconds), and the caller's row position for geometry
/// stitching.
#[derive(Debug, Clone)]
pub struct SegmentRow {
    pub from: String,
    pub to: String,
    pub weight: f64,
    /// The segment's own key (for path geometry stitching).
    pub key: String,
}

/// A network: nodes keyed by junction key, edges weighted.
pub struct Network {
    graph: DiGraph<String, f64>,
    by_key: HashMap<String, NodeIndex>,
    /// Junction coordinates for the A* heuristic and result geometry.
    coords: HashMap<NodeIndex, Coord<f64>>,
}

impl Network {
    /// Build from junction points and segment rows. Segments referencing
    /// unknown junctions are skipped (a windowed import's boundary
    /// segments do this); self-loops are dropped.
    pub fn build(junctions: &[(String, Coord<f64>)], segments: &[SegmentRow]) -> Self {
        let mut graph = DiGraph::<String, f64>::new();
        let mut by_key = HashMap::with_capacity(junctions.len());
        let mut coords = HashMap::with_capacity(junctions.len());
        for (key, c) in junctions {
            let idx = graph.add_node(key.clone());
            by_key.insert(key.clone(), idx);
            coords.insert(idx, *c);
        }
        for s in segments {
            let (Some(&a), Some(&b)) = (by_key.get(&s.from), by_key.get(&s.to)) else {
                continue;
            };
            if a == b || s.weight <= 0.0 || !s.weight.is_finite() {
                continue;
            }
            graph.add_edge(a, b, s.weight);
        }
        Self {
            graph,
            by_key,
            coords,
        }
    }

    pub fn node_count(&self) -> usize {
        self.graph.node_count()
    }

    pub fn edge_count(&self) -> usize {
        self.graph.edge_count()
    }

    pub fn node(&self, key: &str) -> Option<NodeIndex> {
        self.by_key.get(key).copied()
    }

    pub fn key(&self, idx: NodeIndex) -> &str {
        &self.graph[idx]
    }

    pub fn coord(&self, idx: NodeIndex) -> Option<Coord<f64>> {
        self.coords.get(&idx).copied()
    }

    /// Snap a lon/lat point to the nearest junction by haversine
    /// (brute force; junction sets are a city's worth, and snapping runs
    /// once per endpoint).
    pub fn nearest_node(&self, at: Coord<f64>) -> Option<(NodeIndex, f64)> {
        self.coords
            .iter()
            .map(|(idx, c)| (*idx, measure::haversine_m(at, *c)))
            .min_by(|a, b| a.1.total_cmp(&b.1))
    }

    /// Weighted shortest path cost and node sequence. A* when both
    /// endpoints have coordinates (the heuristic is haversine in the
    /// weight's units: metres, or seconds at `max_heuristic_speed_mps`),
    /// plain Dijkstra otherwise.
    pub fn shortest_path(
        &self,
        from: NodeIndex,
        to: NodeIndex,
        heuristic_speed_mps: Option<f64>,
    ) -> Option<(f64, Vec<NodeIndex>)> {
        match (self.coord(from), self.coord(to), heuristic_speed_mps) {
            (Some(_), Some(t), speed) => {
                let speed = speed.unwrap_or(f64::INFINITY);
                let coords = &self.coords;
                astar(
                    &self.graph,
                    from,
                    |n| n == to,
                    |e| *e.weight(),
                    |n| {
                        coords
                            .get(&n)
                            .map(|c| {
                                let d = measure::haversine_m(*c, t);
                                if speed.is_finite() {
                                    d / speed
                                } else {
                                    d
                                }
                            })
                            .unwrap_or(0.0)
                    },
                )
            }
            _ => {
                let costs = dijkstra(&self.graph, from, Some(to), |e| *e.weight());
                costs.get(&to).map(|c| (*c, Vec::new()))
            }
        }
    }

    /// Bounded Dijkstra for isochrones: every node reachable within
    /// `limit` of the origin, as (node, cost) pairs sorted by cost.
    pub fn reachable_within(&self, from: NodeIndex, limit: f64) -> Vec<(NodeIndex, f64)> {
        let costs = dijkstra(&self.graph, from, None, |e| *e.weight());
        let mut out: Vec<(NodeIndex, f64)> =
            costs.into_iter().filter(|(_, c)| *c <= limit).collect();
        out.sort_by(|a, b| a.1.total_cmp(&b.1));
        out
    }

    /// Multi-source nearest: for every node, the nearest of `sources` and
    /// the cost to it (labelled per-source Dijkstra, merged). M2 scale is
    /// a city's junctions × dozens of facilities; a super-source with
    /// parent tracking is the scale answer if this shows up in profiles.
    pub fn nearest_sources(&self, sources: &[NodeIndex]) -> HashMap<NodeIndex, (NodeIndex, f64)> {
        let mut best: HashMap<NodeIndex, (NodeIndex, f64)> = HashMap::new();
        for &s in sources {
            for (idx, cost) in dijkstra(&self.graph, s, None, |e| *e.weight()) {
                let better = match best.get(&idx) {
                    None => true,
                    Some((_, c)) => cost < *c,
                };
                if better {
                    best.insert(idx, (s, cost));
                }
            }
        }
        best
    }

    /// Edges out of a node, as (to, weight) — for path reconstruction and
    /// geometry stitching.
    pub fn edges_from(&self, idx: NodeIndex) -> Vec<(NodeIndex, f64)> {
        self.graph
            .edges(idx)
            .map(|e| (e.target(), *e.weight()))
            .collect()
    }

    /// The underlying petgraph (for the algorithms `geo-route` runs
    /// directly, e.g. per-source Dijkstra in matrix mode).
    pub fn graph(&self) -> &DiGraph<String, f64> {
        &self.graph
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A tiny grid: (0,0)-(1,0)-(2,0) with a slow detour via (1,1).
    fn grid() -> (Vec<(String, Coord<f64>)>, Vec<SegmentRow>) {
        let j = |name: &str, x: f64, y: f64| (name.to_string(), Coord { x, y });
        let junctions = vec![
            j("a", 0.0, 0.0),
            j("b", 1.0, 0.0),
            j("c", 2.0, 0.0),
            j("d", 1.0, 1.0),
        ];
        let s = |f: &str, t: &str, w: f64| SegmentRow {
            from: f.into(),
            to: t.into(),
            weight: w,
            key: format!("{f}-{t}"),
        };
        let segments = vec![
            s("a", "b", 100.0),
            s("b", "a", 100.0),
            s("b", "c", 100.0),
            s("c", "b", 100.0),
            s("a", "d", 1000.0),
            s("d", "c", 1000.0),
        ];
        (junctions, segments)
    }

    #[test]
    fn shortest_path_prefers_the_direct_route() {
        let (j, s) = grid();
        let net = Network::build(&j, &s);
        let (a, c) = (net.node("a").unwrap(), net.node("c").unwrap());
        let (cost, path) = net.shortest_path(a, c, None).unwrap();
        assert_eq!(cost, 200.0);
        assert_eq!(path.len(), 3, "a→b→c");
        assert_eq!(net.key(path[0]), "a");
        assert_eq!(net.key(path[2]), "c");
    }

    #[test]
    fn unreachable_is_none() {
        let (j, mut s) = grid();
        s.retain(|r| r.from == "a" && r.to == "b"); // only a→b survives
        let net = Network::build(&j, &s);
        let (a, c) = (net.node("a").unwrap(), net.node("c").unwrap());
        assert!(net.shortest_path(a, c, None).is_none());
    }

    #[test]
    fn isochrone_bands() {
        let (j, s) = grid();
        let net = Network::build(&j, &s);
        let a = net.node("a").unwrap();
        let near = net.reachable_within(a, 100.0);
        assert_eq!(near.len(), 2, "a and b");
        let far = net.reachable_within(a, 1000.0);
        assert_eq!(far.len(), 4, "the whole grid, nested");
    }

    #[test]
    fn nearest_facility() {
        let (j, s) = grid();
        let net = Network::build(&j, &s);
        let (a, c) = (net.node("a").unwrap(), net.node("c").unwrap());
        let best = net.nearest_sources(&[a, c]);
        let b = net.node("b").unwrap();
        // b is 100 m from both; either source wins.
        let (_, cost) = best[&b];
        assert_eq!(cost, 100.0);
        let d = net.node("d").unwrap();
        assert_eq!(best[&d].1, 1000.0);
    }

    #[test]
    fn snapping() {
        let (j, s) = grid();
        let net = Network::build(&j, &s);
        let (idx, d) = net.nearest_node(Coord { x: 0.9, y: 0.05 }).unwrap();
        assert_eq!(net.key(idx), "b");
        assert!(d > 5_000.0 && d < 20_000.0, "{d}");
    }
}
