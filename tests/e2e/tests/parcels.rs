//! `parcel-to-graph` against the real host, over the synthetic parcels of
//! `fixtures/parcels/`. The counts are those of its `expected.json`.
//! Skips without a relate binary.

use e2e::{fixture, Env};
use serde_json::{json, Value};
use std::path::Path;

const PKG: &str = "parcel-to-graph";
const COUNTY: &str = "normalised/country=us/region=zz/jurisdiction=99001";
const ALL_RECORDS: &[&str] = &["--owners", "--history", "--sales"];

fn parcels(part: &str) -> String {
    fixture(&format!("parcels/{part}"))
}

/// Install the package and start it once, one test at a time, so that no
/// session pays for the first start of a fresh executable.
fn env() -> Option<Env> {
    static ONE_AT_A_TIME: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let env = Env::new()?;
    let _turn = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    env.install(PKG);
    let started = env.run_raw(PKG, &env.store("first-start"), &[], &[]);
    assert!(
        !started.status.success(),
        "{PKG} without a path must refuse"
    );
    Some(env)
}

fn refused(env: &Env, store: &Path, args: &[&str], reason: &str) {
    let out = env.run_raw(PKG, store, args, &[]);
    let error = String::from_utf8_lossy(&out.stderr);
    assert!(
        !out.status.success() && error.contains(reason),
        "{args:?} should fail on '{reason}': {out:?}"
    );
}

fn warnings(summary: &Value) -> String {
    summary["warnings"].to_string()
}

/// Everything the importer wrote, as text, but the run records.
fn contents(env: &Env, store: &Path) -> String {
    [
        "MATCH (n) WHERE NOT n:GeoImportRun RETURN labels(n) AS l, properties(n) AS p \
         ORDER BY l[0], n.key",
        "MATCH (a)-[r]->(b) RETURN type(r) AS t, a.key AS f, b.key AS g, properties(r) AS p \
         ORDER BY t, f, g",
    ]
    .iter()
    .map(|q| env.query(store, q).to_string())
    .collect()
}

fn counts(env: &Env, store: &Path) -> Value {
    let n = |q: &str| env.count(store, q);
    json!({
        "parcels": n("MATCH (p:Parcel) RETURN count(p) AS c"),
        "stackLeads": n("MATCH (p:Parcel) WHERE p.stackLead RETURN count(p) AS c"),
        "owners": n("MATCH (o:Owner) RETURN count(o) AS c"),
        "ownedBy": n("MATCH (:Parcel)-[r:OWNED_BY]->(:Owner) RETURN count(r) AS c"),
        "assessments": n("MATCH (:Parcel)-[:HAS_ASSESSMENT]->(a:Assessment) RETURN count(a) AS c"),
        "sales": n("MATCH (:Parcel)-[:HAS_SALE]->(s:Sale) RETURN count(s) AS c"),
    })
}

/// The arguments of the continuation a run printed, without `--json`.
/// The fixtures' paths and values need no quotes.
fn continuation_args(summary: &Value) -> Vec<String> {
    let command = summary["continuation"].as_str().expect("a continuation");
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
fn every_fixture_reaches_its_expected_counts_and_a_second_run_changes_nothing() {
    let Some(env) = env() else { return };
    let text = std::fs::read_to_string(fixture("parcels/expected.json")).unwrap();
    let expected: Value = serde_json::from_str(&text).unwrap();
    for (name, expected) in expected["import"].as_object().unwrap() {
        // `<profile>/<country>[/<jurisdiction>]`
        let mut path = name.splitn(3, '/');
        let (profile, country) = (path.next().unwrap(), path.next().unwrap());
        let region = if country == "gb" { "eng" } else { "zz" };
        let mut dir = format!("{profile}/country={country}");
        if let Some(jurisdiction) = path.next() {
            dir.push_str(&format!("/region={region}/jurisdiction={jurisdiction}"));
        }
        let store = env.store(&name.replace('/', "-"));
        let source = parcels(&dir);
        let args = [&[source.as_str()], ALL_RECORDS].concat();
        let summary = env.run_checked(PKG, &store, &args);
        assert_eq!(summary["status"], "complete", "{summary}");
        let mut expected = expected.clone();
        expected
            .as_object_mut()
            .unwrap()
            .remove("touchingLeadPairs");
        assert_eq!(counts(&env, &store), expected, "{name}");

        let before = contents(&env, &store);
        let again = env.run_checked(PKG, &store, &args);
        for quiet in [
            "nodesCreated",
            "relationshipsCreated",
            "relationshipsDeleted",
        ] {
            assert_eq!(again[quiet], 0, "{name}: {quiet}");
        }
        assert_eq!(contents(&env, &store), before, "{name}");
    }
}

#[test]
fn a_parcel_follows_the_convention_and_the_contract() {
    let Some(env) = env() else { return };
    let store = env.store("shape");
    let source = parcels(COUNTY);
    let summary = env.run_checked(PKG, &store, &[&source]);
    let rows = env.query(
        &store,
        "MATCH (p:Parcel {key: 'us/99001/000-100'}) RETURN properties(p) AS p, \
         p.loc.srid AS srid",
    );
    let p = &rows[0]["p"];
    assert_eq!(rows[0]["srid"], 4326);
    for (name, expected) in [
        ("parcelId", json!("000-100")),
        ("source", json!("us-zz-example")),
        ("rollYear", json!(2026)),
        ("geomType", json!("Polygon")),
        ("srid", json!(4326)),
        ("useClass", json!("residential")),
        ("lastSaleDate", json!("2024-05-24")),
        ("ownerKind", json!("company")),
        ("stackLead", json!(true)),
        ("areaCounty", json!("99001")),
    ] {
        assert_eq!(p[name], expected, "{name}: {p}");
    }
    assert!(p["areaM2"].as_f64().unwrap() > 0.0);
    // A null column writes no property, and nothing unasked is written.
    let p = p.as_object().unwrap();
    for absent in [
        "address",
        "sourceSrid",
        "retrieved",
        "raw",
        "areaLad",
        "ownerName",
    ] {
        assert!(!p.contains_key(absent), "{absent}: {p:?}");
    }
    assert_eq!(env.totals(&store).relationships, 0);
    // The run says whom to credit, in its summary and in the store.
    assert_eq!(summary["details"]["sources"][0]["id"], "us-zz-example");
    let run = env.query(&store, "MATCH (r:GeoImportRun) RETURN r.message AS m");
    assert!(
        run[0]["m"].as_str().unwrap().contains("us-zz-example ("),
        "{run}"
    );

    // A parcel its source publishes as a point has no area.
    let canada = env.store("points");
    let _ = env.run_checked(PKG, &canada, &[&parcels("normalised/country=ca")]);
    assert_eq!(
        env.query(
            &canada,
            "MATCH (p:Parcel) WHERE p.geomType = 'Point' RETURN count(p) AS n, \
             count(p.loc) AS loc, count(p.areaM2) AS area"
        ),
        json!([{"n": 2, "loc": 2, "area": 0}])
    );
}

#[test]
fn windows_add_up_to_one_full_run() {
    let Some(env) = env() else { return };
    let source = parcels("normalised/country=us");
    for selection in [
        &[][..],
        &[
            "--area",
            "us/state/99",
            "--bbox",
            "-87.5,43.2,-87.49,43.203",
        ],
    ] {
        let base = [&[source.as_str()], ALL_RECORDS, selection].concat();
        let full = env.store(&format!("full{}", selection.len()));
        let _ = env.run_checked(PKG, &full, &base);
        let windowed = env.store(&format!("windowed{}", selection.len()));
        let mut args: Vec<String> = base.iter().map(|a| a.to_string()).collect();
        args.extend(["--max-rows".into(), "7".into()]);
        let mut runs = 0;
        loop {
            let given: Vec<&str> = args.iter().map(String::as_str).collect();
            let summary = env.run_checked(PKG, &windowed, &given);
            runs += 1;
            if summary["continuation"].is_null() {
                assert_eq!(summary["status"], "complete");
                break;
            }
            assert_eq!(summary["nextOffset"], 7 * runs, "{summary}");
            args = continuation_args(&summary);
        }
        assert!(runs > 2, "{runs} runs");
        assert_eq!(contents(&env, &windowed), contents(&env, &full));
    }
}

#[test]
fn the_selection_flags_choose_parcels() {
    let Some(env) = env() else { return };
    let source = parcels("normalised");
    let shape = env.path("area.geojson");
    std::fs::write(
        &shape,
        r#"{"type":"Polygon","coordinates":[[[-87.4999,43.2001],[-87.4985,43.2001],[-87.4999,43.2015],[-87.4999,43.2001]]]}"#,
    )
    .unwrap();
    let all = env.store("everything");
    let _ = env.run_checked(PKG, &all, &[&source]);
    let wkt = "POLYGON((-87.4999 43.2001,-87.4985 43.2001,-87.4999 43.2015,-87.4999 43.2001))";
    for (name, flags, query) in [
        (
            "one-area",
            vec!["--area", "us/tract/99001000100"],
            "p.areaTract = '99001000100'",
        ),
        // Repeats are a union, across countries.
        (
            "two-areas",
            vec!["--area", "us/county/99003", "--area", "gb/lad/E09999001"],
            "p.areaCounty = '99003' OR p.areaLad = 'E09999001'",
        ),
        // … and the area is where a parcel lies, not its partition.
        (
            "area-and-box",
            vec![
                "--area",
                "us/county/99001",
                "--bbox",
                "-87.4999,43.2001,-87.4985,43.2005",
            ],
            "p.areaCounty = '99001' AND p.bbox[0] <= -87.4985 AND p.bbox[2] >= -87.4999 \
             AND p.bbox[1] <= 43.2005 AND p.bbox[3] >= 43.2001",
        ),
        // The triangle meets three cells of the lattice, its box four.
        (
            "polygon-wkt",
            vec!["--polygon", wkt],
            "p.key IN ['us/99001/000-100', 'us/99001/001-100', 'us/99001/010-100']",
        ),
        (
            "polygon-file",
            vec!["--polygon", shape.to_str().unwrap()],
            "p.key IN ['us/99001/000-100', 'us/99001/001-100', 'us/99001/010-100']",
        ),
    ] {
        let store = env.store(name);
        let summary = env.run_checked(PKG, &store, &[&[source.as_str()], &flags[..]].concat());
        let keys = |store: &Path, test: &str| {
            env.query(
                store,
                &format!("MATCH (p:Parcel) WHERE {test} RETURN p.key AS k ORDER BY k"),
            )
        };
        let got = keys(&store, "true");
        assert!(!got.as_array().unwrap().is_empty(), "{name}: {summary}");
        assert_eq!(got, keys(&all, query), "{name}");
        if !name.starts_with("one") && !name.starts_with("two") {
            // The box statistics spare most of the files.
            let reader = &summary["details"]["reader"];
            assert!(
                reader["rowGroupsRead"].as_u64() < reader["rowGroups"].as_u64(),
                "{name}: {reader}"
            );
        }
    }
    refused(&env, &all, &[&source, "--area", "us/zip/99990"], "us/zcta");
    refused(
        &env,
        &all,
        &[&source, "--area", "us/county/9"],
        "us/county/",
    );
}

#[test]
fn fields_label_provenance_and_raw_shape_the_node() {
    let Some(env) = env() else { return };
    let full = parcels("full");
    let store = env.store("fields");
    let _ = env.run_checked(
        PKG,
        &store,
        &[
            &full,
            "--label",
            "Lot",
            "--field",
            "use",
            "--field",
            "total_value",
            "--provenance",
            "--raw-props",
        ],
    );
    let rows = env.query(
        &store,
        "MATCH (p:Lot {key: 'us/99001/001-100'}) RETURN properties(p) AS p",
    );
    let p = rows[0]["p"].as_object().unwrap();
    for present in ["parcelId", "source", "geom", "useCode", "totalValue", "raw"] {
        assert!(p.contains_key(present), "{present}: {p:?}");
    }
    assert_eq!(p["retrieved"], "2027-01-15");
    assert_eq!(p["raw"], r#"{"ZONING":"R-2"}"#);
    for absent in [
        "address",
        "landValue",
        "taxAmount",
        "areaCounty",
        "stackSize",
        "ownerKind",
    ] {
        assert!(!p.contains_key(absent), "{absent}: {p:?}");
    }
    assert_eq!(
        env.count(&store, "MATCH (p:Parcel) RETURN count(p) AS c"),
        0
    );

    // A later run with fewer fields leaves the others as they are.
    let _ = env.run_checked(PKG, &store, &[&full, "--label", "Lot", "--field", "tax"]);
    let rows = env.query(
        &store,
        "MATCH (p:Lot {key: 'us/99001/001-100'}) RETURN p.useCode AS u, p.taxYear AS t",
    );
    assert_eq!(rows, json!([{"u": "2", "t": 2026}]));

    // Money is never stored without its currency.
    for (field, property) in [
        ("tax", "taxAmount"),
        ("sale", "lastSalePrice"),
        ("land_value", "landValue"),
    ] {
        let store = env.store(&format!("money-{field}"));
        let _ = env.run_checked(PKG, &store, &[&full, "--field", field]);
        let rows = env.query(
            &store,
            &format!(
                "MATCH (p:Parcel) WHERE p.{property} IS NOT NULL \
                 RETURN count(p) > 0 AS some, count(p) = count(p.currency) AS all"
            ),
        );
        assert_eq!(rows, json!([{"some": true, "all": true}]), "{field}");
    }

    let summary = env.run_checked(PKG, &env.store("raw"), &[&parcels(COUNTY), "--raw-props"]);
    assert!(warnings(&summary).contains("full profile"), "{summary}");
    refused(&env, &store, &[&full, "--label", "Owner"], "--label Owner");
    refused(&env, &store, &[&full, "--field", "owner_name"], "--owners");
}

#[test]
fn a_withheld_name_makes_no_owner_and_a_later_file_replaces_the_links() {
    let Some(env) = env() else { return };
    let (public, full) = (parcels(COUNTY), parcels("full"));
    let store = env.store("public");
    let _ = env.run_checked(PKG, &store, &[&public, "--owners"]);
    // The public profile names companies and public bodies only.
    assert_eq!(
        env.query(
            &store,
            "MATCH (p:Parcel) WHERE NOT p.ownerKind IN ['company', 'government'] \
             OPTIONAL MATCH (p)-[r:OWNED_BY]->() RETURN count(p) > 0 AS some, count(r) AS links"
        ),
        json!([{"some": true, "links": 0}])
    );
    assert_eq!(
        env.count(
            &store,
            "MATCH (o:Owner) WHERE o.name CONTAINS 'Jordan' RETURN count(o) AS c"
        ),
        0
    );
    assert_eq!(
        env.count(
            &store,
            "MATCH ()-[r:OWNED_BY]->() WHERE r.mailing IS NOT NULL RETURN count(r) AS c"
        ),
        0
    );

    // The full file adds people, second owners and mailing addresses.
    let _ = env.run_checked(PKG, &store, &[&full, "--owners"]);
    let second = env.query(
        &store,
        "MATCH (:Parcel {key: 'us/99001/002-100'})-[r:OWNED_BY]->(o:Owner) \
         RETURN o.name AS name, r.rank AS rank, r.mailing AS mailing ORDER BY rank",
    );
    assert_eq!(
        second,
        json!([
            {"name": "Jordan Example", "rank": 1, "mailing": "PO Box 2, Exampleton"},
            {"name": "Riley Example", "rank": 2, "mailing": null},
        ])
    );
    // Back to the public file: a link it does not give is taken away. A
    // link to an owner that someone else keyed is not this package's.
    let add = env
        .cmd()
        .args(["query", "-d"])
        .arg(&store)
        .arg(
            "MATCH (p:Parcel {key: 'us/99001/002-100'}) \
             CREATE (p)-[:OWNED_BY]->(:Owner {key: 'mine'})",
        )
        .output()
        .unwrap();
    assert!(add.status.success(), "{add:?}");
    let _ = env.run_checked(PKG, &store, &[&public, "--owners"]);
    assert_eq!(
        env.count(
            &store,
            "MATCH (:Parcel)-[r:OWNED_BY]->(:Owner) RETURN count(r) AS c"
        ),
        14
    );
    // Without --owners, no link is read or changed.
    let _ = env.run_checked(PKG, &store, &[&public]);
    assert_eq!(env.totals(&store).relationships, 14);
}

#[test]
fn listing_and_planning_write_nothing() {
    let Some(env) = env() else { return };
    let source = parcels("normalised");
    let store = env.store("read-only");
    // A store that exists, so that the totals mean something.
    let _ = env.run_checked(PKG, &store, &[&parcels("normalised/country=gb")]);
    let before = env.totals(&store);

    let listed = env.run_json(PKG, &store, &[&source, "--list-areas"]);
    assert_eq!(
        (&listed["recorded"], &listed["rowsSent"]),
        (&json!(false), &json!(0))
    );
    assert_eq!(listed["details"]["parcels"], 55);
    let counties = listed["details"]["areas"]
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["area"] == "us/county")
        .unwrap();
    assert_eq!(
        counties["listed"],
        json!([{"code": "99001", "parcels": 31}, {"code": "99003", "parcels": 12}])
    );
    let text = env.run_ext(
        PKG,
        &store,
        &[&source, "--list-areas", "--area", "us/county/99003"],
    );
    assert!(text.contains("us/county/99003 (12)"), "{text}");
    refused(
        &env,
        &store,
        &[&source, "--list-areas", "--owners"],
        "--list-areas",
    );

    let args = [&[source.as_str(), "--plan"], ALL_RECORDS].concat();
    let planned = env.run_json(PKG, &store, &args);
    assert_eq!(planned["recorded"], false);
    let plan = &planned["details"]["plan"];
    assert_eq!(plan["parcels"], 55);
    assert_eq!(plan["openMemoryBytes"], 55 * 2_900);
    assert_eq!(env.totals(&store), before);
    assert!(env.run_ext(PKG, &store, &args).contains("estimate"));

    // The plan of an empty store is what the import then does.
    let fresh = env.store("planned");
    let done = env.run_checked(PKG, &fresh, &[&[source.as_str()], ALL_RECORDS].concat());
    assert_eq!(plan["nodes"], done["nodesCreated"]);
    assert_eq!(plan["relationships"], done["relationshipsCreated"]);
    assert_eq!(plan["writeRows"], done["rowsSent"]);

    // With owners stored, the import also sends a row per parcel to take
    // former links away. The plan counts it, so its figure is a budget.
    let planned = env.run_json(PKG, &fresh, &args);
    let rows = planned["details"]["plan"]["writeRows"].as_u64().unwrap();
    assert_eq!(rows, plan["writeRows"].as_u64().unwrap() + 55);
    let (under, exact) = ((rows - 1).to_string(), rows.to_string());
    let import = [&[source.as_str()], ALL_RECORDS].concat();
    for plan in [&[][..], &["--plan"]] {
        refused(
            &env,
            &fresh,
            &[&import[..], plan, &["--max-features", &under]].concat(),
            "--max-features",
        );
    }
    let again = env.run_checked(
        PKG,
        &fresh,
        &[&import[..], &["--max-features", &exact]].concat(),
    );
    assert_eq!(again["rowsSent"], rows);
    // Without --owners there is no such row.
    let planned = env.run_json(PKG, &fresh, &[&source, "--plan"]);
    assert_eq!(planned["details"]["plan"]["writeRows"], 55);
}

#[test]
fn budgets_refuse_before_a_row_is_written() {
    let Some(env) = env() else { return };
    let source = parcels(COUNTY);
    let store = env.store("budgets");
    let plan = env.run_json(PKG, &store, &[&source, "--plan"]);
    let size = plan["details"]["plan"]["uploadBytes"].as_u64().unwrap();
    let (under, exact) = ((size - 1).to_string(), size.to_string());
    refused(
        &env,
        &store,
        &[&source, "--max-transfer-bytes", &under],
        "--max-transfer-bytes",
    );
    refused(
        &env,
        &store,
        &[&source, "--max-decoded-bytes", "100"],
        "--max-decoded-bytes",
    );
    refused(
        &env,
        &store,
        &[&source, "--max-features", "30"],
        "--max-features",
    );
    refused(
        &env,
        &store,
        &[&source, "--plan", "--max-features", "30"],
        "--max-features",
    );
    assert_eq!(
        env.count(&store, "MATCH (p:Parcel) RETURN count(p) AS c"),
        0
    );
    let ok = env.run_checked(
        PKG,
        &store,
        &[
            &source,
            "--max-transfer-bytes",
            &exact,
            "--max-features",
            "31",
        ],
    );
    assert_eq!(ok["rowsSent"], 31);
}

#[test]
fn a_full_store_stops_the_run_where_it_can_go_on() {
    let Some(env) = env() else { return };
    let source = parcels(COUNTY);
    let store = env.store("full");
    let args = [&[source.as_str()], ALL_RECORDS].concat();
    let before = env.totals(&store);
    let limit = [("RELATE_LOGICAL_GRAPH_SIZE_LIMIT", "20000")];
    let stopped = env.run_json_env(PKG, &store, &args, &limit);
    env.assert_summary_matches_store(&store, before, &stopped);
    assert_eq!(stopped["status"], "capacity", "{stopped}");
    // Nothing of the first chunk is taken as done, so the next run, with
    // room, reads it again and the store ends up as one full run leaves it.
    assert_eq!(stopped["nextOffset"], 0, "{stopped}");
    let next = continuation_args(&stopped);
    let next: Vec<&str> = next.iter().map(String::as_str).collect();
    let _ = env.run_checked(PKG, &store, &next);
    let whole = env.store("whole");
    let _ = env.run_checked(PKG, &whole, &args);
    assert_eq!(contents(&env, &store), contents(&env, &whole));
}

#[test]
fn a_parcel_over_the_vertex_cap_is_skipped_and_named() {
    let Some(env) = env() else { return };
    let source = parcels(COUNTY);
    let store = env.store("cap");
    let summary = env.run_checked(PKG, &store, &[&source, "--max-vertices", "5"]);
    let skipped = summary["skipped"].as_i64().unwrap();
    assert!(
        skipped > 0 && warnings(&summary).contains("us/99001/043-100"),
        "{summary}"
    );
    assert_eq!(
        env.count(&store, "MATCH (p:Parcel) RETURN count(p) AS c"),
        31 - skipped
    );
    // The plan leaves out the same parcels, and their records.
    for thinned in [&[][..], &["--simplify-m", "1"]] {
        let args = [
            &[source.as_str(), "--max-vertices", "5"],
            ALL_RECORDS,
            thinned,
        ]
        .concat();
        let planned = env.run_json(PKG, &store, &[&args[..], &["--plan"]].concat());
        let plan = &planned["details"]["plan"];
        let fresh = env.store(&format!("cap-plan{}", thinned.len()));
        let done = env.run_checked(PKG, &fresh, &args);
        assert_eq!(planned["skipped"], done["skipped"]);
        assert_eq!(planned["warnings"], done["warnings"]);
        assert_eq!(plan["nodes"], done["nodesCreated"]);
        assert_eq!(plan["relationships"], done["relationshipsCreated"]);
    }
    // It still has its place in the window.
    let windowed = env.store("cap-window");
    let first = env.run_checked(
        PKG,
        &windowed,
        &[&source, "--max-vertices", "5", "--max-rows", "30"],
    );
    assert_eq!(first["nextOffset"], 30);
    refused(
        &env,
        &store,
        &[&source, "--max-vertices", "5", "--strict"],
        "(--strict)",
    );
    refused(
        &env,
        &store,
        &[&source, "--max-vertices", "5", "--strict", "--plan"],
        "(--strict)",
    );
    let coarse = env.run_checked(PKG, &store, &[&source, "--simplify-m", "1"]);
    assert_eq!(
        (&coarse["skipped"], &coarse["rowsSent"]),
        (&json!(0), &json!(31))
    );
}

/// The stack fields exist so that adjacency is not dominated by units
/// that share one footprint.
#[test]
fn adjacency_over_stack_leads_matches_the_fixture() {
    let Some(env) = env() else { return };
    env.install("geo-enrich");
    let store = env.store("touches");
    let _ = env.run_checked(PKG, &store, &[&parcels(COUNTY)]);
    let _ = env.run_checked(
        "geo-enrich",
        &store,
        &[
            "--from",
            "Parcel",
            "--predicate",
            "touches",
            "--from-where",
            "n.stackLead",
            "--to-where",
            "n.stackLead",
        ],
    );
    let text = std::fs::read_to_string(fixture("parcels/expected.json")).unwrap();
    let expected: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(
        env.count(
            &store,
            "MATCH (a:Parcel)-[r:TOUCHES]->(b:Parcel) WHERE a.stackLead AND b.stackLead \
             RETURN count(r) AS c"
        ),
        expected["import"]["normalised/us/99001"]["touchingLeadPairs"]
            .as_i64()
            .unwrap()
    );
}

#[test]
fn what_is_not_a_parcel_file_is_refused() {
    let Some(env) = env() else { return };
    let store = env.store("refused");
    for (path, says) in [
        (fixture("overture/places"), "no 'parcels:schema' metadata"),
        (fixture("parcels/raw"), "holds no part-<n>.parquet"),
        (
            "https://example.org/parcels/".to_string(),
            "local files only",
        ),
        (env.path("absent").display().to_string(), "No such file"),
    ] {
        refused(&env, &store, &[&path], says);
    }
    assert_eq!(
        env.count(&store, "MATCH (p:Parcel) RETURN count(p) AS c"),
        0
    );
}
