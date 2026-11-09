//! The `gtfs-to-graph` logic (plan §6.5): open the GTFS feed (zip or
//! directory) *after* the handshake, expand the calendar for `--date`,
//! and write the transit graph — `(:Stop)`, `(:Route)`, `(:Trip)`,
//! `NEXT_STOP` chains (the windowed bulk), `TRANSFER` radius edges from
//! the child's R-tree, `WALK` snaps to a street-graph label, and
//! optional time-expanded `(:StopTime)` nodes.
//!
//! The parsing and graph-building layers are pure functions over the
//! feed structs, so the tests need no MCP session.

use geo::Coord;
use relate_geo::index::SpatialIndex;
use relate_geo::measure::haversine_m;
use relate_geo::wire;
use relate_geo_child::{session::RealSession, statements, RunRecord, WriteStatus};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::io::Read;
use std::path::{Path, PathBuf};

/// The request envelope: resolved flag values keyed by the manifest's
/// flag names verbatim (kebab-case), the positional verbatim.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct Envelope {
    #[serde(rename = "FEED", default)]
    pub feed: Option<String>,
    #[serde(default)]
    pub date: String,
    #[serde(default = "default_transfer_m")]
    pub transfer_m: i64,
    #[serde(default = "default_walk_to")]
    pub walk_to: String,
    #[serde(default)]
    pub time_expanded: bool,
    #[serde(default)]
    pub limit: i64,
    #[serde(default)]
    pub offset: i64,
}

fn default_transfer_m() -> i64 {
    200
}
fn default_walk_to() -> String {
    "Junction".into()
}

/// A service day: the GTFS `YYYYMMDD` integer plus its weekday (Monday =
/// 0 … Sunday = 6) for the calendar flags.
pub type ServiceDate = (i32, usize);

/// The validated, lowered options.
#[derive(Debug)]
pub struct Opts {
    pub feed: PathBuf,
    /// `None` imports every trip (no calendar filtering).
    pub date: Option<ServiceDate>,
    pub transfer_m: f64,
    pub walk_to: String,
    pub time_expanded: bool,
    pub limit: i64,
    pub offset: i64,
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
        let date = if self.date.is_empty() {
            None
        } else {
            Some(parse_service_date(&self.date)?)
        };
        if self.transfer_m < 0 {
            return Err("--transfer-m must be non-negative".into());
        }
        if self.walk_to.is_empty() {
            return Err("--walk-to must name a label".into());
        }
        if self.limit < 0 || self.offset < 0 {
            return Err("--limit and --offset must be non-negative".into());
        }
        Ok(Opts {
            feed,
            date,
            transfer_m: self.transfer_m as f64,
            walk_to: self.walk_to.clone(),
            time_expanded: self.time_expanded,
            limit: self.limit,
            offset: self.offset,
        })
    }
}

// ---------------------------------------------------------------------------
// The feed: parsed GTFS tables. All parsing is tolerant of missing
// optional files (calendar.txt, calendar_dates.txt, shapes.txt) and
// optional columns; required files and columns fail with the file named.
// ---------------------------------------------------------------------------

pub struct Stop {
    pub id: String,
    pub name: String,
    pub lon: f64,
    pub lat: f64,
}

pub struct Route {
    pub id: String,
    pub short_name: String,
    pub long_name: String,
    pub route_type: String,
}

pub struct Trip {
    pub id: String,
    pub route_id: String,
    pub service_id: String,
}

pub struct StopTime {
    pub trip_id: String,
    pub stop_id: String,
    pub arrival_s: i64,
    pub departure_s: i64,
    pub seq: i64,
}

pub struct Calendar {
    pub service_id: String,
    /// Monday = 0 … Sunday = 6.
    pub days: [bool; 7],
    pub start: i32,
    pub end: i32,
}

pub struct CalendarDate {
    pub service_id: String,
    pub date: i32,
    pub exception_type: i64,
}

/// The parsed feed.
pub struct Feed {
    pub stops: Vec<Stop>,
    pub routes: Vec<Route>,
    pub trips: Vec<Trip>,
    pub stop_times: Vec<StopTime>,
    pub calendars: Vec<Calendar>,
    pub calendar_dates: Vec<CalendarDate>,
}

// Raw CSV rows, stringly-typed so optional columns can default and
// numeric parsing can name its file and column on failure.
#[derive(Deserialize)]
struct StopRow {
    stop_id: String,
    #[serde(default)]
    stop_name: String,
    #[serde(default)]
    stop_lat: String,
    #[serde(default)]
    stop_lon: String,
}

#[derive(Deserialize)]
struct RouteRow {
    route_id: String,
    #[serde(default)]
    route_short_name: String,
    #[serde(default)]
    route_long_name: String,
    #[serde(default)]
    route_type: String,
}

#[derive(Deserialize)]
struct TripRow {
    trip_id: String,
    #[serde(default)]
    route_id: String,
    #[serde(default)]
    service_id: String,
}

#[derive(Deserialize)]
struct StopTimeRow {
    trip_id: String,
    #[serde(default)]
    stop_id: String,
    arrival_time: String,
    departure_time: String,
    stop_sequence: String,
}

#[derive(Deserialize)]
struct CalendarRow {
    service_id: String,
    #[serde(default)]
    monday: String,
    #[serde(default)]
    tuesday: String,
    #[serde(default)]
    wednesday: String,
    #[serde(default)]
    thursday: String,
    #[serde(default)]
    friday: String,
    #[serde(default)]
    saturday: String,
    #[serde(default)]
    sunday: String,
    start_date: String,
    end_date: String,
}

#[derive(Deserialize)]
struct CalendarDateRow {
    service_id: String,
    date: String,
    exception_type: String,
}

impl Feed {
    /// Open a feed zip or directory and parse the tables. Required files
    /// are stops/routes/trips/stop_times; calendar.txt and
    /// calendar_dates.txt are optional (§6.5).
    pub fn open(path: &Path) -> Result<Feed, String> {
        let read = |name: &str| read_entry(path, name);
        let stops = parse_required::<StopRow>(read("stops.txt")?, "stops.txt")?
            .into_iter()
            .map(|r| {
                Ok(Stop {
                    id: r.stop_id,
                    name: r.stop_name,
                    lat: parse_f64(&r.stop_lat, "stops.txt", "stop_lat")?,
                    lon: parse_f64(&r.stop_lon, "stops.txt", "stop_lon")?,
                })
            })
            .collect::<Result<Vec<_>, String>>()?;
        let routes = parse_required::<RouteRow>(read("routes.txt")?, "routes.txt")?
            .into_iter()
            .map(|r| Route {
                id: r.route_id,
                short_name: r.route_short_name,
                long_name: r.route_long_name,
                route_type: r.route_type,
            })
            .collect();
        let trips = parse_required::<TripRow>(read("trips.txt")?, "trips.txt")?
            .into_iter()
            .map(|r| Trip {
                id: r.trip_id,
                route_id: r.route_id,
                service_id: r.service_id,
            })
            .collect();
        let stop_times = parse_required::<StopTimeRow>(read("stop_times.txt")?, "stop_times.txt")?
            .into_iter()
            .map(|r| {
                Ok(StopTime {
                    trip_id: r.trip_id,
                    stop_id: r.stop_id,
                    arrival_s: parse_gtfs_time(&r.arrival_time)?,
                    departure_s: parse_gtfs_time(&r.departure_time)?,
                    seq: parse_i64(&r.stop_sequence, "stop_times.txt", "stop_sequence")?,
                })
            })
            .collect::<Result<Vec<_>, String>>()?;
        let calendars = match read("calendar.txt")? {
            Some(bytes) => parse_csv::<CalendarRow>(&bytes, "calendar.txt")?
                .into_iter()
                .map(|r| {
                    Ok(Calendar {
                        service_id: r.service_id,
                        days: [
                            flag(&r.monday),
                            flag(&r.tuesday),
                            flag(&r.wednesday),
                            flag(&r.thursday),
                            flag(&r.friday),
                            flag(&r.saturday),
                            flag(&r.sunday),
                        ],
                        start: parse_yyyymmdd(&r.start_date, "calendar.txt", "start_date")?,
                        end: parse_yyyymmdd(&r.end_date, "calendar.txt", "end_date")?,
                    })
                })
                .collect::<Result<Vec<_>, String>>()?,
            None => Vec::new(),
        };
        let calendar_dates = match read("calendar_dates.txt")? {
            Some(bytes) => parse_csv::<CalendarDateRow>(&bytes, "calendar_dates.txt")?
                .into_iter()
                .map(|r| {
                    Ok(CalendarDate {
                        service_id: r.service_id,
                        date: parse_yyyymmdd(&r.date, "calendar_dates.txt", "date")?,
                        exception_type: parse_i64(
                            &r.exception_type,
                            "calendar_dates.txt",
                            "exception_type",
                        )?,
                    })
                })
                .collect::<Result<Vec<_>, String>>()?,
            None => Vec::new(),
        };
        Ok(Feed {
            stops,
            routes,
            trips,
            stop_times,
            calendars,
            calendar_dates,
        })
    }
}

/// Read one member of the feed: a file under the directory, or an entry
/// of the zip. `Ok(None)` when the member is absent (optional files).
fn read_entry(feed: &Path, name: &str) -> Result<Option<Vec<u8>>, String> {
    if feed.is_dir() {
        return match std::fs::read(feed.join(name)) {
            Ok(bytes) => Ok(Some(bytes)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(format!("cannot read {}: {e}", feed.join(name).display())),
        };
    }
    let file =
        std::fs::File::open(feed).map_err(|e| format!("cannot open {}: {e}", feed.display()))?;
    let mut zip = zip::ZipArchive::new(file)
        .map_err(|e| format!("{} is not a GTFS zip: {e}", feed.display()))?;
    let result = match zip.by_name(name) {
        Ok(mut entry) => {
            let mut buf = Vec::new();
            entry
                .read_to_end(&mut buf)
                .map_err(|e| format!("cannot read {name} in {}: {e}", feed.display()))?;
            Ok(Some(buf))
        }
        Err(zip::result::ZipError::FileNotFound) => Ok(None),
        Err(e) => Err(format!("cannot read {name} in {}: {e}", feed.display())),
    };
    result
}

fn parse_csv<T: serde::de::DeserializeOwned>(bytes: &[u8], file: &str) -> Result<Vec<T>, String> {
    csv::ReaderBuilder::new()
        .flexible(true)
        .from_reader(bytes)
        .into_deserialize()
        .map(|r| r.map_err(|e| format!("{file}: {e}")))
        .collect()
}

fn parse_required<T: serde::de::DeserializeOwned>(
    bytes: Option<Vec<u8>>,
    file: &str,
) -> Result<Vec<T>, String> {
    match bytes {
        Some(b) => parse_csv(&b, file),
        None => Err(format!("the feed is missing the required {file}")),
    }
}

fn parse_f64(s: &str, file: &str, column: &str) -> Result<f64, String> {
    s.trim()
        .parse()
        .map_err(|_| format!("{file}: bad {column} value '{s}'"))
}

fn parse_i64(s: &str, file: &str, column: &str) -> Result<i64, String> {
    s.trim()
        .parse()
        .map_err(|_| format!("{file}: bad {column} value '{s}'"))
}

/// A calendar weekday flag cell: "1" is on, anything else (including an
/// absent column) is off.
fn flag(s: &str) -> bool {
    s.trim() == "1"
}

/// A GTFS date cell ("20260112") to the comparable `YYYYMMDD` integer.
fn parse_yyyymmdd(s: &str, file: &str, column: &str) -> Result<i32, String> {
    let s = s.trim();
    if s.len() == 8 && s.bytes().all(|b| b.is_ascii_digit()) {
        return s
            .parse()
            .map_err(|_| format!("{file}: bad {column} value '{s}'"));
    }
    Err(format!("{file}: bad {column} value '{s}' (want YYYYMMDD)"))
}

/// A GTFS time ("HH:MM:SS") to seconds since midnight. Hours may exceed
/// 23 for after-midnight service (GTFS spec); minutes and seconds may
/// not exceed 59.
pub fn parse_gtfs_time(s: &str) -> Result<i64, String> {
    let s = s.trim();
    let bad = || format!("bad GTFS time '{s}' (want HH:MM:SS)");
    let mut parts = s.split(':');
    let h: i64 = parts.next().and_then(|p| p.parse().ok()).ok_or_else(bad)?;
    let m: i64 = parts.next().and_then(|p| p.parse().ok()).ok_or_else(bad)?;
    let sec: i64 = parts.next().and_then(|p| p.parse().ok()).ok_or_else(bad)?;
    if parts.next().is_some() || h < 0 || !(0..60).contains(&m) || !(0..60).contains(&sec) {
        return Err(bad());
    }
    Ok(h * 3600 + m * 60 + sec)
}

/// A `--date YYYYMMDD` flag value to a [`ServiceDate`].
pub fn parse_service_date(s: &str) -> Result<ServiceDate, String> {
    let d = parse_yyyymmdd(s, "--date", "date")?;
    let (y, m, day) = (d / 10_000, (d / 100) % 100, d % 100);
    if !(1..=12).contains(&m) || !(1..=31).contains(&day) {
        return Err(format!("--date: bad date '{s}' (want YYYYMMDD)"));
    }
    Ok((d, weekday(y as i64, m as u32, day as u32)))
}

/// Days since 1970-01-01 (Howard Hinnant's days_from_civil).
fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let mp = (m as i64 + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// Monday = 0 … Sunday = 6 (1970-01-01 was a Thursday).
fn weekday(y: i64, m: u32, d: u32) -> usize {
    (days_from_civil(y, m, d) + 3).rem_euclid(7) as usize
}

/// The services running on a date: calendar rows whose span covers it
/// with the weekday flag on, minus `exception_type = 2` removals, plus
/// `exception_type = 1` additions (§6.5).
pub fn active_services(feed: &Feed, date: ServiceDate) -> BTreeSet<String> {
    let (d, wd) = date;
    let mut active: BTreeSet<String> = feed
        .calendars
        .iter()
        .filter(|c| c.start <= d && d <= c.end && c.days[wd])
        .map(|c| c.service_id.clone())
        .collect();
    for cd in &feed.calendar_dates {
        if cd.date == d {
            match cd.exception_type {
                1 => {
                    active.insert(cd.service_id.clone());
                }
                2 => {
                    active.remove(&cd.service_id);
                }
                _ => {}
            }
        }
    }
    active
}

// ---------------------------------------------------------------------------
// The graph rows, computed from the feed without a session.
// ---------------------------------------------------------------------------

/// Every row a run can write, grouped by statement.
#[derive(Default)]
pub struct GraphRows {
    pub stops: Vec<Value>,
    pub routes: Vec<Value>,
    pub trips: Vec<Value>,
    pub next_stops: Vec<Value>,
    pub transfers: Vec<Value>,
    /// `--time-expanded`: `(:StopTime)` nodes.
    pub stop_times: Vec<Value>,
    /// `--time-expanded`: `(:StopTime)-[:AT]->(:Stop)` edges.
    pub stop_time_ats: Vec<Value>,
}

/// Build the graph rows for a feed: calendar-filter the trips, chain
/// each active trip's stop_times into `NEXT_STOP` pairs, and radius-join
/// the stops into `TRANSFER` pairs (undirected, low-key → high-key).
pub fn build_rows(
    feed: &Feed,
    date: Option<ServiceDate>,
    transfer_m: f64,
    time_expanded: bool,
) -> GraphRows {
    let stops = feed
        .stops
        .iter()
        .map(|s| json!({"key": s.id, "name": s.name, "lon": s.lon, "lat": s.lat}))
        .collect();
    let routes = feed
        .routes
        .iter()
        .map(|r| {
            json!({"key": r.id, "shortName": r.short_name, "longName": r.long_name,
                   "type": r.route_type})
        })
        .collect();

    let active = date.map(|d| active_services(feed, d));
    let trip_active = |t: &Trip| match &active {
        None => true,
        Some(set) => set.contains(&t.service_id),
    };
    let trips = feed
        .trips
        .iter()
        .filter(|t| trip_active(t))
        .map(|t| json!({"key": t.id, "routeKey": t.route_id}))
        .collect();

    // Group the active trips' stop_times and chain consecutive stops.
    let mut by_trip: BTreeMap<&str, Vec<&StopTime>> = BTreeMap::new();
    let trip_ids: BTreeSet<&str> = feed
        .trips
        .iter()
        .filter(|t| trip_active(t))
        .map(|t| t.id.as_str())
        .collect();
    for st in &feed.stop_times {
        if trip_ids.contains(st.trip_id.as_str()) {
            by_trip.entry(st.trip_id.as_str()).or_default().push(st);
        }
    }
    let mut next_stops = Vec::new();
    let mut stop_times = Vec::new();
    let mut stop_time_ats = Vec::new();
    for (trip_id, mut times) in by_trip {
        times.sort_by_key(|st| st.seq);
        for pair in times.windows(2) {
            let (a, b) = (pair[0], pair[1]);
            next_stops.push(json!({
                "tripKey": trip_id,
                "a": a.stop_id,
                "b": b.stop_id,
                "departsS": a.departure_s,
                "arrivesS": b.arrival_s,
                "seq": a.seq,
            }));
        }
        if time_expanded {
            for st in &times {
                let key = format!("{trip_id}:{}", st.seq);
                stop_times.push(json!({
                    "key": key,
                    "departsS": st.departure_s,
                    "arrivesS": st.arrival_s,
                }));
                stop_time_ats.push(json!({"key": key, "stop": st.stop_id}));
            }
        }
    }

    let transfers = transfer_rows(
        &feed
            .stops
            .iter()
            .map(|s| (s.id.clone(), Coord { x: s.lon, y: s.lat }))
            .collect::<Vec<_>>(),
        transfer_m,
    );
    GraphRows {
        stops,
        routes,
        trips,
        next_stops,
        transfers,
        stop_times,
        stop_time_ats,
    }
}

/// The `TRANSFER` radius graph over stop coordinates: every unordered
/// pair within `transfer_m`, written once low-key → high-key (§6.5).
pub fn transfer_rows(stops: &[(String, Coord<f64>)], transfer_m: f64) -> Vec<Value> {
    let geoms: Vec<geo::Geometry<f64>> = stops
        .iter()
        .map(|(_, c)| geo::Geometry::Point(geo::Point(*c)))
        .collect();
    let index = SpatialIndex::bulk_load(&geoms);
    let mut out = Vec::new();
    for (i, (key, c)) in stops.iter().enumerate() {
        for j in index.within_radius_m(*c, transfer_m) {
            if j == i {
                continue; // never transfer to the same stop
            }
            let d = haversine_m(*c, stops[j].1);
            if d > transfer_m {
                continue; // bbox candidates are a superset; haversine decides
            }
            let (lo, hi) = if key <= &stops[j].0 {
                (key, &stops[j].0)
            } else {
                (&stops[j].0, key)
            };
            out.push(json!({"lo": lo, "hi": hi, "props": {"distanceM": d}}));
        }
    }
    out.sort_by(|a, b| {
        (a["lo"].as_str(), a["hi"].as_str()).cmp(&(b["lo"].as_str(), b["hi"].as_str()))
    });
    out.dedup_by(|a, b| a["lo"] == b["lo"] && a["hi"] == b["hi"]);
    out
}

/// The `WALK` rows: each stop snapped to its nearest junction by
/// haversine distance (§6.5). Pure — the caller page-reads the junction
/// `key`/`loc` pairs from the store.
pub fn walk_rows(stops: &[(String, Coord<f64>)], junctions: &[(String, Coord<f64>)]) -> Vec<Value> {
    if junctions.is_empty() {
        return Vec::new();
    }
    let geoms: Vec<geo::Geometry<f64>> = junctions
        .iter()
        .map(|(_, c)| geo::Geometry::Point(geo::Point(*c)))
        .collect();
    let index = SpatialIndex::bulk_load(&geoms);
    stops
        .iter()
        .filter_map(|(key, c)| {
            let j = index.nearest_candidates(*c, 1).into_iter().next()?;
            let d = haversine_m(*c, junctions[j].1);
            Some(json!({"a": key, "b": junctions[j].0, "props": {"distanceM": d}}))
        })
        .collect()
}

// ---------------------------------------------------------------------------
// The run.
// ---------------------------------------------------------------------------

/// One import over the session.
pub fn import(mut session: RealSession, envelope: Envelope) -> Result<(), String> {
    let opts = envelope.opts()?;
    let feed = Feed::open(&opts.feed)?;
    let rows = build_rows(&feed, opts.date, opts.transfer_m, opts.time_expanded);

    // Schema before the first write (§6.5).
    let mut ddl = vec![
        statements::range_index("Stop").map_err(|e| e.to_string())?,
        statements::point_index("Stop").map_err(|e| e.to_string())?,
        statements::range_index("Route").map_err(|e| e.to_string())?,
        statements::range_index("Trip").map_err(|e| e.to_string())?,
    ];
    if opts.time_expanded {
        ddl.push(statements::range_index("StopTime").map_err(|e| e.to_string())?);
    }
    session.ensure_schema(&ddl).map_err(String::from)?;

    // The node phases are small and must land whole: NEXT_STOP/TRANSFER/
    // WALK MATCH on them, so a half-written node set would silently drop
    // edges.
    let mut written: u64 = 0;
    for (statement, rows) in [
        (statements::merge_stop(), &rows.stops),
        (statements::merge_route(), &rows.routes),
        (statements::merge_trip(), &rows.trips),
    ] {
        match session
            .write_budgeted(statement, rows.iter().cloned())
            .map_err(String::from)?
        {
            WriteStatus::Done => written += rows.len() as u64,
            WriteStatus::BudgetExhausted { .. } => {
                return Err(
                    "the stream budget ran out while writing stops/routes/trips; \
                            free budget or narrow the feed"
                        .into(),
                );
            }
        }
    }

    // The bulk: NEXT_STOP edges, windowed by --offset/--limit (§3.3).
    let offset = opts.offset as usize;
    let windowed = rows.next_stops.iter().skip(offset).take(if opts.limit > 0 {
        opts.limit as usize
    } else {
        usize::MAX
    });
    let status = session
        .write_budgeted(statements::merge_next_stop(), windowed.cloned())
        .map_err(String::from)?;
    let (next_written, next_offset, exhausted) = match status {
        WriteStatus::Done => (windowed_count(&rows, &opts) as u64, None, false),
        WriteStatus::BudgetExhausted { written: n } => {
            (n as u64, Some(opts.offset + n as i64), true)
        }
    };
    written += next_written;

    // TRANSFER edges: derived from the stops alone, so they are complete
    // on every run regardless of the NEXT_STOP window.
    if !exhausted {
        session
            .write_budgeted(statements::merge_transfer(), rows.transfers.iter().cloned())
            .map_err(String::from)?;
        written += rows.transfers.len() as u64;
    }

    // WALK edges: only when the store actually has the --walk-to label.
    let mut walk_note = String::new();
    if !exhausted {
        let junctions = read_junctions(&mut session, &opts.walk_to)?;
        if junctions.is_empty() {
            walk_note = format!("; no :{} nodes found — WALK edges skipped", opts.walk_to);
        } else {
            let stop_coords: Vec<(String, Coord<f64>)> = feed
                .stops
                .iter()
                .map(|s| (s.id.clone(), Coord { x: s.lon, y: s.lat }))
                .collect();
            let walk = walk_rows(&stop_coords, &junctions);
            let stmt = statements::merge_walk(&opts.walk_to).map_err(|e| e.to_string())?;
            session
                .write_budgeted(&stmt, walk.iter().cloned())
                .map_err(String::from)?;
            written += walk.len() as u64;
        }
    }

    // Optional time-expanded nodes and AT edges.
    if opts.time_expanded && !exhausted {
        session
            .write_budgeted(
                statements::merge_stop_time(),
                rows.stop_times.iter().cloned(),
            )
            .map_err(String::from)?;
        session
            .write_budgeted(
                statements::merge_stop_time_at(),
                rows.stop_time_ats.iter().cloned(),
            )
            .map_err(String::from)?;
        written += (rows.stop_times.len() + rows.stop_time_ats.len()) as u64;
    }

    session
        .record_run(&RunRecord {
            tool: "gtfs-to-graph",
            source: opts.feed.display().to_string(),
            window: window_label(&opts),
            next_offset,
            written,
        })
        .map_err(String::from)?;

    let (summary, starters) = summarize(&opts, &rows, written, next_offset, &walk_note);
    session
        .report_output(&summary, &starters)
        .map_err(String::from)?;
    Ok(())
}

/// How many NEXT_STOP rows the window admitted (for the written count).
fn windowed_count(rows: &GraphRows, opts: &Opts) -> usize {
    let available = rows.next_stops.len().saturating_sub(opts.offset as usize);
    if opts.limit > 0 {
        available.min(opts.limit as usize)
    } else {
        available
    }
}

/// Page-read the `--walk-to` label's `key` + `loc` (§6.5). Nodes without
/// a usable point are skipped rather than fatal.
fn read_junctions(
    session: &mut RealSession,
    label: &str,
) -> Result<Vec<(String, Coord<f64>)>, String> {
    let stmt = statements::paged_read(label, &["loc"], None).map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    let mut after = -1;
    loop {
        let (page, next) = session.read_page(&stmt, after, 512).map_err(String::from)?;
        if page.is_empty() {
            break;
        }
        for row in &page {
            let Some(key) = row.get("key").and_then(Value::as_str) else {
                continue;
            };
            let Some(c) = row.get("loc").and_then(wire::decode_point) else {
                continue;
            };
            out.push((key.to_string(), c));
        }
        match next {
            Some(a) => after = a,
            None => break,
        }
    }
    Ok(out)
}

fn window_label(opts: &Opts) -> String {
    let mut s = format!("offset={}", opts.offset);
    if opts.limit > 0 {
        s.push_str(&format!(" limit={}", opts.limit));
    }
    match opts.date {
        Some((d, _)) => s.push_str(&format!(" date={d}")),
        None => s.push_str(" date=all"),
    }
    s
}

/// The summary line and the two starter queries (§6.5).
pub fn summarize(
    opts: &Opts,
    rows: &GraphRows,
    written: u64,
    next_offset: Option<i64>,
    walk_note: &str,
) -> (String, Vec<String>) {
    let mut text = format!(
        "imported {} from {}: {} stops, {} routes, {} trips, {} NEXT_STOP edges, \
         {} TRANSFER edges ({} rows written{walk_note})",
        match opts.date {
            Some((d, _)) => format!("service day {d}"),
            None => "all service".to_string(),
        },
        opts.feed.display(),
        rows.stops.len(),
        rows.routes.len(),
        rows.trips.len(),
        rows.next_stops.len(),
        rows.transfers.len(),
        written,
    );
    if let Some(next) = next_offset {
        text.push_str(&format!(
            " — the session byte budget ran out; continue with: relate run gtfs-to-graph {} --offset {next}",
            opts.feed.display()
        ));
    }
    let starters = vec![
        "MATCH (a:Stop)-[n:NEXT_STOP]->(b:Stop) RETURN a.name, b.name, n.tripKey LIMIT 25"
            .to_string(),
        "MATCH (a:Stop)-[t:TRANSFER]->(b:Stop) RETURN a.name, b.name, round(t.distanceM) AS m ORDER BY m LIMIT 25"
            .to_string(),
    ];
    (text, starters)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    // A tiny synthetic feed in downtown Portland: four stops (three
    // within 200 m of each other, one far away), two routes, three
    // trips over two services, and both calendar exception kinds.
    const STOPS: &str = "stop_id,stop_name,stop_lat,stop_lon\n\
        S1,First & Main,45.5180,-122.6770\n\
        S2,Second & Main,45.5180,-122.6780\n\
        S3,Third & Main,45.5182,-122.6790\n\
        S4,Far Away,45.5300,-122.6500\n";
    const ROUTES: &str = "route_id,route_short_name,route_long_name,route_type\n\
        R1,1,Blue Line,3\n\
        R2,2,Red Line,3\n";
    const TRIPS: &str = "route_id,service_id,trip_id\n\
        R1,WKDY,T1\n\
        R1,WKDY,T2\n\
        R2,SAT,T3\n";
    const STOP_TIMES: &str = "trip_id,arrival_time,departure_time,stop_id,stop_sequence\n\
        T1,08:00:00,08:00:00,S1,1\n\
        T1,08:02:00,08:02:30,S2,2\n\
        T1,08:10:00,08:10:00,S4,3\n\
        T2,09:00:00,09:00:00,S2,1\n\
        T2,09:03:00,09:03:00,S3,2\n\
        T3,25:05:00,25:05:00,S3,1\n\
        T3,25:10:00,25:10:00,S4,2\n";
    const CALENDAR: &str =
        "service_id,monday,tuesday,wednesday,thursday,friday,saturday,sunday,start_date,end_date\n\
        WKDY,1,1,1,1,1,0,0,20260101,20261231\n\
        SAT,0,0,0,0,0,1,0,20260101,20261231\n";
    // 2026-01-12 is a Monday, 2026-01-13 a Tuesday, 2026-01-19 a Monday.
    const CALENDAR_DATES: &str = "service_id,date,exception_type\n\
        WKDY,20260119,2\n\
        SAT,20260113,1\n";

    const FILES: [(&str, &str); 6] = [
        ("stops.txt", STOPS),
        ("routes.txt", ROUTES),
        ("trips.txt", TRIPS),
        ("stop_times.txt", STOP_TIMES),
        ("calendar.txt", CALENDAR),
        ("calendar_dates.txt", CALENDAR_DATES),
    ];

    /// Write the feed as a zip into `dir`, returning its path.
    fn write_feed_zip(dir: &Path) -> PathBuf {
        let path = dir.join("feed.zip");
        let file = std::fs::File::create(&path).unwrap();
        let mut zw = zip::ZipWriter::new(file);
        let options = zip::write::SimpleFileOptions::default();
        for (name, content) in FILES {
            zw.start_file(name, options).unwrap();
            zw.write_all(content.as_bytes()).unwrap();
        }
        zw.finish().unwrap();
        path
    }

    /// Write the feed as a directory into `dir`, returning its path.
    fn write_feed_dir(dir: &Path) -> PathBuf {
        let path = dir.join("feed");
        std::fs::create_dir(&path).unwrap();
        for (name, content) in FILES {
            std::fs::write(path.join(name), content).unwrap();
        }
        path
    }

    fn monday() -> ServiceDate {
        parse_service_date("20260112").unwrap()
    }

    #[test]
    fn the_envelope_decodes_kebab_case_flags() {
        let dir = tempfile::tempdir().unwrap();
        let feed = write_feed_zip(dir.path());
        let e: Envelope = serde_json::from_value(json!({
            "FEED": feed.to_str().unwrap(),
            "date": "20260112",
            "transfer-m": 150,
            "walk-to": "WayPoint",
            "time-expanded": true,
            "limit": 10,
            "offset": 5
        }))
        .unwrap();
        let o = e.opts().unwrap();
        assert_eq!(o.date, Some(monday()));
        assert_eq!(o.transfer_m, 150.0);
        assert_eq!(o.walk_to, "WayPoint");
        assert!(o.time_expanded);
        assert_eq!((o.limit, o.offset), (10, 5));
    }

    #[test]
    fn defaults_and_refusals() {
        let e: Envelope = serde_json::from_value(json!({})).unwrap();
        assert_eq!(e.transfer_m, 200);
        assert_eq!(e.walk_to, "Junction");
        assert!(e.opts().is_err(), "FEED is required");
        let mut e = e;
        e.feed = Some("no-such-feed.zip".into());
        assert!(e
            .opts()
            .unwrap_err()
            .contains("not a GTFS zip or directory"));
        let dir = tempfile::tempdir().unwrap();
        e.feed = Some(write_feed_zip(dir.path()).to_str().unwrap().into());
        e.date = "2026-01-12".into();
        assert!(e.opts().is_err(), "dashed dates refuse");
        e.date = "20261301".into();
        assert!(e.opts().is_err(), "month 13 refuses");
    }

    #[test]
    fn gtfs_times_parse_past_midnight() {
        assert_eq!(parse_gtfs_time("00:00:00").unwrap(), 0);
        assert_eq!(parse_gtfs_time("08:02:30").unwrap(), 8 * 3600 + 2 * 60 + 30);
        assert_eq!(parse_gtfs_time("25:10:00").unwrap(), 90_600);
        assert_eq!(parse_gtfs_time(" 9:05:00 ").unwrap(), 9 * 3600 + 300);
        assert!(parse_gtfs_time("08:60:00").is_err());
        assert!(parse_gtfs_time("08:00").is_err());
        assert!(parse_gtfs_time("aa:00:00").is_err());
    }

    #[test]
    fn weekdays_come_out_right() {
        // 2026-01-12 is a Monday; 2026-01-17 a Saturday; 2026-01-18 a Sunday.
        assert_eq!(monday().1, 0);
        assert_eq!(parse_service_date("20260117").unwrap().1, 5);
        assert_eq!(parse_service_date("20260118").unwrap().1, 6);
    }

    #[test]
    fn the_feed_loads_from_zip_and_directory() {
        let dir = tempfile::tempdir().unwrap();
        for path in [write_feed_zip(dir.path()), write_feed_dir(dir.path())] {
            let feed = Feed::open(&path).unwrap();
            assert_eq!(feed.stops.len(), 4);
            assert_eq!(feed.routes.len(), 2);
            assert_eq!(feed.trips.len(), 3);
            assert_eq!(feed.stop_times.len(), 7);
            assert_eq!(feed.calendars.len(), 2);
            assert_eq!(feed.calendar_dates.len(), 2);
            let s1 = &feed.stops[0];
            assert_eq!((s1.id.as_str(), s1.name.as_str()), ("S1", "First & Main"));
            assert!((s1.lon, s1.lat) == (-122.677, 45.518));
        }
    }

    #[test]
    fn missing_optional_files_do_not_fail() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("bare");
        std::fs::create_dir(&path).unwrap();
        for (name, content) in &FILES[..4] {
            std::fs::write(path.join(name), content).unwrap();
        }
        let feed = Feed::open(&path).unwrap();
        assert!(feed.calendars.is_empty() && feed.calendar_dates.is_empty());
        // With no calendar tables, any --date leaves every trip out of
        // the base set — but no --date still imports everything.
        let rows = build_rows(&feed, None, 200.0, false);
        assert_eq!(rows.trips.len(), 3);
    }

    #[test]
    fn missing_required_files_fail_with_the_name() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("empty");
        std::fs::create_dir(&path).unwrap();
        let err = match Feed::open(&path) {
            Ok(_) => panic!("an empty directory is not a feed"),
            Err(e) => e,
        };
        assert!(err.contains("stops.txt"), "{err}");
    }

    #[test]
    fn the_calendar_filters_trips_by_date() {
        let dir = tempfile::tempdir().unwrap();
        let feed = Feed::open(&write_feed_zip(dir.path())).unwrap();
        // Monday: WKDY active, SAT not — T3 drops out.
        let rows = build_rows(&feed, Some(monday()), 200.0, false);
        let keys: BTreeSet<&str> = rows
            .trips
            .iter()
            .map(|t| t["key"].as_str().unwrap())
            .collect();
        assert_eq!(keys, BTreeSet::from(["T1", "T2"]));
        // T1 chains S1→S2→S4 (two pairs), T2 chains S2→S3 (one pair).
        assert_eq!(rows.next_stops.len(), 3);
        assert!(rows
            .next_stops
            .iter()
            .all(|r| r["tripKey"].as_str().unwrap() != "T3"));
    }

    #[test]
    fn exception_type_2_removes_a_service() {
        let dir = tempfile::tempdir().unwrap();
        let feed = Feed::open(&write_feed_zip(dir.path())).unwrap();
        // 2026-01-19 is a Monday with an exception_type=2 for WKDY.
        let rows = build_rows(
            &feed,
            Some(parse_service_date("20260119").unwrap()),
            200.0,
            false,
        );
        assert!(rows.trips.is_empty());
        assert!(rows.next_stops.is_empty());
    }

    #[test]
    fn exception_type_1_adds_a_service() {
        let dir = tempfile::tempdir().unwrap();
        let feed = Feed::open(&write_feed_zip(dir.path())).unwrap();
        // 2026-01-13 is a Tuesday with an exception_type=1 for SAT.
        let rows = build_rows(
            &feed,
            Some(parse_service_date("20260113").unwrap()),
            200.0,
            false,
        );
        let keys: BTreeSet<&str> = rows
            .trips
            .iter()
            .map(|t| t["key"].as_str().unwrap())
            .collect();
        assert_eq!(keys, BTreeSet::from(["T1", "T2", "T3"]));
        let t3 = rows
            .next_stops
            .iter()
            .find(|r| r["tripKey"] == "T3")
            .unwrap();
        assert_eq!(t3["departsS"], json!(90_300)); // 25:05:00
        assert_eq!(t3["arrivesS"], json!(90_600)); // 25:10:00
    }

    #[test]
    fn no_date_imports_every_trip() {
        let dir = tempfile::tempdir().unwrap();
        let feed = Feed::open(&write_feed_zip(dir.path())).unwrap();
        let rows = build_rows(&feed, None, 200.0, false);
        assert_eq!(rows.trips.len(), 3);
        assert_eq!(rows.next_stops.len(), 4);
    }

    #[test]
    fn next_stop_pairs_carry_seq_and_seconds() {
        let dir = tempfile::tempdir().unwrap();
        let feed = Feed::open(&write_feed_zip(dir.path())).unwrap();
        let rows = build_rows(&feed, Some(monday()), 200.0, false);
        let first = rows
            .next_stops
            .iter()
            .find(|r| r["tripKey"] == "T1" && r["seq"] == json!(1))
            .unwrap();
        assert_eq!(first["a"], json!("S1"));
        assert_eq!(first["b"], json!("S2"));
        assert_eq!(first["departsS"], json!(28_800)); // departs S1 08:00:00
        assert_eq!(first["arrivesS"], json!(28_920)); // arrives S2 08:02:00
        let second = rows
            .next_stops
            .iter()
            .find(|r| r["tripKey"] == "T1" && r["seq"] == json!(2))
            .unwrap();
        assert_eq!(second["b"], json!("S4"));
    }

    #[test]
    fn transfers_link_close_stops_only() {
        let dir = tempfile::tempdir().unwrap();
        let feed = Feed::open(&write_feed_zip(dir.path())).unwrap();
        let rows = build_rows(&feed, None, 200.0, false);
        let pairs: BTreeSet<(&str, &str)> = rows
            .transfers
            .iter()
            .map(|r| (r["lo"].as_str().unwrap(), r["hi"].as_str().unwrap()))
            .collect();
        // S1/S2/S3 are pairwise within 200 m; S4 is kilometres away.
        assert_eq!(
            pairs,
            BTreeSet::from([("S1", "S2"), ("S1", "S3"), ("S2", "S3")])
        );
        for r in &rows.transfers {
            let d = r["props"]["distanceM"].as_f64().unwrap();
            assert!(d > 0.0 && d < 200.0, "{r}");
        }
        // A smaller radius drops the S1–S3 pair (~160 m apart).
        let rows = build_rows(&feed, None, 100.0, false);
        let pairs: BTreeSet<(&str, &str)> = rows
            .transfers
            .iter()
            .map(|r| (r["lo"].as_str().unwrap(), r["hi"].as_str().unwrap()))
            .collect();
        assert_eq!(pairs, BTreeSet::from([("S1", "S2"), ("S2", "S3")]));
    }

    #[test]
    fn transfers_never_self_link() {
        let stops = vec![
            ("A".to_string(), Coord { x: 0.0, y: 0.0 }),
            ("B".to_string(), Coord { x: 0.0001, y: 0.0 }),
        ];
        let rows = transfer_rows(&stops, 500.0);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0]["lo"], json!("A"));
        assert_eq!(rows[0]["hi"], json!("B"));
    }

    #[test]
    fn walk_snaps_to_the_nearest_junction() {
        let stops = vec![
            (
                "S1".to_string(),
                Coord {
                    x: -122.677,
                    y: 45.518,
                },
            ),
            (
                "S4".to_string(),
                Coord {
                    x: -122.65,
                    y: 45.53,
                },
            ),
        ];
        let junctions = vec![
            (
                "J1".to_string(),
                Coord {
                    x: -122.6771,
                    y: 45.5181,
                },
            ),
            (
                "J2".to_string(),
                Coord {
                    x: -122.651,
                    y: 45.5301,
                },
            ),
        ];
        let rows = walk_rows(&stops, &junctions);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0]["b"], json!("J1"));
        assert_eq!(rows[1]["b"], json!("J2"));
        assert!(rows[0]["props"]["distanceM"].as_f64().unwrap() < 30.0);
        // No junctions → no rows (the import notes the skip instead).
        assert!(walk_rows(&stops, &[]).is_empty());
    }

    #[test]
    fn time_expanded_adds_stop_time_nodes() {
        let dir = tempfile::tempdir().unwrap();
        let feed = Feed::open(&write_feed_zip(dir.path())).unwrap();
        let rows = build_rows(&feed, Some(monday()), 200.0, true);
        // Monday: T1 (3 stop_times) + T2 (2).
        assert_eq!(rows.stop_times.len(), 5);
        assert_eq!(rows.stop_time_ats.len(), 5);
        let st = rows.stop_times.iter().find(|r| r["key"] == "T2:2").unwrap();
        assert_eq!(st["arrivesS"], json!(32_580)); // 09:03:00
        let at = rows
            .stop_time_ats
            .iter()
            .find(|r| r["key"] == "T2:2")
            .unwrap();
        assert_eq!(at["stop"], json!("S3"));
        // Off by default: no StopTime rows.
        let rows = build_rows(&feed, Some(monday()), 200.0, false);
        assert!(rows.stop_times.is_empty() && rows.stop_time_ats.is_empty());
    }
}
