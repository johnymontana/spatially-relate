//! gtfs-to-graph against the real host, over a synthetic feed built here:
//! two routes, a frequency-based trip, a blank intermediate time, a
//! transfers.txt with a rule and a prohibition, a parent station and a
//! station without coordinates. Every run goes through `run_checked`, so
//! the summary's counters are compared with what appeared in the store.
//! Skips without a relate binary.

use e2e::Env;
use serde_json::{json, Value};
use std::io::Write;
use std::path::{Path, PathBuf};

const STOPS: &str = "stop_id,stop_code,stop_name,stop_lat,stop_lon,location_type,parent_station\n\
    s1,1001,First & Main,45.5180,-122.6780,0,\n\
    s2,1002,Second & Main,45.5190,-122.6770,0,\n\
    s3,1003,Third & Main,45.5200,-122.6760,,\n\
    s4,1004,Depot,45.5210,-122.6700,0,\n\
    p1,,Central platform 1,45.5300,-122.6600,0,central\n\
    p2,,Central platform 2,45.5302,-122.6602,0,central\n\
    central,,Central Station,45.5301,-122.6601,1,\n\
    annex,,Annex Station,,,1,\n";
const AGENCY: &str = "agency_id,agency_name,agency_url,agency_timezone\n\
    tt,Test Transit,https://example.org,America/Los_Angeles\n";
const ROUTES: &str = "route_id,agency_id,route_short_name,route_long_name,route_type\n\
    r1,tt,9,Powell,3\n\
    r2,tt,MAX,Central Line,0\n";
const TRIPS: &str = "route_id,service_id,trip_id,trip_headsign,direction_id\n\
    r1,wkdy,t1,Depot,0\n\
    r1,wkdy,t2,Depot,0\n\
    r1,wkdy,t3,Downtown,1\n\
    r1,sat,t4,Depot,0\n\
    r2,wkdy,f1,Central,0\n";
// t1 has no times at its second stop. f1 is frequency-based: its times
// are relative to each departure in frequencies.txt.
const STOP_TIMES: &str = "trip_id,arrival_time,departure_time,stop_id,stop_sequence\n\
    t1,08:00:00,08:00:00,s1,1\n\
    t1,,,s2,2\n\
    t1,08:06:00,08:06:00,s3,3\n\
    t1,08:10:00,08:10:00,s4,4\n\
    t2,08:20:00,08:20:00,s1,1\n\
    t2,08:22:00,08:22:00,s2,2\n\
    t2,08:25:00,08:25:00,s3,3\n\
    t2,08:30:00,08:30:00,s4,4\n\
    t3,09:00:00,09:00:00,s4,1\n\
    t3,09:05:00,09:05:00,s3,2\n\
    t3,09:10:00,09:10:00,s1,3\n\
    t4,10:00:00,10:00:00,s1,1\n\
    t4,10:05:00,10:05:00,s4,2\n\
    f1,00:00:00,00:00:00,s4,1\n\
    f1,00:08:00,00:08:00,p1,2\n";
// The same rows with no trip contiguous.
const STOP_TIMES_UNGROUPED: &str = "trip_id,arrival_time,departure_time,stop_id,stop_sequence\n\
    t2,08:30:00,08:30:00,s4,4\n\
    t1,08:00:00,08:00:00,s1,1\n\
    f1,00:08:00,00:08:00,p1,2\n\
    t3,09:05:00,09:05:00,s3,2\n\
    t1,08:10:00,08:10:00,s4,4\n\
    t4,10:00:00,10:00:00,s1,1\n\
    t2,08:20:00,08:20:00,s1,1\n\
    t1,,,s2,2\n\
    t3,09:10:00,09:10:00,s1,3\n\
    f1,00:00:00,00:00:00,s4,1\n\
    t2,08:25:00,08:25:00,s3,3\n\
    t4,10:05:00,10:05:00,s4,2\n\
    t1,08:06:00,08:06:00,s3,3\n\
    t3,09:00:00,09:00:00,s4,1\n\
    t2,08:22:00,08:22:00,s2,2\n";
const FREQUENCIES: &str = "trip_id,start_time,end_time,headway_secs\n\
    f1,08:00:00,08:45:00,900\n";
const TRANSFERS: &str = "from_stop_id,to_stop_id,transfer_type,min_transfer_time\n\
    p1,p2,2,90\n\
    s1,s2,3,\n\
    s4,s4,2,120\n\
    s3,s3,0,\n";
const CALENDAR: &str =
    "service_id,monday,tuesday,wednesday,thursday,friday,saturday,sunday,start_date,end_date\n\
    wkdy,1,1,1,1,1,0,0,20260101,20261231\n\
    sat,0,0,0,0,0,1,0,20260101,20261231\n";

/// 2026-11-09 is a Monday: t1, t2, t3 and f1 run; t4 (Saturday) does not.
const MONDAY: &str = "20261109";

fn write_feed(dir: &Path, name: &str, stop_times: &str) -> PathBuf {
    let path = dir.join(name);
    let f = std::fs::File::create(&path).unwrap();
    let mut z = zip::ZipWriter::new(f);
    let opts = zip::write::SimpleFileOptions::default();
    for (member, body) in [
        ("stops.txt", STOPS),
        ("agency.txt", AGENCY),
        ("routes.txt", ROUTES),
        ("trips.txt", TRIPS),
        ("stop_times.txt", stop_times),
        ("frequencies.txt", FREQUENCIES),
        ("transfers.txt", TRANSFERS),
        ("calendar.txt", CALENDAR),
    ] {
        z.start_file(member, opts).unwrap();
        z.write_all(body.as_bytes()).unwrap();
    }
    z.finish().unwrap();
    path
}

/// Three street-network nodes: one beside s1, one beside the depot (s4),
/// one far from everything.
fn create_junctions(env: &Env, store: &Path) {
    env.query(
        store,
        "CREATE (:Junction {key: 'j1', loc: point({longitude: -122.6781, latitude: 45.5181})}), \
                (:Junction {key: 'j2', loc: point({longitude: -122.6701, latitude: 45.5211})}), \
                (:Junction {key: 'j3', loc: point({longitude: -122.5000, latitude: 45.4000})})",
    );
}

fn phase<'a>(summary: &'a Value, name: &str) -> &'a Value {
    summary["phases"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["name"] == name)
        .unwrap_or_else(|| panic!("no phase {name} in {summary}"))
}

/// Node counts per label and relationship counts per type.
fn census(env: &Env, store: &Path) -> (Value, Value) {
    let nodes = env.query(
        store,
        "MATCH (n) UNWIND labels(n) AS label RETURN label, count(*) AS c ORDER BY label",
    );
    let rels = env.query(
        store,
        "MATCH ()-[r]->() RETURN type(r) AS type, count(*) AS c ORDER BY type",
    );
    let fold = |rows: &Value, name: &str| {
        Value::Object(
            rows.as_array()
                .unwrap()
                .iter()
                .map(|r| (r[name].as_str().unwrap().to_string(), r["c"].clone()))
                .collect(),
        )
    };
    (fold(&nodes, "label"), fold(&rels, "type"))
}

/// Everything in the store but the run records, in a canonical order.
fn dump(env: &Env, store: &Path) -> (Value, Value) {
    let nodes = env.query(
        store,
        "MATCH (n) WHERE NOT n:GeoImportRun \
         RETURN labels(n) AS labels, n.key AS key, properties(n) AS props ORDER BY labels[0], key",
    );
    let rels = env.query(
        store,
        "MATCH (a)-[r]->(b) \
         RETURN type(r) AS type, a.key AS a, b.key AS b, properties(r) AS props \
         ORDER BY type, a, b, r.key",
    );
    (nodes, rels)
}

/// Exercise the actual timetable writer, route reader and file exporter
/// together. A missed departure must change the itinerary in the export.
#[test]
fn imported_timetable_routes_and_exports_both_departures() {
    let Some(env) = Env::new() else {
        return;
    };
    for package in ["gtfs-to-graph", "geo-route", "geo-export"] {
        env.install(package);
    }
    let store = env.store("journeys");
    let feed = write_feed(env.dir.path(), "weekday service.zip", STOP_TIMES_UNGROUPED);
    env.run_checked(
        "gtfs-to-graph",
        &store,
        &[
            feed.to_str().unwrap(),
            "--date",
            MONDAY,
            "--time-expanded",
            "--transfer-m",
            "0",
        ],
    );

    for depart in ["07:59", "08:01"] {
        let route = env.run_checked(
            "geo-route",
            &store,
            &[
                "--mode",
                "transit",
                "--from-stop",
                "s1",
                "--to-stop",
                "s4",
                "--depart",
                depart,
            ],
        );
        assert_eq!(route["details"]["found"], true, "{route}");
        assert_eq!(route["nodesCreated"], 1);
    }
    let file = env.path("answers.geojsonl");
    let summary = env.run_checked(
        "geo-export",
        &store,
        &[
            "--label",
            "RoutePath",
            "--out",
            file.to_str().unwrap(),
            "--props",
            "arriveS",
            "--props",
            "legs",
        ],
    );
    assert_eq!(summary["recorded"], false);
    let text = std::fs::read_to_string(&file).unwrap();
    assert_eq!(summary["details"]["bytes"], text.len());
    let mut features: Vec<Value> = text
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    features.sort_by_key(|feature| feature["properties"]["arriveS"].as_i64().unwrap());
    assert_eq!(features.len(), 2);
    for (feature, trip, arrival) in [(&features[0], "t1", 29_400), (&features[1], "t2", 30_600)] {
        let props = &feature["properties"];
        assert_eq!(props["arriveS"], arrival);
        let legs: Value = serde_json::from_str(props["legs"].as_str().unwrap()).unwrap();
        assert_eq!(legs[0]["tripKey"], trip);
        assert_eq!(feature["geometry"]["type"], "LineString");
        let coordinates = feature["geometry"]["coordinates"].as_array().unwrap();
        assert_eq!(coordinates.first(), Some(&json!([-122.678, 45.518])));
        assert_eq!(coordinates.last(), Some(&json!([-122.67, 45.521])));
    }
}

#[test]
fn a_service_day_becomes_the_transit_graph() {
    let Some(env) = Env::new() else {
        return;
    };
    env.install("gtfs-to-graph");
    let feed = write_feed(env.dir.path(), "feed.zip", STOP_TIMES);
    let feed = feed.to_str().unwrap();
    let store = env.store("transit");
    create_junctions(&env, &store);
    let args = [feed, "--date", MONDAY, "--walk-max-m", "100"];
    let summary = env.run_checked("gtfs-to-graph", &store, &args);
    assert_eq!(summary["status"], "complete", "{summary}");

    // Exact counts of everything, from the store.
    let (nodes, rels) = census(&env, &store);
    assert_eq!(
        nodes,
        json!({"GeoImportRun": 1, "Junction": 3, "Route": 2, "Stop": 7, "Trip": 6}),
    );
    assert_eq!(
        rels,
        json!({"NEXT_STOP": 6, "PART_OF": 2, "TRANSFER": 6, "WALK": 2}),
    );
    // The summary says the same, phase by phase (the old summary claimed
    // TRANSFER and WALK edges it never wrote).
    assert_eq!(phase(&summary, "stops")["nodesCreated"], 7);
    assert_eq!(phase(&summary, "trips")["nodesCreated"], 6);
    assert_eq!(phase(&summary, "next-stop")["relationshipsCreated"], 6);
    assert_eq!(phase(&summary, "transfers")["relationshipsCreated"], 6);
    assert_eq!(phase(&summary, "part-of")["relationshipsCreated"], 2);
    assert_eq!(phase(&summary, "walk")["relationshipsCreated"], 2);
    let message = summary["message"].as_str().unwrap();
    assert!(message.contains("6 TRANSFER (6 created)"), "{message}");
    assert!(
        message.contains("2 WALK to :Junction (2 created)"),
        "{message}"
    );

    // The station without coordinates is skipped and counted, not fatal.
    assert_eq!(summary["skipped"], 1, "{summary}");
    let warnings = summary["warnings"].to_string();
    assert!(
        warnings.contains("station 'annex' has no coordinates"),
        "{warnings}"
    );
    // Stops out of reach of the street network are counted, not dropped
    // silently: s2, s3, both platforms and the station.
    assert!(
        warnings.contains("5 of 7 stops have no :Junction node within 100 m"),
        "{warnings}"
    );
    assert_eq!(summary["details"]["tripsOnDay"], 4);
    assert_eq!(summary["details"]["tripRuns"], 6);
    assert_eq!(summary["details"]["interpolatedTimes"], 1);

    // Stops carry the full geometry convention and their GTFS attributes.
    let rows = env.query(
        &store,
        "MATCH (s:Stop {key: 's3'}) RETURN s.name AS name, s.code AS code, \
         s.locationType AS locationType, s.geom AS geom, s.geomType AS geomType, \
         s.bbox AS bbox, s.srid AS srid, s.loc.longitude AS lon, s.sourceSrid AS sourceSrid",
    );
    assert_eq!(
        rows[0],
        json!({"name": "Third & Main", "code": "1003", "locationType": 0,
               "geom": "POINT(-122.676 45.52)", "geomType": "Point",
               "bbox": [-122.676, 45.52, -122.676, 45.52], "srid": 4326, "lon": -122.676,
               "sourceSrid": null}),
    );
    let rows = env.query(
        &store,
        "MATCH (r:Route {key: 'r2'}) RETURN r.shortName AS s, r.longName AS l, r.type AS t, \
         r.agency AS a",
    );
    assert_eq!(
        rows[0],
        json!({"s": "MAX", "l": "Central Line", "t": 0, "a": "Test Transit"})
    );
    let rows = env.query(
        &store,
        "MATCH (t:Trip) RETURN t.key AS key, t.routeKey AS route, t.serviceId AS service, \
         t.headsign AS headsign, t.directionId AS direction ORDER BY key",
    );
    let keys: Vec<&str> = rows
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["key"].as_str().unwrap())
        .collect();
    // The frequency-based trip is one Trip per departure; Saturday's t4
    // does not run.
    assert_eq!(
        keys,
        [
            "f1@08:00:00",
            "f1@08:15:00",
            "f1@08:30:00",
            "t1",
            "t2",
            "t3"
        ]
    );
    assert_eq!(
        rows[5],
        json!({"key": "t3", "route": "r1", "service": "wkdy", "headsign": "Downtown",
               "direction": 1}),
    );

    // One aggregated NEXT_STOP per route, direction and stop pair. s1 → s2
    // on route 9: t1 leaves 08:00 and reaches s2 at an interpolated 08:03
    // (180 s), t2 leaves 08:20 and takes 120 s.
    let rows = env.query(
        &store,
        "MATCH (:Stop {key: 's1'})-[n:NEXT_STOP]->(:Stop {key: 's2'}) RETURN properties(n) AS p",
    );
    assert_eq!(rows.as_array().unwrap().len(), 1, "{rows}");
    assert_eq!(
        rows[0]["p"],
        json!({"key": "r1/0/s1/s2", "routeKey": "r1", "directionId": 0, "trips": 2,
               "minSeconds": 120, "medianSeconds": 150, "headwaySeconds": 1200,
               "firstDepartsS": 28800, "lastDepartsS": 30000}),
    );
    // Three departures of the frequency-based trip, 15 minutes apart.
    let rows = env.query(
        &store,
        "MATCH (:Stop {key: 's4'})-[n:NEXT_STOP]->(:Stop {key: 'p1'}) \
         RETURN n.trips AS trips, n.headwaySeconds AS headway, n.minSeconds AS seconds",
    );
    assert_eq!(rows[0], json!({"trips": 3, "headway": 900, "seconds": 480}));
    // A single trip has no headway.
    let rows = env.query(
        &store,
        "MATCH (:Stop {key: 's4'})-[n:NEXT_STOP]->(:Stop {key: 's3'}) \
         RETURN n.trips AS trips, n.headwaySeconds AS headway, n.directionId AS direction",
    );
    assert_eq!(
        rows[0],
        json!({"trips": 1, "headway": null, "direction": 1})
    );

    // TRANSFER is one relationship per direction. p1 → p2 comes from
    // transfers.txt with its minimum time; s1 → s2 is "not possible"
    // there, so only s2 → s1 exists.
    let rows = env.query(
        &store,
        "MATCH (a:Stop)-[t:TRANSFER]->(b:Stop) RETURN a.key AS a, b.key AS b, t.source AS source, \
         t.minTransferS AS s, t.distanceM > 0 AS measured ORDER BY a, b",
    );
    let pairs: Vec<(&str, &str, &str)> = rows
        .as_array()
        .unwrap()
        .iter()
        .map(|r| {
            (
                r["a"].as_str().unwrap(),
                r["b"].as_str().unwrap(),
                r["source"].as_str().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        pairs,
        [
            ("p1", "p2", "transfers.txt"),
            ("p2", "p1", "proximity"),
            ("s2", "s1", "proximity"),
            ("s2", "s3", "proximity"),
            ("s3", "s2", "proximity"),
            ("s4", "s4", "transfers.txt"),
        ]
    );
    assert_eq!(rows[0]["s"], 90);
    // A stop paired with itself is the time to change vehicles there; it
    // is written only when the feed gives one (s4 does, s3 does not).
    assert_eq!(rows[5]["s"], 120);
    assert!(rows.as_array().unwrap()[..5]
        .iter()
        .all(|r| r["measured"] == true));
    // Platforms belong to their station.
    let rows = env.query(
        &store,
        "MATCH (p:Stop)-[:PART_OF]->(s:Stop {key: 'central'}) RETURN p.key AS p ORDER BY p",
    );
    assert_eq!(rows, json!([{"p": "p1"}, {"p": "p2"}]));
    // WALK ties a stop to its nearest street node, in metres.
    let rows = env.query(
        &store,
        "MATCH (s:Stop)-[w:WALK]->(j:Junction) RETURN s.key AS s, j.key AS j, \
         w.distanceM < 20 AS near ORDER BY s",
    );
    assert_eq!(
        rows,
        json!([{"s": "s1", "j": "j1", "near": true}, {"s": "s4", "j": "j2", "near": true}])
    );
    // The aggregate keeps traversals small: one path s1 → s4 by NEXT_STOP.
    let rows = env.query(
        &store,
        "MATCH p = (:Stop {key: 's1'})-[:NEXT_STOP*1..3]->(:Stop {key: 's4'}) RETURN count(p) AS c",
    );
    assert_eq!(rows[0]["c"], 1);

    // A second run merges every row and creates nothing.
    let again = env.run_checked("gtfs-to-graph", &store, &args);
    assert_eq!(again["status"], "complete");
    assert_eq!(again["nodesCreated"], 0, "{again}");
    assert_eq!(again["relationshipsCreated"], 0, "{again}");
    assert_eq!(again["relationshipsDeleted"], 0, "{again}");
    assert_eq!(again["rowsSent"], summary["rowsSent"]);
    let (nodes_again, rels_again) = census(&env, &store);
    assert_eq!(nodes_again["Stop"], 7);
    assert_eq!(nodes_again["GeoImportRun"], 2);
    assert_eq!(rels_again, rels);

    // A stop's access point follows the network: with a junction right at
    // s1, a re-run replaces its WALK instead of adding a second one.
    env.query(
        &store,
        "CREATE (:Junction {key: 'j0', loc: point({longitude: -122.6780, latitude: 45.5180})})",
    );
    let moved = env.run_checked("gtfs-to-graph", &store, &args);
    assert_eq!(moved["relationshipsCreated"], 1, "{moved}");
    assert_eq!(moved["relationshipsDeleted"], 1, "{moved}");
    let rows = env.query(
        &store,
        "MATCH (:Stop {key: 's1'})-[:WALK]->(j:Junction) RETURN j.key AS j",
    );
    assert_eq!(rows, json!([{"j": "j0"}]));
}

#[test]
fn the_time_expanded_graph_is_connected_and_windows_equal_one_run() {
    let Some(env) = Env::new() else {
        return;
    };
    env.install("gtfs-to-graph");
    let feed = write_feed(env.dir.path(), "feed.zip", STOP_TIMES);
    let feed = feed.to_str().unwrap();
    let full = env.store("full");
    create_junctions(&env, &full);
    let base = [
        feed,
        "--date",
        MONDAY,
        "--walk-max-m",
        "100",
        "--time-expanded",
    ];
    let summary = env.run_checked("gtfs-to-graph", &full, &base);
    assert_eq!(summary["status"], "complete", "{summary}");
    assert!(summary["continuation"].is_null());

    let (nodes, rels) = census(&env, &full);
    // 4 + 4 + 3 calls of t1, t2, t3 and 2 for each of f1's 3 departures.
    assert_eq!(
        nodes,
        json!({"GeoImportRun": 1, "Junction": 3, "Route": 2, "Stop": 7, "StopTime": 17,
               "Trip": 6}),
    );
    assert_eq!(
        rels,
        json!({"AT": 17, "NEXT_STOP": 6, "PART_OF": 2, "RIDE": 11, "TRANSFER": 6, "WAIT": 12,
               "WALK": 2}),
    );
    assert_eq!(phase(&summary, "stop-times")["nodesCreated"], 17);
    assert_eq!(phase(&summary, "stop-times")["relationshipsCreated"], 17);
    assert_eq!(phase(&summary, "ride")["relationshipsCreated"], 11);
    assert_eq!(phase(&summary, "wait")["relationshipsCreated"], 12);

    // A StopTime carries what the transit router reads; the blank time of
    // t1 at s2 is halfway between 08:00 at s1 and 08:06 at s3.
    let rows = env.query(
        &full,
        "MATCH (st:StopTime {key: 't1/2'})-[:AT]->(s:Stop) RETURN properties(st) AS p, s.key AS at",
    );
    assert_eq!(
        rows[0],
        json!({"p": {"key": "t1/2", "tripKey": "t1", "stopKey": "s2", "routeKey": "r1", "seq": 2,
                     "arrivesS": 28980, "departsS": 28980}, "at": "s2"}),
    );
    // RIDE follows the trip; a frequency departure is shifted to its time.
    let rows = env.query(
        &full,
        "MATCH (a:StopTime {key: 'f1@08:15:00/1'})-[r:RIDE]->(b:StopTime) \
         RETURN a.departsS AS departs, r.seconds AS seconds, b.key AS b, b.arrivesS AS arrives",
    );
    assert_eq!(
        rows[0],
        json!({"departs": 29700, "seconds": 480, "b": "f1@08:15:00/2", "arrives": 30180})
    );
    // WAIT chains the calls at a stop in departure order (ties by key):
    // the depot sees f1 08:00, t1 08:10, f1 08:15, f1 08:30, t2 08:30, t3 09:00.
    let rows = env.query(
        &full,
        "MATCH (a:StopTime {stopKey: 's4'})-[w:WAIT]->(b:StopTime) \
         WITH a, b, w ORDER BY a.departsS, a.key \
         RETURN a.key AS a, b.key AS b, w.seconds AS s",
    );
    assert_eq!(
        rows,
        json!([
            {"a": "f1@08:00:00/1", "b": "t1/4", "s": 600},
            {"a": "t1/4", "b": "f1@08:15:00/1", "s": 300},
            {"a": "f1@08:15:00/1", "b": "f1@08:30:00/1", "s": 900},
            {"a": "f1@08:30:00/1", "b": "t2/4", "s": 0},
            {"a": "t2/4", "b": "t3/1", "s": 1800},
        ])
    );

    // Earliest arrival, by hand: board t1 at s1 at 08:00, reach the depot
    // at 08:10, wait for the 08:15 departure of the Central Line, arrive
    // at platform 1 at 08:23. The old graph had no path at all here.
    let rows = env.query(
        &full,
        "MATCH (:StopTime {key: 't1/1'})-[:RIDE|WAIT*1..8]->(b:StopTime)-[:AT]->(:Stop {key: 'p1'}) \
         RETURN min(b.arrivesS) AS arrives",
    );
    assert_eq!(rows[0]["arrives"], 8 * 3600 + 23 * 60);
    // And from the depot at 08:15 the way back downtown is to wait
    // through three later departures for t3 at 09:00, reaching s3 at 09:05.
    let rows = env.query(
        &full,
        "MATCH (:StopTime {key: 'f1@08:15:00/1'})-[:RIDE|WAIT*1..8]->(b:StopTime)-[:AT]->(:Stop {key: 's3'}) \
         RETURN min(b.arrivesS) AS arrives",
    );
    assert_eq!(rows[0]["arrives"], 9 * 3600 + 5 * 60);

    // The same day in two windows of two trips each (ordered by trip_id:
    // f1, t1 | t2, t3) equals the single run.
    let windowed = env.store("windowed");
    create_junctions(&env, &windowed);
    let mut first = base.to_vec();
    first.extend(["--max-trips", "2"]);
    let one = env.run_checked("gtfs-to-graph", &windowed, &first);
    assert_eq!(one["status"], "window", "{one}");
    assert_eq!(one["nextOffset"], 2);
    // The continuation carries every flag (the old one kept only FEED and
    // --offset, silently dropping the service date and --walk-to).
    let continuation = one["continuation"].as_str().unwrap();
    assert_eq!(
        continuation,
        format!(
            "relate run gtfs-to-graph {feed} --date {MONDAY} --walk-max-m 100 --time-expanded \
             --max-trips 2 --json --offset 2 -d <store>"
        )
    );
    assert_eq!(phase(&one, "stop-times")["nodesCreated"], 6 + 4);
    let (nodes_one, _) = census(&env, &windowed);
    assert_eq!(nodes_one["StopTime"], 10);
    assert_eq!(
        nodes_one["Trip"], 6,
        "the base graph is whole in every window"
    );

    let mut second = first.clone();
    second.extend(["--offset", "2"]);
    let two = env.run_checked("gtfs-to-graph", &windowed, &second);
    assert_eq!(two["status"], "complete", "{two}");
    assert!(two["nextOffset"].is_null());
    assert_eq!(phase(&two, "stop-times")["nodesCreated"], 4 + 3);
    assert_eq!(dump(&env, &windowed), dump(&env, &full));

    // Windows may be imported in any order.
    let reversed = env.store("reversed");
    create_junctions(&env, &reversed);
    env.run_checked("gtfs-to-graph", &reversed, &second);
    env.run_checked("gtfs-to-graph", &reversed, &first);
    assert_eq!(dump(&env, &reversed), dump(&env, &full));

    // And a second full run creates nothing.
    let again = env.run_checked("gtfs-to-graph", &full, &base);
    assert_eq!(again["nodesCreated"], 0, "{again}");
    assert_eq!(again["relationshipsCreated"], 0, "{again}");
    assert_eq!(again["rowsSent"], summary["rowsSent"]);
}

#[test]
fn an_ungrouped_stop_times_file_imports_the_same_graph() {
    let Some(env) = Env::new() else {
        return;
    };
    env.install("gtfs-to-graph");
    let grouped = write_feed(env.dir.path(), "grouped.zip", STOP_TIMES);
    let ungrouped = write_feed(env.dir.path(), "ungrouped.zip", STOP_TIMES_UNGROUPED);
    let (a, b) = (env.store("grouped"), env.store("ungrouped"));
    let flags = ["--date", MONDAY, "--time-expanded", "--walk-to", ""];
    let run = |feed: &Path, store: &Path| {
        let mut args = vec![feed.to_str().unwrap()];
        args.extend(flags);
        env.run_checked("gtfs-to-graph", store, &args)
    };
    let want = run(&grouped, &a);
    let got = run(&ungrouped, &b);
    assert_eq!(want["details"]["stopTimesSortedOnDisk"], false);
    assert_eq!(got["details"]["stopTimesSortedOnDisk"], true);
    assert!(
        got["warnings"].to_string().contains("not grouped by trip"),
        "{got}"
    );
    assert_eq!(got["nodesCreated"], want["nodesCreated"]);
    assert_eq!(got["relationshipsCreated"], want["relationshipsCreated"]);
    assert_eq!(dump(&env, &b), dump(&env, &a));
    // No WALK phase at all with an empty --walk-to.
    assert!(want["details"].get("walk").is_none());
}

#[test]
fn a_full_store_stops_the_timetable_and_says_so() {
    let Some(env) = Env::new() else {
        return;
    };
    env.install("gtfs-to-graph");
    // A feed big enough to outgrow a small store: 400 trips over 20 stops.
    let dir = env.dir.path().join("big");
    std::fs::create_dir(&dir).unwrap();
    let mut stops = String::from("stop_id,stop_name,stop_lat,stop_lon\n");
    for s in 0..20 {
        stops.push_str(&format!(
            "s{s},Stop {s},{},-122.6\n",
            45.5 + s as f64 * 0.01
        ));
    }
    let mut trips = String::from("route_id,service_id,trip_id\n");
    let mut stop_times =
        String::from("trip_id,arrival_time,departure_time,stop_id,stop_sequence\n");
    for t in 0..400 {
        trips.push_str(&format!("r1,d,trip{t:04}\n"));
        for s in 0..20 {
            let at = 6 * 3600 + t * 120 + s * 90;
            let hms = format!("{:02}:{:02}:{:02}", at / 3600, (at / 60) % 60, at % 60);
            stop_times.push_str(&format!("trip{t:04},{hms},{hms},s{s},{s}\n"));
        }
    }
    for (name, body) in [
        ("stops.txt", stops.as_str()),
        (
            "routes.txt",
            "route_id,route_short_name,route_type\nr1,1,3\n",
        ),
        ("trips.txt", trips.as_str()),
        ("stop_times.txt", stop_times.as_str()),
    ] {
        std::fs::write(dir.join(name), body).unwrap();
    }
    let store = env.store("small");
    let before = env.totals(&store);
    let summary = env.run_json_env(
        "gtfs-to-graph",
        &store,
        &[
            dir.to_str().unwrap(),
            "--time-expanded",
            "--transfer-m",
            "0",
        ],
        &[("RELATE_LOGICAL_GRAPH_SIZE_LIMIT", "2mb")],
    );
    // The run stops cleanly, and what it reports is what is in the store
    // (the old code went on to claim phases it never wrote).
    assert_eq!(summary["status"], "capacity", "{summary}");
    env.assert_summary_matches_store(&store, before, &summary);
    // The base graph went in first, whole.
    assert_eq!(phase(&summary, "stops")["nodesCreated"], 20);
    assert_eq!(phase(&summary, "trips")["nodesCreated"], 400);
    assert_eq!(phase(&summary, "next-stop")["relationshipsCreated"], 19);
    let calls = phase(&summary, "stop-times")["nodesCreated"]
        .as_i64()
        .unwrap();
    assert!(calls > 0 && calls < 8_000, "{summary}");
    assert_eq!(
        env.count(&store, "MATCH (n:StopTime) RETURN count(n) AS c"),
        calls
    );
    assert!(
        summary["message"].as_str().unwrap().contains(&format!(
            "merged {} StopTime ({calls} created",
            phase(&summary, "stop-times")["rowsSent"]
        )),
        "{summary}"
    );
}
