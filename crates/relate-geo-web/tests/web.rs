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
    let text =
        relate_geo_web::import_file(db.into(), format, bytes, JsValue::UNDEFINED, name, opts)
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
fn geopackage_layers_keys_types_and_projection_match_the_cli() {
    let bytes = include_bytes!("../../../fixtures/adversarial/sites.gpkg");
    let layers: Value =
        serde_json::from_str(&relate_geo_web::geo_package_layers(bytes).unwrap()).unwrap();
    assert_eq!(
        layers,
        json!([{"name":"sites","label":"Sites"},{"name":"sites_utm","label":"SitesUtm"}])
    );
    let db = memory_db();
    let report = relate_geo_web::inspect(
        "gpkg",
        bytes.to_vec(),
        JsValue::UNDEFINED,
        "sites.gpkg",
        Some(json!({"layer":"sites_utm"}).to_string()),
    )
    .unwrap();
    let report: Value = serde_json::from_str(&report).unwrap();
    let d = &report["details"];
    assert_eq!(d["format"], "GeoPackage");
    assert_eq!(d["layers"]["all"], json!(["sites", "sites_utm"]));
    assert_eq!(d["layers"]["selected"], "sites_utm");
    assert_eq!(d["crs"]["used"], "EPSG:32610");
    assert_eq!(d["crs"]["reprojected"], true);

    let default = import(&db, "geopackage", bytes.to_vec(), "sites.gpkg", None);
    assert_eq!(default["details"]["layer"], "sites");
    assert_eq!(default["nodesCreated"], 5);
    assert_eq!(
        count(
            &db,
            "MATCH (n:Feature {key: '10', open: true, visitors: 1000}) RETURN count(n) AS c"
        ),
        1.0
    );
    let utm = import(
        &db,
        "gpkg",
        bytes.to_vec(),
        "sites.gpkg",
        Some(json!({"layer":"sites_utm","label":"Utm","key":"code","props":["name"]}).to_string()),
    );
    assert_eq!(utm["details"]["sourceCrs"], "EPSG:32610");
    assert_eq!(utm["nodesCreated"], 5);
    assert_eq!(
        count(&db, "MATCH (a:Feature), (b:Utm) WHERE a.code = b.key AND a.name = b.name AND b.visitors IS NULL AND point.distance(a.loc, b.loc) < 1 RETURN count(b) AS c"),
        5.0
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

    // STAC can reduce the entire collection to one candidate. A large
    // footer may need a second range before the selected column reads.
    // The deterministic index tests also check requests to excluded files.
    let reader = &summary["details"]["reader"];
    let requests = reader["requests"].as_u64().unwrap_or(0);
    let footers = reader["footerRequests"].as_u64().unwrap_or(0);
    let fetched = reader["bytesFetched"].as_u64().unwrap_or(0);
    let files = reader["files"].as_u64().unwrap();
    let files_read = reader["filesRead"].as_u64().unwrap();
    assert!((1..=files).contains(&files_read), "{reader}");
    assert!(footers >= files, "missing candidate footer: {reader}");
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

/// A few blocks of downtown Portland: the size of area a user draws.
const DOWNTOWN_BOX: &str = "-122.685,45.515,-122.675,45.522";

/// One phase of a summary, by name.
fn phase<'a>(summary: &'a Value, name: &str) -> &'a Value {
    summary["phases"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["name"] == name)
        .unwrap_or_else(|| panic!("no phase {name}: {summary}"))
}

/// What one reader of a several-pass import cost, for the test log.
fn cost(reader: &Value) -> String {
    format!(
        "{} requests ({} footers), {:.1} MB fetched ({:.1} MB footers), {} of {} row groups in {} of {} files",
        reader["requests"],
        reader["footerRequests"],
        reader["bytesFetched"].as_f64().unwrap_or(0.0) / 1e6,
        reader["footerBytes"].as_f64().unwrap_or(0.0) / 1e6,
        reader["rowGroupsRead"],
        reader["rowGroups"],
        reader["filesRead"],
        reader["files"],
    )
}

#[wasm_bindgen_test]
async fn an_overture_transportation_import_writes_the_street_network() {
    let db = memory_db();
    let started = js_sys::Date::now();
    let text = relate_geo_web::import_overture(
        db.clone().into(),
        "transportation".into(),
        "latest".into(),
        Some(DOWNTOWN_BOX.into()),
        None,
        None,
    )
    .await
    .unwrap();
    let seconds = (js_sys::Date::now() - started) / 1000.0;
    let summary: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(summary["status"], "complete", "{summary}");
    assert_eq!(summary["tool"], "overture-to-graph");
    let details = &summary["details"];
    assert_eq!(details["theme"], "transportation");
    assert!(
        summary["source"]
            .as_str()
            .unwrap()
            .ends_with("/theme=transportation/type=segment/"),
        "the source is named as the CLI names it: {summary}"
    );

    // Each directory can use all its STAC candidates while still pruning
    // row groups. Connectors use the wider extent of the selected segments.
    for kind in ["segments", "connectors"] {
        let reader = &details["reader"][kind];
        let files = reader["files"].as_u64().unwrap_or(0);
        let files_read = reader["filesRead"].as_u64().unwrap_or(0);
        assert!(
            (1..=files).contains(&files_read),
            "{kind}: {files_read} of {files} part files: {reader}"
        );
        let groups = reader["rowGroups"].as_u64().unwrap_or(0);
        let read = reader["rowGroupsRead"].as_u64().unwrap_or(0);
        assert!(
            read >= 1 && read < groups,
            "{kind}: {read} of {groups} row groups: {reader}"
        );
        assert!(
            reader["footerRequests"].as_u64().unwrap_or(0) >= files,
            "{kind}: missing candidate footer: {reader}"
        );
        assert!(
            reader["requests"].as_u64().unwrap() > reader["footerRequests"].as_u64().unwrap(),
            "{kind}: expected data beyond the footer: {reader}"
        );
    }
    let planned = details["plannedReadBytes"].as_u64().unwrap();
    assert!(
        planned > 0 && planned < 64 * 1024 * 1024,
        "a few blocks plan a few megabytes of row groups, not {planned} bytes"
    );

    // The network the store then holds: junctions that are connectors,
    // and arcs between them that carry their length.
    let junctions = count(&db, "MATCH (j:Junction) RETURN count(j) AS c");
    let connectors = count(&db, "MATCH (j:Connector:Junction) RETURN count(j) AS c");
    let arcs = count(&db, "MATCH ()-[s:SEGMENT]->() RETURN count(s) AS c");
    assert!(junctions > 100.0 && arcs > 200.0, "{summary}");
    assert_eq!(junctions, connectors, "every junction is a connector");
    assert_eq!(
        count(
            &db,
            "MATCH (j:Junction) WHERE j.loc IS NOT NULL AND j.geomType = 'Point' \
             RETURN count(j) AS c"
        ),
        junctions,
        "a junction is a point of the convention"
    );
    assert_eq!(
        count(
            &db,
            "MATCH (:Junction)-[s:SEGMENT]->(:Junction) WHERE s.lengthM > 0 \
             AND s.geom STARTS WITH 'LINESTRING' AND s.sourceKey IS NOT NULL \
             RETURN count(s) AS c"
        ),
        arcs,
        "every arc joins two junctions and has a length and a line"
    );

    // One relationship per direction of travel: an arc is the forward or
    // the reverse of one piece of one segment, no key twice; a two-way
    // street has both, each the other's ends swapped, and a one-way
    // street does not get a drivable arc against its direction.
    assert_eq!(
        count(
            &db,
            "MATCH ()-[s:SEGMENT]->() WHERE s.key ENDS WITH '/f' OR s.key ENDS WITH '/r' \
             RETURN count(DISTINCT s.key) AS c"
        ),
        arcs
    );
    let forward = count(
        &db,
        "MATCH ()-[s:SEGMENT]->() WHERE s.key ENDS WITH '/f' RETURN count(s) AS c",
    );
    let reverse = count(
        &db,
        "MATCH ()-[s:SEGMENT]->() WHERE s.key ENDS WITH '/r' RETURN count(s) AS c",
    );
    assert!(forward > 0.0 && reverse > 0.0, "{forward} + {reverse}");
    assert_eq!(forward + reverse, arcs);
    let paired = count(
        &db,
        "MATCH (a:Junction)-[f:SEGMENT]->(b:Junction), (b)-[r:SEGMENT]->(a) \
         WHERE f.key ENDS WITH '/f' AND r.key ENDS WITH '/r' \
         AND f.sourceKey = r.sourceKey AND f.lengthM = r.lengthM \
         RETURN count(DISTINCT r.key) AS c",
    );
    // (All of them in the release this was written against; a street
    // open one way only to walkers against its digitised direction
    // would be a reverse arc without a forward one.)
    assert!(
        paired > 0.0 && paired >= reverse * 0.9 && paired <= reverse,
        "{paired} of {reverse} reverse arcs run back along their forward arc"
    );
    assert_eq!(
        count(
            &db,
            "MATCH ()-[s:SEGMENT {oneway: true}]->() WHERE s.key ENDS WITH '/r' AND s.car = true \
             RETURN count(s) AS c"
        ),
        0.0,
        "nobody drives a one-way street backwards"
    );

    // The summary's counts are the store's.
    assert_eq!(
        phase(&summary, "junctions")["nodesCreated"]
            .as_f64()
            .unwrap(),
        junctions
    );
    assert_eq!(
        phase(&summary, "segments")["relationshipsCreated"]
            .as_f64()
            .unwrap(),
        arcs
    );
    assert_eq!(summary["nodesCreated"].as_f64().unwrap(), junctions);
    assert_eq!(summary["relationshipsCreated"].as_f64().unwrap(), arcs);
    let record = run_record(&db, summary["run"].as_str().unwrap());
    assert_eq!(record["tool"], "overture-to-graph");
    assert_eq!(record["status"], "complete");
    assert_eq!(record["nodesCreated"].as_f64().unwrap(), junctions);
    assert_eq!(record["relationshipsCreated"].as_f64().unwrap(), arcs);

    console_log!(
        "transportation {DOWNTOWN_BOX}: {junctions} junctions, {arcs} arcs from {} segments in \
         {seconds:.1} s; {planned} data bytes planned; segments: {}; connectors: {}",
        details["segmentsWritten"],
        cost(&details["reader"]["segments"]),
        cost(&details["reader"]["connectors"]),
    );

    // The network routes: the package the bridge already runs finds a
    // way between two of its junctions.
    let reachable = count(
        &db,
        "MATCH (a:Junction)-[:SEGMENT {foot: true}]->(b:Junction) RETURN count(DISTINCT a) AS c",
    );
    assert!(reachable > 100.0, "{reachable} junctions to walk from");
}

#[wasm_bindgen_test]
async fn an_overture_divisions_import_writes_the_hierarchy() {
    let db = memory_db();
    let started = js_sys::Date::now();
    let text = relate_geo_web::import_overture(
        db.clone().into(),
        "divisions".into(),
        "latest".into(),
        Some(DOWNTOWN_BOX.into()),
        None,
        None,
    )
    .await
    .unwrap();
    let seconds = (js_sys::Date::now() - started) / 1000.0;
    let summary: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(summary["status"], "complete", "{summary}");
    assert_eq!(summary["tool"], "overture-to-graph");
    let details = &summary["details"];
    assert_eq!(details["theme"], "divisions");
    for kind in ["areas", "divisions"] {
        let reader = &details["reader"][kind];
        let groups = reader["rowGroups"].as_u64().unwrap_or(0);
        let read = reader["rowGroupsRead"].as_u64().unwrap_or(0);
        assert!(
            read >= 1 && read < groups,
            "{kind}: {read} of {groups} row groups: {reader}"
        );
    }

    // Divisions with polygons (the areas over the box: the city, its
    // county, its state, its country), and the chain up to the country.
    let divisions = count(&db, "MATCH (d:Division) RETURN count(d) AS c");
    let polygons = count(
        &db,
        "MATCH (d:Division) WHERE d.geomType IN ['Polygon', 'MultiPolygon'] \
         RETURN count(d) AS c",
    );
    let part_of = count(
        &db,
        "MATCH (:Division)-[r:PART_OF]->(:Division) RETURN count(r) AS c",
    );
    assert!(
        divisions >= 4.0 && polygons >= 3.0 && part_of >= 3.0,
        "{summary}"
    );
    assert_eq!(
        count(
            &db,
            "MATCH (d:Division {name: 'Portland'})-[:PART_OF*1..6]->(c:Division {subtype: 'country'}) \
             RETURN count(DISTINCT c) AS c"
        ),
        1.0,
        "Portland hangs from its country: {summary}"
    );
    assert!(
        count(
            &db,
            "MATCH (d:Division)-[:PART_OF]->(:Division)-[:PART_OF]->(:Division) \
             RETURN count(DISTINCT d) AS c"
        ) >= 1.0,
        "a chain, not a star"
    );

    // The summary's counts are the store's.
    assert_eq!(summary["nodesCreated"].as_f64().unwrap(), divisions);
    assert_eq!(summary["relationshipsCreated"].as_f64().unwrap(), part_of);
    assert_eq!(
        phase(&summary, "part-of")["relationshipsCreated"]
            .as_f64()
            .unwrap(),
        part_of
    );
    let record = run_record(&db, summary["run"].as_str().unwrap());
    assert_eq!(record["status"], "complete");
    assert_eq!(record["nodesCreated"].as_f64().unwrap(), divisions);
    assert_eq!(record["relationshipsCreated"].as_f64().unwrap(), part_of);

    let largest = count(&db, "MATCH (d:Division) RETURN max(size(d.geom)) AS c");
    console_log!(
        "divisions {DOWNTOWN_BOX}: {divisions} divisions ({polygons} with a polygon, the largest \
         {largest} bytes of WKT), {part_of} PART_OF in {seconds:.1} s; {} data bytes planned; {} \
         skipped; areas: {}; divisions: {}",
        details["plannedReadBytes"],
        summary["skipped"],
        cost(&details["reader"]["areas"]),
        cost(&details["reader"]["divisions"]),
    );
}

#[wasm_bindgen_test]
async fn an_area_too_large_for_a_tab_is_refused_before_its_rows_are_fetched() {
    let db = memory_db();
    // The planet: the first part file's row groups alone pass the bound,
    // so the read stops on its first few footers.
    let e = error_of(relate_geo_web::import_overture(
        db.clone().into(),
        "transportation".into(),
        "latest".into(),
        Some("-180,-85,180,85".into()),
        None,
        None,
    ))
    .await;
    assert!(
        e.contains("too large for a browser import of --theme transportation"),
        "{e}"
    );
    assert!(e.contains("more than 192 MiB of row groups"), "{e}");
    assert!(e.contains("draw a smaller area"), "{e}");
    assert!(!e.contains(". "), "one sentence: {e}");
    assert_eq!(
        count_all(&db),
        (0.0, 0.0),
        "nothing was written, and no run was started"
    );

    // And like the feature themes, the several-pass ones need an area.
    for theme in ["transportation", "divisions"] {
        let e = error_of(relate_geo_web::import_overture(
            db.clone().into(),
            theme.into(),
            "latest".into(),
            None,
            None,
            None,
        ))
        .await;
        assert!(e.contains("--release needs --bbox"), "{theme}: {e}");
    }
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
        &format!("{url}/fixture.unsupported"),
        Some("{\"bbox\": \"-123,45,-122,46\"}".into()),
    ))
    .await;
    close(&server);
    assert!(err.contains("remote reads take GeoParquet"), "{err}");
}

const ZONING: &[u8] = include_bytes!("../../../fixtures/downtown-zoning.geojson");

/// A bridge call's JSON answer.
fn answer(text: Result<String, JsError>) -> Value {
    match text {
        Ok(t) => serde_json::from_str(&t).unwrap(),
        Err(e) => {
            let v: JsValue = e.into();
            panic!("{:?}", js_sys::Reflect::get(&v, &"message".into()))
        }
    }
}

/// The contract network's Main Street / Oak Avenue junction (node 3 of
/// fixtures/osm/README.md), as an `--origin`.
const NODE_3: &str = "-122.678,45.521";

#[wasm_bindgen_test]
fn enrich_writes_the_relationships_the_store_then_holds() {
    let db = memory_db();
    for (bytes, name, label) in [
        (BUILDINGS, "downtown-buildings.geojson", "Building"),
        (ZONING, "downtown-zoning.geojson", "Zone"),
    ] {
        let opts = json!({"label": label}).to_string();
        let summary = import(&db, "geojson", bytes.to_vec(), name, Some(opts));
        assert_eq!(summary["status"], "complete", "{summary}");
    }

    // A dry run counts the pairs and writes nothing, run record included.
    let dry = answer(relate_geo_web::enrich(
        db.clone().into(),
        r#"{"from": "Building", "to": "Zone", "predicate": "within", "dry-run": true}"#,
    ));
    assert_eq!(dry["status"], "dry-run", "{dry}");
    assert_eq!(dry["recorded"], false, "{dry}");
    assert_eq!(
        count(&db, "MATCH (:Building)-[r]->(:Zone) RETURN count(r) AS c"),
        0.0
    );

    let summary = answer(relate_geo_web::enrich(
        db.clone().into(),
        r#"{"from": "Building", "to": "Zone", "predicate": "within"}"#,
    ));
    assert_eq!(summary["status"], "complete", "{summary}");
    assert_eq!(summary["tool"], "geo-enrich");
    let rels = count(&db, "MATCH (:Building)-[r]->(:Zone) RETURN count(r) AS c");
    assert!(rels > 0.0, "{summary}");
    assert_eq!(summary["relationshipsCreated"].as_f64().unwrap(), rels);
    let record = run_record(&db, summary["run"].as_str().unwrap());
    assert_eq!(record["tool"], "geo-enrich");
    assert_eq!(record["status"], "complete");
    assert_eq!(record["relationshipsCreated"].as_f64().unwrap(), rels);

    // A second run merges on the same keys: nothing new.
    let again = answer(relate_geo_web::enrich(
        db.clone().into(),
        r#"{"from": "Building", "to": "Zone", "predicate": "within"}"#,
    ));
    assert_eq!(again["relationshipsCreated"], 0, "{again}");
}

#[wasm_bindgen_test]
fn an_isochrone_comes_back_in_memory_and_then_lands_in_the_store() {
    let db = memory_db();
    import(&db, "osm", OSM_PBF.to_vec(), "contract.osm.pbf", None);

    // `no-write`: the bands come back as GeoJSON and the store is untouched.
    let opts = json!({
        "mode": "isochrone", "origin": NODE_3, "bands": ["150", "300"], "no-write": true,
    });
    let dry = answer(relate_geo_web::route(
        db.clone().into(),
        &opts.to_string(),
        None,
    ));
    assert_eq!(dry["status"], "dry-run", "{dry}");
    assert_eq!(dry["recorded"], false, "{dry}");
    assert_eq!(dry["out"]["type"], "FeatureCollection", "{dry}");
    let bands = dry["out"]["features"].as_array().unwrap();
    assert_eq!(bands.len(), 2, "one feature per band: {dry}");
    assert_eq!(bands[0]["geometry"]["type"], "Polygon", "{dry}");
    assert_eq!(count(&db, "MATCH (i:Isochrone) RETURN count(i) AS c"), 0.0);
    assert_eq!(
        count(
            &db,
            "MATCH (r:GeoImportRun {tool: 'geo-route'}) RETURN count(r) AS c"
        ),
        0.0
    );

    // Written: the bands are nodes, every reached junction points at one.
    let opts = json!({
        "mode": "isochrone", "origin": NODE_3, "bands": ["150", "300"], "reachable": true,
    });
    let stored = answer(relate_geo_web::route(
        db.clone().into(),
        &opts.to_string(),
        None,
    ));
    assert_eq!(stored["status"], "complete", "{stored}");
    assert_eq!(stored["tool"], "geo-route");
    assert!(
        stored.get("out").is_none(),
        "no --out was asked for: {stored}"
    );
    assert_eq!(count(&db, "MATCH (i:Isochrone) RETURN count(i) AS c"), 2.0);
    let reached = count(
        &db,
        "MATCH (:Junction)-[r:REACHABLE]->(:Isochrone) RETURN count(r) AS c",
    );
    assert!(reached > 0.0, "{stored}");
    let record = run_record(&db, stored["run"].as_str().unwrap());
    assert_eq!(record["tool"], "geo-route");
    assert_eq!(record["status"], "complete");
}

#[wasm_bindgen_test]
fn route_pairs_are_read_from_text() {
    let db = memory_db();
    import(&db, "osm", OSM_PBF.to_vec(), "contract.osm.pbf", None);
    // Main Street end to end: node 1 to node 5.
    let pairs = "fromLon,fromLat,toLon,toLat\n-122.680,45.521,-122.676,45.521\n";
    let summary = answer(relate_geo_web::route(
        db.clone().into(),
        r#"{"mode": "pairs", "steps": true}"#,
        Some(pairs.into()),
    ));
    assert_eq!(summary["status"], "complete", "{summary}");
    assert_eq!(
        count(&db, "MATCH (p:RoutePath) RETURN count(p) AS c"),
        1.0,
        "{summary}"
    );
    assert!(
        count(
            &db,
            "MATCH (:RoutePath)-[s:ROUTE_STEP]->(:Junction) RETURN count(s) AS c"
        ) >= 2.0
    );

    // Pairs mode without the text is refused by name.
    let err = relate_geo_web::route(db.into(), r#"{"mode": "pairs"}"#, None).err();
    assert!(err.is_some(), "pairs mode needs its pairs");
}

#[wasm_bindgen_test]
fn describe_reports_labels_relationships_and_runs() {
    let db = memory_db();
    import(&db, "osm", OSM_PBF.to_vec(), "contract.osm.pbf", None);
    let report = answer(relate_geo_web::describe(db.clone().into(), ""));
    assert_eq!(report["tool"], "geo-describe", "{report}");
    assert_eq!(
        report["recorded"], false,
        "describe stores no run: {report}"
    );
    let labels = report["details"]["labels"].as_array().unwrap();
    let junction = labels
        .iter()
        .find(|l| l["label"] == "Junction")
        .unwrap_or_else(|| panic!("no Junction label in {report}"));
    assert_eq!(
        junction["nodes"].as_f64().unwrap(),
        count(&db, "MATCH (j:Junction) RETURN count(j) AS c")
    );
    assert_eq!(junction["followsConvention"], true, "{report}");
    let rels = report["details"]["relationships"].as_array().unwrap();
    assert!(rels.iter().any(|r| r["type"] == "SEGMENT"), "{report}");
    assert_eq!(
        report["details"]["runs"].as_array().unwrap().len(),
        1,
        "the osm-to-graph run: {report}"
    );
}

#[wasm_bindgen_test]
fn the_router_answers_from_memory_and_writes_nothing() {
    let db = memory_db();
    import(&db, "osm", OSM_PBF.to_vec(), "contract.osm.pbf", None);
    let before = count(&db, "MATCH (n) RETURN count(n) AS c");

    let router = match relate_geo_web::Router::load(
        db.clone().into(),
        r#"{"profile": "walk", "weight": "distance"}"#,
    ) {
        Ok(router) => router,
        Err(e) => {
            let v: JsValue = e.into();
            panic!("{:?}", js_sys::Reflect::get(&v, &"message".into()))
        }
    };
    let info: Value = serde_json::from_str(&router.describe()).unwrap();
    assert_eq!(
        info["nodes"].as_f64().unwrap(),
        count(&db, "MATCH (j:Junction) RETURN count(j) AS c"),
        "{info}"
    );
    assert_eq!(info["unit"], "m", "{info}");

    // Bands come back ascending whatever order they were asked in, with
    // the search behind them as [lon, lat, cost] triples.
    let iso = answer(router.isochrone(-122.678, 45.521, vec![300.0, 150.0]));
    let bands = iso["bands"]["features"].as_array().unwrap();
    assert_eq!(bands.len(), 2, "{iso}");
    assert_eq!(bands[0]["properties"]["band"], 150.0, "{iso}");
    assert_eq!(bands[1]["properties"]["band"], 300.0, "{iso}");
    assert_eq!(bands[0]["geometry"]["type"], "Polygon");
    let reached = iso["reached"].as_array().unwrap();
    assert!(!reached.is_empty() && reached.len() % 3 == 0, "{iso}");
    assert!(
        reached.chunks(3).all(|t| t[2].as_f64().unwrap() <= 300.0),
        "every reached junction is inside the widest band: {iso}"
    );
    assert!(iso["origin"]["key"].is_string(), "{iso}");

    // Main Street end to end.
    let path = answer(router.path(-122.680, 45.521, -122.676, 45.521));
    assert_eq!(path["geometry"]["type"], "LineString", "{path}");
    assert!(path["properties"]["cost"].as_f64().unwrap() > 0.0, "{path}");
    assert!(path["properties"]["junctions"].as_f64().unwrap() >= 2.0);

    // A point nowhere near the network is refused by name.
    assert!(router.isochrone(0.0, 0.0, vec![300.0]).is_err());

    // Nothing was written: no result nodes, no run record.
    assert_eq!(count(&db, "MATCH (n) RETURN count(n) AS c"), before);
    assert_eq!(
        count(
            &db,
            "MATCH (r:GeoImportRun {tool: 'geo-route'}) RETURN count(r) AS c"
        ),
        0.0
    );
}

const ROOMS: &[u8] = include_bytes!("../../../fixtures/warehouse/rooms.geojson");
const WAYPOINTS: &[u8] = include_bytes!("../../../fixtures/warehouse/waypoints.geojson");
const LANES: &str = include_str!("../../../fixtures/warehouse/lanes.csv");

/// The warehouse fixture in a store: rooms and waypoints through the
/// bridge's `geo-import --frame`, the lanes with plain Cypher.
fn warehouse(db: &RelateDb) {
    for (bytes, name, label) in [
        (ROOMS, "rooms.geojson", "Room"),
        (WAYPOINTS, "waypoints.geojson", "Waypoint"),
    ] {
        let opts = json!({"label": label, "frame": "warehouse", "floor": "0"}).to_string();
        let summary = import(db, "geojson", bytes.to_vec(), name, Some(opts));
        assert_eq!(summary["status"], "complete", "{summary}");
        assert_eq!(summary["details"]["frame"], "warehouse", "{summary}");
    }
    let rows: Vec<Value> = LANES
        .lines()
        .skip(1)
        .map(|line| {
            let p: Vec<&str> = line.split(',').collect();
            json!({"a": p[0], "b": p[1], "m": p[2].parse::<f64>().unwrap()})
        })
        .collect();
    let envelope: Value = serde_json::from_str(&db.execute(
        "UNWIND $rows AS l MATCH (a:Waypoint {key: l.a}), (b:Waypoint {key: l.b}) \
         CREATE (a)-[:LANE {key: l.a + '>' + l.b, lengthM: l.m}]->(b)",
        Some(json!({"rows": rows}).to_string()),
    ))
    .unwrap();
    assert!(envelope["error"].is_null(), "{envelope}");
}

#[wasm_bindgen_test]
fn a_local_frame_imports_and_routes_in_metres_in_the_browser() {
    let db = memory_db();
    warehouse(&db);

    // A Cartesian point and planar measures, not a patch of the globe.
    let hall: Value = serde_json::from_str(&db.execute(
        "MATCH (r:Room {key: 'hall'}) RETURN r.loc.x AS x, r.areaM2 AS area, r.frame AS frame",
        None,
    ))
    .unwrap();
    assert_eq!(
        hall["rows"][0],
        json!({"x": 28.0, "area": 2016.0, "frame": "warehouse"})
    );

    // The in-memory router reads the frame and answers in metres.
    let router = match relate_geo_web::Router::load(
        db.clone().into(),
        r#"{"node-label": "Waypoint", "edge-type": "LANE"}"#,
    ) {
        Ok(router) => router,
        Err(e) => {
            let v: JsValue = e.into();
            panic!("{:?}", js_sys::Reflect::get(&v, &"message".into()))
        }
    };
    let path = answer(router.path(8.0, -4.0, 48.0, 44.0));
    assert_eq!(path["properties"]["cost"].as_f64(), Some(88.0), "{path}");
    assert_eq!(path["properties"]["lengthM"].as_f64(), Some(88.0), "{path}");
    let reach = answer(router.isochrone(8.0, -3.0, vec![12.0]));
    assert!(
        (reach["origin"]["snapM"].as_f64().unwrap() - 1.0).abs() < 1e-9,
        "{reach}"
    );

    // And a stored route names the frame it is in.
    let stored = answer(relate_geo_web::route(
        db.clone().into(),
        r#"{"mode": "pairs", "node-label": "Waypoint", "edge-type": "LANE",
            "weight": "time", "speed-mps": "0.5"}"#,
        Some("fromKey,toKey\ndock1,cold-in\n".into()),
    ));
    assert_eq!(stored["details"]["frame"], "warehouse", "{stored}");
    let route: Value = serde_json::from_str(&db.execute(
        "MATCH (p:RoutePath) RETURN p.cost AS cost, p.unit AS unit, p.frame AS frame",
        None,
    ))
    .unwrap();
    assert_eq!(
        route["rows"][0],
        json!({"cost": 176.0, "unit": "s", "frame": "warehouse"})
    );

    // The description lists the frame.
    let report = answer(relate_geo_web::describe(db.into(), ""));
    assert_eq!(
        report["details"]["frames"][0]["key"], "warehouse",
        "{report}"
    );
}

/// A refusal's text.
fn message(e: JsError) -> String {
    let v: JsValue = e.into();
    js_sys::Reflect::get(&v, &"message".into())
        .ok()
        .and_then(|m| m.as_string())
        .unwrap_or_default()
}

#[wasm_bindgen_test]
fn a_local_frame_is_enriched_exported_and_inspected_in_the_browser() {
    let db = memory_db();
    warehouse(&db);

    // The join is on the floor's metres: every waypoint inside the hall's
    // 56 m by 36 m is WITHIN it.
    let within = answer(relate_geo_web::enrich(
        db.clone().into(),
        r#"{"from": "Waypoint", "to": "Room", "predicate": "within"}"#,
    ));
    assert_eq!(within["details"]["frame"], "warehouse", "{within}");
    let expected = count(
        &db,
        "MATCH (w:Waypoint) WHERE w.loc.x > 0 AND w.loc.x < 56 AND w.loc.y > 0 AND w.loc.y < 36 \
         RETURN count(w) AS c",
    );
    assert!(expected > 0.0);
    assert_eq!(
        count(
            &db,
            "MATCH (:Waypoint)-[r:WITHIN]->(:Room {key: 'hall'}) RETURN count(r) AS c"
        ),
        expected
    );

    // GeoJSON is longitude and latitude; an unplaced frame has none.
    let refusal = message(
        relate_geo_web::export_store(db.clone().into(), r#"{"label": "Room"}"#).unwrap_err(),
    );
    assert!(
        refusal.contains("has no origin and bearing on record"),
        "{refusal}"
    );
    // CSV keeps the frame's metres.
    let csv_text =
        relate_geo_web::export_store(db.clone().into(), r#"{"label": "Room", "format": "csv"}"#)
            .unwrap();
    assert!(
        csv_text.contains("POLYGON((0 0,56 0,56 36,0 36,0 0))"),
        "{csv_text}"
    );

    // Placed on the globe, the same label converts on the way out.
    let opts = json!({
        "label": "Room", "frame": "warehouse", "floor": "0",
        "frame-origin": "-122.6794,45.5189", "frame-bearing": "0",
    })
    .to_string();
    import(&db, "geojson", ROOMS.to_vec(), "rooms.geojson", Some(opts));
    let geojson = relate_geo_web::export_store(db.into(), r#"{"label": "Room"}"#).unwrap();
    let fc: Value = serde_json::from_str(&geojson).unwrap();
    let corner = &fc["features"][0]["geometry"]["coordinates"][0][0];
    let (lon, lat) = (corner[0].as_f64().unwrap(), corner[1].as_f64().unwrap());
    assert!(
        (lon + 122.679).abs() < 0.01 && (lat - 45.519).abs() < 0.01,
        "{corner}"
    );

    // The inspection of a floor plan says metres when told the frame.
    let report: Value = serde_json::from_str(
        &relate_geo_web::inspect(
            "geojson",
            ROOMS.to_vec(),
            JsValue::UNDEFINED,
            "rooms.geojson",
            Some(r#"{"frame": "warehouse"}"#.into()),
        )
        .unwrap(),
    )
    .unwrap();
    assert_eq!(report["details"]["crs"]["source"], "frame", "{report}");
    assert!(
        report["details"]["suggestedCommand"]
            .as_str()
            .unwrap()
            .contains("--frame warehouse"),
        "{report}"
    );
}

#[wasm_bindgen_test]
fn the_router_answers_what_if_a_street_is_closed_and_shows_its_search() {
    let db = memory_db();
    warehouse(&db);
    let mut router = relate_geo_web::Router::load(
        db.clone().into(),
        r#"{"node-label": "Waypoint", "edge-type": "LANE"}"#,
    )
    .unwrap_or_else(|e| panic!("{}", message(e)));

    // The search behind a path: what it expanded, in order, the origin first.
    let path = answer(router.path(8.0, -4.0, 48.0, 44.0));
    let p = &path["properties"];
    assert_eq!(p["cost"].as_f64(), Some(88.0), "{path}");
    let explored = p["explored"].as_array().unwrap();
    let count = p["exploredCount"].as_u64().unwrap() as usize;
    assert_eq!(explored.len(), count * 2, "{path}");
    assert!(count >= 2 && count <= 59, "{count} of 59 junctions");
    assert_eq!(
        (explored[0].as_f64(), explored[1].as_f64()),
        (Some(8.0), Some(-4.0)),
        "the origin is expanded first"
    );
    assert_eq!(p["search"], "astar");
    assert_eq!(p["networkJunctions"], 59);

    // Close the lane inside the cold room's door: nothing is written, the
    // waypoint beyond it is cut off, and a route to it now ends at the
    // door (a position snaps to the main network, as in `geo-route`).
    let before = count_all(&db);
    let state = answer(router.close(48.0, 39.0));
    assert_eq!(state["closed"].as_array().unwrap().len(), 1, "{state}");
    assert!(state["cutOff"].as_u64().unwrap() >= 1, "{state}");
    assert_eq!(
        state["cutOffAt"].as_array().unwrap().len() as u64,
        state["cutOff"].as_u64().unwrap() * 2
    );
    assert!(
        state["components"].as_u64().unwrap() > state["componentsBefore"].as_u64().unwrap(),
        "{state}"
    );
    assert_eq!(
        state["cutOffAt"],
        json!([48.0, 44.0]),
        "the waypoint inside the cold room: {state}"
    );
    let blocked = answer(router.path(8.0, -4.0, 48.0, 44.0));
    assert_eq!(blocked["properties"]["toKey"], "cold-door", "{blocked}");
    assert_eq!(blocked["properties"]["cost"].as_f64(), Some(82.0));
    assert_eq!(count_all(&db), before, "a what-if writes nothing");

    // Reopened, the way in is back.
    let state: Value = serde_json::from_str(&router.reopen()).unwrap();
    assert_eq!(state["cutOff"], 0, "{state}");
    assert_eq!(state["closed"].as_array().unwrap().len(), 0);
    let again = answer(router.path(8.0, -4.0, 48.0, 44.0));
    assert_eq!(again["properties"]["cost"].as_f64(), Some(88.0));
}

/// Every node and relationship in the store.
fn count_all(db: &RelateDb) -> (f64, f64) {
    (
        count(db, "MATCH (n) RETURN count(n) AS c"),
        count(db, "MATCH ()-[r]->() RETURN count(r) AS c"),
    )
}

fn uploads(files: &[(&str, &[u8])]) -> JsValue {
    let list = js_sys::Array::new();
    for (path, bytes) in files {
        let item = js_sys::Array::new();
        item.push(&JsValue::from_str(path));
        item.push(&js_sys::Uint8Array::from(*bytes));
        list.push(&item);
    }
    list.into()
}

#[wasm_bindgen_test]
fn browser_source_directory_windows_and_sorts_once_across_files() {
    let files = uploads(&[
        ("b.geojson", ZONING),
        ("a.geojson", BUILDINGS),
        ("not-selected.parquet", PARQUET),
    ]);
    let report = answer(relate_geo_web::inspect_files(
        files.clone(),
        "*.geojson",
        None,
    ));
    assert_eq!(report["details"]["features"]["count"], 6);
    let db = memory_db();
    let result = answer(relate_geo_web::import_files(
        db.clone().into(),
        files.clone(),
        "*.geojson",
        Some(json!({"offset":3, "limit":2}).to_string()),
    ));
    assert_eq!(result["nodesCreated"], 2);
    assert_eq!(result["nextOffset"], 5);
    assert_eq!(
        count(
            &db,
            "MATCH (n:Feature) WHERE n.zone IS NOT NULL RETURN count(n) AS c"
        ),
        1.0
    );
    assert_eq!(
        count(&db, "MATCH (r:GeoImportRun) RETURN count(r) AS c"),
        1.0
    );
    assert!(relate_geo_web::inspect_files(files, "mixed", None).is_err());
}

#[wasm_bindgen_test]
fn browser_source_gtfs_tables_and_zip_are_interchangeable() {
    use std::io::Read;
    let feed = gtfs_zip();
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(&feed)).unwrap();
    let tables: Vec<_> = (0..archive.len())
        .map(|i| {
            let mut table = archive.by_index(i).unwrap();
            let mut bytes = Vec::new();
            table.read_to_end(&mut bytes).unwrap();
            (format!("tiny/{}", table.name()), bytes)
        })
        .collect();
    let files = uploads(
        &tables
            .iter()
            .map(|(n, b)| (n.as_str(), b.as_slice()))
            .collect::<Vec<_>>(),
    );
    let report = answer(relate_geo_web::inspect_gtfs_files(files.clone()));
    assert_eq!(report["stops"], 3);
    let options = Some(json!({"walk-to":"", "time-expanded":true, "date":"20260112"}).to_string());
    let db = memory_db();
    let first = answer(relate_geo_web::import_gtfs_files(
        db.clone().into(),
        files,
        "tiny",
        options.clone(),
    ));
    assert_eq!(first["status"], "complete", "{first}");
    let again = import(&db, "gtfs", feed, "tiny.zip", options);
    assert_eq!(again["nodesCreated"], 0);
    assert_eq!(again["relationshipsCreated"], 0);
    assert_eq!(count(&db, "MATCH (n:StopTime) RETURN count(n) AS c"), 3.0);
}

const SEGMENTS: &[u8] =
    include_bytes!("../../../fixtures/overture/transportation/type=segment/part-00000.parquet");
const CONNECTORS: &[u8] =
    include_bytes!("../../../fixtures/overture/transportation/type=connector/part-00000.parquet");
const DIVISIONS: &[u8] =
    include_bytes!("../../../fixtures/overture/divisions/type=division/part-00000.parquet");
const AREAS: &[u8] =
    include_bytes!("../../../fixtures/overture/divisions/type=division_area/part-00000.parquet");

#[wasm_bindgen_test]
fn browser_source_overture_uploads_build_all_four_themes() {
    let db = memory_db();
    let files = uploads(&[
        (
            "theme=places/type=place/1.parquet",
            include_bytes!("../../../fixtures/overture/places/part-00001.parquet"),
        ),
        ("theme=places/type=place/0.parquet", PARQUET),
        (
            "theme=buildings/type=building/0.parquet",
            include_bytes!("../../../fixtures/overture/buildings.parquet"),
        ),
        ("theme=transportation/type=segment/0.parquet", SEGMENTS),
        ("theme=transportation/type=connector/0.parquet", CONNECTORS),
        ("theme=divisions/type=division/0.parquet", DIVISIONS),
        ("theme=divisions/type=division_area/0.parquet", AREAS),
    ]);
    for theme in ["places", "buildings", "transportation", "divisions"] {
        let summary = answer(relate_geo_web::import_overture_files(
            db.clone().into(),
            files.clone(),
            &json!({"theme":theme}).to_string(),
        ));
        assert_eq!(summary["status"], "complete", "{summary}");
        assert_eq!(summary["details"]["theme"], theme);
        assert_eq!(summary["tool"], "overture-to-graph");
    }
    for (query, n) in [
        ("MATCH (a:Place) RETURN count(a) AS c", 10.0),
        ("MATCH (a:Building) RETURN count(a) AS c", 6.0),
        ("MATCH (a:Junction:Connector) RETURN count(a) AS c", 9.0),
        ("MATCH ()-[s:SEGMENT]->() RETURN count(s) AS c", 20.0),
        ("MATCH (d:Division) RETURN count(d) AS c", 7.0),
        (
            "MATCH (:Division)-[p:PART_OF]->(:Division) RETURN count(p) AS c",
            6.0,
        ),
        ("MATCH (a:GeoImportRun) RETURN count(a) AS c", 4.0),
    ] {
        assert_eq!(count(&db, query), n, "{query}");
    }
}

#[wasm_bindgen_test]
fn browser_source_overture_accepts_explicit_network_names_and_flat_divisions() {
    let db = memory_db();
    let files = uploads(&[("roads.parquet", SEGMENTS), ("ends.parquet", CONNECTORS)]);
    let args = json!({"theme":"transportation", "segments":"roads.parquet", "connectors":"ends.parquet", "offset":2, "max-rows":4, "segment-nodes":true});
    let summary = answer(relate_geo_web::import_overture_files(
        db.clone().into(),
        files,
        &args.to_string(),
    ));
    assert_eq!(summary["nextOffset"], 6, "{summary}");
    assert_eq!(count(&db, "MATCH (s:Segment) RETURN count(s) AS c"), 4.0);
    for data in [DIVISIONS, AREAS] {
        let summary = answer(relate_geo_web::import_overture_files(
            db.clone().into(),
            uploads(&[("extract.parquet", data)]),
            r#"{"theme":"divisions"}"#,
        ));
        assert_eq!(summary["status"], "complete");
    }
    assert_eq!(
        count(
            &db,
            "MATCH (n:Division) WHERE n.areaM2 > 0 RETURN count(n) AS c"
        ),
        4.0
    );
}

#[wasm_bindgen_test]
async fn browser_source_inspect_url_and_import_http_object() {
    let db = memory_db();
    let (url, server) = serve(PARQUET).await;
    let path = format!("{url}/places.parquet");
    let opts = json!({"bbox":"-123,45,-122,46"});
    let report = answer(relate_geo_web::inspect_url(&path, Some(opts.to_string())).await);
    assert_eq!(report["details"]["features"]["count"], 5);
    assert_eq!(report["details"]["format"], "GeoParquet");
    let summary = answer(
        relate_geo_web::import_overture_url(
            db.clone().into(),
            &json!({"theme":"places", "PATH_OR_URL":path,"bbox":opts["bbox"], "raw-props":true})
                .to_string(),
        )
        .await,
    );
    assert_eq!(summary["nodesCreated"], 5);
    assert_eq!(
        count(
            &db,
            "MATCH (p:Place {name:'Lattice Coffee'}) RETURN count(p) AS c"
        ),
        1.0
    );
    let summary = answer(relate_geo_web::import_url(db.clone().into(), &path,
        Some(json!({"label":"Parcel", "bbox":opts["bbox"],"props":["names_primary"],"flatten":true}).to_string())).await);
    assert_eq!(summary["nodesCreated"], 5);
    assert_eq!(
        count(
            &db,
            "MATCH (p:Parcel {names_primary:'Lattice Coffee'}) RETURN count(p) AS c"
        ),
        1.0
    );
    close(&server);
    let (url, server) = serve(DIVISIONS).await;
    let summary = answer(relate_geo_web::import_overture_url(db.clone().into(),
        &json!({"theme":"divisions", "PATH_OR_URL":format!("{url}/div.parquet"), "bbox":opts["bbox"]}).to_string()).await);
    close(&server);
    assert_eq!(summary["status"], "complete");
    assert!(count(&db, "MATCH (n:Division) RETURN count(n) AS c") > 0.0);
}

#[wasm_bindgen_test]
async fn browser_source_flatgeobuf_and_geopackage_urls_use_byte_readers() {
    for (path, bytes) in [
        (
            "sites.fgb",
            &include_bytes!("../../../fixtures/adversarial/sites.fgb")[..],
        ),
        (
            "sites.gpkg",
            &include_bytes!("../../../fixtures/adversarial/sites.gpkg")[..],
        ),
    ] {
        let db = memory_db();
        let (url, server) = serve(bytes).await;
        let path = format!("{url}/{path}");
        let opts = Some(json!({"bbox":"-123,45,-122,46"}).to_string());
        let report = answer(relate_geo_web::inspect_url(&path, opts.clone()).await);
        let summary = answer(relate_geo_web::import_url(db.into(), &path, opts).await);
        close(&server);
        assert_eq!(report["details"]["features"]["count"], 5, "{report}");
        assert_eq!(summary["nodesCreated"], 5, "{summary}");
    }
}
