//! Native plans and bounded imports use the same clip, projection and
//! dependency passes. No external service or release is needed.
#[path = "../../../crates/relate-geo-io/src/remote/test_server.rs"]
mod test_server;

use e2e::{fixture, Env};
use serde_json::{json, Value};
use std::path::Path;
use test_server::Server;

const PACKAGE: &str = "overture-to-graph";

fn refused(env: &Env, store: &Path, args: &[&str], reason: &str) {
    let result = env.run_raw(PACKAGE, store, args, &[]);
    let error = String::from_utf8_lossy(&result.stderr);
    assert!(
        !result.status.success() && error.contains(reason),
        "{result:?}"
    );
}

#[test]
fn preflight_and_execution_check_local_upload_source_pages_and_graph_rows() {
    let Some(env) = Env::new() else { return };
    env.install(PACKAGE);
    let store = env.store("plans");
    let before = env.totals(&store);
    let places = fixture("overture/places");
    let request = [&places as &str, "--theme", "places"];
    let preview = env.run_json(PACKAGE, &store, &[&request[..], &["--plan"]].concat());
    assert_eq!(preview["recorded"], false);
    let plan = &preview["details"]["plan"];
    assert_eq!(plan["rowUpperBound"], 11);
    assert_eq!(plan["files"].as_array().unwrap().len(), 2);
    assert_eq!(plan["networkBytes"], 0);
    let size = plan["uploadBytes"].as_u64().unwrap();
    for flag in ["--max-transfer-bytes", "--max-decoded-bytes"] {
        refused(
            &env,
            &store,
            &[&request[..], &["--plan", flag, &(size - 1).to_string()]].concat(),
            flag,
        );
    }
    assert_eq!(env.totals(&store), before);
    refused(
        &env,
        &store,
        &[&request[..], &["--max-features", "1"]].concat(),
        "--max-features",
    );
    assert_eq!(env.count(&store, "MATCH (p:Place) RETURN count(p) AS c"), 0);

    let actual = env.run_checked(
        PACKAGE,
        &store,
        &[&request[..], &["--max-transfer-bytes", &size.to_string()]].concat(),
    );
    assert_eq!(actual["details"]["execution"], *plan);
    assert!(actual["rowsSent"].as_u64().unwrap() > 1);

    let doc = env.path("places.geojson");
    std::fs::write(&doc, r#"{"type":"FeatureCollection","features":[]}"#).unwrap();
    let unknown = env.run_json(
        PACKAGE,
        &store,
        &[doc.to_str().unwrap(), "--theme", "places", "--plan"],
    );
    assert_eq!(unknown["details"]["plan"]["rowUpperBound"], Value::Null);
    assert!(unknown["details"]["plan"]["unknown"]
        .as_array()
        .unwrap()
        .contains(&json!("rowUpperBound")));
}

#[test]
fn bounded_network_combines_both_sources_and_finds_outside_connectors() {
    let Some(env) = Env::new() else { return };
    env.install(PACKAGE);
    let store = env.store("network");
    let path = fixture("overture/transportation");
    let request = [
        &path as &str,
        "--theme",
        "transportation",
        "--bbox",
        "-122.6805,45.5185,-122.6775,45.5195",
    ];
    let preview = env.run_json(PACKAGE, &store, &[&request[..], &["--plan"]].concat());
    let plan = &preview["details"]["plan"];
    let files = plan["files"].as_array().unwrap();
    assert_eq!(files.len(), 2);
    let projected: u64 = files
        .iter()
        .map(|f| f["projectedBytes"].as_u64().unwrap())
        .sum();
    assert_eq!(plan["projectedBytes"], projected);
    let upload = plan["uploadBytes"].as_u64().unwrap();
    refused(
        &env,
        &store,
        &[
            &request[..],
            &["--plan", "--max-transfer-bytes", &(upload - 1).to_string()],
        ]
        .concat(),
        "--max-transfer-bytes",
    );
    assert_eq!(env.totals(&store).nodes, 0);
    let result = env.run_checked(
        PACKAGE,
        &store,
        &[&request[..], &["--max-transfer-bytes", &upload.to_string()]].concat(),
    );
    assert_eq!(result["details"]["execution"], *plan);
    assert_eq!(result["details"]["connectorsLoaded"], 4);
    assert_eq!(result["details"]["segmentsWritten"], 3);
}

#[test]
fn remote_footer_and_projected_bytes_are_distinct() {
    let Some(env) = Env::new() else { return };
    env.install(PACKAGE);
    let store = env.store("remote");
    let server = Server::start();
    let data = std::fs::read(fixture("adversarial/places.parquet")).unwrap();
    let bytes = data.len() as u64;
    server.put("/places.parquet", data);
    let url = server.url("/places.parquet");
    let request = [
        &url as &str,
        "--theme",
        "places",
        "--bbox",
        "-122.9505,44.9,-122.9005,45.1",
    ];
    let plan = env.run_json(
        PACKAGE,
        &store,
        &[
            &request[..],
            &["--plan", "--max-transfer-bytes", &bytes.to_string()],
        ]
        .concat(),
    );
    let report = &plan["details"]["plan"];
    assert_eq!(report["rowUpperBound"], 50);
    assert_eq!(report["files"][0]["rowGroups"], 4);
    assert_eq!(report["files"][0]["rowGroupsRead"], 1);
    assert_eq!(report["metadataBytes"], bytes);
    assert_eq!(report["networkBytes"], server.body_bytes());
    assert_eq!(report["transferBytes"], 0);
    assert!(report["projectedBytes"].as_u64().unwrap() > 0);
    let decoded = report["uncompressedBytes"].as_u64().unwrap();
    refused(
        &env,
        &store,
        &[
            &request[..],
            &["--plan", "--max-decoded-bytes", &(decoded - 1).to_string()],
        ]
        .concat(),
        "--max-decoded-bytes",
    );
    refused(
        &env,
        &store,
        &[
            &request[..],
            &["--plan", "--max-transfer-bytes", &(bytes - 1).to_string()],
        ]
        .concat(),
        "--max-transfer-bytes",
    );
    assert_eq!(env.totals(&store).nodes, 0);
    let run = env.run_checked(
        PACKAGE,
        &store,
        &[&request[..], &["--max-transfer-bytes", &bytes.to_string()]].concat(),
    );
    assert_eq!(run["details"]["execution"], *report);
}

#[test]
fn a_known_oversized_remote_projection_never_fetches_its_columns() {
    let Some(env) = Env::new() else { return };
    env.install(PACKAGE);
    let store = env.store("ranges");
    let server = Server::start();
    let mut data = std::fs::read(fixture("adversarial/places.parquet")).unwrap();
    // Insert padding immediately before the footer. Column offsets remain
    // unchanged, and now all data ranges sit outside the initial suffix.
    let end = data.len() - 8;
    let footer = end - u32::from_le_bytes(data[end..end + 4].try_into().unwrap()) as usize;
    data.splice(footer..footer, std::iter::repeat_n(0, 300 * 1024));
    server.put("/large.parquet", data);
    let url = server.url("/large.parquet");
    let request = [
        &url as &str,
        "--theme",
        "places",
        "--bbox",
        "-122.9505,44.9,-122.9005,45.1",
    ];
    let plan = env.run_json(PACKAGE, &store, &[&request[..], &["--plan"]].concat());
    let report = &plan["details"]["plan"];
    let meta = server.body_bytes();
    let transfer = report["transferBytes"].as_u64().unwrap();
    assert!(transfer > 0);
    let allowance = meta + transfer;
    server.reset();
    refused(
        &env,
        &store,
        &[
            &request[..],
            &["--max-transfer-bytes", &(allowance - 1).to_string()],
        ]
        .concat(),
        "--max-transfer-bytes",
    );
    assert_eq!(server.body_bytes(), meta);
    server.reset();
    let actual = env.run_checked(
        PACKAGE,
        &store,
        &[
            &request[..],
            &["--max-transfer-bytes", &allowance.to_string()],
        ]
        .concat(),
    );
    assert_eq!(actual["details"]["execution"]["networkBytes"], allowance);
    assert_eq!(server.body_bytes(), allowance);
}
