//! The service day, computed without a session: which trips run, each
//! trip's cleaned calls (blank times interpolated), frequency-based trips
//! expanded into departures, the aggregated `NEXT_STOP` relationships and
//! the `WAIT` chains of the time-expanded graph.
//!
//! One pass over `stop_times.txt` builds a [`Day`]. It holds eight bytes
//! per consecutive stop pair and twenty per call (with `--time-expanded`),
//! not the rows themselves.

use crate::feed::{active_services, hms, Feed, Frequency, Notes, ServiceDate};
use crate::stop_times::{scan_csv, Lookup, RawCall, Scan, ScanStats, SortedCalls, NO_STOP};
use relate_geo::StoredGeometry;
use std::collections::HashMap;

/// One scheduled call of a trip, after cleaning.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Call {
    pub stop: u32,
    pub seq: u32,
    pub arr: i32,
    pub dep: i32,
}

/// A trip's calls in stop-sequence order, and what cleaning did.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Cleaned {
    pub calls: Vec<Call>,
    /// Calls whose time was interpolated.
    pub interpolated: u32,
    /// Rows dropped because an earlier row had the same `stop_sequence`.
    pub duplicates: u32,
    /// Calls dropped because their stop is unknown or was not written.
    pub off_network: u32,
}

/// Fill blank times: a call with one of arrival and departure takes it
/// for both; a call with neither is placed linearly between the timed
/// calls around it, by its position in the trip. `None` when the first or
/// the last call has no time, which leaves nothing to interpolate from.
pub fn interpolate(times: &[(Option<i32>, Option<i32>)]) -> Option<(Vec<(i32, i32)>, u32)> {
    let known: Vec<Option<(i32, i32)>> = times
        .iter()
        .map(|t| match *t {
            (Some(a), Some(d)) => Some((a, d)),
            (Some(a), None) => Some((a, a)),
            (None, Some(d)) => Some((d, d)),
            (None, None) => None,
        })
        .collect();
    known.first().copied().flatten()?;
    known.last().copied().flatten()?;
    let mut out = Vec::with_capacity(known.len());
    let mut interpolated = 0;
    // The timed call at or before the current one.
    let mut before = 0usize;
    for (i, k) in known.iter().enumerate() {
        if let Some(t) = k {
            before = i;
            out.push(*t);
            continue;
        }
        let after = (i..known.len()).find(|j| known[*j].is_some())?;
        let (from, to) = (known[before]?.1, known[after]?.0);
        let span = (after - before) as f64;
        let t = f64::from(from) + f64::from(to - from) * ((i - before) as f64 / span);
        let t = t.round() as i32;
        out.push((t, t));
        interpolated += 1;
    }
    Some((out, interpolated))
}

/// Order a trip's rows by `stop_sequence`, drop repeats of a sequence
/// number, fill blank times and drop calls at stops that are not in the
/// graph (`usable` is by stop index). `Err` names why the trip cannot be
/// used at all.
pub fn clean_trip(raw: &mut [RawCall], usable: &[bool]) -> Result<Cleaned, &'static str> {
    raw.sort_by_key(|c| (c.seq, c.line));
    let mut rows: Vec<&RawCall> = Vec::with_capacity(raw.len());
    let mut duplicates = 0;
    for c in raw.iter() {
        if rows.last().is_some_and(|p| p.seq == c.seq) {
            duplicates += 1;
        } else {
            rows.push(c);
        }
    }
    let times: Vec<(Option<i32>, Option<i32>)> = rows.iter().map(|c| (c.arr, c.dep)).collect();
    let (times, interpolated) =
        interpolate(&times).ok_or("its first or last stop has no arrival or departure time")?;
    let mut cleaned = Cleaned {
        interpolated,
        duplicates,
        ..Cleaned::default()
    };
    for (c, (arr, dep)) in rows.iter().zip(times) {
        if c.stop == NO_STOP || !usable.get(c.stop as usize).copied().unwrap_or(false) {
            cleaned.off_network += 1;
            continue;
        }
        cleaned.calls.push(Call {
            stop: c.stop,
            seq: c.seq,
            arr,
            dep,
        });
    }
    Ok(cleaned)
}

/// The departure times a frequency-based trip expands to: every
/// `headway` seconds from `start` up to, not including, `end`, over all
/// of the trip's rows, ascending and without repeats.
pub fn departures(frequencies: &[Frequency]) -> Vec<i32> {
    let mut out = Vec::new();
    for f in frequencies {
        if f.headway <= 0 {
            continue;
        }
        let mut t = i64::from(f.start);
        while t < i64::from(f.end) {
            out.push(t as i32);
            t += i64::from(f.headway);
        }
    }
    out.sort_unstable();
    out.dedup();
    out
}

/// The `Trip.key` of one run of a trip: the `trip_id`, or
/// `<trip_id>@HH:MM:SS` for a departure of a frequency-based trip.
pub fn trip_key(trip_id: &str, departure: Option<i32>) -> String {
    match departure {
        Some(t) => format!("{trip_id}@{}", hms(t)),
        None => trip_id.to_string(),
    }
}

/// The marker for "no direction_id" in a [`PairKey`].
pub const NO_DIRECTION: i32 = i32::MIN;

/// What one `NEXT_STOP` relationship aggregates over.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct PairKey {
    pub route: u32,
    /// The trips' `direction_id`, or [`NO_DIRECTION`].
    pub direction: i32,
    pub from: u32,
    pub to: u32,
}

/// The aggregate of one route, direction and consecutive stop pair.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PairStats {
    pub trips: u64,
    pub min_seconds: i64,
    pub median_seconds: i64,
    /// The median gap between consecutive departures; `None` with fewer
    /// than two trips.
    pub headway_seconds: Option<i64>,
    pub first_departs: i64,
    pub last_departs: i64,
}

/// The median of ascending values: the middle one, or the mean of the
/// middle two rounded half up.
pub fn median(sorted: &[i64]) -> Option<i64> {
    let n = sorted.len();
    match n {
        0 => None,
        _ if n % 2 == 1 => Some(sorted[n / 2]),
        _ => Some((sorted[n / 2 - 1] + sorted[n / 2] + 1).div_euclid(2)),
    }
}

/// Aggregate one pair's observations, each `(departs from the first
/// stop, seconds to the second)`.
pub fn pair_stats(observations: &[(i32, i32)]) -> Option<PairStats> {
    let mut seconds: Vec<i64> = observations.iter().map(|o| i64::from(o.1)).collect();
    let mut departs: Vec<i64> = observations.iter().map(|o| i64::from(o.0)).collect();
    seconds.sort_unstable();
    departs.sort_unstable();
    let gaps: Vec<i64> = {
        let mut g: Vec<i64> = departs.windows(2).map(|w| w[1] - w[0]).collect();
        g.sort_unstable();
        g
    };
    Some(PairStats {
        trips: observations.len() as u64,
        min_seconds: *seconds.first()?,
        median_seconds: median(&seconds)?,
        headway_seconds: median(&gaps),
        first_departs: *departs.first()?,
        last_departs: *departs.last()?,
    })
}

/// The day's consecutive stop pairs, grouped for `NEXT_STOP`.
#[derive(Debug, Default)]
pub struct NextStops {
    pairs: HashMap<PairKey, Vec<(i32, i32)>>,
}

impl NextStops {
    /// Fold in one run of a trip: its calls, shifted by `shift` seconds
    /// (non-zero for a departure of a frequency-based trip).
    pub fn add(&mut self, route: u32, direction: i32, calls: &[Call], shift: i32) {
        for pair in calls.windows(2) {
            let (a, b) = (pair[0], pair[1]);
            self.pairs
                .entry(PairKey {
                    route,
                    direction,
                    from: a.stop,
                    to: b.stop,
                })
                .or_default()
                .push((a.dep + shift, b.arr - a.dep));
        }
    }

    /// Relationships this aggregates to.
    pub fn len(&self) -> usize {
        self.pairs.len()
    }

    pub fn is_empty(&self) -> bool {
        self.pairs.is_empty()
    }

    /// Stop-pair observations folded in (one per trip per pair).
    pub fn observations(&self) -> u64 {
        self.pairs.values().map(|v| v.len() as u64).sum()
    }

    /// Every pair with its aggregate, in key order.
    pub fn stats(&self) -> Vec<(PairKey, PairStats)> {
        let mut out: Vec<(PairKey, PairStats)> = self
            .pairs
            .iter()
            .filter_map(|(k, v)| pair_stats(v).map(|s| (*k, s)))
            .collect();
        out.sort_unstable_by_key(|(k, _)| *k);
        out
    }
}

/// The marker for "not a frequency departure" in a [`WaitEntry`].
pub const NO_DEPARTURE: i32 = i32::MIN;

/// One call as the `WAIT` chains need it: enough to order the calls at a
/// stop and to rebuild each `StopTime.key`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WaitEntry {
    pub stop: u32,
    pub departs: i32,
    /// Index of the trip in the feed.
    pub trip: u32,
    /// The frequency departure this run of the trip is, or
    /// [`NO_DEPARTURE`].
    pub departure: i32,
    pub seq: u32,
}

impl WaitEntry {
    pub fn departure(&self) -> Option<i32> {
        (self.departure != NO_DEPARTURE).then_some(self.departure)
    }
}

/// The `StopTime.key` of a call: `<tripKey>/<seq>`.
pub fn stop_time_key(trip_key: &str, seq: u32) -> String {
    format!("{trip_key}/{seq}")
}

/// Order the calls into per-stop chains: by stop, then departure time,
/// ties by `StopTime.key` (`key` builds it).
pub fn sort_waits(entries: &mut [WaitEntry], key: impl Fn(&WaitEntry) -> String) {
    entries.sort_unstable_by(|a, b| {
        (a.stop, a.departs)
            .cmp(&(b.stop, b.departs))
            .then_with(|| key(a).cmp(&key(b)))
    });
}

/// The `WAIT` relationships of sorted entries: each call to the next
/// departure at the same stop.
pub fn wait_pairs(sorted: &[WaitEntry]) -> impl Iterator<Item = (&WaitEntry, &WaitEntry)> {
    sorted
        .windows(2)
        .filter(|w| w[0].stop == w[1].stop)
        .map(|w| (&w[0], &w[1]))
}

/// What became of a trip of the feed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TripState {
    /// Its service does not run on the day.
    NotOnDay,
    /// It runs but stop_times.txt has no usable row for it.
    NoCalls,
    /// It was skipped (the reason is in the notes).
    Skipped,
    /// It runs and is in the graph.
    Running,
}

/// The feed seen through one invocation: which stops go in the graph and
/// which trips run on the service day. Built before `stop_times.txt` is
/// read.
pub struct Plan<'a> {
    pub feed: &'a Feed,
    /// By stop index: the encoded geometry of a stop that goes in the
    /// graph, `None` for one that was skipped.
    pub stop_geometry: Vec<Option<StoredGeometry>>,
    /// By stop index: whether the stop is in the graph.
    pub usable: Vec<bool>,
    /// By trip index: whether the trip's service runs on the day.
    pub wanted: Vec<bool>,
    /// By trip index: the trip's position among the day's trips ordered
    /// by `trip_id` — the unit `--offset` and `--max-trips` count in.
    pub ordinal: Vec<u32>,
    /// Trips running on the day.
    pub on_day: u32,
    /// The distinct `route_id`s the trips name, and each trip's index
    /// into them.
    pub route_ids: Vec<&'a str>,
    pub route_of_trip: Vec<u32>,
    /// Services running on the day (`None` without `--date`).
    pub services: Option<usize>,
}

impl<'a> Plan<'a> {
    pub fn new(feed: &'a Feed, date: Option<ServiceDate>, notes: &mut Notes) -> Self {
        let mut stop_geometry = Vec::with_capacity(feed.stops.len());
        for s in &feed.stops {
            let encoded = match s.coord {
                None => Err("has no coordinates".to_string()),
                Some(c) => StoredGeometry::encode(&geo::Geometry::Point(geo::Point(c)))
                    .map_err(|e| e.to_string()),
            };
            match encoded {
                Ok(g) => stop_geometry.push(Some(g)),
                Err(why) => {
                    notes.skip(|| {
                        format!(
                            "stops.txt: {} '{}' {why}",
                            location_type_name(s.location_type),
                            s.id
                        )
                    });
                    stop_geometry.push(None);
                }
            }
        }
        let usable = stop_geometry.iter().map(Option::is_some).collect();

        let active = date.map(|d| active_services(feed, d));
        let wanted: Vec<bool> = feed
            .trips
            .iter()
            .map(|t| match &active {
                None => true,
                Some(set) => set.contains(&t.service_id),
            })
            .collect();
        let mut order: Vec<u32> = (0..feed.trips.len() as u32)
            .filter(|t| wanted[*t as usize])
            .collect();
        order.sort_unstable_by(|a, b| feed.trips[*a as usize].id.cmp(&feed.trips[*b as usize].id));
        let mut ordinal = vec![u32::MAX; feed.trips.len()];
        for (i, t) in order.iter().enumerate() {
            ordinal[*t as usize] = i as u32;
        }

        let mut route_index: HashMap<&str, u32> = HashMap::new();
        let mut route_ids: Vec<&str> = Vec::new();
        let route_of_trip = feed
            .trips
            .iter()
            .map(|t| {
                *route_index.entry(t.route_id.as_str()).or_insert_with(|| {
                    route_ids.push(t.route_id.as_str());
                    route_ids.len() as u32 - 1
                })
            })
            .collect();
        Self {
            feed,
            stop_geometry,
            usable,
            wanted,
            ordinal,
            on_day: order.len() as u32,
            route_ids,
            route_of_trip,
            services: active.map(|a| a.len()),
        }
    }

    /// The reader's view of the feed.
    pub fn lookup(&self) -> Lookup<'a> {
        Lookup {
            trips: self
                .feed
                .trips
                .iter()
                .enumerate()
                .map(|(i, t)| (t.id.as_str(), i as u32))
                .collect(),
            wanted: self.wanted.clone(),
            stops: self
                .feed
                .stops
                .iter()
                .enumerate()
                .map(|(i, s)| (s.id.as_str(), i as u32))
                .collect(),
        }
    }

    /// The runs of a trip: one (`None`), or one per departure of a
    /// frequency-based trip.
    pub fn run_departures(&self, trip: u32) -> Vec<Option<i32>> {
        match self
            .feed
            .frequencies
            .get(&self.feed.trips[trip as usize].id)
        {
            None => vec![None],
            Some(f) => departures(f).into_iter().map(Some).collect(),
        }
    }

    /// [`Self::run_departures`] with the seconds to shift the trip's
    /// times by for each run, given the trip's first departure.
    pub fn runs(&self, trip: u32, first_departs: i32) -> Vec<(Option<i32>, i32)> {
        self.run_departures(trip)
            .into_iter()
            .map(|d| (d, d.map_or(0, |t| t - first_departs)))
            .collect()
    }

    /// Whether the trip is frequency-based.
    pub fn is_frequency_based(&self, trip: u32) -> bool {
        self.feed
            .frequencies
            .contains_key(&self.feed.trips[trip as usize].id)
    }

    /// The trip's `direction_id` as a [`PairKey`] direction.
    pub fn direction(&self, trip: u32) -> i32 {
        self.feed.trips[trip as usize]
            .direction
            .and_then(|d| i32::try_from(d).ok())
            .unwrap_or(NO_DIRECTION)
    }
}

fn location_type_name(location_type: i64) -> &'static str {
    match location_type {
        1 => "station",
        2 => "entrance",
        3 => "generic node",
        4 => "boarding area",
        _ => "stop",
    }
}

/// Counters of the pass over stop_times.txt.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct DayStats {
    pub scan: ScanStats,
    /// Trips in the graph, counting each frequency departure.
    pub trip_runs: u64,
    /// Frequency-based trips expanded.
    pub frequency_trips: u64,
    /// Calls in the graph, over all runs.
    pub calls: u64,
    pub interpolated: u64,
    pub duplicates: u64,
    pub off_network: u64,
}

/// The service day: everything the write phases need that depends on
/// stop_times.txt.
pub struct Day {
    /// By trip index.
    pub state: Vec<TripState>,
    pub next_stops: NextStops,
    /// Every call of the day, unsorted; empty unless the time-expanded
    /// graph was asked for.
    pub waits: Vec<WaitEntry>,
    pub stats: DayStats,
    /// Whether stop_times.txt had to be sorted on disk.
    pub ungrouped: bool,
}

struct DayBuilder<'p, 'a> {
    plan: &'p Plan<'a>,
    time_expanded: bool,
    day: Day,
    notes: Notes,
}

impl<'p, 'a> DayBuilder<'p, 'a> {
    fn new(plan: &'p Plan<'a>, time_expanded: bool) -> Self {
        let state = plan
            .wanted
            .iter()
            .map(|w| {
                if *w {
                    TripState::NoCalls
                } else {
                    TripState::NotOnDay
                }
            })
            .collect();
        Self {
            plan,
            time_expanded,
            day: Day {
                state,
                next_stops: NextStops::default(),
                waits: Vec::new(),
                stats: DayStats::default(),
                ungrouped: false,
            },
            notes: Notes::default(),
        }
    }

    fn add_trip(&mut self, trip: u32, raw: &mut [RawCall]) {
        let id = &self.plan.feed.trips[trip as usize].id;
        let cleaned = match clean_trip(raw, &self.plan.usable) {
            Ok(c) => c,
            Err(why) => {
                self.day.state[trip as usize] = TripState::Skipped;
                self.notes.skip(|| format!("trip '{id}': {why}"));
                return;
            }
        };
        let stats = &mut self.day.stats;
        stats.duplicates += u64::from(cleaned.duplicates);
        stats.off_network += u64::from(cleaned.off_network);
        let Some(first) = cleaned.calls.first() else {
            self.day.state[trip as usize] = TripState::Skipped;
            self.notes
                .skip(|| format!("trip '{id}': none of its stops is in the graph"));
            return;
        };
        let runs = self.plan.runs(trip, first.dep);
        if runs.is_empty() {
            self.day.state[trip as usize] = TripState::Skipped;
            self.notes
                .skip(|| format!("trip '{id}': its frequencies.txt rows yield no departure"));
            return;
        }
        self.day.state[trip as usize] = TripState::Running;
        stats.interpolated += u64::from(cleaned.interpolated) * runs.len() as u64;
        stats.trip_runs += runs.len() as u64;
        stats.calls += (cleaned.calls.len() * runs.len()) as u64;
        if self.plan.is_frequency_based(trip) {
            stats.frequency_trips += 1;
        }
        let (route, direction) = (
            self.plan.route_of_trip[trip as usize],
            self.plan.direction(trip),
        );
        for (departure, shift) in runs {
            self.day
                .next_stops
                .add(route, direction, &cleaned.calls, shift);
            if self.time_expanded {
                self.day
                    .waits
                    .extend(cleaned.calls.iter().map(|c| WaitEntry {
                        stop: c.stop,
                        departs: c.dep + shift,
                        trip,
                        departure: departure.unwrap_or(NO_DEPARTURE),
                        seq: c.seq,
                    }));
            }
        }
    }

    fn finish(mut self, scan: ScanStats) -> (Day, Notes) {
        self.day.stats.scan = scan;
        for (t, state) in self.day.state.iter().enumerate() {
            if *state == TripState::NoCalls {
                let id = &self.plan.feed.trips[t].id;
                self.notes
                    .skip(|| format!("trip '{id}' has no usable row in stop_times.txt"));
            }
        }
        if self.day.stats.duplicates > 0 {
            self.notes.warn(format!(
                "{} stop_times rows repeat a stop_sequence within their trip; the first of each \
                 was kept",
                self.day.stats.duplicates
            ));
        }
        if self.day.stats.off_network > 0 {
            self.notes.warn(format!(
                "{} calls are at stops that are not in the graph (unknown stop_id, or a stop \
                 without coordinates) and were left out of their trips",
                self.day.stats.off_network
            ));
        }
        (self.day, self.notes)
    }
}

/// Read stop_times.txt once and build the [`Day`]. A file that is not
/// grouped by trip is sorted on disk first (through runs of `run_rows`);
/// the sorted copy is returned so the time-expanded pass can re-read it.
pub fn plan_day(
    plan: &Plan,
    lookup: &Lookup,
    time_expanded: bool,
    run_rows: usize,
) -> Result<(Day, Option<SortedCalls>, Notes), String> {
    let source = &plan.feed.source;
    let mut builder = DayBuilder::new(plan, time_expanded);
    let mut stats = ScanStats::default();
    let mut row_notes = Notes::default();
    let scan = source.read_required("stop_times.txt", |reader| {
        scan_csv(reader, lookup, &mut row_notes, &mut stats, |t, raw| {
            builder.add_trip(t, raw);
            Ok(true)
        })
    })?;
    let Scan::Ungrouped { trip_id, line } = scan else {
        row_notes.absorb(std::mem::take(&mut builder.notes));
        builder.notes = row_notes;
        let (day, notes) = builder.finish(stats);
        return Ok((day, None, notes));
    };
    // Start over from a sorted copy: what the first pass folded in is
    // built on partial trips, and its notes cover only part of the file.
    let mut builder = DayBuilder::new(plan, time_expanded);
    let mut stats = ScanStats::default();
    let sorted = source.read_required("stop_times.txt", |reader| {
        SortedCalls::build(reader, lookup, &mut builder.notes, &mut stats, run_rows)
    })?;
    sorted.for_each_trip(|t, raw| {
        builder.add_trip(t, raw);
        Ok(true)
    })?;
    builder.day.ungrouped = true;
    builder.notes.warn(format!(
        "stop_times.txt is not grouped by trip (trip '{trip_id}' resumes at line {line}); it was \
         sorted on disk first"
    ));
    let (day, notes) = builder.finish(stats);
    Ok((day, Some(sorted), notes))
}

/// Stream the day's trips a second time (the time-expanded pass), from
/// the sorted copy when the first pass had to make one.
pub fn replay_trips(
    plan: &Plan,
    lookup: &Lookup,
    sorted: Option<&SortedCalls>,
    mut on_trip: impl FnMut(u32, &mut Vec<RawCall>) -> Result<bool, String>,
) -> Result<(), String> {
    if let Some(sorted) = sorted {
        return sorted.for_each_trip(on_trip);
    }
    // The first pass already counted this file's rows and bad records.
    let (mut notes, mut stats) = (Notes::default(), ScanStats::default());
    let scan = plan.feed.source.read_required("stop_times.txt", |reader| {
        scan_csv(reader, lookup, &mut notes, &mut stats, &mut on_trip)
    })?;
    match scan {
        Scan::Complete => Ok(()),
        Scan::Ungrouped { .. } => {
            Err("stop_times.txt changed while it was being imported; run again".into())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn raw(stop: u32, seq: u32, arr: Option<i32>, dep: Option<i32>) -> RawCall {
        RawCall {
            stop,
            seq,
            arr,
            dep,
            line: u64::from(seq),
        }
    }

    #[test]
    fn blank_times_interpolate_between_timed_stops() {
        // 08:00 … three untimed stops … 08:20 arrive / 08:21 depart.
        let times = [
            (Some(28_800), Some(28_800)),
            (None, None),
            (None, None),
            (None, None),
            (Some(30_000), Some(30_060)),
            (None, None),
            (Some(30_660), None),
        ];
        let (out, n) = interpolate(&times).unwrap();
        assert_eq!(n, 4);
        assert_eq!(out[1], (29_100, 29_100)); // a quarter of the way
        assert_eq!(out[2], (29_400, 29_400));
        assert_eq!(out[3], (29_700, 29_700));
        assert_eq!(out[4], (30_000, 30_060));
        // From the 08:21 departure to the 08:31 arrival.
        assert_eq!(out[5], (30_360, 30_360));
        // An arrival alone stands for both.
        assert_eq!(out[6], (30_660, 30_660));
    }

    #[test]
    fn a_trip_needs_timed_ends() {
        assert!(interpolate(&[(None, None), (Some(1), Some(1))]).is_none());
        assert!(interpolate(&[(Some(1), Some(1)), (None, None)]).is_none());
        assert!(interpolate(&[]).is_none());
        assert_eq!(interpolate(&[(None, Some(5))]).unwrap(), (vec![(5, 5)], 0));
    }

    #[test]
    fn cleaning_orders_dedups_and_drops_unknown_stops() {
        let mut rows = vec![
            raw(2, 30, Some(300), Some(300)),
            raw(0, 10, Some(100), Some(100)),
            raw(NO_STOP, 20, None, None),
            raw(1, 20, None, None), // a repeat of sequence 20
            raw(9, 25, None, None), // a stop that was skipped
        ];
        let usable = vec![true, true, true];
        let c = clean_trip(&mut rows, &usable).unwrap();
        assert_eq!(c.duplicates, 1);
        assert_eq!(c.off_network, 2);
        assert_eq!(c.interpolated, 2);
        assert_eq!(
            c.calls,
            vec![
                Call {
                    stop: 0,
                    seq: 10,
                    arr: 100,
                    dep: 100
                },
                Call {
                    stop: 2,
                    seq: 30,
                    arr: 300,
                    dep: 300
                }
            ]
        );
        let mut untimed = vec![raw(0, 1, None, None), raw(1, 2, Some(5), Some(5))];
        assert!(clean_trip(&mut untimed, &usable)
            .unwrap_err()
            .contains("first or last"));
    }

    #[test]
    fn frequencies_expand_to_departures() {
        let f = [
            Frequency {
                start: 21_600,
                end: 23_400,
                headway: 600,
            },
            // Overlaps the first row at 06:20 and is exclusive of 07:00.
            Frequency {
                start: 22_800,
                end: 25_200,
                headway: 1_200,
            },
        ];
        assert_eq!(departures(&f), vec![21_600, 22_200, 22_800, 24_000]);
        assert!(departures(&[Frequency {
            start: 10,
            end: 10,
            headway: 60
        }])
        .is_empty());
        assert_eq!(trip_key("t9", Some(22_200)), "t9@06:10:00");
        assert_eq!(trip_key("t9", None), "t9");
        assert_eq!(stop_time_key("t9@06:10:00", 3), "t9@06:10:00/3");
    }

    #[test]
    fn medians() {
        assert_eq!(median(&[]), None);
        assert_eq!(median(&[7]), Some(7));
        assert_eq!(median(&[1, 2, 9]), Some(2));
        assert_eq!(median(&[100, 110]), Some(105));
        assert_eq!(median(&[100, 101]), Some(101)); // half rounds up
    }

    fn call(stop: u32, seq: u32, arr: i32, dep: i32) -> Call {
        Call {
            stop,
            seq,
            arr,
            dep,
        }
    }

    #[test]
    fn next_stop_aggregates_trips_per_route_direction_and_pair() {
        let mut agg = NextStops::default();
        // Three trips of route 0, direction 0, over stops 0 → 1 → 2,
        // leaving at 08:00, 08:10 and 08:30; the hop 0 → 1 takes 120 s,
        // 180 s and 150 s.
        agg.add(
            0,
            0,
            &[
                call(0, 1, 0, 28_800),
                call(1, 2, 28_920, 28_950),
                call(2, 3, 29_200, 29_200),
            ],
            0,
        );
        agg.add(
            0,
            0,
            &[
                call(0, 1, 0, 29_400),
                call(1, 2, 29_580, 29_580),
                call(2, 3, 29_800, 29_800),
            ],
            0,
        );
        agg.add(
            0,
            0,
            &[call(0, 1, 0, 30_600), call(1, 2, 30_750, 30_750)],
            0,
        );
        // The other direction and another route are separate relationships.
        agg.add(
            0,
            1,
            &[call(1, 1, 0, 40_000), call(0, 2, 40_100, 40_100)],
            0,
        );
        agg.add(
            7,
            0,
            &[call(0, 1, 0, 50_000), call(1, 2, 50_090, 50_090)],
            0,
        );
        // A frequency departure: the same calls shifted by an hour.
        agg.add(
            7,
            0,
            &[call(0, 1, 0, 50_000), call(1, 2, 50_090, 50_090)],
            3_600,
        );
        assert_eq!(agg.len(), 4);
        assert_eq!(agg.observations(), 3 + 2 + 1 + 2);
        let stats = agg.stats();
        let (key, s) = stats[0];
        assert_eq!(
            key,
            PairKey {
                route: 0,
                direction: 0,
                from: 0,
                to: 1
            }
        );
        assert_eq!(s.trips, 3);
        assert_eq!(s.min_seconds, 120);
        assert_eq!(s.median_seconds, 150);
        // Gaps of 600 s and 1200 s: the median is their mean.
        assert_eq!(s.headway_seconds, Some(900));
        assert_eq!((s.first_departs, s.last_departs), (28_800, 30_600));
        // 1 → 2 has two trips: one gap.
        let (key, s) = stats[1];
        assert_eq!((key.from, key.to), (1, 2));
        assert_eq!(s.trips, 2);
        assert_eq!(s.headway_seconds, Some(29_580 - 28_950));
        // One trip: no headway.
        let (key, s) = stats[2];
        assert_eq!((key.direction, key.from, key.to), (1, 1, 0));
        assert_eq!(s.trips, 1);
        assert_eq!(s.headway_seconds, None);
        assert_eq!(s.median_seconds, 100);
        // The frequency pair: two departures an hour apart.
        let (key, s) = stats[3];
        assert_eq!(key.route, 7);
        assert_eq!(s.trips, 2);
        assert_eq!(s.headway_seconds, Some(3_600));
        assert_eq!((s.first_departs, s.last_departs), (50_000, 53_600));
        assert_eq!(s.min_seconds, 90);
    }

    #[test]
    fn wait_chains_run_per_stop_in_departure_order() {
        let entry = |stop, departs, trip, seq| WaitEntry {
            stop,
            departs,
            trip,
            departure: NO_DEPARTURE,
            seq,
        };
        let mut entries = vec![
            entry(1, 500, 0, 2),
            entry(0, 100, 0, 1),
            entry(0, 300, 2, 1),
            entry(0, 300, 1, 1), // ties with trip 2 at the same second
            entry(1, 400, 1, 2),
            entry(2, 900, 0, 3), // alone at its stop: no WAIT
        ];
        let key = |e: &WaitEntry| stop_time_key(&format!("t{}", e.trip), e.seq);
        sort_waits(&mut entries, key);
        let pairs: Vec<(String, String, i32)> = wait_pairs(&entries)
            .map(|(a, b)| (key(a), key(b), b.departs - a.departs))
            .collect();
        assert_eq!(
            pairs,
            vec![
                ("t0/1".to_string(), "t1/1".to_string(), 200),
                ("t1/1".to_string(), "t2/1".to_string(), 0),
                ("t1/2".to_string(), "t0/2".to_string(), 100),
            ]
        );
    }
}
