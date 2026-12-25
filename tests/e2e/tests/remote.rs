//! `geo-import <URL>`: remote GeoParquet through the real host.
//!
//! The hermetic tests serve the committed `places.parquet` fixture from a
//! tiny HTTP server inside the test process; the child fetches it with
//! range requests like any remote object. One test reads the real
//! Overture bucket; it is ignored by default and also needs an
//! environment variable:
//!
//! ```sh
//! cargo build -p geo-import
//! SPATIALLY_RELATE_NETWORK_TESTS=1 \
//!   cargo test -p e2e --test remote -- --ignored --nocapture
//! ```

#[path = "../../../crates/relate-geo-io/src/remote/test_server.rs"]
mod test_server;

use e2e::{fixture, Env};
use test_server::Server;

const PKG: &str = "geo-import";

/// The fixture: 200 points at `(-123 + i * 0.001, 45)`, four row groups
/// of 50, keyed `place-0000`….
fn serve_places() -> (Server, String, u64) {
    let bytes = std::fs::read(fixture("adversarial/places.parquet")).expect("the fixture");
    let size = bytes.len() as u64;
    let server = Server::start();
    server.put("/release/theme=places/places.parquet", bytes);
    let url = server.url("/release/theme=places/places.parquet");
    (server, url, size)
}

/// Rows 50..=99: the second row group.
const BOX: &str = "-122.9505,44.9,-122.9005,45.1";

#[test]
fn a_url_imports_like_the_file_it_names() {
    let Some(env) = Env::new() else {
        return;
    };
    env.install(PKG);
    let (server, url, size) = serve_places();

    let remote = env.store("remote");
    let s = env.run_checked(PKG, &remote, &[&url, "--label", "Place", "--bbox", BOX]);
    assert_eq!(s["status"], "complete", "{s}");
    assert_eq!(s["nodesCreated"], 50, "{s}");
    assert_eq!(s["details"]["format"], "GeoParquet");
    assert_eq!(s["source"], url.as_str(), "{s}");

    // The same import from the local file gives the same nodes.
    let local = env.store("local");
    let l = env.run_checked(
        PKG,
        &local,
        &[
            &fixture("adversarial/places.parquet"),
            "--label",
            "Place",
            "--bbox",
            BOX,
        ],
    );
    assert_eq!(l["nodesCreated"], 50);
    let q = "MATCH (n:Place) RETURN n.key AS k, n.geom AS g, n.names AS names ORDER BY k";
    assert_eq!(env.query(&remote, q), env.query(&local, q));
    assert_eq!(
        env.count(
            &remote,
            "MATCH (n:Place) WHERE n.key >= 'place-0050' AND n.key <= 'place-0099' \
             RETURN count(n) AS c"
        ),
        50
    );

    // What it cost: reported by the run, and it is what the server saw —
    // the footer and the one row group's columns, not the object.
    let reader = &s["details"]["reader"];
    assert_eq!(reader["requests"], server.requests(), "{s}");
    assert_eq!(reader["bytesFetched"], server.body_bytes(), "{s}");
    assert_eq!(reader["footerRequests"], 1, "{s}");
    assert_eq!(reader["rowGroups"], 4, "{s}");
    assert_eq!(reader["rowGroupsRead"], 1, "{s}");
    assert_eq!(reader["rowGroupsMatched"], 1, "{s}");
    assert_eq!(reader["filesRead"], 1, "{s}");
    assert_eq!(
        (server.requests(), server.body_bytes()),
        (1, size),
        "an object smaller than the first tail arrives in one request: {:?}",
        server.log()
    );
    for line in server.log() {
        assert!(
            line.contains(" bytes="),
            "a request without a range: {line}"
        );
    }
    // A local read reports no network.
    assert!(l["details"]["reader"].get("requests").is_none(), "{l}");
}

#[test]
fn a_url_without_a_bbox_is_refused_before_any_request() {
    let Some(env) = Env::new() else {
        return;
    };
    env.install(PKG);
    let (server, url, _) = serve_places();
    let store = env.store("refused");
    let out = env.run_raw(PKG, &store, &[&url, "--label", "Place"], &[]);
    assert!(
        !out.status.success(),
        "a remote read without --bbox must fail"
    );
    let said = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(said.contains("a remote read needs --bbox"), "{said}");
    assert!(said.contains("--allow-full-remote"), "{said}");
    assert_eq!(
        server.requests(),
        0,
        "refused before asking the server anything"
    );

    // Said explicitly, the whole object is imported.
    let s = env.run_checked(
        PKG,
        &store,
        &[&url, "--label", "Place", "--allow-full-remote"],
    );
    assert_eq!(s["nodesCreated"], 200, "{s}");
    assert_eq!(s["details"]["reader"]["rowGroupsRead"], 4, "{s}");

    // A URL that is not there is one clear error naming it.
    let missing = server.url("/release/theme=places/nope.parquet");
    let out = env.run_raw(
        PKG,
        &env.store("missing"),
        &[&missing, "--label", "Place", "--bbox", BOX],
        &[],
    );
    assert!(!out.status.success());
    let said = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(
        said.contains("nope.parquet") && said.contains("404"),
        "{said}"
    );
}

/// The exit gate of the remediation plan's Phase 6, through `geo-import`:
/// downtown Portland places from the public Overture bucket, nothing
/// downloaded beforehand.
#[test]
#[ignore = "reads the public Overture bucket: set SPATIALLY_RELATE_NETWORK_TESTS=1"]
fn overture_places_for_downtown_portland() {
    if std::env::var("SPATIALLY_RELATE_NETWORK_TESTS").as_deref() != Ok("1") {
        eprintln!("skipping: set SPATIALLY_RELATE_NETWORK_TESTS=1 to read the Overture bucket");
        return;
    }
    let Some(env) = Env::new() else {
        return;
    };
    env.install(PKG);
    let store = env.store("pdx");
    let started = std::time::Instant::now();
    let s = env.run_checked(
        PKG,
        &store,
        &[
            "s3://overturemaps-us-west-2/release/2026-11-18.0/theme=places/type=place/",
            "--label",
            "Place",
            "--bbox",
            "-122.70,45.50,-122.64,45.54",
        ],
    );
    eprintln!("{:.1} s: {s}", started.elapsed().as_secs_f64());
    assert_eq!(s["status"], "complete", "{s}");
    // 19,690 places lie in the box. (The reader hands over 19,691 — one
    // more whose float32 covering bbox touches the box — and the exact
    // test drops it; DuckDB's `bbox.xmin BETWEEN … AND bbox.ymin BETWEEN …`
    // counts 19,689 because it drops a place at x = -122.699997 whose
    // float32 xmin rounds to just outside.)
    assert_eq!(
        env.count(&store, "MATCH (n:Place) RETURN count(n) AS c"),
        19_690
    );
    assert_eq!(s["nodesCreated"], 19_690, "{s}");
    assert_eq!(s["details"]["outsideBbox"], 1, "{s}");
    assert_eq!(
        env.count(
            &store,
            "MATCH (n:Place) WHERE n.names IS NOT NULL RETURN count(n) AS c"
        ),
        19_690,
        "every place carries its names"
    );
    let reader = &s["details"]["reader"];
    let index = &reader["indexes"][0];
    if index["fallback"].is_string() {
        assert_eq!(reader["files"], 16, "{s}");
        assert_eq!(reader["rowGroups"], 6912, "{s}");
    } else {
        assert_eq!(index["candidates"], 1, "{s}");
        assert_eq!(index["skippedFooters"], 15, "{s}");
        assert_eq!(reader["files"], 1, "{s}");
        assert_eq!(reader["rowGroups"], 512, "{s}");
    }
    assert_eq!(reader["filesRead"], 1, "{s}");
    assert!(reader["requests"].as_u64().unwrap() <= 48, "{s}");
    assert!(
        reader["bytesFetched"].as_u64().unwrap() < 120_000_000,
        "{s}"
    );
}

/// Insert padding before the Parquet metadata. Its column offsets stay
/// valid and the suffix read no longer contains the whole small fixture.
fn cache_server() -> (Server, String) {
    let mut data = std::fs::read(fixture("adversarial/places.parquet")).unwrap();
    let end = data.len() - 8;
    let metadata = u32::from_le_bytes(data[end..end + 4].try_into().unwrap()) as usize;
    let footer = data.split_off(end - metadata);
    data.resize(data.len() + 512 * 1024, 0);
    data.extend_from_slice(&footer);
    let server = Server::start();
    server.put("/places.parquet", data);
    server.headers("ETag: \"stable\"\r\n");
    let url = server.url("/places.parquet");
    (server, url)
}

#[test]
fn completed_ranges_survive_an_interrupted_import_and_resume_only_after_revalidation() {
    let Some(env) = Env::new() else {
        return;
    };
    env.install(PKG);
    let (server, url) = cache_server();
    let db = env.store("resume");
    let dir = env.path("cache");
    let vars = [("RELATE_GEO_RANGE_CACHE", dir.to_str().unwrap())];
    let args = [url.as_str(), "--label", "Place", "--bbox", BOX];
    server.break_after(2);
    let out = env.run_raw(PKG, &db, &args, &vars);
    assert!(!out.status.success(), "{:?}", server.log());
    assert_eq!(env.count(&db, "MATCH (p:Place) RETURN count(p)"), 0);
    let log = server.log();
    assert!(log.len() > 2, "{log:?}");
    server.break_after(0);
    server.reset();
    let run = env.run_json_env(PKG, &db, &args, &vars);
    let reader = &run["details"]["reader"];
    assert!(
        reader["reusedBytes"].as_u64().unwrap() > 0,
        "{run} {:?}",
        server.log()
    );
    assert!(!server.log().contains(&log[1]));
    assert_eq!(server.log()[0], log[0], "always revalidate via suffix");
    assert_eq!(reader["bytesFetched"], server.body_bytes());
    assert!(server.if_range().iter().any(|s| s == "\"stable\""));
    assert_eq!(run["nodesCreated"], 50);
    let cold = env.store("cold");
    env.run_checked(PKG, &cold, &args);
    let query = "MATCH (p:Place) RETURN p.key AS k,p.geom AS g ORDER BY k";
    assert_eq!(env.query(&db, query), env.query(&cold, query));
    server.reset();
    // The suffix fits this allowance exactly. The rest must come from disk.
    let mut bounded = args.to_vec();
    bounded.extend(["--max-transfer-bytes", "262144"]);
    let warm = env.run_json_env(PKG, &db, &bounded, &vars);
    assert_eq!(warm["nodesCreated"], 0);
    assert_eq!(server.requests(), 1, "{:?}", server.log());
    server.headers("ETag: \"changed\"\r\n");
    server.reset();
    let changed = env.run_raw(PKG, &db, &bounded, &vars);
    assert!(!changed.status.success());
    assert!(String::from_utf8_lossy(&changed.stderr).contains("--max-transfer-bytes"));
    assert_eq!(
        server.requests(),
        1,
        "stop before spending beyond the allowance"
    );
    assert_eq!(env.count(&db, "MATCH (p:Place) RETURN count(p)"), 50);
}

#[test]
fn range_cache_refuses_stale_prohibited_or_damaged_contents() {
    let Some(env) = Env::new() else {
        return;
    };
    env.install(PKG);
    let (server, url) = cache_server();
    let db = env.store("cache-check");
    let dir = env.path("cache");
    let vars = [("RELATE_GEO_RANGE_CACHE", dir.to_str().unwrap())];
    let args = [url.as_str(), "--label", "Place", "--bbox", BOX];
    let reused = || {
        env.run_json_env(PKG, &db, &args, &vars)["details"]["reader"]["reusedBytes"]
            .as_u64()
            .unwrap()
    };
    assert_eq!(reused(), 0);
    assert!(reused() > 0);
    let cache = dir.join("relate-geo-ranges-v1");
    for item in std::fs::read_dir(&cache).unwrap() {
        let path = item.unwrap().path();
        if path.extension().is_some_and(|e| e == "range") {
            let mut bytes = std::fs::read(&path).unwrap();
            bytes[0] ^= 1;
            std::fs::write(path, bytes).unwrap();
        }
    }
    assert_eq!(reused(), 0);
    server.headers("ETag: \"new\"\r\n");
    assert_eq!(reused(), 0);
    assert!(reused() > 0);
    server.headers("ETag: \"new\"\r\nCache-Control: no-store\r\n");
    assert_eq!(reused(), 0);
    assert_eq!(reused(), 0);
    server.headers("ETag: W/\"new\"\r\n");
    assert_eq!(reused(), 0);
    server.headers("ETag: \"new\"\r\n");
    server.wrong_range(true);
    let out = env.run_raw(PKG, &db, &args, &vars);
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("Content-Range"));
    server.wrong_range(false);
    let tiny = [vars[0], ("RELATE_GEO_RANGE_CACHE_BYTES", "1")];
    for _ in 0..2 {
        let run = env.run_json_env(PKG, &db, &args, &tiny);
        assert_eq!(run["details"]["reader"]["reusedBytes"], 0);
    }
}

#[test]
fn cancellation_during_retry_after_prevents_another_request() {
    let Some(env) = Env::new() else { return };
    env.install(PKG);
    let (server, url) = cache_server();
    server.headers("Retry-After: 10\r\n");
    server.fail_requests(1);
    let cancel = env.path("stop");
    let stop = cancel.clone();
    let monitor = server.clone();
    let worker = std::thread::spawn(move || {
        let start = std::time::Instant::now();
        while monitor.requests() == 0 && start.elapsed().as_secs() < 10 {
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        std::fs::write(stop, "").unwrap();
    });
    let out = env.run_raw(
        PKG,
        &env.store("interrupted"),
        &[&url, "--label", "Place", "--bbox", BOX],
        &[("RELATE_GEO_CANCEL_FILE", cancel.to_str().unwrap())],
    );
    worker.join().unwrap();
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("cancelled"));
    assert_eq!(server.requests(), 1);
}
