//! gtfs-to-graph over a synthetic feed (a zip of CSVs), plus a multimodal
//! traversal against a hand-loaded street grid. Skips without a relate
//! binary.

use e2e::Env;
use std::io::Write;

/// A tiny feed: one route, two trips (one weekday-only, one Saturday-only),
/// four stops near downtown Portland, transfers within walking distance.
fn write_feed(dir: &std::path::Path) -> std::path::PathBuf {
    let path = dir.join("feed.zip");
    let f = std::fs::File::create(&path).unwrap();
    let mut z = zip::ZipWriter::new(f);
    let opts = zip::write::SimpleFileOptions::default();
    let put = |z: &mut zip::ZipWriter<std::fs::File>, name: &str, body: &str| {
        z.start_file(name, opts).unwrap();
        z.write_all(body.as_bytes()).unwrap();
    };
    put(
        &mut z,
        "stops.txt",
        "stop_id,stop_name,stop_lat,stop_lon\n\
        s1,First & Main,45.5180,-122.6780\n\
        s2,Second & Main,45.5190,-122.6770\n\
        s3,Third & Main,45.5200,-122.6760\n\
        s4,Depot,45.5210,-122.6700\n",
    );
    put(
        &mut z,
        "routes.txt",
        "route_id,route_short_name,route_long_name,route_type\n\
        r1,9,Powell,3\n",
    );
    put(
        &mut z,
        "trips.txt",
        "route_id,service_id,trip_id\n\
        r1,wkdy,t1\n\
        r1,wkdy,t2\n\
        r1,sat,t3\n",
    );
    put(
        &mut z,
        "stop_times.txt",
        "trip_id,arrival_time,departure_time,stop_id,stop_sequence\n\
        t1,08:00:00,08:00:00,s1,1\n\
        t1,08:02:00,08:02:00,s2,2\n\
        t1,08:05:00,08:05:00,s3,3\n\
        t2,09:00:00,09:00:00,s3,1\n\
        t2,09:03:00,09:03:00,s2,2\n\
        t2,09:06:00,09:06:00,s1,3\n\
        t3,10:00:00,10:00:00,s1,1\n\
        t3,10:05:00,10:05:00,s4,2\n",
    );
    put(
        &mut z,
        "calendar.txt",
        "service_id,monday,tuesday,wednesday,thursday,friday,saturday,sunday,start_date,end_date\n\
        wkdy,1,1,1,1,1,0,0,20260101,20261231\n\
        sat,0,0,0,0,0,1,0,20260101,20261231\n",
    );
    put(
        &mut z,
        "calendar_dates.txt",
        "service_id,date,exception_type\n",
    );
    z.finish().unwrap();
    path
}

#[test]
fn feed_to_transit_graph() {
    let Some(env) = Env::new() else {
        eprintln!("skipping: no relate binary (set RELATE_BIN)");
        return;
    };
    env.install("gtfs-to-graph");
    let feed = write_feed(env.dir.path());
    let store = env.store("gtfs");
    // 2026-11-09 is a Monday: only the wkdy trips run.
    let out = env.run_ext(
        "gtfs-to-graph",
        &store,
        &[feed.to_str().unwrap(), "--date", "20261109"],
    );
    assert!(out.contains("stops") || out.contains("imported"), "{out}");
    // Two weekday trips × two hops each = 4 NEXT_STOP edges; the Saturday
    // trip is filtered out.
    let rows = env.query(&store, "MATCH ()-[n:NEXT_STOP]->() RETURN count(n) AS c");
    assert_eq!(rows[0]["c"], 4);
    let rows = env.query(
        &store,
        "MATCH (a:Stop)-[n:NEXT_STOP]->(b:Stop) WHERE n.tripKey = 't1' \
         RETURN a.name, b.name, n.seq, n.departsS, n.arrivesS ORDER BY n.seq",
    );
    assert_eq!(rows.as_array().unwrap().len(), 2);
    assert_eq!(rows[0]["a.name"], "First & Main");
    assert_eq!(rows[0]["n.departsS"], 8 * 3600);
    assert_eq!(rows[1]["n.arrivesS"], 8 * 3600 + 5 * 60);
    // s1/s2/s3 are within 200 m chains; the depot (s4) is ~700 m away.
    let rows = env.query(&store, "MATCH ()-[t:TRANSFER]->() RETURN count(t) AS c");
    assert!(rows[0]["c"].as_i64().unwrap() >= 2, "{rows}");
    // A variable-length transit traversal reaches s3 from s1.
    let rows = env.query(
        &store,
        "MATCH (a:Stop {key: 's1'})-[:NEXT_STOP|TRANSFER*1..4]->(b:Stop {key: 's3'}) RETURN count(*) AS c",
    );
    assert!(rows[0]["c"].as_i64().unwrap() > 0);
}
