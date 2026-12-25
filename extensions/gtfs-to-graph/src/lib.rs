//! `gtfs-to-graph`: one service day of a GTFS feed (zip or directory) as
//! the transit graph of `docs/conventions.md` ("Transit").
//!
//! A run reads the small tables, makes one streaming pass over
//! `stop_times.txt` to work out the day ([`schedule`]), then writes, in
//! this order, so the small phases every later one depends on land
//! first: stops, routes, `PART_OF`, `TRANSFER`, `WALK`, trips and the
//! aggregated `NEXT_STOP`. With `--time-expanded` a second streaming pass
//! writes the timetable itself: `StopTime` nodes with `AT`, `RIDE` along
//! each trip and `WAIT` between consecutive departures at a stop.
//!
//! Every count in the summary is the host's own, from the write reports.

#![deny(unused_must_use)]

pub mod feed;
pub mod links;
pub mod schedule;
pub mod stop_times;

use feed::{calendar_span, parse_service_date, Feed, Notes, ServiceDate};
use geo::Coord;
use links::{plan_part_of, plan_transfers, plan_walk, Transfers};
use relate_geo::wire;
use relate_geo_child::statements::{self, transit};
use relate_geo_child::{Session, WriteReport};
use schedule::{
    clean_trip, plan_day, replay_trips, sort_waits, stop_time_key, trip_key, wait_pairs, Day, Plan,
    TripState, WaitEntry, NO_DIRECTION,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::path::PathBuf;
use stop_times::SortedCalls;

/// The request envelope: resolved flag values keyed by the manifest's
/// flag names verbatim (kebab-case), the positional verbatim.
#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub struct Envelope {
    #[serde(rename = "FEED", default, skip_serializing_if = "Option::is_none")]
    pub feed: Option<String>,
    /// The service day, `YYYYMMDD`. Empty overlays every trip of the feed.
    #[serde(default)]
    pub date: String,
    /// Radius of the proximity `TRANSFER`s in metres; 0 writes none.
    #[serde(default = "default_transfer_m")]
    pub transfer_m: i64,
    /// The street-network label stops snap to with `WALK`; empty skips.
    #[serde(default = "default_walk_to")]
    pub walk_to: String,
    /// The farthest a stop may be from its `WALK` target, in metres.
    #[serde(default = "default_walk_max_m")]
    pub walk_max_m: i64,
    /// Also write the timetable: `StopTime`, `AT`, `RIDE`, `WAIT`.
    #[serde(default)]
    pub time_expanded: bool,
    /// Window of the time-expanded phase: how many of the day's trips
    /// (ordered by `trip_id`) this run writes. 0 is all of them.
    #[serde(default)]
    pub max_trips: i64,
    /// Window of the time-expanded phase: the first trip's ordinal.
    #[serde(default)]
    pub offset: i64,
    /// Print the run summary as one JSON object (handled by the session).
    #[serde(default)]
    pub json: bool,
    #[serde(flatten)]
    pub upload: relate_geo_child::upload::Upload,
}

fn default_transfer_m() -> i64 {
    200
}
fn default_walk_to() -> String {
    "Junction".into()
}
fn default_walk_max_m() -> i64 {
    250
}

/// The validated, lowered options.
#[derive(Debug)]
pub struct Opts {
    pub feed: PathBuf,
    /// `None` overlays every trip of the feed (no calendar filtering).
    pub date: Option<ServiceDate>,
    pub transfer_m: f64,
    /// `None` writes no `WALK`.
    pub walk_to: Option<String>,
    pub walk_max_m: f64,
    pub time_expanded: bool,
    /// `None` is every trip from `offset` on.
    pub max_trips: Option<u32>,
    pub offset: u32,
}

impl Envelope {
    pub fn opts(&self) -> Result<Opts, String> {
        let feed = self
            .feed
            .as_ref()
            .ok_or_else(|| "the FEED positional is required".to_string())?;
        let feed = PathBuf::from(feed);
        if !feed.is_file() && !feed.is_dir() {
            return Err(format!("not a GTFS zip or directory: {}", feed.display()));
        }
        self.lowered(feed)
    }

    /// The flags lowered to [`Opts`], with `feed` naming the feed in
    /// messages and the run record: a path, or a label for an in-memory
    /// feed (the wasm bridge's upload).
    pub fn lowered(&self, feed: PathBuf) -> Result<Opts, String> {
        let date = if self.date.is_empty() {
            None
        } else {
            Some(parse_service_date(&self.date)?)
        };
        if self.transfer_m < 0 {
            return Err("--transfer-m must be non-negative".into());
        }
        if self.walk_max_m < 0 {
            return Err("--walk-max-m must be non-negative".into());
        }
        let walk_to = if self.walk_to.is_empty() {
            None
        } else {
            relate_geo_child::ident(&self.walk_to)
                .map_err(|e| format!("--walk-to must name a label: {e}"))?;
            Some(self.walk_to.clone())
        };
        let window = |v: i64, flag: &str| {
            u32::try_from(v).map_err(|_| format!("--{flag} must be between 0 and {}", u32::MAX))
        };
        let (max_trips, offset) = (
            window(self.max_trips, "max-trips")?,
            window(self.offset, "offset")?,
        );
        if !self.time_expanded && (max_trips > 0 || offset > 0) {
            return Err(
                "--max-trips and --offset window the --time-expanded phase; pass \
                 --time-expanded with them (the rest of the graph is written whole on every run)"
                    .into(),
            );
        }
        Ok(Opts {
            feed,
            date,
            transfer_m: self.transfer_m as f64,
            walk_to,
            walk_max_m: self.walk_max_m as f64,
            time_expanded: self.time_expanded,
            max_trips: (max_trips > 0).then_some(max_trips),
            offset,
        })
    }
}

impl Opts {
    /// Whether a trip ordinal falls in the time-expanded window.
    pub fn in_window(&self, ordinal: u32) -> bool {
        ordinal != u32::MAX
            && ordinal >= self.offset
            && self
                .max_trips
                .is_none_or(|n| u64::from(ordinal) < u64::from(self.offset) + u64::from(n))
    }

    /// One past the window's last ordinal, capped at the day's trips.
    fn window_end(&self, on_day: u32) -> u32 {
        match self.max_trips {
            Some(n) => (u64::from(self.offset) + u64::from(n)).min(u64::from(on_day)) as u32,
            None => on_day,
        }
    }
}

// ---------------------------------------------------------------------------
// Rows.
// ---------------------------------------------------------------------------

fn put(props: &mut Map<String, Value>, name: &str, text: &str) {
    if !text.is_empty() {
        props.insert(name.to_string(), Value::String(text.to_string()));
    }
}

/// The `Stop` rows: the full geometry convention plus the GTFS
/// attributes under `props`.
pub fn stop_rows<'a>(plan: &'a Plan<'a>) -> impl Iterator<Item = Value> + 'a {
    plan.feed
        .stops
        .iter()
        .zip(&plan.stop_geometry)
        .filter_map(|(s, g)| {
            let g = g.as_ref()?;
            let mut props = Map::new();
            put(&mut props, "name", &s.name);
            put(&mut props, "code", &s.code);
            put(&mut props, "desc", &s.desc);
            put(&mut props, "platformCode", &s.platform_code);
            put(&mut props, "zoneId", &s.zone_id);
            props.insert("locationType".into(), json!(s.location_type));
            if let Some(w) = s.wheelchair {
                props.insert("wheelchairBoarding".into(), json!(w));
            }
            Some(g.row(&s.id, None, props, Map::new()))
        })
}

/// The `Route` rows.
pub fn route_rows(feed: &Feed) -> impl Iterator<Item = Value> + '_ {
    feed.routes.iter().map(|r| {
        let mut props = Map::new();
        put(&mut props, "shortName", &r.short_name);
        put(&mut props, "longName", &r.long_name);
        match r.route_type.parse::<i64>() {
            Ok(t) => {
                props.insert("type".into(), json!(t));
            }
            Err(_) => put(&mut props, "type", &r.route_type),
        }
        if let Some(agency) = feed.agency_of(r) {
            put(&mut props, "agency", &agency);
        }
        json!({"key": r.id, "props": props})
    })
}

/// The `Trip` rows: one per run of each trip in the graph.
pub fn trip_rows<'a>(plan: &'a Plan<'a>, day: &'a Day) -> impl Iterator<Item = Value> + 'a {
    plan.feed
        .trips
        .iter()
        .enumerate()
        .filter(|(i, _)| day.state[*i] == TripState::Running)
        .flat_map(|(i, t)| {
            plan.run_departures(i as u32).into_iter().map(move |d| {
                let mut props = Map::new();
                put(&mut props, "routeKey", &t.route_id);
                put(&mut props, "serviceId", &t.service_id);
                put(&mut props, "headsign", &t.headsign);
                if let Some(dir) = t.direction {
                    props.insert("directionId".into(), json!(dir));
                }
                json!({"key": trip_key(&t.id, d), "props": props})
            })
        })
}

/// The aggregated `NEXT_STOP` rows. The key is
/// `<routeKey>/<directionId or ->/<from stop>/<to stop>`.
pub fn next_stop_rows(plan: &Plan, day: &Day) -> Vec<Value> {
    let stops = &plan.feed.stops;
    day.next_stops
        .stats()
        .into_iter()
        .map(|(k, s)| {
            let route = plan.route_ids[k.route as usize];
            let (a, b) = (&stops[k.from as usize].id, &stops[k.to as usize].id);
            let (direction, shown) = if k.direction == NO_DIRECTION {
                (Value::Null, "-".to_string())
            } else {
                (json!(k.direction), k.direction.to_string())
            };
            json!({
                "key": format!("{route}/{shown}/{a}/{b}"),
                "a": a,
                "b": b,
                "props": {
                    "routeKey": route,
                    "directionId": direction,
                    "trips": s.trips,
                    "minSeconds": s.min_seconds,
                    "medianSeconds": s.median_seconds,
                    "headwaySeconds": s.headway_seconds,
                    "firstDepartsS": s.first_departs,
                    "lastDepartsS": s.last_departs,
                },
            })
        })
        .collect()
}

/// The `StopTime.key` of a call in the `WAIT` chains.
fn wait_key(feed: &Feed, e: &WaitEntry) -> String {
    stop_time_key(
        &trip_key(&feed.trips[e.trip as usize].id, e.departure()),
        e.seq,
    )
}

// ---------------------------------------------------------------------------
// The run.
// ---------------------------------------------------------------------------

/// Copy notes gathered without a session into the run record.
fn record_notes<S: Session>(session: &mut S, notes: Notes) {
    let kept = notes.reasons.len() as u64;
    for reason in notes.reasons {
        session.run().skip(reason);
    }
    for _ in kept..notes.skipped {
        session.run().skip("another source record was skipped");
    }
    for w in notes.warnings {
        session.run().warn(w);
    }
}

fn text(e: relate_geo::Error) -> String {
    e.to_string()
}

/// One import over the session: open the feed, then [`import_feed`].
pub fn import<S: Session>(session: &mut S, envelope: Envelope) -> Result<(), String> {
    session.run().read_only = envelope.upload.plan;
    let opts = envelope.opts()?;
    if envelope.upload.requested() {
        let files = if opts.feed.is_dir() {
            let mut paths = std::fs::read_dir(&opts.feed)
                .map_err(|e| e.to_string())?
                .map(|e| e.map(|e| e.path()))
                .collect::<Result<Vec<_>, _>>()
                .map_err(|e| e.to_string())?;
            paths.retain(|p| p.extension().is_some_and(|ext| ext == "txt"));
            paths.sort();
            paths
        } else {
            vec![opts.feed.clone()]
        };
        if envelope.upload.preflight(session, Some(files))? {
            return Ok(());
        }
    }
    let feed = Feed::open(&opts.feed)?;
    import_feed(session, &opts, feed)
}

/// The import itself over an already-read feed: [`Feed::open`] from a
/// path, or [`Feed::from_bytes`] (the wasm bridge's upload).
pub fn import_feed<S: Session>(session: &mut S, opts: &Opts, feed: Feed) -> Result<(), String> {
    let mut feed = feed;
    let mut notes = std::mem::take(&mut feed.notes);
    let feed = feed;
    let plan = Plan::new(&feed, opts.date, &mut notes);
    let lookup = plan.lookup();
    let (mut day, sorted, day_notes) =
        plan_day(&plan, &lookup, opts.time_expanded, SortedCalls::RUN_ROWS)?;
    notes.absorb(day_notes);

    session.run().source = opts.feed.display().to_string();
    session.run().window = window_label(opts, plan.on_day);
    match opts.date {
        None => session.run().warn(
            "no --date: every trip of the feed is overlaid as one day, so `trips` and \
             `headwaySeconds` count all service patterns at once; pass --date YYYYMMDD for a \
             real service day",
        ),
        Some((d, _)) if plan.on_day == 0 => {
            let span = match calendar_span(&feed) {
                Some((lo, hi)) => format!(" (its calendar runs from {lo} to {hi})"),
                None => " (it has no calendar.txt or calendar_dates.txt)".to_string(),
            };
            session
                .run()
                .warn(format!("no trip of the feed runs on {d}{span}"));
        }
        Some(_) => {}
    }

    // Schema before the first write.
    let mut ddl = vec![
        statements::range_index("Stop").map_err(text)?,
        statements::point_index("Stop").map_err(text)?,
        statements::range_index("Route").map_err(text)?,
        statements::range_index("Trip").map_err(text)?,
    ];
    if opts.time_expanded {
        ddl.push(statements::range_index("StopTime").map_err(text)?);
    }
    session.ensure_schema(&ddl).map_err(String::from)?;

    // The base graph, small phases first: everything later matches on
    // these nodes, and a store that runs out of room mid-timetable has
    // them whole.
    let stop_statement = statements::merge_feature("Stop", false).map_err(text)?;
    let mut complete = session
        .write("stops", &stop_statement, stop_rows(&plan))
        .map_err(String::from)?
        .complete();
    complete &= session
        .write("routes", transit::merge_route(), route_rows(&feed))
        .map_err(String::from)?
        .complete();

    let (part_of, orphans) = plan_part_of(&plan);
    if orphans > 0 {
        session.run().warn(format!(
            "{orphans} stops name a parent_station that is not in the graph; no PART_OF was \
             written for them"
        ));
    }
    let stop_id = |i: u32| feed.stops[i as usize].id.as_str();
    complete &= session
        .write(
            "part-of",
            transit::merge_part_of(),
            part_of
                .iter()
                .map(|(c, p)| json!({"a": stop_id(*c), "b": stop_id(*p)})),
        )
        .map_err(String::from)?
        .complete();

    let transfers = plan_transfers(&plan, opts.transfer_m, &mut notes);
    complete &= session
        .write(
            "transfers",
            transit::merge_transfer(),
            transfers.edges.iter().map(|e| {
                json!({
                    "a": stop_id(e.from),
                    "b": stop_id(e.to),
                    "props": {
                        "distanceM": e.distance_m,
                        "minTransferS": e.min_transfer_s,
                        "source": e.source,
                    },
                })
            }),
        )
        .map_err(String::from)?
        .complete();
    record_notes(session, notes);

    let walk = match &opts.walk_to {
        Some(label) if complete => Some(write_walk(session, &plan, label, opts.walk_max_m)?),
        _ => None,
    };

    complete &= session
        .write("trips", transit::merge_trip(), trip_rows(&plan, &day))
        .map_err(String::from)?
        .complete();
    let report = session
        .write(
            "next-stop",
            transit::merge_next_stop(),
            next_stop_rows(&plan, &day).into_iter(),
        )
        .map_err(String::from)?;
    complete &= report.complete();

    if opts.time_expanded && complete {
        let finished = write_timetable(session, opts, &plan, &lookup, &mut day, sorted.as_ref())?;
        let end = opts.window_end(plan.on_day);
        if finished && end < plan.on_day {
            session.continue_from("offset", i64::from(end));
        }
    }
    drop(sorted);

    details(session, opts, &plan, &day, &transfers, walk.as_ref());
    let (headline, starters) = summarize(session, opts, &plan, walk.as_ref());
    session.finish(&headline, &starters).map_err(String::from)
}

/// What the `WALK` phase found.
struct Walk {
    label: String,
    /// Nodes of the label with a location.
    targets: usize,
    /// Stops with a target within reach.
    snapped: usize,
    /// Stops with no target within reach.
    out_of_reach: usize,
}

/// Page-read the street-network nodes of `label`, snap every stop to
/// the nearest one within `max_m`, and write `WALK`. A stop's `WALK` to
/// some other node of the label (from a run against an earlier network)
/// is removed first, so each stop has one access point.
fn write_walk<S: Session>(
    session: &mut S,
    plan: &Plan,
    label: &str,
    max_m: f64,
) -> Result<Walk, String> {
    let read = statements::paged_read(label, &["loc"], None).map_err(text)?;
    let mut targets: Vec<(i64, Coord<f64>)> = Vec::new();
    let mut without_location: u64 = 0;
    for row in session.read_paged(&read, 2048).map_err(String::from)? {
        let row = row.map_err(String::from)?;
        match (
            row.get("id").and_then(Value::as_i64),
            row.get("loc").and_then(wire::decode_point),
        ) {
            (Some(id), Some(c)) => targets.push((id, c)),
            _ => without_location += 1,
        }
    }
    if without_location > 0 {
        session.run().warn(format!(
            "{without_location} :{label} nodes have no `loc` point and cannot be WALK targets"
        ));
    }
    if targets.is_empty() {
        // The default label on a store without a street network is the
        // ordinary transit-only import; a label the user chose and the
        // store lacks is worth a warning.
        if label != default_walk_to() {
            session.run().warn(format!(
                "the store has no :{label} nodes with a location; no WALK was written"
            ));
        }
        return Ok(Walk {
            label: label.to_string(),
            targets: 0,
            snapped: 0,
            out_of_reach: 0,
        });
    }
    let stops: Vec<(u32, Coord<f64>)> = plan
        .feed
        .stops
        .iter()
        .enumerate()
        .filter(|(i, _)| plan.usable[*i])
        .filter_map(|(i, s)| s.coord.map(|c| (i as u32, c)))
        .collect();
    let snaps = plan_walk(&stops, &targets, max_m);
    let out_of_reach = snaps.iter().filter(|s| s.target.is_none()).count();
    let stop_id = |i: u32| plan.feed.stops[i as usize].id.as_str();
    let prune = transit::prune_walk(label).map_err(text)?;
    let pruned = session
        .write(
            "walk-prune",
            &prune,
            snaps
                .iter()
                .map(|s| json!({"a": stop_id(s.stop), "b": s.target.map_or(-1, |t| t.0)})),
        )
        .map_err(String::from)?;
    if pruned.complete() {
        let merge = transit::merge_walk(label).map_err(text)?;
        let written: WriteReport = session
            .write(
                "walk",
                &merge,
                snaps.iter().filter_map(|s| {
                    s.target
                        .map(|(id, d)| json!({"a": stop_id(s.stop), "b": id, "distanceM": d}))
                }),
            )
            .map_err(String::from)?;
        // A capacity stop here is reported by the session's status.
        let _ = written.complete();
    }
    if out_of_reach > 0 {
        session.run().warn(format!(
            "{out_of_reach} of {} stops have no :{label} node within {max_m} m; no WALK was \
             written for them (raise --walk-max-m, or import the street network around them)",
            snaps.len()
        ));
    }
    Ok(Walk {
        label: label.to_string(),
        targets: targets.len(),
        snapped: snaps.len() - out_of_reach,
        out_of_reach,
    })
}

/// Rows a time-expanded batch holds before it is written.
const TIMETABLE_BATCH: usize = 20_000;

/// The time-expanded phase: stream the trips of the window again and
/// write each one's `StopTime` nodes (with `AT`) and `RIDE`s, then the
/// `WAIT` chains that touch the window. Returns whether everything
/// landed (`false` when the store ran out of room).
fn write_timetable<S: Session>(
    session: &mut S,
    opts: &Opts,
    plan: &Plan,
    lookup: &stop_times::Lookup,
    day: &mut Day,
    sorted: Option<&SortedCalls>,
) -> Result<bool, String> {
    let feed = plan.feed;
    let mut calls: Vec<Value> = Vec::with_capacity(TIMETABLE_BATCH);
    let mut rides: Vec<Value> = Vec::with_capacity(TIMETABLE_BATCH);
    let flush =
        |session: &mut S, calls: &mut Vec<Value>, rides: &mut Vec<Value>| -> Result<bool, String> {
            let nodes = session
                .write("stop-times", transit::merge_stop_time(), calls.drain(..))
                .map_err(String::from)?;
            if !nodes.complete() {
                rides.clear();
                return Ok(false);
            }
            // RIDE matches both of its StopTime nodes, so it follows them.
            let edges = session
                .write("ride", transit::merge_ride(), rides.drain(..))
                .map_err(String::from)?;
            Ok(edges.complete())
        };
    let mut landed = true;
    replay_trips(plan, lookup, sorted, |trip, raw| {
        let t = trip as usize;
        if day.state[t] != TripState::Running || !opts.in_window(plan.ordinal[t]) {
            return Ok(true);
        }
        let source = &feed.trips[t];
        let cleaned = clean_trip(raw, &plan.usable)
            .map_err(|why| format!("trip '{}' changed between passes: {why}", source.id))?;
        let Some(first) = cleaned.calls.first() else {
            return Ok(true);
        };
        for (departure, shift) in plan.runs(trip, first.dep) {
            let key = trip_key(&source.id, departure);
            let mut previous: Option<(String, i32)> = None;
            for c in &cleaned.calls {
                let call_key = stop_time_key(&key, c.seq);
                let (arrives, departs) = (c.arr + shift, c.dep + shift);
                if let Some((from, left)) = previous.take() {
                    rides.push(json!({"a": from, "b": call_key, "seconds": arrives - left}));
                }
                calls.push(json!({
                    "key": call_key,
                    "tripKey": key,
                    "stopKey": feed.stops[c.stop as usize].id,
                    "routeKey": source.route_id,
                    "seq": c.seq,
                    "arrivesS": arrives,
                    "departsS": departs,
                }));
                previous = Some((call_key, departs));
            }
        }
        if calls.len() >= TIMETABLE_BATCH {
            landed = flush(session, &mut calls, &mut rides)?;
        }
        Ok(landed)
    })?;
    if landed {
        landed = flush(session, &mut calls, &mut rides)?;
    }
    if !landed {
        return Ok(false);
    }

    // WAIT: each call to the next departure at its stop, over the whole
    // day. A windowed run sends the pairs that touch its window; a pair
    // whose other end belongs to a window not yet imported matches
    // nothing now and is written by that window's run.
    let mut chain = std::mem::take(&mut day.waits);
    sort_waits(&mut chain, |e| wait_key(feed, e));
    let touches = |e: &WaitEntry| opts.in_window(plan.ordinal[e.trip as usize]);
    let report = session
        .write(
            "wait",
            transit::merge_wait(),
            wait_pairs(&chain)
                .filter(|(a, b)| touches(a) || touches(b))
                .map(|(a, b)| {
                    json!({
                        "a": wait_key(feed, a),
                        "b": wait_key(feed, b),
                        "seconds": b.departs - a.departs,
                    })
                }),
        )
        .map_err(String::from)?;
    Ok(report.complete())
}

fn window_label(opts: &Opts, on_day: u32) -> String {
    let mut s = match opts.date {
        Some((d, _)) => format!("date={d}"),
        None => "date=all".to_string(),
    };
    if opts.time_expanded {
        s.push_str(&format!(
            " trips={}..{} of {on_day}",
            opts.offset.min(on_day),
            opts.window_end(on_day).max(opts.offset.min(on_day))
        ));
    }
    s
}

/// Package facts for the JSON summary.
fn details<S: Session>(
    session: &mut S,
    opts: &Opts,
    plan: &Plan,
    day: &Day,
    transfers: &Transfers,
    walk: Option<&Walk>,
) {
    let run = session.run();
    run.detail(
        "serviceDate",
        opts.date.map_or(Value::Null, |(d, _)| json!(d.to_string())),
    );
    if let Some(services) = plan.services {
        run.detail("servicesOnDay", services as u64);
    }
    run.detail("tripsInFeed", plan.feed.trips.len() as u64);
    run.detail("tripsOnDay", u64::from(plan.on_day));
    run.detail("tripRuns", day.stats.trip_runs);
    run.detail("frequencyTrips", day.stats.frequency_trips);
    run.detail("stopTimesRows", day.stats.scan.rows);
    run.detail("stopTimesRowsOnDay", day.stats.scan.rows_on_day);
    run.detail("calls", day.stats.calls);
    run.detail("interpolatedTimes", day.stats.interpolated);
    run.detail("stopPairObservations", day.next_stops.observations());
    run.detail("stopTimesSortedOnDisk", day.ungrouped);
    run.detail(
        "transfers",
        json!({
            "fromFeed": transfers.from_feed,
            "proximity": transfers.proximity,
            "notPossible": transfers.not_possible,
            "inSeat": transfers.in_seat,
            "sameStopWithoutTime": transfers.same_stop,
            "radiusM": opts.transfer_m,
        }),
    );
    if let Some(w) = walk {
        run.detail(
            "walk",
            json!({
                "label": w.label,
                "targets": w.targets,
                "stopsInReach": w.snapped,
                "stopsOutOfReach": w.out_of_reach,
                "maxM": opts.walk_max_m,
            }),
        );
    }
    if opts.time_expanded {
        run.detail(
            "timeExpanded",
            json!({
                "offset": opts.offset,
                "maxTrips": opts.max_trips,
                "windowEnd": opts.window_end(plan.on_day),
            }),
        );
    }
}

/// The headline and the starter queries. Every number is the host's:
/// rows it accepted, and how many of them were new.
fn summarize<S: Session>(
    session: &S,
    opts: &Opts,
    plan: &Plan,
    walk: Option<&Walk>,
) -> (String, Vec<String>) {
    let run = session.run_ref();
    let nodes = |phase: &str, what: &str| {
        let p = run.phase(phase);
        format!(
            "{} {what} ({} created)",
            p.rows_sent, p.counts.nodes_created
        )
    };
    let rels = |phase: &str, what: &str| {
        let p = run.phase(phase);
        format!(
            "{} {what} ({} created)",
            p.rows_sent, p.counts.relationships_created
        )
    };
    let day = match opts.date {
        Some((d, _)) => format!("service day {d}"),
        None => "every service day overlaid".to_string(),
    };
    let mut parts = vec![
        nodes("stops", "stops"),
        nodes("routes", "routes"),
        nodes("trips", "trips"),
        rels("next-stop", "NEXT_STOP"),
        rels("transfers", "TRANSFER"),
        rels("part-of", "PART_OF"),
    ];
    if let Some(w) = walk.filter(|w| w.targets > 0) {
        parts.push(rels("walk", &format!("WALK to :{}", w.label)));
    }
    let mut text = format!(
        "merged {} from {} ({day})",
        parts.join(", "),
        opts.feed.display()
    );
    if opts.time_expanded {
        let p = run.phase("stop-times");
        text.push_str(&format!(
            "; timetable for trips {}..{} of {}: merged {} StopTime ({} created, {} AT created), {}, {}",
            opts.offset.min(plan.on_day),
            opts.window_end(plan.on_day).max(opts.offset.min(plan.on_day)),
            plan.on_day,
            p.rows_sent,
            p.counts.nodes_created,
            p.counts.relationships_created,
            rels("ride", "RIDE"),
            rels("wait", "WAIT"),
        ));
    }
    let mut starters = vec![
        "MATCH (a:Stop)-[n:NEXT_STOP]->(b:Stop) RETURN n.routeKey AS route, a.name AS stop, \
         b.name AS next, n.trips AS trips, n.headwaySeconds AS headway ORDER BY trips DESC LIMIT 25"
            .to_string(),
        "MATCH (a:Stop)-[t:TRANSFER]->(b:Stop) RETURN a.name, b.name, t.distanceM AS metres, \
         t.minTransferS AS seconds, t.source ORDER BY metres LIMIT 25"
            .to_string(),
    ];
    if opts.time_expanded {
        starters.push(
            "MATCH (s:Stop)<-[:AT]-(st:StopTime) WITH s, st ORDER BY st.departsS LIMIT 1 \
             MATCH (st)-[:RIDE|WAIT*1..4]->(later:StopTime)-[:AT]->(reached:Stop) \
             RETURN s.name AS origin, reached.name AS stop, min(later.arrivesS) AS arrivesS \
             ORDER BY arrivesS LIMIT 25"
                .to_string(),
        );
    }
    (text, starters)
}

#[cfg(test)]
mod tests;
