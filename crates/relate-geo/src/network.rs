//! The routable-network kernel: a directed graph of junctions and arcs
//! (one arc per direction of travel, `docs/conventions.md` "Network"),
//! with the searches `geo-route` runs over it:
//!
//! - [`Network::shortest_path`]: Dijkstra, or A* under a heuristic that
//!   is admissible by construction ([`Network::heuristic`]);
//! - [`Network::reachable_within`]: bounded Dijkstra for isochrones;
//! - [`Network::nearest_targets`]: the k nearest of a set of targets
//!   *from* every node, searched on the reversed graph, so the cost is
//!   node → target (the direction a `NEAREST_FACILITY` edge is written);
//! - [`Network::components`]: weakly connected components, so snapping
//!   can avoid islands;
//! - [`Snapper`]: a point to the nearest place on an arc's geometry.
//!
//! Arc costs are whatever the caller chose (metres, seconds, a custom
//! property); the kernel only requires them positive and finite. Paths
//! come back as node *and* arc sequences, so the caller can stitch the
//! arcs' own geometries rather than draw straight lines between
//! junctions.

pub mod matching;
pub mod positions;
pub mod turns;

use geo::Coord;
use std::cmp::Ordering;
use std::collections::{BinaryHeap, HashMap, HashSet};

use crate::index::{PointIndex, SpatialIndex};
#[cfg(test)]
use crate::measure;
use crate::simplify::LocalFrame;
use crate::space::Space;

/// One arc as read from the store.
#[derive(Debug, Clone)]
pub struct ArcInput {
    pub from: String,
    pub to: String,
    /// The arc's own key, when it has one (reported on snaps).
    pub key: Option<String>,
    /// The cost of travelling it, in the run's unit.
    pub cost: f64,
    /// Its length in metres (`NaN` when the source has none).
    pub length_m: f64,
    /// Its line in the direction of travel, when stored.
    pub geom: Option<Vec<Coord<f64>>>,
}

/// One arc of the built network.
#[derive(Debug, Clone)]
pub struct Arc {
    pub from: usize,
    pub to: usize,
    pub key: Option<Box<str>>,
    pub cost: f64,
    pub length_m: f64,
    geom: Option<Box<[Coord<f64>]>>,
}

/// A shortest path: its cost, the nodes it visits and the arcs it takes
/// (`arcs.len() == nodes.len() - 1`).
#[derive(Debug, Clone, PartialEq)]
pub struct Path {
    pub cost: f64,
    pub nodes: Vec<usize>,
    pub arcs: Vec<usize>,
}

/// A lower bound on the cost between two nodes, for A*.
///
/// `h(n) = max(0, scale × haversine(n, target) − slack)`. `scale`
/// converts metres to cost units with the 0.995 factor that keeps the
/// spherical distance under the ellipsoidal one almost everywhere;
/// `slack` is the sum, over every arc of the network, of how far that
/// arc's cost falls short of `scale × haversine(from, to)`. A simple
/// path uses each arc at most once, so its cost is at least
/// `scale × Σ haversine(arc) − slack ≥ scale × haversine(n, target) −
/// slack` by the triangle inequality: the bound holds for *any* data,
/// including arcs whose stored length is shorter than the straight line
/// between their rounded endpoints. On honest data the slack is a few
/// metres and the heuristic is nearly as sharp as plain haversine; on
/// data whose weights are not distances it grows until the search is
/// Dijkstra.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Heuristic {
    scale: f64,
    slack: f64,
}

impl Heuristic {
    /// The slack in cost units (0 on data that never undercuts the
    /// straight line).
    pub fn slack(&self) -> f64 {
        self.slack
    }
}

/// The share of the haversine distance used as a lower bound on the
/// geodesic one.
pub const HAVERSINE_LOWER_BOUND: f64 = 0.995;

/// The weakly connected components of a network.
#[derive(Debug, Clone)]
pub struct Components {
    /// Component id per node.
    pub id: Vec<u32>,
    /// Node count per component.
    pub sizes: Vec<usize>,
    /// The id of the largest component (ties: the one holding the
    /// lowest-numbered node).
    pub largest: u32,
}

impl Components {
    pub fn count(&self) -> usize {
        self.sizes.len()
    }

    /// Whether `node` is in the largest component.
    pub fn in_largest(&self, node: usize) -> bool {
        self.id[node] == self.largest
    }
}

#[derive(PartialEq)]
struct Entry {
    /// The priority (cost so far plus the heuristic).
    f: f64,
    /// The cost so far.
    g: f64,
    node: u32,
    /// A label carried through the search (the target index in
    /// [`Network::nearest_targets`]).
    tag: u32,
}

impl Eq for Entry {}

impl Ord for Entry {
    /// Reversed, so `BinaryHeap` pops the smallest `f`; ties broken by
    /// node and tag so every run takes the same path.
    fn cmp(&self, other: &Self) -> Ordering {
        other
            .f
            .total_cmp(&self.f)
            .then_with(|| other.node.cmp(&self.node))
            .then_with(|| other.tag.cmp(&self.tag))
    }
}

impl PartialOrd for Entry {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

const NO_ARC: u32 = u32::MAX;

/// A network: junctions keyed by their store key, arcs weighted.
pub struct Network {
    turns: Option<Box<turns::Policy>>,
    keys: Vec<String>,
    coords: Vec<Coord<f64>>,
    by_key: HashMap<String, u32>,
    arcs: Vec<Arc>,
    /// Arc ids leaving each node.
    out: Vec<Vec<u32>>,
    /// Arc ids entering each node.
    inc: Vec<Vec<u32>>,
    dropped: usize,
    /// What the junctions' coordinates are: degrees, or a frame's metres.
    space: Space,
}

impl Network {
    /// Build from junctions and arcs. An arc is dropped (and counted in
    /// [`Self::dropped_arcs`]) when an endpoint is unknown (a windowed
    /// import's boundary), when it is a self-loop, or when its cost is
    /// not a positive finite number. A junction key seen twice keeps its
    /// first position.
    pub fn build(
        junctions: impl IntoIterator<Item = (String, Coord<f64>)>,
        arcs: impl IntoIterator<Item = ArcInput>,
    ) -> Self {
        let mut keys = Vec::new();
        let mut coords = Vec::new();
        let mut by_key: HashMap<String, u32> = HashMap::new();
        for (key, c) in junctions {
            if by_key.contains_key(&key) {
                continue;
            }
            by_key.insert(key.clone(), keys.len() as u32);
            keys.push(key);
            coords.push(c);
        }
        let mut net = Self {
            turns: None,
            out: vec![Vec::new(); keys.len()],
            inc: vec![Vec::new(); keys.len()],
            keys,
            coords,
            by_key,
            arcs: Vec::new(),
            dropped: 0,
            space: Space::Geographic,
        };
        for a in arcs {
            let (Some(&from), Some(&to)) = (net.by_key.get(&a.from), net.by_key.get(&a.to)) else {
                net.dropped += 1;
                continue;
            };
            if from == to || !a.cost.is_finite() || a.cost <= 0.0 {
                net.dropped += 1;
                continue;
            }
            let id = net.arcs.len() as u32;
            net.out[from as usize].push(id);
            net.inc[to as usize].push(id);
            net.arcs.push(Arc {
                from: from as usize,
                to: to as usize,
                key: a.key.map(String::into_boxed_str),
                cost: a.cost,
                length_m: a.length_m,
                geom: a.geom.filter(|g| g.len() >= 2).map(Vec::into_boxed_slice),
            });
        }
        net
    }

    /// Say the junctions' coordinates are in `space` (a network read from
    /// a local frame is planar): the A* bound and snapping measure in it.
    pub fn in_space(mut self, space: Space) -> Self {
        self.space = space;
        self
    }

    /// The space the junctions' coordinates are in.
    pub fn space(&self) -> Space {
        self.space
    }

    pub fn node_count(&self) -> usize {
        self.keys.len()
    }

    pub fn arc_count(&self) -> usize {
        self.arcs.len()
    }

    /// Arcs refused by [`Self::build`].
    pub fn dropped_arcs(&self) -> usize {
        self.dropped
    }

    pub fn node(&self, key: &str) -> Option<usize> {
        self.by_key.get(key).map(|i| *i as usize)
    }

    pub fn key(&self, node: usize) -> &str {
        &self.keys[node]
    }

    pub fn coord(&self, node: usize) -> Coord<f64> {
        self.coords[node]
    }

    pub fn arc(&self, arc: usize) -> &Arc {
        &self.arcs[arc]
    }

    /// The arc's line in the direction of travel: its stored geometry
    /// (turned round if it was stored against the direction of travel),
    /// or the straight line between its junctions when it has none.
    pub fn arc_line(&self, arc: usize) -> Vec<Coord<f64>> {
        let a = &self.arcs[arc];
        let (from, to) = (self.coords[a.from], self.coords[a.to]);
        match &a.geom {
            Some(g) => {
                let d2 = |p: Coord<f64>, q: Coord<f64>| (p.x - q.x).powi(2) + (p.y - q.y).powi(2);
                let (first, last) = (g[0], g[g.len() - 1]);
                let forward = d2(first, from) + d2(last, to);
                let backward = d2(first, to) + d2(last, from);
                if backward < forward {
                    g.iter().rev().copied().collect()
                } else {
                    g.to_vec()
                }
            }
            None => vec![from, to],
        }
    }

    /// The A* lower bound for costs that are `metres_per_cost_unit`
    /// metres per unit at best: `1.0` when costs are metres, the fastest
    /// speed in m/s when costs are seconds. See [`Heuristic`].
    pub fn heuristic(&self, metres_per_cost_unit: f64) -> Heuristic {
        let scale = self.space.fast_lower_bound() / metres_per_cost_unit;
        let mut slack = 0.0;
        for a in &self.arcs {
            let bound = scale
                * self
                    .space
                    .fast_distance_m(self.coords[a.from], self.coords[a.to]);
            if bound > a.cost {
                slack += bound - a.cost;
            }
        }
        // Room for the rounding in the sum itself.
        Heuristic {
            scale,
            slack: slack * (1.0 + 1e-9),
        }
    }

    /// The cheapest path from `from` to `to`: A* under `heuristic`, plain
    /// Dijkstra without one. `None` when `to` cannot be reached.
    pub fn shortest_path(
        &self,
        from: usize,
        to: usize,
        heuristic: Option<&Heuristic>,
    ) -> Option<Path> {
        self.search(from, to, heuristic, None, &[])
    }

    /// [`Self::shortest_path`], and the search behind it: every node the
    /// search expanded, in the order it expanded them (the origin first).
    /// With a heuristic that is the cone A* looks down; without one it is
    /// Dijkstra's disc. A node is listed once, at its first expansion.
    pub fn shortest_path_explored(
        &self,
        from: usize,
        to: usize,
        heuristic: Option<&Heuristic>,
    ) -> (Option<Path>, Vec<usize>) {
        let mut explored = Vec::new();
        let path = self.search(from, to, heuristic, Some(&mut explored), &[]);
        (path, explored)
    }

    /// A copy of the network without the arcs `closed` picks: a what-if
    /// closure. Junctions keep their indexes, so the two networks'
    /// components and reach can be compared node for node.
    pub fn without_arcs(&self, closed: impl Fn(&Arc) -> bool) -> Network {
        let mut net = Network {
            turns: self.turns.clone(),
            keys: self.keys.clone(),
            coords: self.coords.clone(),
            by_key: self.by_key.clone(),
            arcs: Vec::with_capacity(self.arcs.len()),
            out: vec![Vec::new(); self.keys.len()],
            inc: vec![Vec::new(); self.keys.len()],
            dropped: self.dropped,
            space: self.space,
        };
        for a in &self.arcs {
            if closed(a) {
                continue;
            }
            let id = net.arcs.len() as u32;
            net.out[a.from].push(id);
            net.inc[a.to].push(id);
            net.arcs.push(a.clone());
        }
        net
    }

    fn search(
        &self,
        from: usize,
        to: usize,
        heuristic: Option<&Heuristic>,
        mut explored: Option<&mut Vec<usize>>,
        blocked: &[usize],
    ) -> Option<Path> {
        let target = self.coords[to];
        let h = |n: u32| match heuristic {
            Some(h) => (h.scale * self.space.fast_distance_m(self.coords[n as usize], target)
                - h.slack)
                .max(0.0),
            None => 0.0,
        };
        let mut dist = vec![f64::INFINITY; self.keys.len()];
        let mut pred = vec![NO_ARC; self.keys.len()];
        let mut heap = BinaryHeap::new();
        dist[from] = 0.0;
        heap.push(Entry {
            f: h(from as u32),
            g: 0.0,
            node: from as u32,
            tag: 0,
        });
        let mut found = false;
        // Only kept when the caller wants the explored set.
        let mut expanded = vec![
            false;
            if explored.is_some() {
                self.keys.len()
            } else {
                0
            }
        ];
        // No closed set: a node is expanded again whenever a cheaper way
        // to it turns up, which is what makes a heuristic that is only
        // admissible (not consistent) safe.
        while let Some(e) = heap.pop() {
            let n = e.node as usize;
            if e.g > dist[n] {
                continue;
            }
            if let Some(seen) = explored.as_deref_mut() {
                if !expanded[n] {
                    expanded[n] = true;
                    seen.push(n);
                }
            }
            if n == to {
                found = true;
                break;
            }
            for &id in &self.out[n] {
                if blocked.contains(&(id as usize)) {
                    continue;
                }
                let a = &self.arcs[id as usize];
                let g = e.g + a.cost;
                if g < dist[a.to] {
                    dist[a.to] = g;
                    pred[a.to] = id;
                    heap.push(Entry {
                        f: g + h(a.to as u32),
                        g,
                        node: a.to as u32,
                        tag: 0,
                    });
                }
            }
        }
        if !found {
            return None;
        }
        let mut nodes = vec![to];
        let mut arcs = Vec::new();
        let mut at = to;
        while at != from {
            let id = pred[at];
            arcs.push(id as usize);
            at = self.arcs[id as usize].from;
            nodes.push(at);
        }
        nodes.reverse();
        arcs.reverse();
        Some(Path {
            cost: dist[to],
            nodes,
            arcs,
        })
    }

    /// Every node reachable from `from` at a cost of at most `limit`, as
    /// `(node, cost)` in ascending cost (the origin first, at 0).
    pub fn reachable_within(&self, from: usize, limit: f64) -> Vec<(usize, f64)> {
        let mut out = vec![];
        self.walk_within(from, limit, |n, g, _| {
            out.push((n, g));
            true
        });
        out
    }

    // The sparse search backs both isochrones and short matching transitions.
    // Visit a settled node with its cost and incoming arc, stopping on false.
    fn walk_within(
        &self,
        from: usize,
        limit: f64,
        mut visit: impl FnMut(usize, f64, usize) -> bool,
    ) {
        let mut dist: HashMap<u32, f64> = HashMap::new();
        let mut heap = BinaryHeap::new();
        dist.insert(from as u32, 0.0);
        heap.push(Entry {
            f: 0.0,
            g: 0.0,
            node: from as u32,
            tag: NO_ARC,
        });
        while let Some(e) = heap.pop() {
            if e.g > limit {
                break;
            }
            if dist.get(&e.node).is_some_and(|d| e.g > *d) {
                continue;
            }
            if !visit(e.node as usize, e.g, e.tag as usize) {
                break;
            }
            for &id in &self.out[e.node as usize] {
                let a = &self.arcs[id as usize];
                let g = e.g + a.cost;
                if g > limit {
                    continue;
                }
                let to = a.to as u32;
                if dist.get(&to).is_none_or(|d| g < *d) {
                    dist.insert(to, g);
                    heap.push(Entry {
                        f: g,
                        g,
                        node: to,
                        tag: id,
                    });
                }
            }
        }
    }

    /// For every node, the `k` cheapest of `targets` to travel *to* from
    /// that node, as `(index into targets, cost)` in ascending cost. One
    /// labelled search over the reversed graph from all the targets at
    /// once, so the cost of node → target follows the arcs' direction of
    /// travel (a one-way street counts one way). Several targets may sit
    /// on the same node; each is its own entry.
    pub fn nearest_targets(&self, targets: &[usize], k: usize) -> Vec<Vec<(usize, f64)>> {
        let mut labels: Vec<Vec<(usize, f64)>> = vec![Vec::new(); self.keys.len()];
        if k == 0 {
            return labels;
        }
        let mut heap = BinaryHeap::new();
        for (t, &node) in targets.iter().enumerate() {
            heap.push(Entry {
                f: 0.0,
                g: 0.0,
                node: node as u32,
                tag: t as u32,
            });
        }
        while let Some(e) = heap.pop() {
            let n = e.node as usize;
            let t = e.tag as usize;
            if labels[n].len() >= k || labels[n].iter().any(|(seen, _)| *seen == t) {
                continue;
            }
            labels[n].push((t, e.g));
            for &id in &self.inc[n] {
                let a = &self.arcs[id as usize];
                let from = &labels[a.from];
                if from.len() >= k || from.iter().any(|(seen, _)| *seen == t) {
                    continue;
                }
                let g = e.g + a.cost;
                heap.push(Entry {
                    f: g,
                    g,
                    node: a.from as u32,
                    tag: e.tag,
                });
            }
        }
        labels
    }

    /// The weakly connected components (arcs taken as undirected). A
    /// junction no arc touches is a component of its own.
    pub fn components(&self) -> Components {
        let n = self.keys.len();
        let mut parent: Vec<u32> = (0..n as u32).collect();
        fn find(parent: &mut [u32], mut x: u32) -> u32 {
            while parent[x as usize] != x {
                parent[x as usize] = parent[parent[x as usize] as usize];
                x = parent[x as usize];
            }
            x
        }
        for a in &self.arcs {
            let (ra, rb) = (
                find(&mut parent, a.from as u32),
                find(&mut parent, a.to as u32),
            );
            if ra != rb {
                // The lower root wins, so ids follow the lowest node.
                let (lo, hi) = if ra < rb { (ra, rb) } else { (rb, ra) };
                parent[hi as usize] = lo;
            }
        }
        let mut id = vec![0u32; n];
        let mut sizes: Vec<usize> = Vec::new();
        let mut of_root: HashMap<u32, u32> = HashMap::new();
        for node in 0..n as u32 {
            let root = find(&mut parent, node);
            let next = sizes.len() as u32;
            let c = *of_root.entry(root).or_insert(next);
            if c == next {
                sizes.push(0);
            }
            sizes[c as usize] += 1;
            id[node as usize] = c;
        }
        let mut largest = 0u32;
        for (c, size) in sizes.iter().enumerate() {
            if *size > sizes[largest as usize] {
                largest = c as u32;
            }
        }
        Components { id, sizes, largest }
    }

    /// A path's line: its arcs' geometries stitched in order (straight
    /// junction-to-junction lines for arcs without one). A path of one
    /// node is that node's point.
    pub fn path_line(&self, path: &Path) -> Vec<Coord<f64>> {
        let mut line: Vec<Coord<f64>> = Vec::new();
        if path.arcs.is_empty() {
            line.extend(path.nodes.first().map(|n| self.coords[*n]));
            return line;
        }
        for &arc in &path.arcs {
            for c in self.arc_line(arc) {
                // Consecutive arcs share their junction; keep one copy
                // (junction and line ends are both rounded to 7 places).
                let same = line
                    .last()
                    .is_some_and(|l| (l.x - c.x).abs() < 1e-7 && (l.y - c.y).abs() < 1e-7);
                if !same {
                    line.push(c);
                }
            }
        }
        line
    }

    /// The summed `lengthM` of a path's arcs (`NaN` when an arc has no
    /// length).
    pub fn path_length_m(&self, path: &Path) -> f64 {
        path.arcs.iter().map(|a| self.arcs[*a].length_m).sum()
    }
}

/// The index of the smallest band that contains `cost` (`sorted_bands`
/// ascending), or `None` when it is beyond the largest.
pub fn band_of(cost: f64, sorted_bands: &[f64]) -> Option<usize> {
    sorted_bands.iter().position(|b| cost <= *b)
}

/// Where a point meets the network.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Snap {
    /// The junction the point attaches to: the nearer end of the arc.
    pub node: usize,
    /// The arc whose geometry is nearest.
    pub arc: usize,
    /// Metres from the point to the nearest place on that arc.
    pub offset_m: f64,
    /// Metres along the arc from that place to `node`.
    pub along_m: f64,
    /// The nearest place on the arc.
    pub at: Coord<f64>,
}

/// Snaps points to the nearest place on an arc's geometry, within a
/// maximum distance, over the arcs of the allowed part of a network.
pub struct Snapper<'a> {
    net: &'a Network,
    /// The indexed arcs (one of each opposing pair).
    arcs: Vec<u32>,
    boxes: SpatialIndex,
    /// The allowed junctions that have an arc, for a quick radius bound.
    nodes: PointIndex,
    max_snap_m: f64,
}

impl<'a> Snapper<'a> {
    /// Index the arcs whose junctions `allowed` admits (`None`: all).
    /// Points farther than `max_snap_m` from every indexed arc do not
    /// snap.
    pub fn new(net: &'a Network, allowed: Option<&dyn Fn(usize) -> bool>, max_snap_m: f64) -> Self {
        Self::index(net, allowed, max_snap_m, false)
    }

    /// For directed positions, keep distinct parallel roads even when
    /// they join the same junctions and have the same stored length.
    pub fn for_positions(
        net: &'a Network,
        allowed: Option<&dyn Fn(usize) -> bool>,
        max_snap_m: f64,
    ) -> Self {
        Self::index(net, allowed, max_snap_m, true)
    }

    fn index(
        net: &'a Network,
        allowed: Option<&dyn Fn(usize) -> bool>,
        max_snap_m: f64,
        exact: bool,
    ) -> Self {
        let ok = |n: usize| allowed.is_none_or(|f| f(n));
        let mut arcs = Vec::new();
        let mut rects = Vec::new();
        let mut used = vec![false; net.node_count()];
        // The two directions of a street share one line; index it once.
        let mut seen = HashSet::new();
        for (id, a) in net.arcs.iter().enumerate() {
            if !ok(a.from) || !ok(a.to) {
                continue;
            }
            used[a.from] = true;
            used[a.to] = true;
            if exact {
                if net.physical_arc(id) != id {
                    continue;
                }
            } else if !seen.insert((a.from.min(a.to), a.from.max(a.to), a.length_m.to_bits())) {
                continue;
            }
            let line = net.arc_line(id);
            let (mut min, mut max) = (line[0], line[0]);
            for c in &line {
                min.x = min.x.min(c.x);
                min.y = min.y.min(c.y);
                max.x = max.x.max(c.x);
                max.y = max.y.max(c.y);
            }
            rects.push(geo::Geometry::Rect(geo::Rect::new(min, max)));
            arcs.push(id as u32);
        }
        let points: Vec<Coord<f64>> = (0..net.node_count())
            .map(|n| {
                if used[n] {
                    net.coords[n]
                } else {
                    // Not a snap target: `PointIndex` skips non-finite points.
                    Coord {
                        x: f64::NAN,
                        y: f64::NAN,
                    }
                }
            })
            .collect();
        Self {
            net,
            arcs,
            boxes: SpatialIndex::bulk_load(&rects),
            nodes: PointIndex::bulk_load(&points),
            max_snap_m,
        }
    }

    /// Whether there is anything to snap to.
    pub fn is_empty(&self) -> bool {
        self.arcs.is_empty()
    }

    pub fn max_snap_m(&self) -> f64 {
        self.max_snap_m
    }

    /// Snap `at`, or `None` when no indexed arc is within the maximum
    /// distance.
    pub fn snap(&self, at: Coord<f64>) -> Option<Snap> {
        if !at.x.is_finite() || !at.y.is_finite() || self.arcs.is_empty() {
            return None;
        }
        let space = self.net.space;
        // The nearest junction bounds the search: the nearest place on an
        // arc is never farther than the nearest arc end. (The point index
        // ranks by geodesic distance, so a local frame searches the whole
        // snap radius instead.)
        let mut radius = self.max_snap_m;
        if space == Space::Geographic {
            if let Some((_, d)) = self.nodes.nearest(at, 1, |_| false).first() {
                radius = radius.min(*d * 1.01 + 0.5);
            }
        }
        let here = geo::Rect::new(at, at);
        let (w, s, e, n) = space.expand_rect_m(&here, radius);
        // Work in metres around the point: a tangent plane on the globe,
        // a plain shift in a local frame (which is metres already).
        let frame = LocalFrame::at(at.x, at.y);
        let forward = |c: Coord<f64>| match space {
            Space::Geographic => frame.forward(c),
            Space::Planar => Coord {
                x: c.x - at.x,
                y: c.y - at.y,
            },
        };
        let slots: Vec<usize> = match space {
            Space::Geographic => self.boxes.candidates_wrapping(w, s, e, n),
            Space::Planar => self
                .boxes
                .candidates(&geo::Rect::new(Coord { x: w, y: s }, Coord { x: e, y: n }))
                .collect(),
        };
        // (planar distance, arc, fraction along, nearest planar point)
        let mut best: Option<(f64, usize, f64, Coord<f64>)> = None;
        for slot in slots {
            let arc = self.arcs[slot] as usize;
            let line: Vec<Coord<f64>> = self.net.arc_line(arc).into_iter().map(forward).collect();
            let (d, fraction, p) = nearest_on_line(&line);
            let better = match &best {
                None => true,
                Some((bd, barc, ..)) => d < *bd || (d == *bd && arc < *barc),
            };
            if better {
                best = Some((d, arc, fraction, p));
            }
        }
        let (_, arc, fraction, p) = best?;
        let snapped = match space {
            Space::Geographic => frame.inverse(p),
            Space::Planar => Coord {
                x: p.x + at.x,
                y: p.y + at.y,
            },
        };
        let offset_m = space.distance_m(at, snapped);
        if offset_m > self.max_snap_m {
            return None;
        }
        let a = &self.net.arcs[arc];
        let length = if a.length_m.is_finite() && a.length_m > 0.0 {
            a.length_m
        } else {
            space.fast_distance_m(self.net.coords[a.from], self.net.coords[a.to])
        };
        let (node, along_m) = if fraction <= 0.5 {
            (a.from, fraction * length)
        } else {
            (a.to, (1.0 - fraction) * length)
        };
        Some(Snap {
            node,
            arc,
            offset_m,
            along_m,
            at: snapped,
        })
    }
}

/// The place on a planar polyline nearest the origin: its distance, how
/// far along the line it is (0 to 1 by length), and the place itself.
fn nearest_on_line(line: &[Coord<f64>]) -> (f64, f64, Coord<f64>) {
    let mut best = (f64::INFINITY, 0.0, line[0]);
    let mut walked = 0.0;
    for w in line.windows(2) {
        let (a, b) = (w[0], w[1]);
        let (dx, dy) = (b.x - a.x, b.y - a.y);
        let len2 = dx * dx + dy * dy;
        let len = len2.sqrt();
        let t = if len2 > 0.0 {
            (-(a.x * dx + a.y * dy) / len2).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let p = Coord {
            x: a.x + t * dx,
            y: a.y + t * dy,
        };
        let d = (p.x * p.x + p.y * p.y).sqrt();
        if d < best.0 {
            best = (d, walked + t * len, p);
        }
        walked += len;
    }
    let fraction = if walked > 0.0 { best.1 / walked } else { 0.0 };
    (best.0, fraction, best.2)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn j(name: &str, x: f64, y: f64) -> (String, Coord<f64>) {
        (name.to_string(), Coord { x, y })
    }

    fn arc(from: &str, to: &str, cost: f64) -> ArcInput {
        ArcInput {
            from: from.into(),
            to: to.into(),
            key: Some(format!("{from}-{to}")),
            cost,
            length_m: cost,
            geom: None,
        }
    }

    /// (0,0)-(1,0)-(2,0) with a slow detour via (1,1).
    fn grid() -> Network {
        Network::build(
            vec![
                j("a", 0.0, 0.0),
                j("b", 1.0, 0.0),
                j("c", 2.0, 0.0),
                j("d", 1.0, 1.0),
            ],
            vec![
                arc("a", "b", 100.0),
                arc("b", "a", 100.0),
                arc("b", "c", 100.0),
                arc("c", "b", 100.0),
                arc("a", "d", 1000.0),
                arc("d", "c", 1000.0),
            ],
        )
    }

    fn keys(net: &Network, nodes: &[usize]) -> Vec<String> {
        nodes.iter().map(|n| net.key(*n).to_string()).collect()
    }

    #[test]
    fn shortest_path_prefers_the_direct_route() {
        let net = grid();
        let (a, c) = (net.node("a").unwrap(), net.node("c").unwrap());
        let path = net.shortest_path(a, c, None).unwrap();
        assert_eq!(path.cost, 200.0);
        assert_eq!(keys(&net, &path.nodes), ["a", "b", "c"]);
        assert_eq!(path.arcs.len(), 2);
        assert_eq!(net.arc(path.arcs[0]).key.as_deref(), Some("a-b"));
        assert_eq!(net.path_length_m(&path), 200.0);
        // A path to itself is one node, no arcs, cost 0.
        let stay = net.shortest_path(a, a, None).unwrap();
        assert_eq!((stay.cost, stay.nodes.len(), stay.arcs.len()), (0.0, 1, 0));
    }

    /// The search behind a path: what it expanded, in order. A closure
    /// takes arcs out without renumbering the junctions.
    #[test]
    fn a_search_reports_what_it_expanded_and_a_closure_reroutes() {
        let net = grid();
        let (a, b, c, d) = (
            net.node("a").unwrap(),
            net.node("b").unwrap(),
            net.node("c").unwrap(),
            net.node("d").unwrap(),
        );
        let (path, explored) = net.shortest_path_explored(a, c, None);
        assert_eq!(path.unwrap().cost, 200.0);
        // Dijkstra settles a (0), b (100), then c (200): d, at 1000, never.
        assert_eq!(keys(&net, &explored), ["a", "b", "c"]);
        assert!(!explored.contains(&d));
        // The plain search is the same path.
        assert_eq!(net.shortest_path(a, c, None).unwrap().cost, 200.0);

        // Close the street between b and c, both ways.
        let closed = net
            .without_arcs(|arc| (arc.from == b && arc.to == c) || (arc.from == c && arc.to == b));
        assert_eq!(closed.arc_count(), net.arc_count() - 2);
        assert_eq!(closed.node_count(), net.node_count());
        assert_eq!(closed.node("c"), Some(c), "junctions keep their indexes");
        let (detour, explored) = closed.shortest_path_explored(a, c, None);
        let detour = detour.unwrap();
        assert_eq!(detour.cost, 2000.0);
        assert_eq!(keys(&closed, &detour.nodes), ["a", "d", "c"]);
        assert_eq!(explored.len(), 4, "every junction, on the way round");
        // The original is untouched.
        assert_eq!(net.shortest_path(a, c, None).unwrap().cost, 200.0);
        // Closing the detour too cuts c off: no path, and it is alone.
        let cut = closed.without_arcs(|arc| arc.to == c);
        assert!(cut.shortest_path(a, c, None).is_none());
        assert!(!cut.components().in_largest(c));
    }

    #[test]
    fn unreachable_is_none() {
        let net = Network::build(
            vec![j("a", 0.0, 0.0), j("b", 1.0, 0.0), j("c", 2.0, 0.0)],
            vec![arc("a", "b", 100.0)],
        );
        let (a, c) = (net.node("a").unwrap(), net.node("c").unwrap());
        assert!(net.shortest_path(a, c, None).is_none());
        // Direction matters: b cannot get back to a.
        assert!(net.shortest_path(net.node("b").unwrap(), a, None).is_none());
    }

    #[test]
    fn bad_arcs_are_dropped_and_counted() {
        let net = Network::build(
            vec![j("a", 0.0, 0.0), j("b", 1.0, 0.0)],
            vec![
                arc("a", "b", 100.0),
                arc("a", "nowhere", 1.0),
                arc("a", "a", 1.0),
                arc("a", "b", 0.0),
                arc("a", "b", f64::NAN),
                arc("b", "a", -3.0),
            ],
        );
        assert_eq!(net.arc_count(), 1);
        assert_eq!(net.dropped_arcs(), 5);
    }

    #[test]
    fn reachable_is_bounded_and_ordered() {
        let net = grid();
        let a = net.node("a").unwrap();
        let near = net.reachable_within(a, 100.0);
        assert_eq!(
            near.iter()
                .map(|(n, c)| (net.key(*n), *c))
                .collect::<Vec<_>>(),
            [("a", 0.0), ("b", 100.0)]
        );
        let far = net.reachable_within(a, 1000.0);
        assert_eq!(far.len(), 4, "the whole grid, nested");
        assert!(far.windows(2).all(|w| w[0].1 <= w[1].1));
    }

    #[test]
    fn bands_take_the_smallest_that_contains() {
        let bands = [100.0, 300.0, 600.0];
        assert_eq!(band_of(0.0, &bands), Some(0));
        assert_eq!(band_of(100.0, &bands), Some(0));
        assert_eq!(band_of(100.5, &bands), Some(1));
        assert_eq!(band_of(600.0, &bands), Some(2));
        assert_eq!(band_of(601.0, &bands), None);
    }

    /// The review's F-25 case: on a one-way street the cost from the
    /// place to the facility is not the cost from the facility to the
    /// place.
    #[test]
    fn nearest_targets_cost_runs_from_the_node_to_the_target() {
        // a -> b is one-way (100); the way back is b -> c -> a (300 + 300).
        let net = Network::build(
            vec![j("a", 0.0, 0.0), j("b", 1.0, 0.0), j("c", 0.5, 1.0)],
            vec![
                arc("a", "b", 100.0),
                arc("b", "c", 300.0),
                arc("c", "a", 300.0),
            ],
        );
        let (a, b, c) = (
            net.node("a").unwrap(),
            net.node("b").unwrap(),
            net.node("c").unwrap(),
        );
        // The facility is at b.
        let to_b = net.nearest_targets(&[b], 1);
        assert_eq!(to_b[a], [(0, 100.0)], "a reaches b down the one-way");
        assert_eq!(to_b[c], [(0, 400.0)], "c goes round through a");
        assert_eq!(to_b[b], [(0, 0.0)]);
        // The facility is at a: b must go round, 600, not 100.
        let to_a = net.nearest_targets(&[a], 1);
        assert_eq!(to_a[b], [(0, 600.0)]);
        // And each answer is the forward shortest path.
        assert_eq!(net.shortest_path(b, a, None).unwrap().cost, 600.0);
    }

    #[test]
    fn nearest_targets_ranks_k_and_keeps_co_located_targets_apart() {
        let net = grid();
        let (a, b, c, d) = (
            net.node("a").unwrap(),
            net.node("b").unwrap(),
            net.node("c").unwrap(),
            net.node("d").unwrap(),
        );
        // Targets: two at c, one at a.
        let best = net.nearest_targets(&[c, c, a], 3);
        // All three are 100 from b: equal costs rank in target order.
        assert_eq!(best[b], [(0, 100.0), (1, 100.0), (2, 100.0)]);
        // d only has the arc d -> c.
        assert_eq!(best[d], [(0, 1000.0), (1, 1000.0), (2, 1200.0)]);
        let one = net.nearest_targets(&[c, c, a], 1);
        assert_eq!(one[a], [(2, 0.0)]);
        assert_eq!(one[d].len(), 1);
        assert!(net.nearest_targets(&[c], 0)[b].is_empty());
    }

    #[test]
    fn the_largest_component_is_found() {
        let net = Network::build(
            vec![
                j("a", 0.0, 0.0),
                j("b", 1.0, 0.0),
                j("c", 2.0, 0.0),
                j("x", 9.0, 9.0),
                j("y", 9.1, 9.0),
                j("lonely", 5.0, 5.0),
            ],
            vec![
                // One-way arcs still connect (weakly).
                arc("a", "b", 1.0),
                arc("c", "b", 1.0),
                arc("x", "y", 1.0),
                arc("y", "x", 1.0),
            ],
        );
        let comps = net.components();
        assert_eq!(comps.count(), 3);
        let mut sizes = comps.sizes.clone();
        sizes.sort_unstable();
        assert_eq!(sizes, [1, 2, 3]);
        for k in ["a", "b", "c"] {
            assert!(comps.in_largest(net.node(k).unwrap()), "{k}");
        }
        for k in ["x", "y", "lonely"] {
            assert!(!comps.in_largest(net.node(k).unwrap()), "{k}");
        }
    }

    /// A deterministic generator (no extra dependency).
    struct Lcg(u64);
    impl Lcg {
        fn next(&mut self) -> f64 {
            self.0 = self
                .0
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (self.0 >> 11) as f64 / (1u64 << 53) as f64
        }
        fn below(&mut self, n: usize) -> usize {
            ((self.next() * n as f64) as usize).min(n - 1)
        }
    }

    /// A random street-like network around `lat0`: nodes scattered over
    /// about 4 km, each joined to a few others. `honest` arcs are at
    /// least as long as the geodesic between their ends (times a random
    /// detour); otherwise a tenth of the arcs are *shorter* than the
    /// straight line, which a naive haversine heuristic would get wrong.
    fn random_net(seed: u64, lat0: f64, honest: bool, seconds: bool) -> Network {
        let mut rng = Lcg(seed);
        let n = 120;
        let junctions: Vec<(String, Coord<f64>)> = (0..n)
            .map(|i| {
                j(
                    &format!("n{i}"),
                    10.0 + rng.next() * 0.04,
                    lat0 + rng.next() * 0.04,
                )
            })
            .collect();
        let mut arcs = Vec::new();
        for i in 0..n {
            for _ in 0..3 {
                let k = rng.below(n);
                if k == i {
                    continue;
                }
                let straight = measure::geodesic_distance_m(junctions[i].1, junctions[k].1);
                let mut length = straight * (1.0 + rng.next() * 0.6);
                if !honest && rng.next() < 0.1 {
                    length = straight * (0.5 + rng.next() * 0.4);
                }
                // Seconds at a random speed up to the 130 km/h top speed.
                let cost = if seconds {
                    length / ((20.0 + rng.next() * 110.0) / 3.6)
                } else {
                    length
                };
                let mut a = arc(&junctions[i].0, &junctions[k].0, cost);
                a.length_m = length;
                arcs.push(a.clone());
                if rng.next() < 0.7 {
                    a.from = junctions[k].0.clone();
                    a.to = junctions[i].0.clone();
                    arcs.push(a);
                }
            }
        }
        Network::build(junctions, arcs)
    }

    /// A* must return Dijkstra's cost on every pair, for metre and second
    /// weights, at the equator (where haversine overshoots most), at
    /// mid-latitude and far north, on honest data and on data whose
    /// lengths undercut the straight line.
    #[test]
    fn astar_and_dijkstra_agree_on_random_graphs() {
        let mut compared = 0;
        let mut sharp = 0;
        for (seed, lat0) in [(1u64, 0.0), (2, 45.5), (3, 69.0), (4, -33.9)] {
            for honest in [true, false] {
                for seconds in [false, true] {
                    let net = random_net(seed, lat0, honest, seconds);
                    let h = net.heuristic(if seconds { 130.0 / 3.6 } else { 1.0 });
                    if honest && lat0 != 0.0 {
                        assert_eq!(h.slack(), 0.0, "honest data needs no slack at {lat0}");
                    }
                    if h.slack() == 0.0 {
                        sharp += 1;
                    }
                    let mut rng = Lcg(seed * 977 + 13);
                    for _ in 0..150 {
                        let (a, b) = (rng.below(120), rng.below(120));
                        let plain = net.shortest_path(a, b, None);
                        let guided = net.shortest_path(a, b, Some(&h));
                        match (plain, guided) {
                            (None, None) => {}
                            (Some(p), Some(g)) => {
                                assert!(
                                    (p.cost - g.cost).abs() <= 1e-9 * p.cost.max(1.0),
                                    "seed {seed} lat {lat0} honest {honest} seconds {seconds}: \
                                     {a}->{b} dijkstra {} astar {}",
                                    p.cost,
                                    g.cost
                                );
                                // The A* path is a real path of that cost.
                                let sum: f64 = g.arcs.iter().map(|i| net.arc(*i).cost).sum();
                                assert!((sum - g.cost).abs() <= 1e-9 * g.cost.max(1.0));
                                assert_eq!(g.nodes.first(), Some(&a));
                                assert_eq!(g.nodes.last(), Some(&b));
                                compared += 1;
                            }
                            (p, g) => panic!("reachability differs: {p:?} vs {g:?}"),
                        }
                    }
                }
            }
        }
        assert!(compared > 1000, "{compared} pairs compared");
        assert!(sharp >= 6, "the heuristic stays sharp on honest data");
    }

    /// The heuristic the old code used (plain haversine against geodesic
    /// lengths) is not a lower bound at the equator; the slack is what
    /// repairs it.
    #[test]
    fn the_slack_covers_arcs_shorter_than_the_spherical_distance() {
        // A north-south arc on the equator: the ellipsoid is 0.56 %
        // shorter than the sphere there.
        let (a, b) = (Coord { x: 10.0, y: 0.0 }, Coord { x: 10.0, y: 0.01 });
        let geodesic = measure::geodesic_distance_m(a, b);
        assert!(HAVERSINE_LOWER_BOUND * measure::haversine_m(a, b) > geodesic);
        let net = Network::build(
            vec![("a".to_string(), a), ("b".to_string(), b)],
            vec![arc("a", "b", geodesic)],
        );
        let h = net.heuristic(1.0);
        assert!(h.slack() > 0.0);
        let bound = (h.scale * measure::haversine_m(a, b) - h.slack()).max(0.0);
        assert!(bound <= geodesic);
    }

    #[test]
    fn path_lines_follow_the_arcs_geometry() {
        let bend = vec![
            Coord { x: 0.0, y: 0.0 },
            Coord { x: 0.5, y: 0.2 },
            Coord { x: 1.0, y: 0.0 },
        ];
        let mut ab = arc("a", "b", 100.0);
        ab.geom = Some(bend.clone());
        // Stored against the direction of travel: turned round on use.
        let mut bc = arc("b", "c", 100.0);
        bc.geom = Some(vec![
            Coord { x: 2.0, y: 0.0 },
            Coord { x: 1.5, y: -0.2 },
            Coord { x: 1.0, y: 0.0 },
        ]);
        let net = Network::build(
            vec![
                j("a", 0.0, 0.0),
                j("b", 1.0, 0.0),
                j("c", 2.0, 0.0),
                j("d", 3.0, 0.0),
            ],
            vec![ab, bc, arc("c", "d", 100.0)],
        );
        let path = net
            .shortest_path(net.node("a").unwrap(), net.node("d").unwrap(), None)
            .unwrap();
        let line = net.path_line(&path);
        let xy: Vec<(f64, f64)> = line.iter().map(|c| (c.x, c.y)).collect();
        assert_eq!(
            xy,
            [
                (0.0, 0.0),
                (0.5, 0.2),
                (1.0, 0.0),
                (1.5, -0.2),
                (2.0, 0.0),
                (3.0, 0.0)
            ]
        );
        // One node: a point.
        let stay = net
            .shortest_path(net.node("a").unwrap(), net.node("a").unwrap(), None)
            .unwrap();
        assert_eq!(net.path_line(&stay).len(), 1);
    }

    /// A 200 m street west to east at 45°N with its junctions at the
    /// ends, and an island 5 km north.
    fn street() -> Network {
        let lon = |m: f64| 10.0 + m / (111_320.0 * 45.0_f64.to_radians().cos());
        let lat = |m: f64| 45.0 + m / 110_574.0;
        let mut ab = arc("a", "b", 200.0);
        ab.geom = Some(vec![
            Coord {
                x: lon(0.0),
                y: 45.0,
            },
            Coord {
                x: lon(100.0),
                y: 45.0,
            },
            Coord {
                x: lon(200.0),
                y: 45.0,
            },
        ]);
        let mut ba = arc("b", "a", 200.0);
        ba.geom = ab.geom.clone().map(|mut g| {
            g.reverse();
            g
        });
        Network::build(
            vec![
                (
                    "a".to_string(),
                    Coord {
                        x: lon(0.0),
                        y: 45.0,
                    },
                ),
                (
                    "b".to_string(),
                    Coord {
                        x: lon(200.0),
                        y: 45.0,
                    },
                ),
                (
                    "x".to_string(),
                    Coord {
                        x: lon(0.0),
                        y: lat(5000.0),
                    },
                ),
                (
                    "y".to_string(),
                    Coord {
                        x: lon(50.0),
                        y: lat(5000.0),
                    },
                ),
            ],
            vec![ab, ba, arc("x", "y", 50.0), arc("y", "x", 50.0)],
        )
    }

    #[test]
    fn snapping_projects_onto_the_segment() {
        let net = street();
        let lon = |m: f64| 10.0 + m / (111_320.0 * 45.0_f64.to_radians().cos());
        let lat = |m: f64| 45.0 + m / 110_574.0;
        let snapper = Snapper::new(&net, None, 250.0);
        // 30 m north of the street, 60 m along it: nearer a. The nearest
        // *node* is 67 m away; the street itself is 30 m away.
        let s = snapper
            .snap(Coord {
                x: lon(60.0),
                y: lat(30.0),
            })
            .unwrap();
        assert_eq!(net.key(s.node), "a");
        assert!((s.offset_m - 30.0).abs() < 0.3, "{s:?}");
        assert!((s.along_m - 60.0).abs() < 0.3, "{s:?}");
        // 150 m along: nearer b, 50 m from it.
        let s = snapper
            .snap(Coord {
                x: lon(150.0),
                y: lat(-10.0),
            })
            .unwrap();
        assert_eq!(net.key(s.node), "b");
        assert!((s.offset_m - 10.0).abs() < 0.3, "{s:?}");
        assert!((s.along_m - 50.0).abs() < 0.3, "{s:?}");
        // Beyond the end of the street: the end itself.
        let s = snapper
            .snap(Coord {
                x: lon(240.0),
                y: 45.0,
            })
            .unwrap();
        assert_eq!(net.key(s.node), "b");
        assert!(
            (s.offset_m - 40.0).abs() < 0.3 && s.along_m.abs() < 1e-6,
            "{s:?}"
        );
    }

    #[test]
    fn snapping_respects_the_maximum_and_the_allowed_component() {
        let net = street();
        let lon = |m: f64| 10.0 + m / (111_320.0 * 45.0_f64.to_radians().cos());
        let lat = |m: f64| 45.0 + m / 110_574.0;
        let far = Coord {
            x: lon(100.0),
            y: lat(400.0),
        };
        assert!(Snapper::new(&net, None, 250.0).snap(far).is_none());
        assert!(Snapper::new(&net, None, 500.0).snap(far).is_some());
        // Next to the island: it snaps there only when islands are allowed.
        let by_island = Coord {
            x: lon(20.0),
            y: lat(4990.0),
        };
        let any = Snapper::new(&net, None, 250.0).snap(by_island).unwrap();
        assert_eq!(net.key(any.node), "x");
        let comps = net.components();
        let main = |n: usize| comps.in_largest(n);
        let main_only = Snapper::new(&net, Some(&main), 250.0);
        assert!(main_only.snap(by_island).is_none());
        assert!(main_only
            .snap(Coord {
                x: lon(10.0),
                y: lat(5.0)
            })
            .is_some());
    }

    #[test]
    fn snapping_falls_back_to_straight_lines_without_geometry() {
        // No stored geometry: the arc is the straight line a - b.
        let net = Network::build(
            vec![j("a", 10.0, 45.0), j("b", 10.002, 45.0)],
            vec![arc("a", "b", 157.0), arc("b", "a", 157.0)],
        );
        let s = Snapper::new(&net, None, 250.0)
            .snap(Coord {
                x: 10.0005,
                y: 45.0002,
            })
            .unwrap();
        assert_eq!(net.key(s.node), "a");
        assert!((s.offset_m - 22.1).abs() < 0.5, "{s:?}");
        assert!((s.along_m - 39.25).abs() < 0.5, "{s:?}");
    }

    /// A local frame: the same network read as metres on a plane. The
    /// heuristic is the straight line (with no slack on honest lengths),
    /// and a snap is measured in metres, not across the globe.
    #[test]
    fn a_network_in_a_local_frame_snaps_and_routes_in_metres() {
        let c = |x: f64, y: f64| Coord { x, y };
        let net = Network::build(
            vec![
                ("a".to_string(), c(0.0, 0.0)),
                ("b".to_string(), c(10.0, 0.0)),
                ("c".to_string(), c(10.0, 10.0)),
                // Far beyond ±180: a frame has no antimeridian to wrap at.
                ("d".to_string(), c(400.0, 10.0)),
            ],
            vec![
                arc("a", "b", 10.0),
                arc("b", "a", 10.0),
                arc("b", "c", 10.0),
                arc("c", "b", 10.0),
                arc("c", "d", 390.0),
                arc("d", "c", 390.0),
            ],
        )
        .in_space(Space::Planar);
        assert_eq!(net.space(), Space::Planar);

        let h = net.heuristic(1.0);
        assert!(
            h.slack() < 1e-6,
            "straight arcs leave no slack: {}",
            h.slack()
        );
        let path = net
            .shortest_path(net.node("a").unwrap(), net.node("d").unwrap(), Some(&h))
            .unwrap();
        assert_eq!(path.cost, 410.0);
        assert_eq!(path.nodes.len(), 4);

        let snapper = Snapper::new(&net, None, 5.0);
        // One metre off the a–b lane, four metres along it.
        let snap = snapper.snap(c(4.0, 1.0)).unwrap();
        assert!((snap.offset_m - 1.0).abs() < 1e-9, "{snap:?}");
        assert!((snap.at.x - 4.0).abs() < 1e-9 && snap.at.y.abs() < 1e-9);
        assert_eq!(net.key(snap.node), "a");
        assert!((snap.along_m - 4.0).abs() < 1e-9);
        // Out at x = 300 the only lane is c–d, eight metres away: too far.
        assert!(snapper.snap(c(300.0, 18.0)).is_none());
        assert!(snapper.snap(c(300.0, 13.0)).is_some());
        // The same numbers read as degrees would be hundreds of km away.
        let globe = Network::build(
            vec![
                ("a".to_string(), c(0.0, 0.0)),
                ("b".to_string(), c(10.0, 0.0)),
            ],
            vec![arc("a", "b", 10.0), arc("b", "a", 10.0)],
        );
        assert!(Snapper::new(&globe, None, 5.0).snap(c(4.0, 1.0)).is_none());
    }
}
