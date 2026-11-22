#![cfg(target_arch = "wasm32")]
//! The bridge end to end, against an in-memory `@relate/relate-wasm`
//! store. Run with `wasm-pack test --node` (see README.md).

use serde_json::{json, Value};
use wasm_bindgen::prelude::*;
use wasm_bindgen_test::*;

#[wasm_bindgen(module = "/js/relate.js")]
extern "C" {
    /// An initialised in-memory `RelateDb` (js/relate.js).
    #[wasm_bindgen(js_name = memoryDb)]
    fn memory_db() -> RelateDb;

    /// `@relate/relate-wasm`'s handle.
    type RelateDb;

    #[wasm_bindgen(method)]
    fn execute(this: &RelateDb, query: &str, params_json: Option<String>) -> String;
}

const BUILDINGS: &[u8] = include_bytes!("../../../fixtures/downtown-buildings.geojson");
const OSM_PBF: &[u8] = include_bytes!("../../../fixtures/osm/contract.osm.pbf");

/// One aggregate query's answer: the first row's `c` column.
fn count(db: &RelateDb, statement: &str) -> f64 {
    let envelope: Value = serde_json::from_str(&db.execute(statement, None)).unwrap();
    assert!(envelope["error"].is_null(), "{envelope}");
    envelope["rows"][0]["c"]
        .as_f64()
        .unwrap_or_else(|| panic!("no count in {envelope}"))
}

/// The stored `GeoImportRun` for a run key.
fn run_record(db: &RelateDb, key: &str) -> Value {
    let envelope: Value = serde_json::from_str(&db.execute(
        "MATCH (r:GeoImportRun {key: $key}) \
         RETURN r.tool AS tool, r.status AS status, r.nodesCreated AS nodesCreated, \
         r.relationshipsCreated AS relationshipsCreated, r.written AS written",
        Some(json!({"key": key}).to_string()),
    ))
    .unwrap();
    assert!(envelope["error"].is_null(), "{envelope}");
    let rows = envelope["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 1, "one GeoImportRun per run: {envelope}");
    rows[0].clone()
}

/// The fixture's feature count, counted in the document itself.
fn building_features() -> f64 {
    let fc: Value = serde_json::from_slice(BUILDINGS).unwrap();
    fc["features"].as_array().unwrap().len() as f64
}

fn import(db: &RelateDb, format: &str, bytes: Vec<u8>, name: &str, opts: Option<String>) -> Value {
    let text = relate_geo_web::import_file(
        db.clone().into(),
        format,
        bytes,
        JsValue::UNDEFINED,
        name,
        opts,
    )
    .unwrap();
    serde_json::from_str(&text).unwrap()
}

/// The GTFS fixture, written as a zip in memory (the gtfs-to-graph
/// package's own tests build theirs the same way): three stops, one
/// route, one trip.
fn gtfs_zip() -> Vec<u8> {
    const STOPS: &str = "stop_id,stop_name,stop_lat,stop_lon\n\
        S1,First & Main,45.5180,-122.6770\n\
        S2,Second & Main,45.5180,-122.6780\n\
        S3,Third & Main,45.5182,-122.6790\n";
    const ROUTES: &str = "route_id,route_short_name,route_long_name,route_type\n\
        R1,1,Blue Line,3\n";
    const TRIPS: &str = "route_id,service_id,trip_id\nR1,WKDY,T1\n";
    const STOP_TIMES: &str = "trip_id,arrival_time,departure_time,stop_id,stop_sequence\n\
        T1,08:00:00,08:00:00,S1,1\n\
        T1,08:02:00,08:02:30,S2,2\n\
        T1,08:10:00,08:10:00,S3,3\n";
    const CALENDAR: &str =
        "service_id,monday,tuesday,wednesday,thursday,friday,saturday,sunday,start_date,end_date\n\
        WKDY,1,1,1,1,1,0,0,20260101,20261231\n";
    let files = [
        ("stops.txt", STOPS),
        ("routes.txt", ROUTES),
        ("trips.txt", TRIPS),
        ("stop_times.txt", STOP_TIMES),
        ("calendar.txt", CALENDAR),
    ];
    let mut zw = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let options = zip::write::SimpleFileOptions::default();
    for (name, content) in files {
        zw.start_file(name, options).unwrap();
        std::io::Write::write_all(&mut zw, content.as_bytes()).unwrap();
    }
    zw.finish().unwrap().into_inner()
}

#[wasm_bindgen_test]
fn inspect_reads_the_upload_without_a_store() {
    let report = relate_geo_web::inspect(
        "geojson",
        BUILDINGS.to_vec(),
        JsValue::UNDEFINED,
        "downtown-buildings.geojson",
        None,
    )
    .unwrap();
    let report: Value = serde_json::from_str(&report).unwrap();
    assert_eq!(report["details"]["format"], "GeoJSON", "{report}");
    assert_eq!(
        report["details"]["features"]["count"].as_f64().unwrap(),
        building_features(),
        "{report}"
    );
}

#[wasm_bindgen_test]
fn a_geojson_import_counts_what_the_store_holds() {
    let db = memory_db();
    let summary = import(
        &db,
        "geojson",
        BUILDINGS.to_vec(),
        "downtown-buildings.geojson",
        None,
    );
    assert_eq!(summary["status"], "complete", "{summary}");
    assert_eq!(summary["tool"], "geo-import");
    let features = building_features();
    assert_eq!(summary["nodesCreated"].as_f64().unwrap(), features);
    assert_eq!(summary["relationshipsCreated"], 0);
    assert_eq!(
        count(&db, "MATCH (n:Feature) RETURN count(n) AS c"),
        features
    );
    let record = run_record(&db, summary["run"].as_str().unwrap());
    assert_eq!(
        record,
        json!({
            "tool": "geo-import",
            "status": "complete",
            "nodesCreated": features as u64,
            "relationshipsCreated": 0,
            "written": features as u64,
        })
    );
}

#[wasm_bindgen_test]
fn an_osm_pbf_import_counts_what_the_store_holds() {
    let db = memory_db();
    let summary = import(&db, "osm", OSM_PBF.to_vec(), "contract.osm.pbf", None);
    assert_eq!(summary["status"], "complete", "{summary}");
    assert_eq!(summary["tool"], "osm-to-graph");
    let junctions = count(&db, "MATCH (j:Junction) RETURN count(j) AS c");
    assert_eq!(summary["nodesCreated"].as_f64().unwrap(), junctions);
    let segments = count(&db, "MATCH ()-[s:SEGMENT]->() RETURN count(s) AS c");
    assert_eq!(summary["relationshipsCreated"].as_f64().unwrap(), segments);
    assert!(segments > 0.0);
    let record = run_record(&db, summary["run"].as_str().unwrap());
    assert_eq!(record["tool"], "osm-to-graph");
    assert_eq!(record["status"], "complete");
    assert_eq!(record["nodesCreated"].as_f64().unwrap(), junctions);
}

#[wasm_bindgen_test]
fn a_gtfs_import_counts_what_the_store_holds() {
    let db = memory_db();
    let summary = import(
        &db,
        "gtfs",
        gtfs_zip(),
        "tiny-feed.zip",
        // No street network in this store: no WALK targets to snap to.
        Some("{\"walk-to\": \"\"}".into()),
    );
    assert_eq!(summary["status"], "complete", "{summary}");
    assert_eq!(summary["tool"], "gtfs-to-graph");
    let nodes = count(&db, "MATCH (s:Stop) RETURN count(s) AS c")
        + count(&db, "MATCH (r:Route) RETURN count(r) AS c")
        + count(&db, "MATCH (t:Trip) RETURN count(t) AS c");
    assert_eq!(summary["nodesCreated"].as_f64().unwrap(), nodes);
    assert_eq!(nodes, 5.0, "3 stops + 1 route + 1 trip: {summary}");
    let rels = count(&db, "MATCH ()-[n:NEXT_STOP]->() RETURN count(n) AS c")
        + count(&db, "MATCH ()-[t:TRANSFER]->() RETURN count(t) AS c")
        + count(&db, "MATCH ()-[p:PART_OF]->() RETURN count(p) AS c");
    assert_eq!(summary["relationshipsCreated"].as_f64().unwrap(), rels);
    let record = run_record(&db, summary["run"].as_str().unwrap());
    assert_eq!(record["tool"], "gtfs-to-graph");
    assert_eq!(record["status"], "complete");
    assert_eq!(record["nodesCreated"].as_f64().unwrap(), nodes);
}

#[wasm_bindgen_test]
fn export_returns_a_parseable_feature_collection_and_csv() {
    let db = memory_db();
    import(
        &db,
        "geojson",
        BUILDINGS.to_vec(),
        "downtown-buildings.geojson",
        None,
    );
    let features = building_features() as usize;

    let geojson =
        relate_geo_web::export_store(db.clone().into(), "{\"label\": \"Feature\"}").unwrap();
    let fc: Value = serde_json::from_str(&geojson).unwrap();
    assert_eq!(fc["type"], "FeatureCollection", "{fc}");
    assert_eq!(fc["features"].as_array().unwrap().len(), features);

    let csv_text =
        relate_geo_web::export_store(db.into(), "{\"label\": \"Feature\", \"format\": \"csv\"}")
            .unwrap();
    let mut reader = csv::Reader::from_reader(csv_text.as_bytes());
    let header = reader.headers().unwrap().clone();
    assert!(header.iter().any(|c| c == "key"), "{header:?}");
    assert!(header.iter().any(|c| c == "geom"), "{header:?}");
    let rows = reader.records().collect::<Result<Vec<_>, _>>().unwrap();
    assert_eq!(rows.len(), features);
}
