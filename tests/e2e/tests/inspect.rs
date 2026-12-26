//! `geo-inspect` end to end against the real host: what a file holds,
//! before it is imported. Every inspection goes through `run_checked`,
//! which proves it writes nothing and records no run; each test then
//! runs the command the inspection suggests and checks that `geo-import`
//! imports exactly the number of features the inspection counted.

use e2e::{fixture, Env};
use serde_json::{json, Value};
use std::path::Path;
use std::sync::{Mutex, MutexGuard};

const PKG: &str = "geo-inspect";

/// One test at a time (see `import.rs`).
static SERIAL: Mutex<()> = Mutex::new(());

fn env() -> Option<(MutexGuard<'static, ()>, Env)> {
    let serial = SERIAL
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let env = Env::new()?;
    env.install(PKG);
    env.install("geo-import");
    Some((serial, env))
}

fn adversarial(name: &str) -> String {
    fixture(&format!("adversarial/{name}"))
}

/// Inspect `file` with extra flags; returns the summary's `details`.
fn inspect(env: &Env, store: &Path, file: &str, flags: &[&str]) -> Value {
    let mut args = vec![file];
    args.extend_from_slice(flags);
    let s = env.run_checked(PKG, store, &args);
    assert_eq!(s["status"], "complete", "{s}");
    assert_eq!(s["recorded"], false, "an inspection stores no run: {s}");
    assert_eq!(s["rowsSent"], 0);
    let mut details = s["details"].clone();
    details["warnings"] = s["warnings"].clone();
    details["message"] = s["message"].clone();
    details
}

fn column<'a>(details: &'a Value, name: &str) -> &'a Value {
    details["columns"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["name"] == name)
        .unwrap_or_else(|| panic!("no column {name} in {}", details["columns"]))
}

/// Split a suggested command into words (single quotes group).
fn words(command: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut quoted = false;
    let mut any = false;
    for c in command.chars() {
        match c {
            '\'' => {
                quoted = !quoted;
                any = true;
            }
            ' ' if !quoted => {
                if any || !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                }
                any = false;
            }
            other => cur.push(other),
        }
    }
    if any || !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// Run the inspection's suggested command into `store` (the `<store>`
/// placeholder substituted) and return the import's summary.
fn import_as_suggested(env: &Env, store: &Path, details: &Value) -> Value {
    let command = details["suggestedCommand"]
        .as_str()
        .unwrap_or_else(|| panic!("no suggestedCommand in {details}"));
    let w = words(command);
    assert_eq!(&w[..3], ["relate", "run", "geo-import"], "{command}");
    assert_eq!(&w[w.len() - 2..], ["-d", "<store>"], "{command}");
    let args: Vec<&str> = w[3..w.len() - 2].iter().map(String::as_str).collect();
    env.run_checked("geo-import", store, &args)
}

/// The suggested import brings in exactly the features the inspection
/// counted.
fn assert_import_matches(env: &Env, store: &Path, details: &Value) -> Value {
    let s = import_as_suggested(env, store, details);
    assert_eq!(
        s["nodesCreated"], details["features"]["count"],
        "the import and the inspection disagree\ninspection: {details}\nimport: {s}"
    );
    s
}

fn near_portland(extent: &Value) {
    let e: Vec<f64> = extent
        .as_array()
        .unwrap_or_else(|| panic!("no extent: {extent}"))
        .iter()
        .map(|v| v.as_f64().unwrap())
        .collect();
    assert!(e[0] > -122.75 && e[2] < -122.55, "longitudes: {e:?}");
    assert!(e[1] > 45.45 && e[3] < 45.6, "latitudes: {e:?}");
}

#[test]
fn a_geojson_file_is_described_and_imports_as_suggested() {
    let Some((_serial, env)) = env() else { return };
    // A store that already holds something: the inspection must leave
    // it exactly as it was.
    let store = env.store("geojson");
    env.query(&store, "CREATE (:Note {text: 'here before'})");
    let before = env.totals(&store);
    let file = fixture("downtown-buildings.geojson");
    let d = inspect(&env, &store, &file, &[]);
    assert_eq!(env.totals(&store), before, "the store is untouched");
    assert_eq!(
        env.count(&store, "MATCH (r:GeoImportRun) RETURN count(r) AS c"),
        0
    );

    assert_eq!(d["format"], "GeoJSON");
    assert_eq!(d["features"]["count"], 4);
    assert_eq!(d["features"]["exact"], true);
    assert_eq!(d["crs"]["used"], "EPSG:4326");
    assert_eq!(d["crs"]["reprojected"], false);
    assert_eq!(d["crs"]["plausible"], true);
    assert_eq!(d["extent"], json!([-122.679, 45.517, -122.676, 45.52]));
    assert_eq!(
        d["geometryTypes"],
        json!([{"geomType": "Polygon", "features": 4}])
    );
    assert_eq!(d["columns"].as_array().unwrap().len(), 2);
    assert_eq!(column(&d, "floors")["type"], "int");
    assert_eq!(column(&d, "name")["type"], "string");
    assert_eq!(column(&d, "name")["nullRate"], json!(0.0));
    assert_eq!(column(&d, "name")["example"], "Pioneer Tower");
    assert_eq!(d["key"]["nativeId"], true);
    assert_eq!(d["key"]["use"], "native");
    assert_eq!(d["size"]["maxVertices"], 5);
    assert!(d["size"]["bytesPerRow"].as_u64().unwrap() > 100);
    assert_eq!(d["size"]["storeGrowth"], Value::Null);
    assert_eq!(d["reader"]["rowsScanned"], 4);
    assert_eq!(d["suggestedLabel"], "DowntownBuildings");
    assert!(
        d["message"]
            .as_str()
            .unwrap()
            .starts_with("GeoJSON, 4 features (exact), EPSG:4326, 2 columns, extent ["),
        "{}",
        d["message"]
    );

    assert_import_matches(&env, &store, &d);
    assert_eq!(
        env.query(
            &store,
            "MATCH (n:DowntownBuildings) RETURN n.key AS k ORDER BY k"
        ),
        json!([{"k": "b1"}, {"k": "b2"}, {"k": "b3"}, {"k": "b4"}]),
        "the native ids key the features, as the inspection said"
    );

    // --json is one JSON object and nothing else.
    let out = env.run_raw(PKG, &store, &[&file, "--json"], &[]);
    assert!(out.status.success());
    let text = String::from_utf8_lossy(&out.stdout);
    let whole: Value = serde_json::from_str(text.trim())
        .unwrap_or_else(|e| panic!("--json printed more than one object ({e}):\n{text}"));
    assert_eq!(whole["details"]["features"]["count"], 4);

    // The prose puts one fact per line under the headline.
    let prose = env.run_ext(PKG, &store, &[&file]);
    let lines: Vec<&str> = prose.lines().map(str::trim).collect();
    assert!(
        lines[0].starts_with("GeoJSON, 4 features (exact)"),
        "{prose}"
    );
    for start in [
        "format: GeoJSON",
        "CRS: EPSG:4326 — no reprojection",
        "CRS check: all 4 features land inside",
        "features: 4 (exact",
        "extent (WGS 84): [-122.679,45.517,-122.676,45.52]",
        "geometry types",
        "column floors: int, 0% null, e.g. 42",
        "key: the format's own feature id",
        "size: 5.0 vertices per feature",
        "import with: relate run geo-import ",
    ] {
        assert!(
            lines.iter().any(|l| l.starts_with(start)),
            "no line starting '{start}' in:\n{prose}"
        );
    }
}

#[test]
fn a_csv_declares_no_crs_and_a_sample_is_a_floor() {
    let Some((_serial, env)) = env() else { return };
    let store = env.store("csv");
    let file = fixture("downtown-pois.csv");
    let d = inspect(&env, &store, &file, &[]);
    assert_eq!(d["format"], "CSV");
    assert_eq!(d["crs"]["source"], "assumed");
    assert_eq!(d["crs"]["declared"], Value::Null);
    assert!(
        d["crs"]["handling"]
            .as_str()
            .unwrap()
            .starts_with("undeclared — assumed WGS 84; pass --srid"),
        "{}",
        d["crs"]
    );
    assert_eq!(d["crs"]["plausible"], true);
    assert_eq!(d["features"]["count"], 4);
    assert_eq!(d["features"]["basis"], "scan");
    assert_eq!(
        d["geometryTypes"],
        json!([{"geomType": "Point", "features": 4}])
    );
    // The lon/lat columns are the geometry, not properties.
    let names: Vec<&str> = d["columns"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["name", "kind"]);
    assert_eq!(d["key"]["nativeId"], false);
    assert_eq!(d["key"]["use"], "hash", "no id-like column: {}", d["key"]);
    assert_import_matches(&env, &store, &d);

    // --sample 2: the count is "at least", and --full makes it exact.
    let d = inspect(&env, &store, &file, &["--sample", "2"]);
    assert_eq!(d["features"]["count"], 2);
    assert_eq!(d["features"]["exact"], false);
    assert!(d["message"].as_str().unwrap().contains("(at least)"));
    let d = inspect(&env, &store, &file, &["--sample", "2", "--full"]);
    assert_eq!(d["features"]["count"], 4);
    assert_eq!(d["features"]["exact"], true);

    // Explicit geometry columns pass through to the reader and into the
    // suggested command.
    let d = inspect(
        &env,
        &store,
        &file,
        &["--lon-column", "lon", "--lat-column", "lat"],
    );
    let cmd = d["suggestedCommand"].as_str().unwrap();
    assert!(cmd.contains("--lon-column lon --lat-column lat"), "{cmd}");
    let missing = env.run_raw(PKG, &store, &[&file, "--wkt-column", "shape"], &[]);
    assert!(!missing.status.success());
    assert!(String::from_utf8_lossy(&missing.stderr).contains("--wkt-column 'shape'"));
}

/// F-15 / F-16: a projected shapefile reports its CRS, and its extent in
/// WGS 84.
#[test]
fn a_utm_shapefile_reports_its_crs_and_a_wgs84_extent() {
    let Some((_serial, env)) = env() else { return };
    let store = env.store("utm");
    let file = adversarial("utm10n-esri-prj.shp");
    let d = inspect(&env, &store, &file, &[]);
    assert_eq!(d["format"], "Shapefile");
    assert_eq!(d["crs"]["source"], "file");
    assert_eq!(d["crs"]["reprojected"], true);
    assert_eq!(d["crs"]["plausible"], true);
    let handling = d["crs"]["handling"].as_str().unwrap();
    assert!(handling.contains("+proj=tmerc"), "{handling}");
    assert!(handling.ends_with("reprojected to WGS 84"), "{handling}");
    near_portland(&d["extent"]);
    assert_eq!(d["features"]["count"], 5);
    assert_eq!(d["features"]["declared"], 5, "a shapefile knows its count");
    assert_eq!(column(&d, "site_id")["type"], "int");
    assert_eq!(column(&d, "site_id")["declaredType"], "int");
    assert_eq!(column(&d, "site_id")["unique"], true);
    assert_eq!(d["key"]["nativeId"], false);
    assert_eq!(d["key"]["recommended"], "site_id");
    let cmd = d["suggestedCommand"].as_str().unwrap();
    assert!(cmd.contains("--label Utm10nEsriPrj --key site_id"), "{cmd}");
    assert_import_matches(&env, &store, &d);
    // The import landed where the inspection said it would.
    let rows = env.query(
        &store,
        "MATCH (n:Utm10nEsriPrj) RETURN min(n.loc.longitude) AS w, max(n.loc.longitude) AS e, \
         min(n.loc.latitude) AS s, max(n.loc.latitude) AS n, count(DISTINCT n.key) AS keys",
    );
    let e = d["extent"].as_array().unwrap();
    for (column, i) in [("w", 0), ("s", 1), ("e", 2), ("n", 3)] {
        let (stored, inspected) = (rows[0][column].as_f64().unwrap(), e[i].as_f64().unwrap());
        assert!(
            (stored - inspected).abs() < 1e-4,
            "{column}: {stored} vs {inspected}"
        );
    }
    assert_eq!(rows[0]["keys"], 5);

    // --bbox is tested after reprojection: a lon/lat box over a file in
    // metres. Four of the five points lie in it.
    let d = inspect(
        &env,
        &store,
        &file,
        &["--bbox", "-122.70,45.50,-122.66,45.54"],
    );
    assert_eq!(d["features"]["count"], 4);
    let outside = d["features"]["outsideBbox"].as_u64().unwrap()
        + d["reader"]["rowsClipped"].as_u64().unwrap();
    assert_eq!(outside, 1);
    let fresh = env.store("utm-bbox");
    assert_import_matches(&env, &fresh, &d);
}

/// F-15: a `.prj` nothing can place on the earth is an error naming
/// `--srid`, never a silent lon/lat.
#[test]
fn an_unreadable_prj_is_an_error_naming_srid() {
    let Some((_serial, env)) = env() else { return };
    let store = env.store("prj");
    let file = adversarial("utm10n-unknown-prj.shp");
    let out = env.run_raw(PKG, &store, &[&file], &[]);
    assert!(!out.status.success());
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("--srid"), "{err}");
    assert!(err.contains("utm10n-unknown-prj"), "{err}");
    assert_eq!(
        env.totals(&store).nodes,
        0,
        "a failed inspection records nothing"
    );

    let d = inspect(&env, &store, &file, &["--srid", "32610"]);
    assert_eq!(d["crs"]["source"], "flag");
    assert_eq!(d["crs"]["used"], "EPSG:32610");
    assert_eq!(d["crs"]["epsg"], 32610);
    assert_eq!(d["crs"]["plausible"], true);
    near_portland(&d["extent"]);
    let cmd = d["suggestedCommand"].as_str().unwrap();
    assert!(cmd.contains("--srid 32610"), "{cmd}");
    let s = assert_import_matches(&env, &store, &d);
    assert_eq!(s["details"]["sourceCrs"], "EPSG:32610");

    // The wrong CRS is caught: UTM metres read as lon/lat degrees.
    let d = inspect(&env, &store, &file, &["--srid", "4326"]);
    assert_eq!(d["crs"]["plausible"], false);
    assert_eq!(d["extent"], Value::Null);
    let warnings = d["warnings"].to_string();
    assert!(warnings.contains("CRS check failed"), "{warnings}");
    assert!(warnings.contains("do not look like"), "{warnings}");
}

/// F-02: a source property named `key` (or `geom`, `srid`) is flagged
/// before the import renames it.
#[test]
fn reserved_property_names_are_flagged() {
    let Some((_serial, env)) = env() else { return };
    let store = env.store("reserved");
    let d = inspect(&env, &store, &adversarial("key-property.geojson"), &[]);
    for name in ["key", "geom", "srid"] {
        let c = column(&d, name);
        assert_eq!(c["reserved"], true, "{name}");
        assert_eq!(c["storedAs"], format!("src_{name}"));
    }
    assert_eq!(column(&d, "name")["reserved"], false);
    assert_eq!(column(&d, "name")["storedAs"], "name");
    assert_eq!(column(&d, "key")["unique"], false, "its values repeat");
    let warnings = d["warnings"].to_string();
    assert!(
        warnings.contains("convention names") && warnings.contains("src_key"),
        "{warnings}"
    );
    // The repeated `key` column is not advised as the key.
    assert_eq!(d["key"]["use"], "hash");
    assert_eq!(d["features"]["count"], 3);
    assert_import_matches(&env, &store, &d);
    assert_eq!(
        env.count(
            &store,
            "MATCH (n:KeyProperty) WHERE n.src_key IS NOT NULL RETURN count(n) AS c"
        ),
        3,
        "stored as the inspection said"
    );
}

/// F-22: ids with leading zeros are text; the inspection says so, picks
/// the column as the key, and the suggested import keeps them.
#[test]
fn leading_zero_ids_are_text_and_the_recommended_key() {
    let Some((_serial, env)) = env() else { return };
    let store = env.store("zeros");
    let d = inspect(&env, &store, &adversarial("leading-zero-ids.csv"), &[]);
    let zip = column(&d, "zip");
    assert_eq!(zip["type"], "string", "shown as text: {zip}");
    assert_eq!(zip["example"], "02134");
    assert_eq!(zip["unique"], true);
    assert_eq!(zip["typesHint"], "zip:string");
    assert_eq!(column(&d, "pop")["type"], "int");
    assert_eq!(d["key"]["use"], "column");
    assert_eq!(d["key"]["recommended"], "zip", "{}", d["key"]);
    let cmd = d["suggestedCommand"].as_str().unwrap();
    assert!(cmd.contains("--key zip --types zip:string"), "{cmd}");
    assert_import_matches(&env, &store, &d);
    assert_eq!(
        env.query(
            &store,
            "MATCH (n:LeadingZeroIds) RETURN n.key AS k, n.zip AS zip ORDER BY k"
        ),
        json!([
            {"k": "00501", "zip": "00501"},
            {"k": "007", "zip": "007"},
            {"k": "02134", "zip": "02134"},
            {"k": "97204", "zip": "97204"}
        ]),
        "every zip survives as text, as key and as property"
    );
    // With the override given, the type is declared, not hinted.
    let d = inspect(
        &env,
        &store,
        &adversarial("leading-zero-ids.csv"),
        &["--types", "zip:string"],
    );
    assert_eq!(column(&d, "zip")["declaredType"], "string");
    assert_eq!(column(&d, "zip")["typesHint"], Value::Null);
}

#[test]
fn layers_are_listed_and_selected() {
    let Some((_serial, env)) = env() else { return };
    let store = env.store("layers");
    let file = adversarial("sites.gpkg");
    let d = inspect(&env, &store, &file, &[]);
    assert_eq!(d["format"], "GeoPackage");
    assert_eq!(d["layers"]["all"], json!(["sites", "sites_utm"]));
    assert_eq!(d["layers"]["selected"], "sites");
    assert_eq!(d["crs"]["used"], "EPSG:4326");
    assert_eq!(d["key"]["use"], "native", "the integer primary key");
    assert_eq!(column(&d, "open")["type"], "bool");

    let d = inspect(&env, &store, &file, &["--layer", "sites_utm"]);
    assert_eq!(d["layers"]["selected"], "sites_utm");
    assert_eq!(d["crs"]["used"], "EPSG:32610");
    assert_eq!(d["crs"]["reprojected"], true);
    near_portland(&d["extent"]);
    assert_eq!(d["suggestedLabel"], "SitesUtm");
    let cmd = d["suggestedCommand"].as_str().unwrap();
    assert!(cmd.contains("--label SitesUtm --layer sites_utm"), "{cmd}");
    assert_import_matches(&env, &store, &d);

    // A layer that is not there is an error; so is --layer on a format
    // without layers.
    let out = env.run_raw(PKG, &store, &[&file, "--layer", "nope"], &[]);
    assert!(!out.status.success());
    let out = env.run_raw(
        PKG,
        &store,
        &[&fixture("downtown-pois.csv"), "--layer", "x"],
        &[],
    );
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("no layers"));
}

/// F-11 / F-35: nested GeoParquet columns are named for what the import
/// does with them; the count comes from the footer, not from a scan.
#[test]
fn geoparquet_columns_counts_and_nested_values() {
    let Some((_serial, env)) = env() else { return };
    let store = env.store("parquet");
    let file = adversarial("places.parquet");
    let d = inspect(&env, &store, &file, &["--sample", "50"]);
    assert_eq!(d["format"], "GeoParquet");
    assert_eq!(d["features"]["count"], 200);
    assert_eq!(d["features"]["exact"], true);
    assert_eq!(d["features"]["basis"], "metadata", "from the footer");
    assert_eq!(d["features"]["scanned"], 50);
    assert_eq!(d["crs"]["used"], "EPSG:4326");
    let names = column(&d, "names");
    assert_eq!(names["type"], "nested");
    assert_eq!(names["nested"], true);
    assert_eq!(names["flattenable"], true, "an object lifts with --flatten");
    let addresses = column(&d, "addresses");
    assert_eq!(addresses["nested"], true);
    assert_eq!(
        addresses["flattenable"], false,
        "a list of objects does not"
    );
    assert_eq!(
        column(&d, "categories")["nested"],
        false,
        "a flat list is stored as a list"
    );
    assert_eq!(column(&d, "id")["unique"], true);
    assert_eq!(d["key"]["use"], "native", "the id column is the native id");
    assert_eq!(d["size"]["rowsMeasured"], 50);
    let per_row = d["size"]["bytesPerRow"].as_u64().unwrap();
    assert_eq!(
        d["size"]["estimatedWireBytes"].as_u64().unwrap(),
        per_row * 200
    );
    assert!(
        d["reader"]["rowGroups"].as_u64().unwrap() >= 1,
        "{}",
        d["reader"]
    );

    let s = assert_import_matches(&env, &store, &d);
    // The import's JSON-string properties are the ones flagged nested.
    let json_props: Vec<&str> = s["details"]["jsonProps"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect();
    for c in d["columns"].as_array().unwrap() {
        let name = c["name"].as_str().unwrap();
        assert_eq!(
            c["nested"].as_bool().unwrap(),
            json_props.contains(&name),
            "column {name}: inspect says nested={}, the import's jsonProps are {json_props:?}",
            c["nested"]
        );
    }

    // A full scan agrees with the footer.
    let d = inspect(&env, &store, &file, &["--full"]);
    assert_eq!(d["features"]["count"], 200);
    assert_eq!(d["features"]["basis"], "scan");
    assert_eq!(d["features"]["scanned"], 200);
}

/// F-34: a record that cannot be decoded is counted, and the import
/// skips exactly that one.
#[test]
fn unreadable_records_are_counted() {
    let Some((_serial, env)) = env() else { return };
    let store = env.store("bad");
    let d = inspect(&env, &store, &adversarial("one-bad-feature.geojson"), &[]);
    assert_eq!(d["features"]["count"], 3);
    assert_eq!(d["features"]["badRecords"], 1);
    assert!(
        d["warnings"].to_string().contains("could not be read"),
        "{}",
        d["warnings"]
    );
    let s = assert_import_matches(&env, &store, &d);
    assert_eq!(s["skipped"], 1);

    // A file that is not there, and a format nobody reads.
    let out = env.run_raw(PKG, &store, &["/no/such/file.geojson"], &[]);
    assert!(!out.status.success());
    let error = String::from_utf8_lossy(&out.stderr);
    assert!(!error.contains("/no/such/file.geojson"));
    assert!(error.contains("private-"), "{error}");
    let out = env.run_raw(PKG, &store, &[], &[]);
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("FILE"));
}
