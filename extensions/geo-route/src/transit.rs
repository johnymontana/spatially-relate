//! `--mode transit`: earliest arrival over one service day's timetable,
//! by the connection scan algorithm.
//!
//! The timetable is read from the store as `gtfs-to-graph
//! --time-expanded` writes it (`docs/conventions.md`, "Transit"):
//! `(:StopTime {tripKey, stopKey, seq, arrivesS, departsS})` nodes,
//! `(:Stop)-[:TRANSFER {minTransferS, distanceM}]->(:Stop)` footpaths and
//! `(:Stop {key, loc})`. Consecutive calls of a trip are connections;
//! the scan takes them in departure order and keeps, per stop, the
//! earliest time a rider can be there.

use geo::Coord;
use relate_geo::model::{sorted_json, Feature, StoredGeometry};
use relate_geo::wire;
use relate_geo_child::{statements, Session};
use serde_json::{json, Map, Value};
use std::collections::HashMap;

use crate::load::read_all;
use crate::{clock, exec_keyed, write_out, Opts, Outcome};

/// Rows asked for per page of the timetable reads.
const PAGE: usize = 32_768;

/// Walking pace for a footpath that only has a distance (5 km/h).
const WALK_MPS: f64 = 5.0 / 3.6;

/// One scheduled call, as stored.
#[derive(Debug, Clone, PartialEq)]
pub struct Call {
    pub trip: String,
    pub stop: String,
    pub seq: i64,
    pub arrives_s: i64,
    pub departs_s: i64,
}

/// One footpath between two stops (or, when `from == to`, the minimum
/// time to change vehicles at that stop).
#[derive(Debug, Clone, PartialEq)]
pub struct Footpath {
    pub from: String,
    pub to: String,
    pub seconds: i64,
}

impl Footpath {
    /// The duration of a `TRANSFER`: its `minTransferS` when set, else
    /// its `distanceM` at walking pace. `None` when it has neither.
    pub fn duration(min_transfer_s: Option<f64>, distance_m: Option<f64>) -> Option<i64> {
        match (min_transfer_s, distance_m) {
            (Some(s), _) if s >= 0.0 => Some(s.round() as i64),
            (_, Some(m)) if m >= 0.0 => Some((m / WALK_MPS).ceil() as i64),
            _ => None,
        }
    }
}

/// A ride between two consecutive calls of a trip.
#[derive(Debug, Clone, Copy)]
struct Connection {
    dep_stop: u32,
    arr_stop: u32,
    dep: i64,
    arr: i64,
    trip: u32,
    /// The position of the departing call within the trip.
    pos: u32,
}

/// One leg of a journey.
#[derive(Debug, Clone, PartialEq)]
pub struct Leg {
    /// The trip ridden, or `None` for a walk.
    pub trip: Option<String>,
    pub from: String,
    pub to: String,
    pub depart_s: i64,
    pub arrive_s: i64,
    /// Every stop called at along the leg, both ends included.
    pub stops: Vec<String>,
}

/// An earliest-arrival answer.
#[derive(Debug, Clone, PartialEq)]
pub struct Journey {
    /// The time the rider was ready at the origin (`--depart`).
    pub depart_s: i64,
    pub arrive_s: i64,
    pub legs: Vec<Leg>,
}

impl Journey {
    /// Vehicle changes: rides after the first.
    pub fn transfers(&self) -> usize {
        self.legs
            .iter()
            .filter(|l| l.trip.is_some())
            .count()
            .saturating_sub(1)
    }

    /// The stops along the way in order, each interchange once.
    pub fn stops(&self) -> Vec<&str> {
        let mut out: Vec<&str> = Vec::new();
        for leg in &self.legs {
            for s in &leg.stops {
                if out.last() != Some(&s.as_str()) {
                    out.push(s);
                }
            }
        }
        out
    }

    /// The legs as the JSON stored on the path.
    pub fn legs_json(&self) -> Value {
        Value::Array(
            self.legs
                .iter()
                .map(|l| {
                    json!({
                        "tripKey": l.trip.as_deref().unwrap_or("walk"),
                        "from": l.from,
                        "to": l.to,
                        "departS": l.depart_s,
                        "arriveS": l.arrive_s,
                        "depart": clock(l.depart_s),
                        "arrive": clock(l.arrive_s),
                    })
                })
                .collect(),
        )
    }
}

/// One service day, indexed for scanning.
pub struct Timetable {
    stops: Vec<String>,
    by_key: HashMap<String, u32>,
    trips: Vec<String>,
    /// The stops each trip calls at, in order.
    trip_stops: Vec<Vec<u32>>,
    /// Sorted by departure.
    connections: Vec<Connection>,
    /// Footpaths out of each stop: `(to, seconds)`.
    footpaths: Vec<Vec<(u32, i64)>>,
    /// Minimum seconds to change vehicles at each stop (0 unless a
    /// `TRANSFER` from the stop to itself says otherwise).
    change: Vec<i64>,
}

/// A leg while scanning: a ride between two connections of a trip, or a
/// walk, chained back to the leg before it.
#[derive(Debug, Clone, Copy)]
struct Step {
    /// `(boarding connection, alighting connection)`, or `None` for a walk.
    ride: Option<(usize, usize)>,
    from: u32,
    to: u32,
    depart: i64,
    arrive: i64,
    prev: Option<usize>,
}

const NEVER: i64 = i64::MAX / 4;

impl Timetable {
    pub fn build(calls: Vec<Call>, footpaths: Vec<Footpath>) -> Self {
        let mut t = Self {
            stops: Vec::new(),
            by_key: HashMap::new(),
            trips: Vec::new(),
            trip_stops: Vec::new(),
            connections: Vec::new(),
            footpaths: Vec::new(),
            change: Vec::new(),
        };
        let mut by_trip: HashMap<String, Vec<Call>> = HashMap::new();
        for c in calls {
            by_trip.entry(c.trip.clone()).or_default().push(c);
        }
        let mut trip_keys: Vec<String> = by_trip.keys().cloned().collect();
        trip_keys.sort();
        for key in trip_keys {
            let mut calls = by_trip.remove(&key).unwrap_or_default();
            calls.sort_by_key(|c| c.seq);
            let trip = t.trips.len() as u32;
            let stops: Vec<u32> = calls.iter().map(|c| t.stop_id(&c.stop)).collect();
            for (pos, pair) in calls.windows(2).enumerate() {
                t.connections.push(Connection {
                    dep_stop: stops[pos],
                    arr_stop: stops[pos + 1],
                    dep: pair[0].departs_s,
                    // A timetable that runs backwards is not ridden
                    // backwards in time.
                    arr: pair[1].arrives_s.max(pair[0].departs_s),
                    trip,
                    pos: pos as u32,
                });
            }
            t.trips.push(key);
            t.trip_stops.push(stops);
        }
        t.connections.sort_by_key(|c| (c.dep, c.arr, c.trip, c.pos));
        for f in footpaths {
            let (a, b) = (t.stop_id(&f.from), t.stop_id(&f.to));
            if a == b {
                t.change[a as usize] = t.change[a as usize].max(f.seconds);
            } else {
                t.footpaths[a as usize].push((b, f.seconds));
            }
        }
        t
    }

    fn stop_id(&mut self, key: &str) -> u32 {
        if let Some(id) = self.by_key.get(key) {
            return *id;
        }
        let id = self.stops.len() as u32;
        self.by_key.insert(key.to_string(), id);
        self.stops.push(key.to_string());
        self.footpaths.push(Vec::new());
        self.change.push(0);
        id
    }

    pub fn connection_count(&self) -> usize {
        self.connections.len()
    }

    pub fn trip_count(&self) -> usize {
        self.trips.len()
    }

    /// Whether any call or footpath touches the stop.
    pub fn knows(&self, stop: &str) -> bool {
        self.by_key.contains_key(stop)
    }

    /// The journey from `from` that reaches `to` earliest for a rider
    /// ready at `depart_s`, or `None` when the day's timetable has none.
    ///
    /// A rider may board a connection when its trip is already being
    /// ridden (staying aboard costs no change time) or when they can be
    /// at its stop by its departure. Arriving on a vehicle, they may
    /// board another after the stop's change time; arriving on foot, or
    /// starting out, at once. Footpaths are taken one at a time (the
    /// stored `TRANSFER`s are expected to be closed under "walk again").
    pub fn earliest_arrival(&self, from: &str, to: &str, depart_s: i64) -> Option<Journey> {
        self.scan(from, to, depart_s, false)
    }

    /// The caller has already searched from the origin and backwards from
    /// the destination. Interior transfers remain available between rides.
    pub(crate) fn platform_journey(&self, from: &str, to: &str, depart_s: i64) -> Option<Journey> {
        self.scan(from, to, depart_s, true)
    }

    fn scan(&self, from: &str, to: &str, depart_s: i64, platforms: bool) -> Option<Journey> {
        let (&origin, &target) = (self.by_key.get(from)?, self.by_key.get(to)?);
        let n = self.stops.len();
        // `arrive`: the earliest the rider is at the stop. `ready`: the
        // earliest they can board there. Each with the leg that got them
        // there.
        let mut arrive = vec![NEVER; n];
        let mut ready = vec![NEVER; n];
        let mut via_arrive: Vec<Option<usize>> = vec![None; n];
        let mut via_ready: Vec<Option<usize>> = vec![None; n];
        let mut steps: Vec<Step> = Vec::new();
        // Per trip: where it was boarded, and the leg before that.
        let mut boarded: Vec<Option<(usize, Option<usize>)>> = vec![None; self.trips.len()];

        arrive[origin as usize] = depart_s;
        ready[origin as usize] = depart_s;
        if !platforms {
            self.walk_on(
                origin,
                None,
                depart_s,
                None,
                &mut arrive,
                &mut ready,
                &mut via_arrive,
                &mut via_ready,
                &mut steps,
            );
        }
        let start = self.connections.partition_point(|c| c.dep < depart_s);
        for (ci, c) in self.connections.iter().enumerate().skip(start) {
            if c.dep >= arrive[target as usize] {
                break; // nothing leaving this late can arrive earlier
            }
            let trip = c.trip as usize;
            if boarded[trip].is_none() {
                if ready[c.dep_stop as usize] > c.dep {
                    continue;
                }
                boarded[trip] = Some((ci, via_ready[c.dep_stop as usize]));
            }
            let Some((board, prev)) = boarded[trip] else {
                continue;
            };
            let s = c.arr_stop as usize;
            let boardable = c.arr + self.change[s];
            let better_arrival = c.arr < arrive[s];
            let better_ready = boardable < ready[s];
            let helps_a_walk = self.footpaths[s].iter().any(|(to, secs)| {
                c.arr + secs < arrive[*to as usize] || c.arr + secs < ready[*to as usize]
            });
            if !(better_arrival || better_ready || helps_a_walk) {
                continue;
            }
            let ride = steps.len();
            steps.push(Step {
                ride: Some((board, ci)),
                from: self.connections[board].dep_stop,
                to: c.arr_stop,
                depart: self.connections[board].dep,
                arrive: c.arr,
                prev,
            });
            if better_arrival {
                arrive[s] = c.arr;
                via_arrive[s] = Some(ride);
            }
            if better_ready {
                ready[s] = boardable;
                via_ready[s] = Some(ride);
            }
            self.walk_on(
                c.arr_stop,
                platforms.then_some(target),
                c.arr,
                Some(ride),
                &mut arrive,
                &mut ready,
                &mut via_arrive,
                &mut via_ready,
                &mut steps,
            );
        }

        if arrive[target as usize] >= NEVER {
            return None;
        }
        let mut chain = Vec::new();
        let mut at = via_arrive[target as usize];
        while let Some(i) = at {
            chain.push(steps[i]);
            at = steps[i].prev;
        }
        chain.reverse();
        let name = |s: u32| self.stops[s as usize].clone();
        let legs = chain
            .iter()
            .map(|step| match step.ride {
                Some((board, alight)) => {
                    let trip = self.connections[board].trip as usize;
                    let (a, b) = (
                        self.connections[board].pos as usize,
                        self.connections[alight].pos as usize + 1,
                    );
                    let (a, b) = (a.min(b), a.max(b));
                    Leg {
                        trip: Some(self.trips[trip].clone()),
                        from: name(step.from),
                        to: name(step.to),
                        depart_s: step.depart,
                        arrive_s: step.arrive,
                        stops: self.trip_stops[trip][a..=b]
                            .iter()
                            .map(|s| name(*s))
                            .collect(),
                    }
                }
                None => Leg {
                    trip: None,
                    from: name(step.from),
                    to: name(step.to),
                    depart_s: step.depart,
                    arrive_s: step.arrive,
                    stops: vec![name(step.from), name(step.to)],
                },
            })
            .collect();
        Some(Journey {
            depart_s,
            arrive_s: arrive[target as usize],
            legs,
        })
    }

    /// Take every footpath out of `stop` for a rider there at `at`.
    #[allow(clippy::too_many_arguments)]
    fn walk_on(
        &self,
        stop: u32,
        skip: Option<u32>,
        at: i64,
        prev: Option<usize>,
        arrive: &mut [i64],
        ready: &mut [i64],
        via_arrive: &mut [Option<usize>],
        via_ready: &mut [Option<usize>],
        steps: &mut Vec<Step>,
    ) {
        for (to, secs) in &self.footpaths[stop as usize] {
            if Some(*to) == skip {
                continue;
            }
            let s = *to as usize;
            let t = at + secs;
            if t >= arrive[s] && t >= ready[s] {
                continue;
            }
            let walk = steps.len();
            steps.push(Step {
                ride: None,
                from: stop,
                to: *to,
                depart: at,
                arrive: t,
                prev,
            });
            if t < arrive[s] {
                arrive[s] = t;
                via_arrive[s] = Some(walk);
            }
            if t < ready[s] {
                ready[s] = t;
                via_ready[s] = Some(walk);
            }
        }
    }
}

/// The key of a transit answer. The departure time is part of the
/// question, so it is part of the key.
pub fn journey_key(from: &str, to: &str, depart_s: i64) -> String {
    format!("route/{from}/{to}/transit/{depart_s}")
}

fn int(row: &Value, name: &str) -> Option<i64> {
    let v = row.get(name)?;
    v.as_i64().or_else(|| v.as_f64().map(|f| f.round() as i64))
}

/// Decode one `StopTime` row. A call with only one of its two times uses
/// it for both; one with neither cannot be scheduled.
pub fn decode_call(row: &Value) -> Option<Call> {
    let (arrives, departs) = (int(row, "arrivesS"), int(row, "departsS"));
    Some(Call {
        trip: row.get("tripKey")?.as_str()?.to_string(),
        stop: row.get("stopKey")?.as_str()?.to_string(),
        seq: int(row, "seq")?,
        arrives_s: arrives.or(departs)?,
        departs_s: departs.or(arrives)?,
    })
}

pub fn run(
    session: &mut impl Session,
    opts: &Opts,
    from: &str,
    to: &str,
    depart_s: i64,
) -> Result<Outcome, String> {
    // Stops: for validating the endpoints and drawing the path.
    let stop_stmt = statements::paged_read("Stop", &["loc"], None).map_err(|e| e.to_string())?;
    let mut locs: HashMap<String, Option<Coord<f64>>> = HashMap::new();
    read_all(session, &stop_stmt, PAGE, |row| {
        if let Some(key) = row.get("key").and_then(Value::as_str) {
            locs.insert(key.to_string(), row.get("loc").and_then(wire::decode_point));
        }
    })?;
    if locs.is_empty() {
        return Err(
            "no :Stop nodes found: import a feed first (gtfs-to-graph --time-expanded)".into(),
        );
    }
    for (flag, key) in [("from-stop", from), ("to-stop", to)] {
        if !locs.contains_key(key) {
            return Err(format!("--{flag}: no :Stop with key '{key}'"));
        }
    }

    let mut calls = Vec::new();
    let mut undated = 0u64;
    read_all(
        session,
        statements::route::stop_times(),
        PAGE,
        |row| match decode_call(row) {
            Some(c) => calls.push(c),
            None => undated += 1,
        },
    )?;
    if calls.is_empty() {
        return Err(
            "no usable :StopTime nodes found: --mode transit reads the timetable that \
             gtfs-to-graph --time-expanded writes"
                .into(),
        );
    }
    if undated > 0 {
        session.run().warn(format!(
            "{undated} :StopTime nodes lack a tripKey, stopKey, seq or time and were left out"
        ));
    }
    let mut footpaths = Vec::new();
    read_all(session, statements::route::transfers(), PAGE, |row| {
        let (Some(a), Some(b)) = (
            row.get("a").and_then(Value::as_str),
            row.get("b").and_then(Value::as_str),
        ) else {
            return;
        };
        let duration = Footpath::duration(
            row.get("minTransferS").and_then(Value::as_f64),
            row.get("distanceM").and_then(Value::as_f64),
        );
        if let Some(seconds) = duration {
            footpaths.push(Footpath {
                from: a.to_string(),
                to: b.to_string(),
                seconds,
            });
        }
    })?;
    let n_calls = calls.len() as u64;
    let n_footpaths = footpaths.len() as u64;
    let first = calls.iter().map(|c| c.arrives_s.min(c.departs_s)).min();
    let last = calls.iter().map(|c| c.arrives_s.max(c.departs_s)).max();
    let timetable = Timetable::build(calls, footpaths);
    let mut diagnostics = crate::diagnostics::initial(opts);
    diagnostics["outcome"] = json!("ready");
    diagnostics["unit"] = json!("s");
    diagnostics["weight"] = json!("earliest-arrival");
    diagnostics["timetable"] = json!({"serviceDate":opts.service_date,"dateSource":"caller",
        "stops":locs.len(),"trips":timetable.trip_count(),"calls":n_calls,"callsOmitted":undated,
        "connections":timetable.connection_count(),"firstS":first,"lastS":last,
        "departureS":depart_s,"transfers":n_footpaths,"transferPolicy":"minTransferS-else-distance",
        "walkMps":WALK_MPS,"streetAccess":false,"streetEgress":false});
    session.run().detail("diagnostics", diagnostics);
    session.run().detail("stopTimes", n_calls);
    session.run().detail("trips", timetable.trip_count() as u64);
    session
        .run()
        .detail("connections", timetable.connection_count() as u64);
    session.run().detail("footpaths", n_footpaths);

    let key = journey_key(from, to, depart_s);
    let Some(journey) = timetable.earliest_arrival(from, to, depart_s) else {
        // An earlier answer to the same question no longer holds.
        if opts.write {
            exec_keyed(
                session,
                statements::route::delete_route_paths(),
                std::slice::from_ref(&key),
                &Map::new(),
            )?;
        }
        if let Some(out) = &opts.out {
            write_out(opts, out, Vec::new())?;
        }
        session.run().detail("found", false);
        return Ok((
            format!(
                "no transit path from stop '{from}' to stop '{to}' departing at or after {} on \
                 this service day; nothing written",
                clock(depart_s)
            ),
            vec![],
        ));
    };

    let stops = journey.stops();
    let mut line: Vec<Coord<f64>> = Vec::new();
    for s in &stops {
        if let Some(c) = locs.get(*s).copied().flatten() {
            if line.last() != Some(&c) {
                line.push(c);
            }
        }
    }
    let geometry = match line.len() {
        0 => {
            return Err(format!(
                "none of the stops along the path from '{from}' to '{to}' has a loc"
            ))
        }
        1 => geo::Geometry::Point(geo::Point(line[0])),
        _ => geo::Geometry::LineString(geo::LineString(line)),
    };
    let stored = StoredGeometry::encode(&geometry).map_err(|e| e.to_string())?;
    let cost = (journey.arrive_s - journey.depart_s) as f64;
    let mut props = Map::new();
    props.insert("mode".into(), json!("transit"));
    props.insert("profile".into(), json!("transit"));
    props.insert("weight".into(), json!("time"));
    props.insert("unit".into(), json!("s"));
    props.insert("cost".into(), json!(cost));
    props.insert("costS".into(), json!(cost));
    props.insert("originKey".into(), json!(from));
    props.insert("destKey".into(), json!(to));
    props.insert("departS".into(), json!(journey.depart_s));
    props.insert("arriveS".into(), json!(journey.arrive_s));
    props.insert("transfers".into(), json!(journey.transfers() as i64));
    props.insert(
        "legs".into(),
        Value::String(sorted_json(journey.legs_json())),
    );
    props.insert("nodes".into(), json!(stops.len() as i64));

    session.run().detail("found", true);
    session.run().detail("arriveS", journey.arrive_s);
    session
        .run()
        .detail("transfers", journey.transfers() as u64);
    if let Some(out) = &opts.out {
        write_out(
            opts,
            out,
            vec![Feature {
                key: key.clone(),
                geometry: geometry.clone(),
                props: props.clone(),
            }],
        )?;
    }
    let summary = format!(
        "stop '{from}' to stop '{to}': depart {}, arrive {} ({} s), {} transfers, {} legs",
        clock(journey.depart_s),
        clock(journey.arrive_s),
        cost as i64,
        journey.transfers(),
        journey.legs.len()
    );
    if !opts.write {
        let out = opts.out.as_ref().expect("--no-write requires --out");
        return Ok((
            format!(
                "computed 1 transit path to {} ({summary}); nothing written to the store",
                out.display()
            ),
            vec![],
        ));
    }
    exec_keyed(
        session,
        statements::route::delete_route_steps(),
        std::slice::from_ref(&key),
        &Map::new(),
    )?;
    let stmt = statements::merge_feature(statements::route::ROUTE_PATH, false)
        .map_err(|e| e.to_string())?;
    let row = stored.row(&key, None, props, Map::new());
    let paths = session
        .write("paths", &stmt, std::iter::once(row))
        .map_err(String::from)?;
    let mut message = format!(
        "merged {} transit path ({} created): {summary}",
        paths.rows_sent, paths.counts.nodes_created
    );
    if paths.complete() {
        let stmt = statements::route::merge_route_step("Stop").map_err(|e| e.to_string())?;
        let rows: Vec<Value> = stops
            .iter()
            .enumerate()
            .map(|(seq, stop)| json!({"path": key, "seq": seq as i64, "node": stop}))
            .collect();
        let steps = session
            .write("steps", &stmt, rows.into_iter())
            .map_err(String::from)?;
        message.push_str(&format!(
            "; {} ROUTE_STEP relationships ({} created)",
            steps.rows_sent, steps.counts.relationships_created
        ));
    }
    Ok((
        message,
        vec![
            "MATCH (p:RoutePath {mode: 'transit'}) RETURN p.key, p.departS, p.arriveS, p.transfers, p.legs LIMIT 25".into(),
            "MATCH (p:RoutePath {mode: 'transit'})-[s:ROUTE_STEP]->(stop:Stop) RETURN p.key, s.seq, stop.key ORDER BY p.key, s.seq LIMIT 50".into(),
        ],
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn call(trip: &str, stop: &str, seq: i64, t: &str) -> Call {
        let s = crate::parse_clock(t).unwrap();
        Call {
            trip: trip.into(),
            stop: stop.into(),
            seq,
            arrives_s: s,
            departs_s: s,
        }
    }

    fn walk(from: &str, to: &str, seconds: i64) -> Footpath {
        Footpath {
            from: from.into(),
            to: to.into(),
            seconds,
        }
    }

    fn at(t: &str) -> i64 {
        crate::parse_clock(t).unwrap()
    }

    /// Two lines that meet at X/Y (a 2-minute walk apart), and a later
    /// direct trip A -> D that arrives after the connection does.
    ///
    /// red:    A 08:00 -> B 08:05 -> X 08:10
    /// blue:   Y 08:15 -> D 08:25          (needs the walk X -> Y)
    /// blue-0: Y 08:11 -> D 08:21          (leaves before the walk ends)
    /// direct: A 08:02 -> D 08:40
    fn day() -> Timetable {
        Timetable::build(
            vec![
                // Out of order on purpose: calls are ordered by seq.
                call("red", "X", 3, "08:10"),
                call("red", "A", 1, "08:00"),
                call("red", "B", 2, "08:05"),
                call("blue", "Y", 1, "08:15"),
                call("blue", "D", 2, "08:25"),
                call("blue-0", "Y", 1, "08:11"),
                call("blue-0", "D", 2, "08:21"),
                call("direct", "A", 1, "08:02"),
                call("direct", "D", 2, "08:40"),
            ],
            vec![walk("X", "Y", 120), walk("Y", "X", 120)],
        )
    }

    #[test]
    fn the_transfer_beats_the_later_direct_trip() {
        let t = day();
        assert_eq!(t.trip_count(), 4);
        assert_eq!(t.connection_count(), 5);
        let j = t.earliest_arrival("A", "D", at("07:55")).unwrap();
        assert_eq!(j.arrive_s, at("08:25"));
        assert_eq!(j.depart_s, at("07:55"));
        assert_eq!(j.transfers(), 1);
        let legs: Vec<(Option<&str>, &str, &str, i64, i64)> = j
            .legs
            .iter()
            .map(|l| {
                (
                    l.trip.as_deref(),
                    l.from.as_str(),
                    l.to.as_str(),
                    l.depart_s,
                    l.arrive_s,
                )
            })
            .collect();
        assert_eq!(
            legs,
            [
                (Some("red"), "A", "X", at("08:00"), at("08:10")),
                (None, "X", "Y", at("08:10"), at("08:12")),
                (Some("blue"), "Y", "D", at("08:15"), at("08:25")),
            ]
        );
        // The ride lists the stop it passes through.
        assert_eq!(j.legs[0].stops, ["A", "B", "X"]);
        assert_eq!(j.stops(), ["A", "B", "X", "Y", "D"]);
        let json = j.legs_json();
        assert_eq!(json[1]["tripKey"], "walk");
        assert_eq!(json[2]["tripKey"], "blue");
        assert_eq!(json[2]["depart"], "08:15:00");
    }

    #[test]
    fn a_missed_connection_falls_back_to_the_direct_trip() {
        let t = day();
        // Ready at 08:01: red has left, the direct trip has not.
        let j = t.earliest_arrival("A", "D", at("08:01")).unwrap();
        assert_eq!(j.arrive_s, at("08:40"));
        assert_eq!(j.transfers(), 0);
        assert_eq!(j.legs.len(), 1);
        assert_eq!(j.legs[0].trip.as_deref(), Some("direct"));
        // Boarding mid-trip: from B only red is useful.
        let j = t.earliest_arrival("B", "D", at("08:00")).unwrap();
        assert_eq!(j.arrive_s, at("08:25"));
        assert_eq!(j.legs[0].stops, ["B", "X"]);
    }

    #[test]
    fn no_path_is_none_not_an_error() {
        let t = day();
        // After the last departure.
        assert!(t.earliest_arrival("A", "D", at("09:00")).is_none());
        // Against the direction of every trip.
        assert!(t.earliest_arrival("D", "A", at("06:00")).is_none());
        // A stop the timetable never mentions.
        assert!(t.earliest_arrival("A", "nowhere", at("06:00")).is_none());
    }

    #[test]
    fn walking_alone_can_be_the_answer() {
        let t = day();
        let j = t.earliest_arrival("X", "Y", at("09:30")).unwrap();
        assert_eq!(j.arrive_s, at("09:32"));
        assert_eq!(j.transfers(), 0);
        assert_eq!(j.legs.len(), 1);
        assert_eq!(j.legs[0].trip, None);
    }

    #[test]
    fn staying_aboard_is_free_but_changing_vehicles_takes_the_stops_minimum() {
        // t1 A -> M -> Z continues through M at once; t2 leaves M one
        // minute after t1 arrives and reaches Z sooner than t1 does.
        let calls = vec![
            call("t1", "A", 1, "08:00"),
            call("t1", "M", 2, "08:10"),
            call("t1", "Z", 3, "08:40"),
            call("t2", "M", 1, "08:11"),
            call("t2", "Z", 2, "08:20"),
        ];
        // No minimum at M: change to t2.
        let quick = Timetable::build(calls.clone(), vec![]);
        let j = quick.earliest_arrival("A", "Z", at("08:00")).unwrap();
        assert_eq!((j.arrive_s, j.transfers()), (at("08:20"), 1));
        // A 3-minute minimum at M (a TRANSFER from M to itself): t2 is
        // missed, and staying on t1, which needs no change, wins.
        let strict = Timetable::build(calls, vec![walk("M", "M", 180)]);
        let j = strict.earliest_arrival("A", "Z", at("08:00")).unwrap();
        assert_eq!((j.arrive_s, j.transfers()), (at("08:40"), 0));
        assert_eq!(j.legs[0].stops, ["A", "M", "Z"]);
    }

    #[test]
    fn footpath_durations() {
        assert_eq!(Footpath::duration(Some(90.0), Some(500.0)), Some(90));
        // 100 m at 5 km/h is 72 s.
        assert_eq!(Footpath::duration(None, Some(100.0)), Some(72));
        assert_eq!(Footpath::duration(Some(0.0), None), Some(0));
        assert_eq!(Footpath::duration(None, None), None);
    }

    #[test]
    fn calls_decode_with_one_or_both_times() {
        let c = decode_call(&json!({"tripKey": "t", "stopKey": "s", "seq": 2,
                                    "arrivesS": 100, "departsS": 130}))
        .unwrap();
        assert_eq!((c.arrives_s, c.departs_s, c.seq), (100, 130, 2));
        let c = decode_call(&json!({"tripKey": "t", "stopKey": "s", "seq": 2.0,
                                    "arrivesS": null, "departsS": 130.0}))
        .unwrap();
        assert_eq!((c.arrives_s, c.departs_s), (130, 130));
        assert!(decode_call(&json!({"tripKey": "t", "stopKey": "s", "seq": 2})).is_none());
        assert!(decode_call(&json!({"stopKey": "s", "seq": 2, "departsS": 1})).is_none());
    }

    #[test]
    fn keys_carry_the_departure() {
        assert_eq!(journey_key("A", "D", 28_800), "route/A/D/transit/28800");
    }
}
