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

    /// A one-file HTTP server on 127.0.0.1 that honours `Range` requests
    /// (js/relate.js): `{ url, close }`.
    #[wasm_bindgen(js_name = serveBytes)]
    fn serve_bytes(bytes: &[u8]) -> js_sys::Promise;
}

const BUILDINGS: &[u8] = include_bytes!("../../../fixtures/downtown-buildings.geojson");
const OSM_PBF: &[u8] = include_bytes!("../../../fixtures/osm/contract.osm.pbf");
const PARQUET: &[u8] = include_bytes!("../../../fixtures/overture/places/part-00000.parquet");

/// Serve `bytes` on 127.0.0.1: `(url, close)`.
async fn serve(bytes: &'static [u8]) -> (String, JsValue) {
    let server = wasm_bindgen_futures::JsFuture::from(serve_bytes(bytes))
        .await
        .unwrap();
    let url = js_sys::Reflect::get(&server, &"url".into())
        .unwrap()
        .as_string()
        .unwrap();
    (url, server)
}

fn close(server: &JsValue) {
    js_sys::Reflect::get(server, &"close".into())
        .unwrap()
        .dyn_into::<js_sys::Function>()
        .unwrap()
        .call0(server)
        .unwrap();
}

/// The error text of a failed remote import.
async fn error_of<T>(future: impl std::future::Future<Output = Result<T, JsError>>) -> String {
    match future.await {
        Ok(_) => panic!("the remote import succeeded"),
        Err(e) => {
            let v: JsValue = e.into();
            js_sys::Reflect::get(&v, &"message".into())
                .ok()
                .and_then(|m| m.as_string())
                .unwrap_or_else(|| format!("{v:?}"))
        }
    }
}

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

// The remote imports: a real Overture release over range requests, and
// `http(s)://` URLs of GeoParquet and GeoJSON over a local server that
// honours `Range`.

const OVERTURE_BOX: &str = "-122.70,45.50,-122.64,45.54";

#[wasm_bindgen_test]
async fn an_overture_places_import_reads_ranges_not_files() {
    let db = memory_db();
    let text = relate_geo_web::import_overture(
        db.clone().into(),
        "places".into(),
        "latest".into(),
        Some(OVERTURE_BOX.into()),
        None,
        None,
    )
    .await
    .unwrap();
    let summary: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(summary["status"], "complete", "{summary}");
    assert_eq!(summary["tool"], "overture-to-graph");

    // The reader stats are the fetch's: a footer per part file, then the
    // ranges the clip's row groups need — never a whole file (places is
    // tens of gigabytes; the box fetches megabytes).
    let reader = &summary["details"]["reader"];
    let requests = reader["requests"].as_u64().unwrap_or(0);
    let footers = reader["footerRequests"].as_u64().unwrap_or(0);
    let fetched = reader["bytesFetched"].as_u64().unwrap_or(0);
    assert!(footers >= 16, "one footer per part file: {reader}");
    assert!(
        requests > footers,
        "data ranges beyond the footers: {reader}"
    );
    assert!(
        fetched < 200_000_000,
        "the box fetched {fetched} bytes; a part file alone is ~750 MB"
    );
    let groups = reader["rowGroups"].as_u64().unwrap_or(0);
    let read = reader["rowGroupsRead"].as_u64().unwrap_or(0);
    assert!(
        read > 0 && read < groups,
        "{read} of {groups} row groups: {reader}"
    );

    let places = count(&db, "MATCH (p:Place) RETURN count(p) AS c");
    assert!(places > 1000.0, "{summary}");
    assert_eq!(summary["nodesCreated"].as_f64().unwrap(), places);
    let record = run_record(&db, summary["run"].as_str().unwrap());
    assert_eq!(record["tool"], "overture-to-graph");
    assert_eq!(record["status"], "complete");
    assert_eq!(record["nodesCreated"].as_f64().unwrap(), places);
}

#[wasm_bindgen_test]
async fn a_remote_read_without_an_area_is_refused_in_one_sentence() {
    let db = memory_db();
    // The CLI's Overture recipe: `--release needs --bbox`.
    let e = error_of(relate_geo_web::import_overture(
        db.clone().into(),
        "places".into(),
        "latest".into(),
        None,
        None,
        None,
    ))
    .await;
    assert!(e.contains("--bbox"), "{e}");
    // geo-import's rule: a remote read needs a bbox.
    let e = error_of(relate_geo_web::import_url(
        db.into(),
        "https://overturemaps-us-west-2.s3.us-west-2.amazonaws.com/release/\
         2026-11-18.0/theme=places/type=place/part-00000-047b6c4a-e1ce-54ab-895f-\
         b2ed88289785-c000.zstd.parquet",
        None,
    ))
    .await;
    assert!(e.contains("--bbox"), "{e}");
}

#[wasm_bindgen_test]
async fn a_geoparquet_url_import_reads_over_range_requests() {
    let db = memory_db();
    let (url, server) = serve(PARQUET).await;
    let text = relate_geo_web::import_url(
        db.clone().into(),
        &format!("{url}/places.parquet"),
        Some("{\"bbox\": \"-123,45,-122,46\"}".into()),
    )
    .await
    .unwrap();
    close(&server);
    let summary: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(summary["status"], "complete", "{summary}");
    assert_eq!(summary["tool"], "geo-import");
    let reader = &summary["details"]["reader"];
    assert!(
        reader["requests"].as_u64().unwrap_or(0) > 0,
        "the fetch shows in the reader stats: {reader}"
    );
    let features = count(&db, "MATCH (n:Feature) RETURN count(n) AS c");
    assert!(features > 0.0, "{summary}");
    assert_eq!(summary["nodesCreated"].as_f64().unwrap(), features);
}

#[wasm_bindgen_test]
async fn a_geojson_url_import_fetches_the_document() {
    let db = memory_db();
    let (url, server) = serve(BUILDINGS).await;
    let text = relate_geo_web::import_url(
        db.clone().into(),
        &format!("{url}/buildings.geojson"),
        Some("{\"bbox\": \"-123,45,-122,46\"}".into()),
    )
    .await
    .unwrap();
    close(&server);
    let summary: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(summary["status"], "complete", "{summary}");
    let features = building_features();
    assert_eq!(summary["nodesCreated"].as_f64().unwrap(), features);

    // Another format is refused, in one sentence.
    let (url, server) = serve(PARQUET).await;
    let err = error_of(relate_geo_web::import_url(
        db.into(),
        &format!("{url}/fixture.csv"),
        Some("{\"bbox\": \"-123,45,-122,46\"}".into()),
    ))
    .await;
    close(&server);
    assert!(err.contains("remote reads take GeoParquet"), "{err}");
}
