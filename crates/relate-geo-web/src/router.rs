//! An in-memory router: the store's street network read once (through
//! `geo-route`'s own loader), then isochrones and paths computed from
//! memory as often as asked. Nothing is written and no run is recorded:
//! this is what lets an isochrone follow a dragged origin. To *store* a
//! result, call `route` with the same options.
//!
//! The router also answers **what if**: `close` takes a street out of the
//! network in memory (both directions), every answer after it is computed
//! without that street, and the junctions that lost their way to the rest
//! of the network are named. The store is never touched.

mod requests;

use crate::session::WebSession;
use geo::Coord;
use geo_route::isochrone;
use relate_geo::network::{Components, Network};
use relate_geo::wkt_io;
use relate_geo_child::Session;
use serde_json::{json, Value};
use wasm_bindgen::prelude::*;

/// A street network held in memory, with the costing it was read under.
#[wasm_bindgen]
pub struct Router {
    /// The network the answers are computed on: the store's, less the
    /// streets closed so far.
    street: geo_route::Street,
    /// The network as the store has it.
    base: Network,
    base_comps: Components,
    closed: Vec<Closure>,
    opts: geo_route::Opts,
}

/// One closed street: its two junctions and its line.
struct Closure {
    a: usize,
    b: usize,
    line: Vec<Coord<f64>>,
    // Edge mode closes only the selected physical piece when keys exist.
    directions: Vec<String>,
}

/// The most positions a what-if or a search hands back for drawing.
const DRAW_CAP: usize = 20_000;

fn js_err(e: impl ToString) -> JsError {
    JsError::new(&e.to_string())
}

fn ring(polygon: &geo::Polygon<f64>) -> Value {
    let coords = |line: &geo::LineString<f64>| -> Value {
        Value::Array(line.0.iter().map(|c| json!([c.x, c.y])).collect())
    };
    let mut rings = vec![coords(polygon.exterior())];
    rings.extend(polygon.interiors().iter().map(coords));
    Value::Array(rings)
}

#[wasm_bindgen]
impl Router {
    /// Read the network behind `db`. `optsJson` takes `geo-route`'s
    /// network flags: `profile` (walk, bike, drive), `weight` (distance,
    /// time or a property), `edge-type`, `node-label`, `max-snap-m` and
    /// `any-component`.
    #[wasm_bindgen(js_name = load)]
    pub fn load(db: JsValue, opts_json: &str) -> Result<Router, JsError> {
        let mut v = crate::opts_object(opts_json)?;
        // Validate pair options once, including custom weight semantics.
        v["mode"] = json!("pairs");
        v["pairs"] = json!("memory");
        v["no-write"] = json!(true);
        v["out"] = json!("memory");
        let envelope: geo_route::Envelope =
            serde_json::from_value(v.clone()).map_err(|e| JsError::new(&format!("opts: {e}")))?;
        let opts = envelope.opts().map_err(js_err)?;
        let mut session = WebSession::new(db, "geo-route", v).map_err(js_err)?;
        session.run().read_only = true;
        let street = geo_route::load::read_network(&mut session, &opts).map_err(js_err)?;
        let base = street.net.without_arcs(|_| false);
        let base_comps = street.comps.clone();
        Ok(Router {
            street,
            base,
            base_comps,
            closed: Vec::new(),
            opts,
        })
    }

    /// Recompute the working network from the store's and the closures.
    fn apply_closures(&mut self) {
        let closed = &self.closed;
        let net = self.base.without_arcs(|arc| {
            closed.iter().any(|c| {
                if c.directions.is_empty() {
                    (arc.from == c.a && arc.to == c.b) || (arc.from == c.b && arc.to == c.a)
                } else {
                    arc.key
                        .as_deref()
                        .is_some_and(|k| c.directions.iter().any(|s| s == k))
                }
            })
        });
        self.street.comps = net.components();
        self.street.net = net;
    }

    /// The closures in force and what they did, as JSON: `closed` (each
    /// street's two junction keys and its line), `components` now and
    /// before, and `cutOff` — how many junctions were part of the main
    /// network and no longer are, with `cutOffAt`, their positions as a
    /// flat `[x, y, …]` list (the first 20,000).
    fn what_if(&self) -> String {
        let net = &self.street.net;
        let mut at = Vec::new();
        let mut cut_off = 0u64;
        for n in 0..net.node_count() {
            if self.base_comps.in_largest(n) && !self.street.comps.in_largest(n) {
                cut_off += 1;
                if at.len() < DRAW_CAP * 2 {
                    let c = net.coord(n);
                    at.extend([c.x, c.y]);
                }
            }
        }
        json!({
            "closed": self.closed.iter().map(|c| json!({
                "from": net.key(c.a),
                "to": net.key(c.b),
                "line": c.line.iter().map(|p| json!([p.x, p.y])).collect::<Vec<_>>(),
            })).collect::<Vec<_>>(),
            "components": self.street.comps.count(),
            "componentsBefore": self.base_comps.count(),
            "cutOff": cut_off,
            "cutOffAt": at,
        })
        .to_string()
    }

    /// Close the street nearest a point, in both directions, for every
    /// answer that follows. Nothing is written to the store. Returns the
    /// what-if state (see [`Self::closures`]).
    #[wasm_bindgen(js_name = close)]
    pub fn close(&mut self, lon: f64, lat: f64) -> Result<String, JsError> {
        let snap = self.snap(lon, lat)?;
        let net = &self.street.net;
        let arc = net.arc(snap.arc);
        let closure = Closure {
            a: arc.from,
            b: arc.to,
            line: net.arc_line(snap.arc),
            directions: if self.opts.edge_snap {
                std::iter::once(snap.arc)
                    .chain(net.opposite(snap.arc))
                    .map(|id| net.arc(id).key.as_deref().map(str::to_owned))
                    .collect::<Option<Vec<_>>>()
                    .unwrap_or_default()
            } else {
                vec![]
            },
        };
        self.closed.push(closure);
        self.apply_closures();
        Ok(self.what_if())
    }

    /// Reopen every closed street.
    #[wasm_bindgen(js_name = reopen)]
    pub fn reopen(&mut self) -> String {
        self.closed.clear();
        self.apply_closures();
        self.what_if()
    }

    /// The closures in force and what they did, as JSON.
    #[wasm_bindgen(js_name = closures)]
    pub fn closures(&self) -> String {
        self.what_if()
    }

    /// The network's size and costing, as JSON.
    #[wasm_bindgen(js_name = describe)]
    pub fn describe(&self) -> String {
        json!({
            "nodes": self.street.net.node_count(),
            "arcs": self.street.net.arc_count(),
            "components": self.street.comps.count(),
            "profile": self.opts.costing.profile.as_str(),
            "weight": self.opts.costing.weight_name(),
            "unit": self.opts.costing.unit(),
            // The local frame the network is in (null: WGS 84). Positions
            // go in and come out in the network's own coordinates.
            "frame": self.street.frame,
            "snapMode": if self.opts.edge_snap {"edge"} else {"junction"},
        })
        .to_string()
    }

    fn snap(&self, lon: f64, lat: f64) -> Result<relate_geo::network::Snap, JsError> {
        self.street
            .snapper(&self.opts)
            .snap(Coord { x: lon, y: lat })
            .ok_or_else(|| {
                JsError::new(&format!(
                    "{lon:.5},{lat:.5} is farther than {} m from the network",
                    geo_route::fmt_num(self.opts.max_snap_m)
                ))
            })
    }

    /// The reachability bands around a point, as JSON: `bands`, a GeoJSON
    /// FeatureCollection of one polygon per limit (ascending, in the
    /// weight's unit), and `reached`, every junction reached as a flat
    /// `[lon, lat, cost, …]` list — the search itself, for drawing it.
    #[wasm_bindgen(js_name = isochrone)]
    pub fn isochrone(&self, lon: f64, lat: f64, limits: Vec<f64>) -> Result<String, JsError> {
        let mut limits: Vec<f64> = limits
            .into_iter()
            .filter(|l| l.is_finite() && *l > 0.0)
            .collect();
        limits.sort_by(f64::total_cmp);
        limits.dedup();
        if limits.is_empty() {
            return Err(JsError::new(
                "an isochrone needs at least one positive band",
            ));
        }
        let snap = self.snap(lon, lat)?;
        let net = &self.street.net;
        let computed = isochrone::compute(net, snap.node, &limits);
        let features: Vec<Value> = computed
            .bands
            .iter()
            .map(|band| {
                json!({
                    "type": "Feature",
                    "geometry": {"type": "Polygon", "coordinates": ring(&band.polygon)},
                    "properties": {
                        "band": band.limit,
                        "nodes": band.nodes,
                        "unit": self.opts.costing.unit(),
                        "profile": self.opts.costing.profile.as_str(),
                        "weight": self.opts.costing.weight_name(),
                    },
                })
            })
            .collect();
        let mut reached = Vec::with_capacity(computed.reached.len() * 3);
        for (node, cost, _) in &computed.reached {
            let c = net.coord(*node);
            reached.extend([c.x, c.y, *cost]);
        }
        Ok(json!({
            "origin": {"key": net.key(snap.node), "at": [snap.at.x, snap.at.y], "snapM": snap.offset_m + snap.along_m},
            "bands": {"type": "FeatureCollection", "features": features},
            "reached": reached,
        })
        .to_string())
    }

    /// The cheapest path between two points, as a GeoJSON Feature (a
    /// LineString with `cost`, `unit`, `lengthM` and the junction count),
    /// or JSON `null` when the second cannot be reached from the first.
    /// `properties.explored` is the search itself: every junction it
    /// expanded, in order, as a flat `[x, y, …]` list (the first 20,000),
    /// with `exploredCount` the whole number — the cone A* looked down,
    /// against the `junctions` the network has.
    #[wasm_bindgen(js_name = path)]
    pub fn path(
        &self,
        from_lon: f64,
        from_lat: f64,
        to_lon: f64,
        to_lat: f64,
    ) -> Result<String, JsError> {
        if self.opts.edge_snap {
            return self.edge_path(from_lon, from_lat, to_lon, to_lat);
        }
        let a = self.snap(from_lon, from_lat)?;
        let b = self.snap(to_lon, to_lat)?;
        let net = &self.street.net;
        let heuristic = self
            .opts
            .costing
            .metres_per_unit()
            .map(|m| net.heuristic(m));
        let (path, explored) = net.shortest_path_explored(a.node, b.node, heuristic.as_ref());
        let Some(path) = path else {
            return Ok("null".into());
        };
        let mut explored_at = Vec::with_capacity(explored.len().min(DRAW_CAP) * 2);
        for node in explored.iter().take(DRAW_CAP) {
            let c = net.coord(*node);
            explored_at.extend([c.x, c.y]);
        }
        let line = geo::LineString::from(net.path_line(&path));
        Ok(json!({
            "type": "Feature",
            "geometry": {
                "type": "LineString",
                "coordinates": line.0.iter().map(|c| json!([c.x, c.y])).collect::<Vec<_>>(),
            },
            "properties": {
                "cost": path.cost,
                "unit": self.opts.costing.unit(),
                "profile": self.opts.costing.profile.as_str(),
                "weight": self.opts.costing.weight_name(),
                "lengthM": net.path_length_m(&path),
                "junctions": path.nodes.len(),
                "fromKey": net.key(a.node),
                "toKey": net.key(b.node),
                "wkt": wkt_io::to_wkt(&geo::Geometry::LineString(line)),
                "explored": explored_at,
                "exploredCount": explored.len(),
                "networkJunctions": net.node_count(),
                "search": if heuristic.is_some() { "astar" } else { "dijkstra" },
            },
        })
        .to_string())
    }
}
