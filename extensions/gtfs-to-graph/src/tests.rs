//! Tests of the whole pure pipeline — feed tables, the service day, the
//! rows — over small synthetic feeds. No session is involved; the e2e
//! suite (`tests/e2e/tests/gtfs.rs`) drives the real host.

use super::*;
use crate::feed::{active_services, parse_gtfs_time};
use crate::links::{FROM_FEED, FROM_PROXIMITY};
use std::collections::{BTreeMap, BTreeSet};
use std::io::Write;
use std::path::Path;

// A tiny feed in downtown Portland: four stops (three within 200 m of
// each other, one far away), two routes, three trips over two services,
// and both calendar exception kinds.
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

/// Write a feed as a zip into `dir`, returning its path.
fn write_zip(dir: &Path, name: &str, files: &[(&str, &str)]) -> PathBuf {
    let path = dir.join(name);
    let file = std::fs::File::create(&path).unwrap();
    let mut zw = zip::ZipWriter::new(file);
    let options = zip::write::SimpleFileOptions::default();
    for (name, content) in files {
        zw.start_file(*name, options).unwrap();
        zw.write_all(content.as_bytes()).unwrap();
    }
    zw.finish().unwrap();
    path
}

/// Write a feed as a directory into `dir`, returning its path.
fn write_dir(dir: &Path, name: &str, files: &[(&str, &str)]) -> PathBuf {
    let path = dir.join(name);
    std::fs::create_dir(&path).unwrap();
    for (name, content) in files {
        std::fs::write(path.join(name), content).unwrap();
    }
    path
}

/// A feed's zip as one in-memory buffer.
fn zip_bytes(files: &[(&str, &str)]) -> Vec<u8> {
    let mut zw = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let options = zip::write::SimpleFileOptions::default();
    for (name, content) in files {
        zw.start_file(*name, options).unwrap();
        zw.write_all(content.as_bytes()).unwrap();
    }
    zw.finish().unwrap().into_inner()
}

/// The whole pipeline over a feed zip held in memory computes what the
/// same zip on disk computes.
#[test]
fn a_feed_in_memory_computes_the_same_day_as_the_zip_on_disk() {
    let dir = tempfile::tempdir().unwrap();
    let path = write_zip(dir.path(), "feed.zip", &FILES);
    let bytes = zip_bytes(&FILES);
    let on_disk = compute(&path, Some(monday()), 200.0, 1000);
    let in_memory = compute_feed(
        Feed::from_bytes(bytes).unwrap(),
        Some(monday()),
        200.0,
        1000,
    );
    assert_eq!(on_disk.stops, in_memory.stops);
    assert_eq!(on_disk.trip_keys, in_memory.trip_keys);
    assert_eq!(on_disk.next, in_memory.next);
    assert_eq!(on_disk.transfers, in_memory.transfers);
    assert_eq!(on_disk.waits, in_memory.waits);
    assert_eq!(on_disk.skipped, in_memory.skipped);
    assert_eq!(on_disk.reasons, in_memory.reasons);
    assert_eq!(on_disk.warnings, in_memory.warnings);
    assert_eq!(on_disk.ungrouped, in_memory.ungrouped);
    assert!(Feed::from_bytes(b"not a zip".to_vec())
        .unwrap_err()
        .contains("not a GTFS zip"));
}

fn uploaded_tables() -> Vec<(String, Vec<u8>)> {
    FILES
        .iter()
        .rev()
        .map(|(name, text)| (format!("my city/service/{name}"), text.as_bytes().to_vec()))
        .collect()
}

#[test]
fn directory_upload_matches_the_zip_including_calendar_exceptions() {
    let mut files = uploaded_tables();
    files.push(("my city/preview.png".into(), vec![0xff, 0x00]));
    // The exception adds the trip scheduled after midnight.
    let date = Some(parse_service_date("20260113").unwrap());
    let upload = compute_feed(Feed::from_tables(files).unwrap(), date, 200.0, 100);
    let zip = compute_feed(
        Feed::from_bytes(zip_bytes(&FILES)).unwrap(),
        date,
        200.0,
        100,
    );
    assert_eq!(upload.trip_keys.len(), 3);
    assert_eq!(upload.next["R2/-/S3/S4"]["props"]["firstDepartsS"], 90_300);
    assert_eq!(upload.stops, zip.stops);
    assert_eq!(upload.trip_keys, zip.trip_keys);
    assert_eq!(upload.next, zip.next);
    assert_eq!(upload.waits, zip.waits);
    assert_eq!(upload.transfers, zip.transfers);
}

#[test]
fn directory_upload_refuses_ambiguous_or_incomplete_feeds() {
    let mut files = uploaded_tables();
    files.push(("other city/stops.txt".into(), STOPS.as_bytes().to_vec()));
    let error = Feed::from_tables(files).unwrap_err();
    assert!(error.contains("more than one stops.txt"), "{error}");
    let mut files = uploaded_tables();
    files.retain(|(path, _)| !path.ends_with("/stop_times.txt"));
    let error = Feed::from_tables(files).unwrap_err();
    assert!(
        error.contains("missing the required stop_times.txt"),
        "{error}"
    );
}

fn monday() -> ServiceDate {
    parse_service_date("20260112").unwrap()
}

/// Everything the pure pipeline computes for one feed and date.
struct Computed {
    trip_keys: BTreeSet<String>,
    /// NEXT_STOP rows by key.
    next: BTreeMap<String, Value>,
    /// (a, b, source) of each TRANSFER.
    transfers: BTreeSet<(String, String, &'static str)>,
    /// WAIT entries, sorted into chains, as (a key, b key, seconds).
    waits: Vec<(String, String, i32)>,
    skipped: u64,
    reasons: Vec<String>,
    warnings: Vec<String>,
    stats: schedule::DayStats,
    ungrouped: bool,
    stops: Vec<Value>,
}

fn compute(path: &Path, date: Option<ServiceDate>, transfer_m: f64, run_rows: usize) -> Computed {
    compute_feed(Feed::open(path).unwrap(), date, transfer_m, run_rows)
}

fn compute_feed(
    feed: Feed,
    date: Option<ServiceDate>,
    transfer_m: f64,
    run_rows: usize,
) -> Computed {
    let mut feed = feed;
    let mut notes = std::mem::take(&mut feed.notes);
    let plan = Plan::new(&feed, date, &mut notes);
    let lookup = plan.lookup();
    let (day, _sorted, day_notes) = plan_day(&plan, &lookup, true, run_rows).unwrap();
    notes.absorb(day_notes);
    let transfers = plan_transfers(&plan, transfer_m, &mut notes);
    let mut chain = day.waits.clone();
    sort_waits(&mut chain, |e| wait_key(&feed, e));
    Computed {
        trip_keys: trip_rows(&plan, &day)
            .map(|r| r["key"].as_str().unwrap().to_string())
            .collect(),
        next: next_stop_rows(&plan, &day)
            .into_iter()
            .map(|r| (r["key"].as_str().unwrap().to_string(), r))
            .collect(),
        transfers: transfers
            .edges
            .iter()
            .map(|e| {
                (
                    feed.stops[e.from as usize].id.clone(),
                    feed.stops[e.to as usize].id.clone(),
                    e.source,
                )
            })
            .collect(),
        waits: wait_pairs(&chain)
            .map(|(a, b)| {
                (
                    wait_key(&feed, a),
                    wait_key(&feed, b),
                    b.departs - a.departs,
                )
            })
            .collect(),
        skipped: notes.skipped,
        reasons: notes.reasons,
        warnings: notes.warnings,
        stats: day.stats,
        ungrouped: day.ungrouped,
        stops: stop_rows(&plan).collect(),
    }
}

#[test]
fn the_envelope_decodes_kebab_case_flags() {
    let dir = tempfile::tempdir().unwrap();
    let feed = write_zip(dir.path(), "feed.zip", &FILES);
    let e: Envelope = serde_json::from_value(json!({
        "FEED": feed.to_str().unwrap(),
        "date": "20260112",
        "transfer-m": 150,
        "walk-to": "WayPoint",
        "walk-max-m": 80,
        "time-expanded": true,
        "max-trips": 10,
        "offset": 5,
        "json": true
    }))
    .unwrap();
    let o = e.opts().unwrap();
    assert_eq!(o.date, Some(monday()));
    assert_eq!(o.transfer_m, 150.0);
    assert_eq!(o.walk_to.as_deref(), Some("WayPoint"));
    assert_eq!(o.walk_max_m, 80.0);
    assert!(o.time_expanded);
    assert_eq!((o.max_trips, o.offset), (Some(10), 5));
    // The window is in trip ordinals: [5, 15).
    assert!(!o.in_window(4) && o.in_window(5) && o.in_window(14) && !o.in_window(15));
    assert!(!o.in_window(u32::MAX), "a trip off the day is in no window");
}

#[test]
fn the_manifest_and_the_envelope_agree() {
    relate_geo_child::testing::assert_manifest_matches_envelope::<Envelope>(include_str!(
        "../package/extension.json"
    ));
}

#[test]
fn defaults_and_refusals() {
    let e: Envelope = serde_json::from_value(json!({})).unwrap();
    assert_eq!(e.transfer_m, 200);
    assert_eq!(e.walk_to, "Junction");
    assert_eq!(e.walk_max_m, 250);
    assert!(e.opts().is_err(), "FEED is required");
    let mut e = e;
    e.feed = Some("no-such-feed.zip".into());
    assert!(e
        .opts()
        .unwrap_err()
        .contains("not a GTFS zip or directory"));
    let dir = tempfile::tempdir().unwrap();
    e.feed = Some(
        write_zip(dir.path(), "feed.zip", &FILES)
            .to_str()
            .unwrap()
            .into(),
    );
    e.date = "2026-01-12".into();
    assert!(e.opts().is_err(), "dashed dates refuse");
    e.date = "20261301".into();
    assert!(e.opts().is_err(), "month 13 refuses");
    e.date = String::new();
    // An empty --walk-to turns WALK off; a hostile one refuses.
    e.walk_to = String::new();
    assert_eq!(e.opts().unwrap().walk_to, None);
    e.walk_to = "J` DETACH DELETE n //".into();
    assert!(e.opts().unwrap_err().contains("--walk-to"));
    e.walk_to = "Junction".into();
    // The window belongs to the time-expanded phase: without it the
    // flags would do nothing, so they refuse instead.
    e.max_trips = 100;
    assert!(e.opts().unwrap_err().contains("--time-expanded"));
    e.time_expanded = true;
    let o = e.opts().unwrap();
    assert_eq!(o.max_trips, Some(100));
    assert_eq!(o.window_end(250), 100);
    assert_eq!(o.window_end(40), 40);
    e.offset = -1;
    assert!(e.opts().is_err());
}

#[test]
fn gtfs_times_parse_past_midnight() {
    assert_eq!(parse_gtfs_time("00:00:00").unwrap(), 0);
    assert_eq!(parse_gtfs_time("08:02:30").unwrap(), 8 * 3600 + 2 * 60 + 30);
    assert_eq!(parse_gtfs_time("25:10:00").unwrap(), 90_600);
    assert_eq!(parse_gtfs_time("47:59:59").unwrap(), 172_799);
    assert_eq!(parse_gtfs_time(" 9:05:00 ").unwrap(), 9 * 3600 + 300);
    assert!(parse_gtfs_time("08:60:00").is_err());
    assert!(parse_gtfs_time("08:00").is_err());
    assert!(parse_gtfs_time("aa:00:00").is_err());
    assert!(parse_gtfs_time("-1:00:00").is_err());
    assert!(parse_gtfs_time("").is_err());
    assert_eq!(feed::hms(90_600), "25:10:00");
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
    for path in [
        write_zip(dir.path(), "feed.zip", &FILES),
        write_dir(dir.path(), "feed", &FILES),
    ] {
        let feed = Feed::open(&path).unwrap();
        assert_eq!(feed.stops.len(), 4);
        assert_eq!(feed.routes.len(), 2);
        assert_eq!(feed.trips.len(), 3);
        assert_eq!(feed.calendars.len(), 2);
        assert_eq!(feed.calendar_dates.len(), 2);
        let s1 = &feed.stops[0];
        assert_eq!((s1.id.as_str(), s1.name.as_str()), ("S1", "First & Main"));
        assert_eq!(
            s1.coord,
            Some(Coord {
                x: -122.677,
                y: 45.518
            })
        );
        let c = compute(&path, None, 200.0, SortedCalls::RUN_ROWS);
        assert_eq!(c.stats.scan.rows, 7);
        assert_eq!(c.stats.calls, 7);
    }
}

#[test]
fn a_zip_that_wraps_the_tables_in_a_folder_loads() {
    let dir = tempfile::tempdir().unwrap();
    let nested: Vec<(String, &str)> = FILES
        .iter()
        .map(|(n, c)| (format!("trimet-gtfs/{n}"), *c))
        .collect();
    let nested: Vec<(&str, &str)> = nested.iter().map(|(n, c)| (n.as_str(), *c)).collect();
    let path = write_zip(dir.path(), "nested.zip", &nested);
    let feed = Feed::open(&path).unwrap();
    assert_eq!(feed.stops.len(), 4);
    assert_eq!(compute(&path, None, 0.0, 100).stats.calls, 7);
}

#[test]
fn missing_optional_files_do_not_fail() {
    let dir = tempfile::tempdir().unwrap();
    let path = write_dir(dir.path(), "bare", &FILES[..4]);
    let feed = Feed::open(&path).unwrap();
    assert!(feed.calendars.is_empty() && feed.calendar_dates.is_empty());
    assert!(feed.transfers.is_empty() && feed.frequencies.is_empty());
    // No --date still imports everything.
    assert_eq!(compute(&path, None, 200.0, 100).trip_keys.len(), 3);
    // With no calendar tables, a --date has nothing to run.
    assert!(compute(&path, Some(monday()), 200.0, 100)
        .trip_keys
        .is_empty());
}

#[test]
fn missing_required_files_fail_with_the_name() {
    let dir = tempfile::tempdir().unwrap();
    let path = write_dir(dir.path(), "empty", &[]);
    assert!(Feed::open(&path).unwrap_err().contains("stops.txt"));
    let path = write_dir(dir.path(), "no-times", &FILES[..3]);
    assert!(Feed::open(&path).unwrap_err().contains("stop_times.txt"));
    let path = write_dir(
        dir.path(),
        "no-column",
        &[
            ("stops.txt", "stop_name\nA\n"),
            ("routes.txt", ROUTES),
            ("trips.txt", TRIPS),
            ("stop_times.txt", STOP_TIMES),
        ],
    );
    let err = Feed::open(&path).unwrap_err();
    assert!(err.contains("stops.txt has no stop_id column"), "{err}");
}

#[test]
fn the_calendar_filters_trips_by_date() {
    let dir = tempfile::tempdir().unwrap();
    let path = write_zip(dir.path(), "feed.zip", &FILES);
    let feed = Feed::open(&path).unwrap();
    assert_eq!(
        active_services(&feed, monday()),
        BTreeSet::from(["WKDY".to_string()])
    );
    // Monday: WKDY active, SAT not — T3 drops out.
    let c = compute(&path, Some(monday()), 200.0, 100);
    assert_eq!(
        c.trip_keys,
        BTreeSet::from(["T1".to_string(), "T2".to_string()])
    );
    // T1 chains S1→S2→S4 (two pairs), T2 chains S2→S3 (one pair).
    assert_eq!(c.next.len(), 3);
    assert!(c.next.keys().all(|k| k.starts_with("R1/")), "{:?}", c.next);
    assert_eq!(c.stats.scan.rows_on_day, 5);
}

#[test]
fn exception_type_2_removes_a_service() {
    let dir = tempfile::tempdir().unwrap();
    let path = write_zip(dir.path(), "feed.zip", &FILES);
    // 2026-01-19 is a Monday with an exception_type=2 for WKDY.
    let c = compute(
        &path,
        Some(parse_service_date("20260119").unwrap()),
        200.0,
        100,
    );
    assert!(c.trip_keys.is_empty());
    assert!(c.next.is_empty());
}

#[test]
fn exception_type_1_adds_a_service() {
    let dir = tempfile::tempdir().unwrap();
    let path = write_zip(dir.path(), "feed.zip", &FILES);
    // 2026-01-13 is a Tuesday with an exception_type=1 for SAT.
    let c = compute(
        &path,
        Some(parse_service_date("20260113").unwrap()),
        200.0,
        100,
    );
    assert_eq!(
        c.trip_keys,
        BTreeSet::from(["T1".to_string(), "T2".to_string(), "T3".to_string()])
    );
    // T3 leaves S3 at 25:05:00 and reaches S4 at 25:10:00.
    let t3 = &c.next["R2/-/S3/S4"]["props"];
    assert_eq!(t3["firstDepartsS"], json!(90_300));
    assert_eq!(t3["minSeconds"], json!(300));
}

#[test]
fn no_date_imports_every_trip() {
    let dir = tempfile::tempdir().unwrap();
    let path = write_zip(dir.path(), "feed.zip", &FILES);
    let c = compute(&path, None, 200.0, 100);
    assert_eq!(c.trip_keys.len(), 3);
    assert_eq!(c.next.len(), 4);
}

#[test]
fn next_stop_rows_carry_the_aggregate() {
    let dir = tempfile::tempdir().unwrap();
    let path = write_zip(dir.path(), "feed.zip", &FILES);
    let c = compute(&path, Some(monday()), 200.0, 100);
    let row = &c.next["R1/-/S1/S2"];
    assert_eq!((&row["a"], &row["b"]), (&json!("S1"), &json!("S2")));
    let p = &row["props"];
    assert_eq!(p["routeKey"], json!("R1"));
    assert_eq!(
        p["directionId"],
        Value::Null,
        "trips.txt has no direction_id"
    );
    assert_eq!(p["trips"], json!(1));
    assert_eq!(p["minSeconds"], json!(120)); // departs 08:00:00, arrives 08:02:00
    assert_eq!(p["medianSeconds"], json!(120));
    assert_eq!(p["headwaySeconds"], Value::Null, "one trip has no headway");
    assert_eq!(p["firstDepartsS"], json!(28_800));
    assert_eq!(p["lastDepartsS"], json!(28_800));
    // The dwell at S2 is not travel time: the next hop starts at 08:02:30.
    assert_eq!(c.next["R1/-/S2/S4"]["props"]["minSeconds"], json!(450));
}

#[test]
fn proximity_transfers_are_directed_and_geodesic() {
    let dir = tempfile::tempdir().unwrap();
    let path = write_zip(dir.path(), "feed.zip", &FILES);
    let c = compute(&path, None, 200.0, 100);
    // S1/S2/S3 are pairwise within 200 m; S4 is kilometres away. Each
    // pair is two relationships.
    let pairs: BTreeSet<(&str, &str)> = c
        .transfers
        .iter()
        .map(|(a, b, _)| (a.as_str(), b.as_str()))
        .collect();
    assert_eq!(
        pairs,
        BTreeSet::from([
            ("S1", "S2"),
            ("S2", "S1"),
            ("S1", "S3"),
            ("S3", "S1"),
            ("S2", "S3"),
            ("S3", "S2")
        ])
    );
    assert!(c.transfers.iter().all(|t| t.2 == FROM_PROXIMITY));
    // A smaller radius drops the S1–S3 pair (~158 m apart).
    let c = compute(&path, None, 100.0, 100);
    assert_eq!(c.transfers.len(), 4);
    // Zero turns proximity off.
    assert!(compute(&path, None, 0.0, 100).transfers.is_empty());
}

// A richer feed for the parts the first one does not reach: a station
// with two platforms, a station and a stop without coordinates, a
// frequency-based trip, blank times, transfers.txt and a trip that
// cannot be used.
const RICH_STOPS: &str =
    "stop_id,stop_code,stop_name,stop_lat,stop_lon,location_type,parent_station\n\
    A,100,Alder,45.5200,-122.6800,0,\n\
    B,101,Birch,45.5200,-122.6700,,\n\
    C,102,Cedar,45.5200,-122.6600,0,\n\
    P1,,Dogwood platform 1,45.5300,-122.6600,0,HUB\n\
    P2,,Dogwood platform 2,45.5301,-122.6601,0,HUB\n\
    HUB,,Dogwood Station,45.5300,-122.6600,1,\n\
    GHOST,,Unsurveyed Station,,,1,\n\
    LOST,,Unsurveyed Stop,,,0,\n\
    E1,,Dogwood entrance,,,2,HUB\n\
    ORPHAN,,Platform of nothing,45.5400,-122.6500,0,GHOST\n";
const RICH_ROUTES: &str = "route_id,agency_id,route_short_name,route_long_name,route_type\n\
    R1,AG,1,Crosstown,3\n\
    R2,AG,2,Loop,0\n";
const RICH_AGENCY: &str = "agency_id,agency_name,agency_url,agency_timezone\n\
    AG,Metro Transit,https://example.org,America/Los_Angeles\n";
const RICH_TRIPS: &str = "route_id,service_id,trip_id,trip_headsign,direction_id\n\
    R1,D,t1,Cedar,0\n\
    R1,D,t2,Cedar,0\n\
    R1,D,t3,Alder,1\n\
    R2,D,loop,Dogwood,0\n\
    R1,D,broken,Cedar,0\n\
    R1,D,empty,Cedar,0\n";
// t1 and t2 run A → B → C with B untimed; t3 runs back; `loop` is
// frequency-based (C → P1 in 5 minutes); `broken` has no time at its
// last stop; `empty` has no rows; t1 also calls at LOST.
const RICH_STOP_TIMES: &str = "trip_id,arrival_time,departure_time,stop_id,stop_sequence\n\
    t1,08:00:00,08:00:00,A,1\n\
    t1,,,B,2\n\
    t1,,,LOST,3\n\
    t1,08:12:00,08:12:00,C,4\n\
    t2,08:30:00,08:30:00,A,1\n\
    t2,,,B,2\n\
    t2,08:40:00,08:40:00,C,3\n\
    t3,09:00:00,09:00:00,C,1\n\
    t3,09:04:00,09:05:00,B,2\n\
    t3,09:10:00,09:10:00,A,3\n\
    loop,00:00:00,00:00:00,C,1\n\
    loop,00:05:00,00:05:00,P1,2\n\
    broken,10:00:00,10:00:00,A,1\n\
    broken,,,B,2\n";
const RICH_FREQUENCIES: &str = "trip_id,start_time,end_time,headway_secs\n\
    loop,08:00:00,08:30:00,600\n";
const RICH_TRANSFERS: &str = "from_stop_id,to_stop_id,transfer_type,min_transfer_time\n\
    C,HUB,2,240\n\
    P1,P2,3,\n\
    B,A,1,\n\
    A,A,0,\n\
    C,C,2,120\n\
    A,NOWHERE,0,\n";

const RICH: [(&str, &str); 7] = [
    ("stops.txt", RICH_STOPS),
    ("routes.txt", RICH_ROUTES),
    ("agency.txt", RICH_AGENCY),
    ("trips.txt", RICH_TRIPS),
    ("stop_times.txt", RICH_STOP_TIMES),
    ("frequencies.txt", RICH_FREQUENCIES),
    ("transfers.txt", RICH_TRANSFERS),
];

#[test]
fn stops_without_coordinates_are_skipped_not_fatal() {
    let dir = tempfile::tempdir().unwrap();
    let path = write_dir(dir.path(), "rich", &RICH);
    let c = compute(&path, None, 0.0, 100);
    let keys: BTreeSet<&str> = c.stops.iter().map(|r| r["key"].as_str().unwrap()).collect();
    assert_eq!(
        keys,
        BTreeSet::from(["A", "B", "C", "P1", "P2", "HUB", "ORPHAN"])
    );
    for who in [
        "station 'GHOST' has no coordinates",
        "stop 'LOST' has no coordinates",
        "entrance 'E1' has no coordinates",
    ] {
        assert!(c.reasons.iter().any(|r| r.contains(who)), "{:?}", c.reasons);
    }
    // A stop row carries the full geometry convention and its GTFS
    // attributes; a blank location_type reads as 0.
    let b = c.stops.iter().find(|r| r["key"] == "B").unwrap();
    assert_eq!(b["geom"], json!("POINT(-122.67 45.52)"));
    assert_eq!(b["geomType"], json!("Point"));
    assert_eq!(b["bbox"], json!([-122.67, 45.52, -122.67, 45.52]));
    assert_eq!((&b["lon"], &b["lat"]), (&json!(-122.67), &json!(45.52)));
    assert_eq!(b["props"]["name"], json!("Birch"));
    assert_eq!(b["props"]["code"], json!("101"));
    assert_eq!(b["props"]["locationType"], json!(0));
    let hub = c.stops.iter().find(|r| r["key"] == "HUB").unwrap();
    assert_eq!(hub["props"]["locationType"], json!(1));
    assert!(
        hub["props"].get("code").is_none(),
        "blank cells are left out"
    );
}

#[test]
fn blank_times_are_interpolated_and_unusable_trips_skipped() {
    let dir = tempfile::tempdir().unwrap();
    let path = write_dir(dir.path(), "rich", &RICH);
    let c = compute(&path, None, 0.0, 100);
    // t1: A 08:00, B and LOST untimed, C 08:12. By position B is a third
    // of the way (08:04) — LOST holds its place in the interpolation
    // even though it is not in the graph.
    let ab = &c.next["R1/0/A/B"]["props"];
    // t1 takes 240 s to B, t2 (A 08:30, C 08:40) takes 300 s.
    assert_eq!(ab["trips"], json!(2));
    assert_eq!(ab["minSeconds"], json!(240));
    assert_eq!(ab["medianSeconds"], json!(270));
    assert_eq!(ab["headwaySeconds"], json!(1_800));
    assert_eq!(ab["firstDepartsS"], json!(28_800));
    assert_eq!(ab["lastDepartsS"], json!(30_600));
    // LOST is dropped from t1, so its next hop is B → C: 08:04 → 08:12.
    let bc = &c.next["R1/0/B/C"]["props"];
    assert_eq!(bc["minSeconds"], json!(300));
    assert_eq!(bc["medianSeconds"], json!(390));
    // The other direction is its own relationship.
    assert_eq!(c.next["R1/1/C/B"]["props"]["directionId"], json!(1));
    assert_eq!(c.next["R1/1/C/B"]["props"]["trips"], json!(1));
    // `broken` ends on an untimed stop; `empty` has no rows.
    assert!(!c.trip_keys.contains("broken") && !c.trip_keys.contains("empty"));
    assert!(c
        .reasons
        .iter()
        .any(|r| r.contains("trip 'broken'") && r.contains("first or last stop")));
    assert!(c
        .reasons
        .iter()
        .any(|r| r.contains("trip 'empty' has no usable row")));
    assert!(c
        .warnings
        .iter()
        .any(|w| w.contains("1 calls are at stops")));
    assert_eq!(c.stats.off_network, 1);
    // t1: B and LOST; t2: B.
    assert_eq!(c.stats.interpolated, 3);
}

#[test]
fn frequency_based_trips_expand_to_departures() {
    let dir = tempfile::tempdir().unwrap();
    let path = write_dir(dir.path(), "rich", &RICH);
    let c = compute(&path, None, 0.0, 100);
    // 08:00, 08:10, 08:20 (08:30 is the exclusive end).
    for key in ["loop@08:00:00", "loop@08:10:00", "loop@08:20:00"] {
        assert!(c.trip_keys.contains(key), "{:?}", c.trip_keys);
    }
    assert!(!c.trip_keys.contains("loop"), "the template is not a trip");
    assert_eq!(c.trip_keys.len(), 3 + 3);
    assert_eq!(c.stats.frequency_trips, 1);
    assert_eq!(c.stats.trip_runs, 6);
    let p = &c.next["R2/0/C/P1"]["props"];
    assert_eq!(p["trips"], json!(3));
    assert_eq!(p["minSeconds"], json!(300));
    assert_eq!(p["headwaySeconds"], json!(600));
    assert_eq!(p["firstDepartsS"], json!(28_800));
    assert_eq!(p["lastDepartsS"], json!(30_000));
    // The WAIT chain at C runs through every departure there in time
    // order: t1 arrives 08:12, t2 08:40, t3 leaves 09:00, the loop leaves
    // at 08:00, 08:10 and 08:20.
    let at_c: Vec<&(String, String, i32)> = c
        .waits
        .iter()
        .filter(|(a, _, _)| {
            [
                "loop@08:00:00/1",
                "loop@08:10:00/1",
                "t1/4",
                "loop@08:20:00/1",
                "t2/3",
            ]
            .contains(&a.as_str())
        })
        .collect();
    assert_eq!(
        at_c,
        vec![
            &(
                "loop@08:00:00/1".to_string(),
                "loop@08:10:00/1".to_string(),
                600
            ),
            &("loop@08:10:00/1".to_string(), "t1/4".to_string(), 120),
            &("t1/4".to_string(), "loop@08:20:00/1".to_string(), 480),
            &("loop@08:20:00/1".to_string(), "t2/3".to_string(), 1_200),
            &("t2/3".to_string(), "t3/1".to_string(), 1_200),
        ]
    );
}

#[test]
fn transfers_txt_wins_over_proximity_and_type_3_writes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let path = write_dir(dir.path(), "rich", &RICH);
    let mut feed = Feed::open(&path).unwrap();
    let mut notes = std::mem::take(&mut feed.notes);
    let plan = Plan::new(&feed, None, &mut notes);
    let t = plan_transfers(&plan, 200.0, &mut notes);
    let id = |i: u32| feed.stops[i as usize].id.as_str();
    let edge = |a: &str, b: &str| {
        t.edges
            .iter()
            .find(|e| id(e.from) == a && id(e.to) == b)
            .cloned()
    };
    // C → HUB names a station: it stands for its platforms, with the
    // feed's minimum transfer time.
    for platform in ["P1", "P2"] {
        let e = edge("C", platform).unwrap();
        assert_eq!((e.source, e.min_transfer_s), (FROM_FEED, 240));
        assert!(e.distance_m > 1_000.0, "{e:?}");
    }
    assert!(edge("C", "HUB").is_none());
    // P1 → P2 is "not possible": not written, and proximity does not
    // bridge it either — but the other direction is only ~14 m of walking.
    assert!(edge("P1", "P2").is_none());
    let back = edge("P2", "P1").unwrap();
    assert_eq!(back.source, FROM_PROXIMITY);
    assert_eq!(back.min_transfer_s, links::walk_seconds(back.distance_m));
    assert!(
        back.min_transfer_s > 0 && back.min_transfer_s < 20,
        "{back:?}"
    );
    // A timed transfer without a time needs none.
    let timed = edge("B", "A").unwrap();
    assert_eq!((timed.source, timed.min_transfer_s), (FROM_FEED, 0));
    // A stop paired with itself is a relationship only when it carries a
    // minimum time to change there.
    assert!(edge("A", "A").is_none());
    let change = edge("C", "C").unwrap();
    assert_eq!((change.min_transfer_s, change.distance_m), (120, 0.0));
    assert_eq!(
        (t.from_feed, t.proximity, t.not_possible, t.same_stop),
        (4, 1, 1, 1),
        "{:?}",
        t.edges
    );
    // The row naming an unknown stop is skipped and counted.
    assert!(notes.reasons.iter().any(|r| r.contains("'NOWHERE'")));
    // PART_OF: both platforms to the station; the entrance has no
    // coordinates and ORPHAN's parent is not in the graph.
    let (pairs, orphans) = plan_part_of(&plan);
    let pairs: BTreeSet<(&str, &str)> = pairs.iter().map(|(c, p)| (id(*c), id(*p))).collect();
    assert_eq!(pairs, BTreeSet::from([("P1", "HUB"), ("P2", "HUB")]));
    assert_eq!(orphans, 1);
}

/// The same rows as `RICH_STOP_TIMES`, shuffled so no trip is contiguous.
const RICH_STOP_TIMES_UNGROUPED: &str =
    "trip_id,arrival_time,departure_time,stop_id,stop_sequence\n\
    t1,08:12:00,08:12:00,C,4\n\
    loop,00:05:00,00:05:00,P1,2\n\
    t2,,,B,2\n\
    t3,09:10:00,09:10:00,A,3\n\
    t1,08:00:00,08:00:00,A,1\n\
    broken,,,B,2\n\
    t3,09:00:00,09:00:00,C,1\n\
    t2,08:40:00,08:40:00,C,3\n\
    t1,,,LOST,3\n\
    loop,00:00:00,00:00:00,C,1\n\
    t2,08:30:00,08:30:00,A,1\n\
    t3,09:04:00,09:05:00,B,2\n\
    broken,10:00:00,10:00:00,A,1\n\
    t1,,,B,2\n";

#[test]
fn an_ungrouped_stop_times_file_gives_the_same_day() {
    let dir = tempfile::tempdir().unwrap();
    let grouped = write_dir(dir.path(), "grouped", &RICH);
    let mut files = RICH;
    files[4] = ("stop_times.txt", RICH_STOP_TIMES_UNGROUPED);
    let ungrouped = write_zip(dir.path(), "ungrouped.zip", &files);
    let want = compute(&grouped, None, 200.0, 100);
    assert!(!want.ungrouped);
    // Runs of three rows force a multi-way merge on disk.
    for run_rows in [3, 1_000] {
        let got = compute(&ungrouped, None, 200.0, run_rows);
        assert!(got.ungrouped);
        assert!(
            got.warnings
                .iter()
                .any(|w| w.contains("not grouped by trip") && w.contains("sorted on disk")),
            "{:?}",
            got.warnings
        );
        assert_eq!(got.trip_keys, want.trip_keys);
        assert_eq!(got.next, want.next);
        assert_eq!(got.waits, want.waits);
        assert_eq!(got.transfers, want.transfers);
        assert_eq!(got.stats, want.stats);
        // The restart does not count the first, abandoned pass twice.
        assert_eq!(got.skipped, want.skipped);
    }
}

#[test]
fn route_and_trip_rows_keep_the_feed_attributes() {
    let dir = tempfile::tempdir().unwrap();
    let path = write_dir(dir.path(), "rich", &RICH);
    let mut feed = Feed::open(&path).unwrap();
    let mut notes = std::mem::take(&mut feed.notes);
    let plan = Plan::new(&feed, None, &mut notes);
    let (day, _, _) = plan_day(&plan, &plan.lookup(), false, 100).unwrap();
    assert!(day.waits.is_empty(), "WAIT entries only when time-expanded");
    let routes: Vec<Value> = route_rows(&feed).collect();
    assert_eq!(
        routes[0],
        json!({"key": "R1", "props": {
            "shortName": "1", "longName": "Crosstown", "type": 3, "agency": "Metro Transit"
        }})
    );
    let trips: Vec<Value> = trip_rows(&plan, &day).collect();
    let t3 = trips.iter().find(|t| t["key"] == "t3").unwrap();
    assert_eq!(
        t3["props"],
        json!({"routeKey": "R1", "serviceId": "D", "headsign": "Alder", "directionId": 1})
    );
    let run = trips.iter().find(|t| t["key"] == "loop@08:10:00").unwrap();
    assert_eq!(run["props"]["routeKey"], json!("R2"));
}
