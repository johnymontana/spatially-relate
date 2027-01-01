//! `parcel-to-graph --release` against the real host: the synthetic
//! release of `fixtures/parcels/release`, served with range requests from
//! inside the test process, or read as a directory. The numbers are those
//! of `expected.json`. Skips without a relate binary.

#[path = "../../../crates/relate-geo-io/src/remote/test_server.rs"]
mod test_server;

use e2e::{fixture, Env};
use serde_json::{json, Value};
use std::path::Path;
use test_server::Server;

const PKG: &str = "parcel-to-graph";
const COUNTY: &[&str] = &["--area", "us/county/99001"];
/// The object that only `us/county/99003` and the box read.
const SAMPLE: &str = "country=us/region=zz/jurisdiction=99003/part-0.parquet";

fn env() -> Option<Env> {
    static ONE_AT_A_TIME: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let env = Env::new()?;
    let _turn = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    env.install(PKG);
    let started = env.run_raw(PKG, &env.store("first-start"), &[], &[]);
    assert!(
        !started.status.success(),
        "{PKG} without a source must refuse"
    );
    Some(env)
}

fn files(dir: &Path, below: &str, each: &mut dyn FnMut(String, Vec<u8>)) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        let name = format!("{below}/{}", path.file_name().unwrap().to_string_lossy());
        if path.is_dir() {
            files(&path, &name, each);
        } else {
            each(name, std::fs::read(&path).unwrap());
        }
    }
}

/// The fixture release below `/parcels`.
fn serve() -> (Server, String) {
    let server = Server::start();
    files(
        Path::new(&fixture("parcels/release")),
        "/parcels",
        &mut |name, body| server.put(&name, body),
    );
    let base = server.url("/parcels");
    (server, base)
}

fn read(path: &str) -> Vec<u8> {
    std::fs::read(fixture(&format!("parcels/release/{path}"))).unwrap()
}

fn expected() -> Value {
    let text = std::fs::read_to_string(fixture("parcels/expected.json")).unwrap();
    serde_json::from_str::<Value>(&text).unwrap()["release"].clone()
}

fn with<'a>(release: &'a str, more: &[&'a str]) -> Vec<&'a str> {
    [&["--release", release], more].concat()
}

/// The run fails, says why, and leaves no node behind but its own record.
fn refused(env: &Env, args: &[&str], reason: &str) {
    let store = env.store("refused");
    let out = env.run_raw(PKG, &store, args, &[]);
    let error = String::from_utf8_lossy(&out.stderr);
    assert!(
        !out.status.success() && error.contains(reason),
        "{args:?} should fail on '{reason}': {out:?}"
    );
    let written = "MATCH (n) WHERE NOT n:GeoImportRun RETURN count(n) AS c";
    assert_eq!(env.count(&store, written), 0, "{args:?}");
}

fn keys(env: &Env, store: &Path) -> Vec<String> {
    let found = env.query(store, "MATCH (p:Parcel) RETURN p.key AS k ORDER BY k");
    let text = found.to_string();
    // Whatever shape the host gives the rows, the keys are its strings.
    let mut keys: Vec<String> = text
        .split('"')
        .filter(|s| s.matches('/').count() >= 2)
        .map(str::to_string)
        .collect();
    keys.sort();
    keys
}

fn contents(env: &Env, store: &Path) -> String {
    let q = "MATCH (n) WHERE NOT n:GeoImportRun RETURN labels(n) AS l, properties(n) AS p \
             ORDER BY l[0], n.key";
    env.query(store, q).to_string()
}

#[test]
fn each_selector_reaches_its_expected_parcels_over_http_and_from_a_directory() {
    let Some(env) = env() else { return };
    let expected = expected();
    let (server, base) = serve();
    let pinned = format!("{base}/2027.01");
    let dir = fixture("parcels/release");
    let bbox: Vec<String> = expected["bbox"]["bbox"]
        .as_array()
        .unwrap()
        .iter()
        .map(Value::to_string)
        .collect();
    let bbox = bbox.join(",");
    for (name, flag, value, want) in [
        (
            "area",
            "--area",
            "us/county/99001",
            &expected["area"]["us/county/99001"],
        ),
        ("bbox", "--bbox", &bbox, &expected["bbox"]),
    ] {
        let mut wanted: Vec<String> = serde_json::from_value(want["keys"].clone()).unwrap();
        wanted.sort();
        let mut first = None;
        for (form, release) in [("latest", &base), ("pinned", &pinned), ("dir", &dir)] {
            server.reset();
            let store = env.store(&format!("{name}-{form}"));
            let run = env.run_checked(PKG, &store, &with(release, &[flag, value]));
            assert_eq!(keys(&env, &store), wanted, "{name} {form}");
            let credited: Vec<&str> = run["details"]["sources"]
                .as_array()
                .unwrap()
                .iter()
                .map(|s| s["id"].as_str().unwrap())
                .collect();
            assert_eq!(json!(credited), want["sources"], "{name} {form}");
            assert_eq!(run["details"]["release"], "2027.01");
            assert_eq!(run["details"]["files"], 2);
            let contents = contents(&env, &store);
            assert_eq!(*first.get_or_insert_with(|| contents.clone()), contents);

            let log = server.log();
            assert!(log.iter().all(|l| !l.contains("list-type")), "{log:?}");
            let asked = |path: &str| log.iter().filter(|l| l.contains(path)).count();
            if form == "dir" {
                assert!(log.is_empty(), "{log:?}");
                continue;
            }
            assert_eq!(asked("latest.json"), usize::from(form == "latest"));
            assert_eq!(asked("manifest.json"), 1);
            assert_eq!(asked("areas.parquet"), usize::from(name == "area"));
            assert_eq!(asked("/part-"), 2, "only the objects needed: {log:?}");
            assert_eq!(run["source"], pinned.as_str());
        }
    }
    // A polygon the size of the box selects what touches it.
    let c = expected["bbox"]["bbox"].as_array().unwrap();
    let wkt = format!(
        "POLYGON(({0} {1},{2} {1},{2} {3},{0} {3},{0} {1}))",
        c[0], c[1], c[2], c[3]
    );
    let store = env.store("polygon");
    let run = env.run_checked(PKG, &store, &with(&base, &["--polygon", &wkt]));
    let n = run["rowsSent"].as_u64().unwrap();
    assert!((1..=6).contains(&n), "{run}");
}

#[test]
fn the_run_credits_table_sources_and_says_what_is_share_alike() {
    let Some(env) = env() else { return };
    let (_server, base) = serve();
    let store = env.store("credits");
    let run = env.run_checked(PKG, &store, &with(&base, COUNTY));
    let message = run["message"].as_str().unwrap();
    for source in ["us-zz-commons (", "us-zz-commons-roll (", "us-zz-example ("] {
        assert!(message.contains(source), "{source}: {message}");
    }
    let warnings = run["warnings"].to_string();
    assert!(
        warnings.contains("share-alike") && warnings.contains("us-zz-commons, us-zz-commons-roll"),
        "{warnings}"
    );
    // The store keeps the line with every credit.
    let kept = env.query(&store, "MATCH (r:GeoImportRun) RETURN r.message AS m");
    assert!(kept.to_string().contains("us-zz-commons-roll ("), "{kept}");

    // One class alone needs no such warning.
    let run = env.run_checked(
        PKG,
        &env.store("one-class"),
        &with(&base, &["--area", "us/county/99003"]),
    );
    assert!(!run["warnings"].to_string().contains("share-alike"));
}

/// What is derived from the rest keeps free of the terms of a share-alike
/// source, from a release and from its files.
#[test]
fn no_share_alike_leaves_those_files_out() {
    let Some(env) = env() else { return };
    let (_server, base) = serve();
    let dir = fixture("parcels/release/2027.01");
    for (name, from) in [("release", with(&base, &[])), ("files", vec![&*dir])] {
        let store = env.store(name);
        let args = [&from[..], COUNTY, &["--no-share-alike"]].concat();
        let run = env.run_checked(PKG, &store, &args);
        assert_eq!(run["rowsSent"], 31, "{name}");
        assert_eq!(keys(&env, &store).len(), 31, "{name}");
        assert!(!keys(&env, &store).iter().any(|k| k.contains("99007")));
        assert!(!run["message"].as_str().unwrap().contains("share-alike"));
        let left = &run["details"]["shareAlikeFilesLeftOut"];
        assert_eq!(left, if name == "release" { 1 } else { 2 });
    }
    // The cut must survive a continuation, even if omitted files are
    // last in release order.
    let windowed = env.store("no-share-alike-window");
    let first = [COUNTY, &["--no-share-alike", "--max-rows", "19"]].concat();
    let run = env.run_checked(PKG, &windowed, &with(&base, &first));
    let next = continuation_args(&run);
    assert!(next.iter().any(|a| a == "--no-share-alike"), "{next:?}");
    let args: Vec<_> = next.iter().map(String::as_str).collect();
    let last = env.run_checked(PKG, &windowed, &args);
    assert!(last["continuation"].is_null());
    assert_eq!(keys(&env, &windowed), keys(&env, &env.store("release")));
    let listed = [
        &with(&base, COUNTY)[..],
        &["--list-areas", "--no-share-alike"],
    ]
    .concat();
    refused(&env, &listed, "--no-share-alike does not apply");
}

/// A credit may hold an address with a query, which the run masks anywhere
/// else because it could be a secret.
#[test]
fn a_required_credit_is_kept_word_for_word() {
    const WAS: &str = "Synthetic data, Example Land Office";
    const NOW: &str = "Town, https://x.example/item?id=123";
    let Some(env) = env() else { return };
    // Of one length, so that the footer stays sound.
    let mut body = read(&format!("2027.01/{SAMPLE}"));
    let mut changed = 0;
    for at in 0..body.len() - WAS.len() {
        if body[at..].starts_with(WAS.as_bytes()) {
            body[at..at + WAS.len()].copy_from_slice(NOW.as_bytes());
            changed += 1;
        }
    }
    assert!(changed > 0);
    let file = env.store("credit-file").with_extension("parquet");
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(&file, body).unwrap();
    let store = env.store("credit");
    let run = env.run_checked(PKG, &store, &[file.to_str().unwrap()]);
    let sources = run["details"]["sources"].as_array().unwrap();
    assert!(sources.iter().any(|s| s["attribution"] == NOW), "{run}");
    let message = run["message"].as_str().unwrap();
    assert!(message.contains(&format!("credit: {NOW})")), "{message}");
    let kept = env.query(&store, "MATCH (r:GeoImportRun) RETURN r.message AS m");
    assert!(kept.to_string().contains(NOW), "{kept}");
}

#[test]
fn a_release_on_this_machine_is_read_past_a_proxy() {
    let Some(env) = env() else { return };
    let (server, base) = serve();
    let proxy = Server::start();
    let address = proxy.url("");
    let mut vars: Vec<(&str, &str)> = [
        "HTTPS_PROXY",
        "HTTP_PROXY",
        "ALL_PROXY",
        "https_proxy",
        "http_proxy",
        "all_proxy",
    ]
    .map(|name| (name, address.as_str()))
    .to_vec();
    vars.extend([("NO_PROXY", ""), ("no_proxy", "")]);
    let args = with(&base, &["--area", "us/county/99003"]);
    let out = env.run_raw(PKG, &env.store("proxied"), &args, &vars);
    assert!(out.status.success(), "{out:?}");
    assert!(server.requests() > 0);
    assert_eq!(proxy.log(), Vec::<String>::new());
}

#[test]
fn a_changed_file_is_refused_before_anything_is_written() {
    let Some(env) = env() else { return };
    let (server, base) = serve();
    let pinned = format!("{base}/2027.01");
    let args = with(&pinned, &["--area", "us/county/99003"]);
    let at = format!("/parcels/2027.01/{SAMPLE}");
    let whole = read(&format!("2027.01/{SAMPLE}"));

    // The same length with one byte of a column changed.
    let mut flipped = whole.clone();
    flipped[100] ^= 1;
    server.put(&at, flipped);
    refused(&env, &args, "SHA-256");
    // Another file, sound in itself, in place of this one.
    server.put(
        &at,
        read("2027.01/country=us/region=zz/jurisdiction=99001/part-0.parquet"),
    );
    refused(&env, &args, "the manifest says");
    server.put(&at, whole);

    let manifest: Value = serde_json::from_slice(&read("2027.01/manifest.json")).unwrap();
    let place = manifest["objects"]
        .as_array()
        .unwrap()
        .iter()
        .position(|o| o["path"] == SAMPLE)
        .unwrap();
    let serve_manifest = |edit: &dyn Fn(&mut Value)| {
        let mut m = manifest.clone();
        edit(&mut m);
        server.put("/parcels/2027.01/manifest.json", m.to_string().into_bytes());
    };
    serve_manifest(&|m| m["objects"][place]["license_class"] = json!("presumed"));
    refused(&env, &args, "licence class");
    serve_manifest(&|m| m["objects"][place]["source_ids"] = json!(["us-zz-example"]));
    refused(&env, &args, "list of sources");
    serve_manifest(&|m| m["version"] = json!("7.3"));
    refused(&env, &args, "version 7.3");
    // Pinned or not: latest.json states the manifest's digest.
    serve_manifest(&|m| m["created"] = json!("2027-01-21"));
    let _ = env.run_checked(PKG, &env.store("pinned"), &args);
    refused(
        &env,
        &with(&base, &["--area", "us/county/99003"]),
        "size or digest",
    );
}

#[test]
fn a_release_that_is_gone_says_so() {
    let Some(env) = env() else { return };
    let (server, base) = serve();
    let gone = format!("{base}/2026.12");
    let never = format!("{base}/2026.07");
    let withdrawn =
        format!("release 2026.12 was withdrawn from {base}. The current release is 2027.01");
    refused(&env, &with(&gone, COUNTY), &withdrawn);
    // A bucket that hides what is missing answers 403.
    server.forbid("/parcels/2026.12/manifest.json");
    refused(&env, &with(&gone, COUNTY), &withdrawn);
    refused(
        &env,
        &with(&never, COUNTY),
        &format!("there is no release 2026.07 at {base}. The current release is 2027.01"),
    );
    server.remove("/parcels/latest.json");
    let out = env.run_raw(PKG, &env.store("bare"), &with(&never, COUNTY), &[]);
    let error = String::from_utf8_lossy(&out.stderr).into_owned();
    assert!(
        error.contains(&format!("there is no release 2026.07 at {base}"))
            && !error.contains("current release"),
        "{error}"
    );
    refused(&env, &with(&base, COUNTY), "latest.json is missing");
    refused(&env, &with("latest", COUNTY), "no public release");
    refused(
        &env,
        &with("http://data.example.org/parcels", COUNTY),
        "use https",
    );
}

/// The arguments of the continuation a run printed, without `--json`.
fn continuation_args(run: &Value) -> Vec<String> {
    let command = run["continuation"].as_str().expect("a continuation");
    command
        .strip_prefix(&format!("relate run {PKG} "))
        .and_then(|c| c.strip_suffix(" -d <store>"))
        .unwrap_or_else(|| panic!("{command}"))
        .split(' ')
        .filter(|a| *a != "--json")
        .map(|a| a.trim_matches('\'').to_string())
        .collect()
}

#[test]
fn windows_over_a_release_add_up_and_stay_with_it() {
    let Some(env) = env() else { return };
    let (server, base) = serve();
    let pinned = format!("{base}/2027.01");
    let records = ["--history", "--sales", "--provenance"];
    let full = env.store("full");
    let _ = env.run_checked(PKG, &full, &with(&pinned, &[COUNTY, &records].concat()));

    let windowed = env.store("windowed");
    // The first run reads the current release and names it in the next.
    let first = [COUNTY, &records, &["--max-rows", "9"]].concat();
    let mut args: Vec<String> = with(&base, &first).iter().map(|a| a.to_string()).collect();
    let mut runs = 0;
    loop {
        let given: Vec<&str> = args.iter().map(String::as_str).collect();
        let run = env.run_checked(PKG, &windowed, &given);
        runs += 1;
        if run["continuation"].is_null() {
            break;
        }
        args = continuation_args(&run);
        assert!(args.contains(&pinned), "{args:?}");
        // Another release may be current by now.
        server.remove("/parcels/latest.json");
    }
    assert_eq!(runs, 4);
    assert_eq!(contents(&env, &windowed), contents(&env, &full));
    refused(
        &env,
        &with(&base, &[COUNTY, &["--offset", "9"]].concat()),
        "--offset",
    );
}

#[test]
fn provenance_names_the_release_and_another_input_takes_it_away() {
    let Some(env) = env() else { return };
    let dir = fixture("parcels/release");
    let part = fixture(&format!("parcels/release/2027.01/{SAMPLE}"));
    let store = env.store("provenance");
    let named = |id: &str| {
        env.count(
            &store,
            &format!("MATCH (p:Parcel) WHERE p.releaseId = '{id}' RETURN count(p) AS c"),
        )
    };
    let area = ["--area", "us/county/99003", "--provenance"];
    let _ = env.run_checked(PKG, &store, &with(&dir, &area));
    assert_eq!(named("2027.01"), 12);
    // Without the flag the id stays as it is.
    let _ = env.run_checked(PKG, &store, &[&part]);
    assert_eq!(named("2027.01"), 12);
    let _ = env.run_checked(PKG, &store, &[&part, "--provenance"]);
    assert_eq!(named("2027.01"), 0);
}

#[test]
fn plans_and_listings_of_a_release_write_nothing() {
    let Some(env) = env() else { return };
    let (server, base) = serve();
    let store = env.store("read-only");
    let _ = env.run_checked(PKG, &store, &with(&base, &["--area", "gb/lad/E09999001"]));
    let before = env.totals(&store);

    server.reset();
    let run = env.run_json(PKG, &store, &with(&base, &[COUNTY, &["--plan"]].concat()));
    assert_eq!(run["recorded"], false);
    let plan = &run["details"]["plan"];
    assert_eq!(plan["release"], "2027.01");
    assert_eq!(plan["rowUpperBound"], 32);
    assert_eq!(plan["openMemoryBytes"], 32 * 2_900);
    assert_eq!(plan["fileCount"], 2);
    let planned = server.body_bytes();
    assert_eq!(plan["metadataBytes"], planned);
    assert_eq!(plan["networkBytes"], planned);
    // Of an object the plan fetched the footer alone: the two small
    // requests that end the file, and not the file.
    for file in plan["files"].as_array().unwrap() {
        let name = file["source"].as_str().unwrap();
        let body = read(&format!("2027.01/{name}"));
        let end = body.len() - 8;
        let footer = u32::from_le_bytes(body[end..end + 4].try_into().unwrap()) as usize;
        let log: Vec<String> = server.log();
        let log: Vec<&String> = log.iter().filter(|l| l.contains(name)).collect();
        assert_eq!(log.len(), 2, "{log:?}");
        assert!(log[0].ends_with("bytes=-8"), "{log:?}");
        let front = format!("bytes={}-{}", end - footer, end - 1);
        assert!(log[1].ends_with(&front), "{log:?}");
        // The import fetches so small a file whole.
        assert_eq!(file["transferBytes"], json!(end - footer));
    }
    // The import receives what the plan did and what it said was to come.
    server.reset();
    let _ = env.run_checked(PKG, &env.store("as-planned"), &with(&base, COUNTY));
    assert_eq!(
        json!(server.body_bytes() - planned),
        plan["transferBytes"],
        "{plan}"
    );
    for absent in ["parcels", "nodes", "relationships", "writeRows"] {
        assert!(plan.get(absent).is_none(), "{absent}");
        assert!(plan["unknown"].as_array().unwrap().contains(&json!(absent)));
    }
    let run = env.run_json(
        PKG,
        &store,
        &with(&base, &[COUNTY, &["--plan", "--max-rows", "4"]].concat()),
    );
    assert_eq!(run["details"]["plan"]["rowUpperBound"], 4);

    // The index answers the bare listing, and no object is opened.
    server.reset();
    let run = env.run_json(PKG, &store, &with(&base, &["--list-areas"]));
    assert_eq!(run["details"]["parcels"], 61);
    let log = server.log();
    assert!(!log.iter().any(|l| l.contains("/part-")), "{log:?}");
    let kind = |run: &Value, area: &str| -> Value {
        let areas = run["details"]["areas"].as_array().unwrap();
        let found = areas.iter().find(|a| a["area"] == area);
        found.cloned().unwrap_or(Value::Null)
    };
    let county = kind(&run, "us/county");
    assert_eq!(county["listed"][0]["code"], "99001");
    assert_eq!(county["listed"][0]["parcels"], 32);
    let order: Vec<&str> = run["details"]["areas"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| &a["area"].as_str().unwrap()[..2])
        .collect();
    let mut sorted = order.clone();
    sorted.sort_by_key(|c| ["us", "ca", "gb"].iter().position(|k| k == c));
    assert_eq!(order, sorted);

    let run = env.run_json(
        PKG,
        &store,
        &with(&base, &["--list-areas", "--area-name", "SAMPLE"]),
    );
    let found = kind(&run, "us/county");
    assert_eq!(found["codes"], 1);
    assert_eq!(found["listed"][0]["name"], "Sample County");
    assert_eq!(found["listed"][0]["code"], "99003");

    // With a selector the parcels are counted, and named from the index.
    let run = env.run_json(
        PKG,
        &store,
        &with(
            &base,
            &[
                "--list-areas",
                "--bbox",
                "-87.4955,43.2005,-87.4935,43.2015",
            ],
        ),
    );
    assert_eq!(run["details"]["parcels"], 6);
    let county = kind(&run, "us/county");
    assert_eq!(
        county["listed"][1],
        json!({"code": "99003", "name": "Sample County", "parcels": 2})
    );
    assert_eq!(env.totals(&store), before);
}

#[test]
fn a_release_keeps_to_its_budgets() {
    let Some(env) = env() else { return };
    let (server, base) = serve();
    server.reset();
    let _ = env.run_checked(PKG, &env.store("free"), &with(&base, COUNTY));
    let all = server.body_bytes();
    let (under, exact) = ((all - 1).to_string(), all.to_string());
    refused(
        &env,
        &with(&base, &[COUNTY, &["--max-transfer-bytes", &under]].concat()),
        "--max-transfer-bytes",
    );
    let _ = env.run_checked(
        PKG,
        &env.store("exact"),
        &with(&base, &[COUNTY, &["--max-transfer-bytes", &exact]].concat()),
    );
    refused(
        &env,
        &with(&base, &[COUNTY, &["--max-decoded-bytes", "100"]].concat()),
        "--max-decoded-bytes",
    );
    refused(
        &env,
        &with(&base, &[COUNTY, &["--max-features", "31"]].concat()),
        "--max-features",
    );
    refused(
        &env,
        &with(
            &base,
            &[COUNTY, &["--plan", "--max-features", "31"]].concat(),
        ),
        "--max-features",
    );
}

#[test]
fn an_area_without_parcels_is_named_and_the_run_succeeds() {
    let Some(env) = env() else { return };
    let (_server, base) = serve();
    let store = env.store("none");
    let run = env.run_checked(PKG, &store, &with(&base, &["--area", "us/county/55025"]));
    assert_eq!(
        (&run["status"], &run["rowsSent"]),
        (&json!("complete"), &json!(0))
    );
    let warnings = run["warnings"].as_array().unwrap();
    assert_eq!(warnings.len(), 1, "{run}");
    assert!(warnings[0].as_str().unwrap().contains("us/county/55025"));
}
