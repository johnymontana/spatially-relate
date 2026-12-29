//! `overture-to-graph` against the real host, over the synthetic
//! Overture-shaped GeoParquet fixtures of `fixtures/overture/` (drawn in
//! its README; written by the package's `overture-fixture` example).
//! Skips without a relate binary.
//!
//! Each test names the review finding it would have failed on.

use e2e::{fixture, Env};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::Path;

const PKG: &str = "overture-to-graph";

/// Install a package into `env` and start it once, one test at a time.
///
/// Each environment gets its own copy of the executable, and macOS vets
/// a new executable the first time it runs (most of a second for a debug
/// build that links the Parquet reader). A dozen tests starting at once
/// queue behind each other there, and the last of them misses the host's
/// ten-second deadline for an extension's first request. Paying that
/// cost serially, in a run that fails on its missing flags before it
/// reads or writes anything, keeps the suite independent of how many
/// tests the machine runs side by side.
fn install(env: &Env, package: &str) {
    static ONE_AT_A_TIME: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _turn = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    env.install(package);
    let started = env.run_raw(package, &env.store("first-start"), &[], &[]);
    assert!(
        !started.status.success(),
        "{package} with no flags must refuse"
    );
}

fn places() -> String {
    fixture("overture/places")
}

fn transportation() -> String {
    fixture("overture/transportation")
}

fn divisions() -> String {
    fixture("overture/divisions")
}

/// Every row of a query as one collected list (`relate query` caps its
/// output under an agent harness, so long results are aggregated).
fn collected(env: &Env, store: &Path, query: &str) -> Vec<Value> {
    let rows = env.query(store, query);
    let rows = rows.as_array().unwrap();
    assert_eq!(rows.len(), 1, "one aggregated row from: {query}");
    rows[0]["rows"]
        .as_array()
        .unwrap_or_else(|| panic!("no `rows` list from: {query}"))
        .clone()
}

fn phase<'a>(summary: &'a Value, name: &str) -> &'a Value {
    summary["phases"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["name"] == name)
        .unwrap_or_else(|| panic!("no phase {name}: {summary}"))
}

fn warnings(summary: &Value) -> String {
    summary["warnings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|w| w.as_str().unwrap())
        .collect::<Vec<_>>()
        .join(" | ")
}

fn sorted_strings(mut rows: Vec<Value>) -> Vec<String> {
    let mut out: Vec<String> = rows
        .drain(..)
        .map(|v| v.as_str().unwrap().to_string())
        .collect();
    out.sort();
    out
}

/// The arguments of the continuation a windowed run printed: everything
/// between `relate run overture-to-graph` and `-d <store>`, without
/// `--json` (`run_checked` adds its own). The fixtures' paths and flag
/// values need no shell quoting.
fn continuation_args(summary: &Value) -> Vec<String> {
    let text = summary["continuation"]
        .as_str()
        .unwrap_or_else(|| panic!("no continuation in {summary}"));
    let words: Vec<&str> = text.split_whitespace().collect();
    assert_eq!(&words[..3], ["relate", "run", PKG], "{text}");
    let end = words.iter().rposition(|w| *w == "-d").expect("-d <store>");
    words[3..end]
        .iter()
        .filter(|w| **w != "--json")
        .map(|w| w.to_string())
        .collect()
}

/// Run, then follow each printed continuation until a run is complete.
fn run_to_completion(env: &Env, store: &Path, args: &[&str]) -> Vec<Value> {
    let mut summaries = vec![env.run_checked(PKG, store, args)];
    for _ in 0..50 {
        let last = summaries.last().unwrap();
        if last["status"] != "window" {
            break;
        }
        let next = continuation_args(last);
        let next: Vec<&str> = next.iter().map(String::as_str).collect();
        summaries.push(env.run_checked(PKG, store, &next));
    }
    assert_eq!(summaries.last().unwrap()["status"], "complete");
    summaries
}

// ---- places and buildings ---------------------------------------------------

/// Every place of a store with all its properties, as comparable lines.
fn place_lines(env: &Env, store: &Path) -> Vec<String> {
    sorted_strings(collected(
        env,
        store,
        "MATCH (p:Place) RETURN collect(p.key + ' ' + p.name + ' ' + p.category + ' ' + \
         coalesce(p.address, '-') + ' ' + coalesce(p.brand, '-') + ' ' + p.geom) AS rows",
    ))
}

#[test]
fn places_report_what_they_wrote_and_keep_their_attributes() {
    let Some(env) = Env::new() else {
        return;
    };
    install(&env, PKG);
    let store = env.store("places");
    let summary = env.run_checked(PKG, &store, &[&places(), "--theme", "places"]);
    assert_eq!(summary["status"], "complete");

    // F-07: the summary used to say "imported 0 Overture places" with
    // every place written. The counts are the host's now.
    assert_eq!(phase(&summary, "places")["rowsSent"], 10);
    assert_eq!(phase(&summary, "places")["nodesCreated"], 10);
    assert_eq!(summary["nodesCreated"], 10);
    let message = summary["message"].as_str().unwrap();
    assert!(
        message.starts_with("merged 10 places into :Place (10 created) from "),
        "{message}"
    );
    assert_eq!(env.count(&store, "MATCH (p:Place) RETURN count(p)"), 10);
    // The directory's two part files were read as one source, and the
    // one record that is not a geometry was skipped and named.
    assert_eq!(summary["details"]["reader"]["files"], 2);
    assert_eq!(summary["skipped"], 1);
    assert!(warnings(&summary).contains("place-bad"), "{summary}");

    // F-11: 0 of 19,689 places had a name; addresses, brand and contact
    // details were dropped with the nested columns.
    assert_eq!(
        env.count(
            &store,
            "MATCH (p:Place) WHERE p.name IS NOT NULL RETURN count(p)"
        ),
        10
    );
    assert_eq!(
        env.count(
            &store,
            "MATCH (p:Place) WHERE p.address IS NOT NULL AND p.locality = 'Rivertown' \
             AND p.region = 'TL-NR' AND p.postcode = '97200' AND p.country = 'TL' \
             RETURN count(p)"
        ),
        9,
        "place-07 has no address"
    );
    let first = env.query(
        &store,
        "MATCH (p:Place {key: 'place-00'}) RETURN p.name AS name, p.category AS category, \
         p.categoriesAlternate AS alternates, p.categoryHierarchy AS hierarchy, \
         p.basic_category AS basic, p.address AS address, p.locality AS locality, \
         p.brand AS brand, p.website AS website, p.phone AS phone, p.email AS email, \
         p.confidence AS confidence, p.source AS source, p.operatingStatus AS status, \
         p.geom AS geom, p.geomType AS type, p.srid AS srid, p.loc.longitude AS lon",
    );
    assert_eq!(
        first[0],
        json!({
            "name": "Lattice Coffee", "category": "cafe",
            "alternates": ["point_of_interest"], "hierarchy": ["food_and_drink", "cafe"],
            "basic": "food_and_drink", "address": "100 Lattice St", "locality": "Rivertown",
            "brand": "Brand 0", "website": "https://place0.example/",
            "phone": "+15035550100", "email": "hello@place0.example", "confidence": 0.5,
            "source": "meta", "status": "open", "geom": "POINT(-122.68 45.5201)",
            "type": "Point", "srid": 4326, "lon": -122.68,
        })
    );
    // What a place does not have is absent, not empty.
    let plain = env.query(
        &store,
        "MATCH (p:Place {key: 'place-07'}) RETURN p.address AS address, p.brand AS brand, \
         p.website AS website, p.operatingStatus AS status, p.categoriesAlternate AS alternates",
    );
    assert_eq!(
        plain[0],
        json!({"address": null, "brand": null, "website": null, "status": null,
               "alternates": null})
    );
    // Nothing nested is stored unasked.
    assert_eq!(
        env.count(
            &store,
            "MATCH (p:Place) WHERE p.raw_names IS NOT NULL RETURN count(p)"
        ),
        0
    );

    // A re-run sends the same rows and creates nothing.
    let again = env.run_checked(PKG, &store, &[&places(), "--theme", "places"]);
    assert_eq!(again["nodesCreated"], 0);
    assert_eq!(again["rowsSent"], 10);
    assert!(
        again["message"]
            .as_str()
            .unwrap()
            .starts_with("merged 10 places into :Place (0 created)"),
        "{again}"
    );

    // --raw-props adds the nested columns whole, as JSON strings.
    let raw = env.run_checked(
        PKG,
        &store,
        &[&places(), "--theme", "places", "--raw-props"],
    );
    assert_eq!(raw["nodesCreated"], 0);
    let json_props = raw["details"]["jsonProps"].as_array().unwrap();
    assert!(json_props.contains(&json!("raw_names")), "{raw}");
    assert!(json_props.contains(&json!("raw_addresses")), "{raw}");
    let kept = env.query(
        &store,
        "MATCH (p:Place {key: 'place-00'}) RETURN p.raw_names AS names, \
         p.raw_websites AS websites, p.name AS name, p.version AS version",
    );
    let names: Value = serde_json::from_str(kept[0]["names"].as_str().unwrap()).unwrap();
    assert_eq!(names, json!({"primary": "Lattice Coffee"}));
    assert_eq!(
        kept[0]["websites"],
        json!(["https://place0.example/", "https://second.example/"])
    );
    assert_eq!(kept[0]["name"], "Lattice Coffee");
    assert_eq!(kept[0]["version"], 1);
}

#[test]
fn a_bbox_prunes_row_groups_and_selects_exactly() {
    let Some(env) = Env::new() else {
        return;
    };
    install(&env, PKG);
    let store = env.store("bbox");
    // The three westernmost places.
    let summary = env.run_checked(
        PKG,
        &store,
        &[
            &places(),
            "--theme",
            "places",
            "--bbox",
            "-122.6805,45.5195,-122.679,45.5215",
        ],
    );
    assert_eq!(summary["status"], "complete");
    assert_eq!(phase(&summary, "places")["nodesCreated"], 3);
    assert_eq!(
        sorted_strings(collected(
            &env,
            &store,
            "MATCH (p:Place) RETURN collect(p.key) AS rows"
        )),
        ["place-00", "place-01", "place-02"]
    );
    // F-35: the reader used to decode every row of every file. One row
    // group of four holds those places; the others are never read (and
    // the unreadable record in one of them is not this run's to report).
    let reader = &summary["details"]["reader"];
    assert_eq!(reader["rowGroups"], 4);
    assert_eq!(reader["rowGroupsRead"], 1);
    assert_eq!(summary["skipped"], 0);
}

#[test]
fn windows_over_part_files_equal_one_run() {
    // F-32: `--max-rows` and `--offset` were applied to each part file
    // separately, and `nextOffset` was the last file's count.
    let Some(env) = Env::new() else {
        return;
    };
    install(&env, PKG);
    let whole = env.store("whole");
    env.run_checked(PKG, &whole, &[&places(), "--theme", "places"]);

    let parts = env.store("parts");
    let runs = run_to_completion(
        &env,
        &parts,
        &[&places(), "--theme", "places", "--max-rows", "4"],
    );
    assert_eq!(runs.len(), 3, "4 + 4 + 2 of the ten places");
    assert_eq!(runs[0]["nextOffset"], 4);
    assert_eq!(runs[1]["nextOffset"], 8);
    assert_eq!(runs[2]["nextOffset"], Value::Null);
    let continuation = runs[0]["continuation"].as_str().unwrap();
    assert!(
        continuation.ends_with("--theme places --max-rows 4 --json --offset 4 -d <store>"),
        "{continuation}"
    );
    let created: Vec<i64> = runs
        .iter()
        .map(|r| r["nodesCreated"].as_i64().unwrap())
        .collect();
    assert_eq!(created, [4, 4, 2]);
    // The second window runs across the boundary between the part files
    // (five places each).
    let second = env.store("second");
    env.run_checked(
        PKG,
        &second,
        &[
            &places(),
            "--theme",
            "places",
            "--max-rows",
            "4",
            "--offset",
            "4",
        ],
    );
    assert_eq!(
        sorted_strings(collected(
            &env,
            &second,
            "MATCH (p:Place) RETURN collect(p.key) AS rows"
        )),
        ["place-04", "place-05", "place-06", "place-07"]
    );
    // The skipped record is reported by exactly one window.
    let skipped: i64 = runs.iter().map(|r| r["skipped"].as_i64().unwrap()).sum();
    assert_eq!(skipped, 1);

    let (a, b) = (place_lines(&env, &whole), place_lines(&env, &parts));
    assert_eq!(a.len(), 10);
    assert_eq!(a, b, "the windows wrote something else than one run");
}

/// Every address of a store, as comparable lines.
fn address_lines(env: &Env, store: &Path) -> Vec<String> {
    sorted_strings(collected(
        env,
        store,
        "MATCH (a:Address) RETURN collect(a.key + ' ' + coalesce(a.address, '-') + ' ' + \
         coalesce(a.locality, '-') + ' ' + a.geom) AS rows",
    ))
}

/// The addresses theme: one point per address with its parts, and a
/// typed address resolved to a coordinate by an ordinary query.
#[test]
fn addresses_are_points_a_query_can_look_up() {
    let Some(env) = Env::new() else { return };
    install(&env, PKG);
    let store = env.store("addresses");
    let source = fixture("overture/addresses");
    let s = env.run_checked(PKG, &store, &[&source, "--theme", "addresses"]);
    assert_eq!(s["status"], "complete", "{s}");
    assert_eq!(s["nodesCreated"], 6, "{s}");
    assert_eq!(s["skipped"], 0, "{s}");
    assert_eq!(phase(&s, "addresses")["nodesCreated"], 6);
    let full = address_lines(&env, &store);
    assert_eq!(full.len(), 6);
    assert!(
        full.contains(&"addr-03 120 Main St Apt 2 Rivertown POINT(-122.6791 45.5202)".to_string()),
        "{full:?}"
    );
    // No number: the line is the street. No levels: no locality.
    assert!(
        full.iter()
            .any(|l| l.starts_with("addr-04 Main St Rivertown ")),
        "{full:?}"
    );
    assert!(
        full.iter().any(|l| l.starts_with("addr-05 150 Main St - ")),
        "{full:?}"
    );

    // Geocoding is a lookup on stored parts.
    let hit = env.query(
        &store,
        "MATCH (a:Address {number: '110', street: 'Main St'}) \
         RETURN a.key AS key, a.loc.longitude AS lon, a.loc.latitude AS lat, a.levels AS levels, \
                a.postcode AS postcode, a.source AS source",
    );
    assert_eq!(
        hit,
        json!([{"key": "addr-01", "lon": -122.6795, "lat": 45.5202,
                "levels": ["TL-NR", "Rivertown"], "postcode": "97200", "source": "OpenAddresses"}])
    );

    // A re-run merges; windows equal the full run.
    let again = env.run_checked(PKG, &store, &[&source, "--theme", "addresses"]);
    assert_eq!(again["nodesCreated"], 0, "{again}");
    let windowed = env.store("addresses-windowed");
    let runs = run_to_completion(
        &env,
        &windowed,
        &[&source, "--theme", "addresses", "--max-rows", "4"],
    );
    assert_eq!(runs.len(), 2);
    assert_eq!(address_lines(&env, &windowed), full);

    // A polygon theme's flag is refused, not ignored.
    let out = env.run_raw(
        PKG,
        &env.store("addresses-refused"),
        &[&source, "--theme", "addresses", "--simplify-m", "5"],
        &[],
    );
    assert!(!out.status.success());
}

#[test]
fn buildings_keep_their_attributes() {
    let Some(env) = Env::new() else {
        return;
    };
    install(&env, PKG);
    let store = env.store("buildings");
    let file = fixture("overture/buildings.parquet");
    let summary = env.run_checked(PKG, &store, &[&file, "--theme", "buildings"]);
    // F-07: "imported 0 Overture buildings".
    assert_eq!(phase(&summary, "buildings")["nodesCreated"], 6);
    assert!(
        summary["message"]
            .as_str()
            .unwrap()
            .starts_with("merged 6 buildings into :Building (6 created)"),
        "{summary}"
    );
    // F-11: names, heights and classes.
    let tower = env.query(
        &store,
        "MATCH (b:Building {key: 'bldg-00'}) RETURN b.name AS name, b.height AS height, \
         b.numFloors AS floors, b.class AS class, b.subtype AS subtype, \
         b.roofShape AS roof, b.isUnderground AS underground, b.hasParts AS parts, \
         b.source AS source, b.geomType AS type, b.areaM2 > 300 AS measured, \
         b.version AS version",
    );
    assert_eq!(
        tower[0],
        json!({
            "name": "Lattice Tower", "height": 61.5, "floors": 15, "class": "office",
            "subtype": "commercial", "roof": "flat", "underground": false, "parts": true,
            "source": "OpenStreetMap", "type": "Polygon", "measured": true, "version": null,
        })
    );
    assert_eq!(
        env.count(
            &store,
            "MATCH (b:Building) WHERE b.name IS NOT NULL RETURN count(b)"
        ),
        3
    );
    assert_eq!(
        env.count(
            &store,
            "MATCH (b:Building) WHERE b.source IS NOT NULL RETURN count(b)"
        ),
        6
    );
    // Windows work the same way for every feature theme.
    let parts = env.store("parts");
    let runs = run_to_completion(
        &env,
        &parts,
        &[&file, "--theme", "buildings", "--max-rows", "4"],
    );
    assert_eq!(runs.len(), 2);
    assert_eq!(env.count(&parts, "MATCH (b:Building) RETURN count(b)"), 6);
}

// ---- divisions --------------------------------------------------------------

/// Every division of a store, by key.
fn division_rows(env: &Env, store: &Path) -> BTreeMap<String, Value> {
    collected(
        env,
        store,
        "MATCH (d:Division) OPTIONAL MATCH (d)-[:PART_OF]->(p:Division) \
         RETURN collect({key: d.key, name: d.name, subtype: d.subtype, class: d.class, \
                type: d.geomType, stub: d.stub, parent: p.key, parentId: d.parentDivisionId, \
                areaId: d.areaId, areaClass: d.areaClass, country: d.country, \
                population: d.population, hasLoc: d.loc IS NOT NULL}) AS rows",
    )
    .into_iter()
    .map(|r| (r["key"].as_str().unwrap().to_string(), r))
    .collect()
}

fn assert_the_division_graph(env: &Env, store: &Path) {
    let d = division_rows(env, store);
    assert_eq!(
        d.keys().collect::<Vec<_>>(),
        [
            "div-city",
            "div-country",
            "div-far",
            "div-hill",
            "div-old",
            "div-region",
            "div-south"
        ]
    );
    // F-12: every division was a label point; the polygons were never
    // read. A division with an area is that area now...
    for key in ["div-country", "div-region", "div-city", "div-old"] {
        assert_eq!(d[key]["type"], "Polygon", "{key}");
        assert_eq!(d[key]["areaClass"], "land", "{key}");
    }
    // ... and the country's is its land, not its (larger, earlier) waters.
    assert_eq!(d["div-country"]["areaId"], "area-country-land");
    // One without keeps its label point.
    for key in ["div-hill", "div-far"] {
        assert_eq!(d[key]["type"], "Point", "{key}");
        assert_eq!(d[key]["areaId"], Value::Null, "{key}");
    }
    // The node is keyed by the division's id, and carries the division's
    // own attributes beside its area's.
    let city = &d["div-city"];
    assert_eq!(city["name"], "Rivertown");
    assert_eq!(city["subtype"], "locality");
    assert_eq!(city["class"], "city");
    assert_eq!(city["country"], "TL");
    assert_eq!(city["population"], 12_345);
    assert_eq!(city["parentId"], "div-region");
    assert_eq!(city["areaId"], "area-city");

    // F-12: `parent_id` was read (the column is `parent_division_id`),
    // so there were 0 PART_OF relationships.
    let parents: Vec<(&str, &str)> = d
        .iter()
        .filter_map(|(k, v)| Some((k.as_str(), v["parent"].as_str()?)))
        .collect();
    assert_eq!(
        parents,
        [
            ("div-city", "div-region"),
            ("div-far", "div-south"),
            ("div-hill", "div-region"),
            ("div-old", "div-city"),
            ("div-region", "div-country"),
            ("div-south", "div-country"),
        ]
    );
    // The parent that is not in the data is a flagged stub, named from
    // the hierarchy, with no geometry, hanging from the country.
    let stub = &d["div-south"];
    assert_eq!(stub["stub"], true);
    assert_eq!(stub["name"], "South Region");
    assert_eq!(stub["subtype"], "region");
    assert_eq!(stub["type"], Value::Null);
    assert_eq!(stub["hasLoc"], false);
    assert!(d.values().filter(|v| v["stub"] == true).count() == 1);

    // The chain is traversable to the country from everywhere.
    assert_eq!(
        sorted_strings(collected(
            env,
            store,
            "MATCH (a:Division)-[:PART_OF*]->(c:Division {subtype: 'country'}) \
             RETURN collect(a.key) AS rows"
        )),
        [
            "div-city",
            "div-far",
            "div-hill",
            "div-old",
            "div-region",
            "div-south"
        ]
    );
    assert_eq!(
        sorted_strings(collected(
            env,
            store,
            "MATCH (:Division {key: 'div-old'})-[:PART_OF*]->(a:Division) \
             RETURN collect(a.name) AS rows"
        )),
        ["North Region", "Rivertown", "Testland"]
    );
}

#[test]
fn divisions_are_polygons_in_a_hierarchy() {
    let Some(env) = Env::new() else {
        return;
    };
    install(&env, PKG);
    let store = env.store("divisions");
    let summary = env.run_checked(PKG, &store, &[&divisions(), "--theme", "divisions"]);
    assert_eq!(summary["status"], "complete");
    assert_eq!(summary["skipped"], 0);
    assert_eq!(summary["warnings"], json!([]));

    // Counts from the host, phase by phase.
    assert_eq!(
        phase(&summary, "areas")["rowsSent"],
        4,
        "one area per division"
    );
    assert_eq!(phase(&summary, "areas")["nodesCreated"], 4);
    assert_eq!(phase(&summary, "divisions")["rowsSent"], 6);
    assert_eq!(phase(&summary, "divisions")["nodesCreated"], 2);
    assert_eq!(phase(&summary, "stubs")["nodesCreated"], 1);
    assert_eq!(phase(&summary, "part-of")["relationshipsCreated"], 6);
    assert_eq!(summary["details"]["areasRead"], 5);
    assert_eq!(summary["details"]["areasNotChosen"], 1);
    let safe_source = summary["source"].as_str().unwrap();
    assert!(safe_source.starts_with("private-"));
    assert!(!summary["message"].as_str().unwrap().contains(&divisions()));
    assert_eq!(
        summary["message"].as_str().unwrap(),
        format!(
            "merged 6 divisions (2 created), 4 division areas (4 created), 1 stub parents \
             (1 created), 6 PART_OF relationships (6 created) from {}",
            safe_source
        )
    );
    assert_eq!(env.count(&store, "MATCH (d:Division) RETURN count(d)"), 7);
    assert_eq!(
        env.count(&store, "MATCH ()-[r:PART_OF]->() RETURN count(r)"),
        6
    );
    assert_the_division_graph(&env, &store);

    // A re-run creates nothing.
    let again = env.run_checked(PKG, &store, &[&divisions(), "--theme", "divisions"]);
    assert_eq!(again["nodesCreated"], 0);
    assert_eq!(again["relationshipsCreated"], 0);
    assert_eq!(again["rowsSent"], summary["rowsSent"]);
    assert_the_division_graph(&env, &store);
}

#[test]
fn divisions_and_areas_compose_across_runs_in_either_order() {
    let Some(env) = Env::new() else {
        return;
    };
    install(&env, PKG);
    let area_dir = fixture("overture/divisions/type=division_area");
    let division_file = fixture("overture/divisions/type=division/part-00000.parquet");

    // Divisions first: label points and the hierarchy, told from areas
    // by the file's columns.
    let store = env.store("divisions-first");
    let first = env.run_checked(PKG, &store, &[&division_file, "--theme", "divisions"]);
    assert_eq!(phase(&first, "divisions")["nodesCreated"], 6);
    assert_eq!(phase(&first, "part-of")["relationshipsCreated"], 6);
    assert_eq!(
        env.count(
            &store,
            "MATCH (d:Division) WHERE d.geomType = 'Point' RETURN count(d)"
        ),
        6
    );
    // Then the areas: polygons replace the points of the same nodes.
    let second = env.run_checked(PKG, &store, &[&area_dir, "--theme", "divisions"]);
    assert_eq!(second["nodesCreated"], 0, "the same seven divisions");
    assert_eq!(phase(&second, "areas")["rowsSent"], 4);
    assert!(
        warnings(&second).contains("no type=division data was given"),
        "{second}"
    );
    assert_the_division_graph(&env, &store);
    // And the divisions again: a label point never replaces an area.
    env.run_checked(PKG, &store, &[&division_file, "--theme", "divisions"]);
    assert_the_division_graph(&env, &store);

    // Areas first.
    let store = env.store("areas-first");
    let first = env.run_checked(PKG, &store, &[&area_dir, "--theme", "divisions"]);
    assert_eq!(first["nodesCreated"], 4);
    assert_eq!(first["relationshipsCreated"], 0);
    env.run_checked(PKG, &store, &[&division_file, "--theme", "divisions"]);
    assert_the_division_graph(&env, &store);

    // A stub that is imported later becomes the division: Hillside's row
    // alone leaves its region and its country as stubs...
    let store = env.store("stub-first");
    let hill = env.run_checked(
        PKG,
        &store,
        &[
            &division_file,
            "--theme",
            "divisions",
            "--bbox",
            "-122.63,45.55,-122.61,45.57",
        ],
    );
    assert_eq!(phase(&hill, "divisions")["rowsSent"], 1);
    assert_eq!(phase(&hill, "stubs")["nodesCreated"], 2);
    assert_eq!(
        phase(&hill, "part-of")["relationshipsCreated"],
        2,
        "Hillside to its region, and the region to the country"
    );
    assert_eq!(
        sorted_strings(collected(
            &env,
            &store,
            "MATCH (d:Division {stub: true}) RETURN collect(d.name) AS rows"
        )),
        ["North Region", "Testland"]
    );
    // ... and the whole data set fills them in and clears the flag.
    let rest = env.run_checked(PKG, &store, &[&divisions(), "--theme", "divisions"]);
    assert_eq!(
        rest["nodesCreated"], 4,
        "three more divisions and the South Region stub"
    );
    assert_the_division_graph(&env, &store);
    // --raw-props on top changes no attribute the graph is read by.
    let raw = env.run_checked(
        PKG,
        &store,
        &[&divisions(), "--theme", "divisions", "--raw-props"],
    );
    assert_eq!(raw["nodesCreated"], 0);
    assert_the_division_graph(&env, &store);
    assert_eq!(
        env.count(
            &store,
            "MATCH (d:Division) WHERE d.raw_hierarchies IS NOT NULL RETURN count(d)"
        ),
        6
    );

    // A bbox around the town: the areas that reach it, the divisions
    // whose label point is in it, and stubs up the hierarchy for the rest.
    let store = env.store("town");
    let town = env.run_checked(
        PKG,
        &store,
        &[
            &divisions(),
            "--theme",
            "divisions",
            "--bbox",
            "-122.69,45.51,-122.67,45.53",
        ],
    );
    assert_eq!(phase(&town, "areas")["rowsSent"], 4);
    assert_eq!(
        phase(&town, "divisions")["rowsSent"],
        2,
        "Rivertown, Old Quarter"
    );
    assert_eq!(
        phase(&town, "stubs")["rowsSent"],
        0,
        "the region and the country came with their areas"
    );
    assert_eq!(
        phase(&town, "part-of")["relationshipsCreated"],
        3,
        "two from the rows, and the region's from the hierarchy"
    );
    assert_eq!(env.count(&store, "MATCH (d:Division) RETURN count(d)"), 4);
    assert_eq!(
        sorted_strings(collected(
            &env,
            &store,
            "MATCH (:Division {key: 'div-old'})-[:PART_OF*]->(a:Division) \
             RETURN collect(a.name) AS rows"
        )),
        ["North Region", "Rivertown", "Testland"]
    );
}

// ---- transportation ---------------------------------------------------------

/// Every `SEGMENT` of a store, by key.
fn arcs(env: &Env, store: &Path) -> BTreeMap<String, Value> {
    let rows = collected(
        env,
        store,
        "MATCH (a:Junction)-[s:SEGMENT]->(b:Junction) \
         RETURN collect({key: s.key, a: a.key, b: b.key, foot: s.foot, bike: s.bike, \
                car: s.car, oneway: s.oneway, class: s.class, subtype: s.subtype, \
                sourceKey: s.sourceKey, name: s.name, maxspeedKph: s.maxspeedKph, \
                lengthM: s.lengthM, geom: s.geom, bbox: s.bbox, \
                roadSurface: s.roadSurface, roadFlags: s.roadFlags}) AS rows",
    );
    let total = env.count(store, "MATCH ()-[s:SEGMENT]->() RETURN count(s)");
    assert_eq!(
        rows.len() as i64,
        total,
        "every SEGMENT joins two junctions"
    );
    rows.into_iter()
        .map(|r| (r["key"].as_str().unwrap().to_string(), r))
        .collect()
}

/// `(foot, bike, car)` of an arc.
fn flags(arc: &Value) -> (bool, bool, bool) {
    let b = |k: &str| {
        arc[k]
            .as_bool()
            .unwrap_or_else(|| panic!("{k} missing: {arc}"))
    };
    (b("foot"), b("bike"), b("car"))
}

fn ends(arc: &Value) -> (&str, &str) {
    (arc["a"].as_str().unwrap(), arc["b"].as_str().unwrap())
}

fn junction_keys(env: &Env, store: &Path) -> Vec<String> {
    sorted_strings(collected(
        env,
        store,
        "MATCH (j:Junction) RETURN collect(j.key) AS rows",
    ))
}

/// The whole street graph of a store as comparable lines.
fn graph(env: &Env, store: &Path) -> (Vec<String>, Vec<String>) {
    let arcs = arcs(env, store)
        .into_iter()
        .map(|(key, a)| {
            format!(
                "{key} {}>{} {:?} {} {} {}",
                a["a"],
                a["b"],
                flags(&a),
                a["lengthM"],
                a["geom"],
                a["name"]
            )
        })
        .collect();
    (junction_keys(env, store), arcs)
}

const ALL: (bool, bool, bool) = (true, true, true);
const FOOT: (bool, bool, bool) = (true, false, false);
const ROAD_JUNCTIONS: [&str; 9] = ["c1", "c10", "c13", "c2", "c3", "c5", "c6", "c7", "c9"];

#[test]
fn the_network_is_written_per_direction_of_travel() {
    let Some(env) = Env::new() else {
        return;
    };
    install(&env, PKG);
    let store = env.store("network");
    let args = [&transportation() as &str, "--theme", "transportation"];
    let summary = env.run_checked(PKG, &store, &args);
    assert_eq!(summary["status"], "complete");
    assert_eq!(summary["skipped"], 0);

    // F-07: "0 segments" with 13,087 written. Exact counts, from the
    // host and in the store.
    assert_eq!(phase(&summary, "junctions")["nodesCreated"], 9);
    assert_eq!(phase(&summary, "segments")["relationshipsCreated"], 20);
    assert_eq!(phase(&summary, "segments")["rowsSent"], 20);
    let message = summary["message"].as_str().unwrap();
    assert!(
        message.starts_with(
            "merged 9 junctions (9 created) and 20 SEGMENT arcs (20 created) from 9 segments"
        ),
        "{message}"
    );
    assert_eq!(junction_keys(&env, &store), ROAD_JUNCTIONS);
    // Every node is both a Connector and a Junction, so the routing
    // defaults (and every OSM-shaped query) work on it.
    assert_eq!(
        env.count(&store, "MATCH (n:Connector:Junction) RETURN count(n)"),
        9
    );
    assert_eq!(env.count(&store, "MATCH (n:Connector) RETURN count(n)"), 9);
    // No (:Segment) feature nodes or ENDPOINT relationships unasked.
    assert_eq!(env.count(&store, "MATCH (n:Segment) RETURN count(n)"), 0);
    assert_eq!(
        env.count(&store, "MATCH ()-[r:ENDPOINT]->() RETURN count(r)"),
        0
    );

    // A junction carries the whole geometry convention.
    let j = env.query(
        &store,
        "MATCH (j:Junction {key: 'c6'}) RETURN j.geom AS geom, j.geomType AS t, j.bbox AS bbox, \
         j.srid AS srid, j.loc.longitude AS lon, j.loc.latitude AS lat",
    );
    assert_eq!(
        j[0],
        json!({"geom": "POINT(-122.679 45.521)", "t": "Point", "srid": 4326,
               "bbox": [-122.679, 45.521, -122.679, 45.521], "lon": -122.679, "lat": 45.521})
    );

    let arcs = arcs(&env, &store);
    assert_eq!(arcs.len(), 20);
    let of = |segment: &str| -> Vec<&str> {
        arcs.keys()
            .filter(|k| k.starts_with(&format!("{segment}/")))
            .map(String::as_str)
            .collect()
    };

    // F-09: one relationship per piece, in digitised direction, made an
    // isochrone reach 2 nodes. A two-way road is two arcs.
    assert_eq!(of("seg-main"), ["seg-main/0/f", "seg-main/0/r"]);
    let main = &arcs["seg-main/0/f"];
    assert_eq!(ends(main), ("c1", "c2"));
    assert_eq!(ends(&arcs["seg-main/0/r"]), ("c2", "c1"));
    assert_eq!(flags(main), ALL);
    assert_eq!(flags(&arcs["seg-main/0/r"]), ALL);
    assert_eq!(main["sourceKey"], "seg-main");
    assert_eq!(main["class"], "residential");
    assert_eq!(main["subtype"], "road");
    assert_eq!(main["name"], "Main St");
    assert_eq!(main["oneway"], false);
    assert_eq!(main["roadSurface"], "paved");
    assert_eq!(main["maxspeedKph"], Value::Null);
    assert!((main["lengthM"].as_f64().unwrap() - 78.1).abs() < 0.5);
    assert_eq!(main["geom"], "LINESTRING(-122.68 45.52,-122.679 45.52)");
    assert_eq!(
        arcs["seg-main/0/r"]["geom"],
        "LINESTRING(-122.679 45.52,-122.68 45.52)"
    );
    assert_eq!(main["bbox"], json!([-122.68, 45.52, -122.679, 45.52]));

    // The one-way street (`denied` + `heading: backward`): cars and
    // bicycles forward only, and a reverse arc for walkers. The bike
    // lane's `designated` rule does not reopen the reverse to bicycles.
    assert_eq!(ends(&arcs["seg-first/0/f"]), ("c2", "c3"));
    assert_eq!(flags(&arcs["seg-first/0/f"]), ALL);
    let against = &arcs["seg-first/0/r"];
    assert_eq!(ends(against), ("c3", "c2"));
    assert_eq!(flags(against), FOOT);
    assert_eq!(against["car"], false);
    assert_eq!(against["foot"], true);
    assert_eq!(against["oneway"], true);
    // 30 mph, in km/h.
    assert!((against["maxspeedKph"].as_f64().unwrap() - 48.28).abs() < 0.01);
    assert_eq!(
        env.count(
            &store,
            "MATCH (:Junction {key: 'c3'})-[s:SEGMENT {car: true}]->(:Junction {key: 'c2'}) \
             RETURN count(s)"
        ),
        0,
        "nobody drives First Ave westbound"
    );

    // The T junction: Oak St is cut at its interior connector.
    assert_eq!(
        of("seg-oak"),
        ["seg-oak/0/f", "seg-oak/0/r", "seg-oak/1/f", "seg-oak/1/r"]
    );
    assert_eq!(ends(&arcs["seg-oak/0/f"]), ("c5", "c6"));
    assert_eq!(ends(&arcs["seg-oak/1/f"]), ("c6", "c7"));
    assert_eq!(
        arcs["seg-oak/1/r"]["geom"],
        "LINESTRING(-122.678 45.521,-122.679 45.521)"
    );
    assert_eq!(arcs["seg-oak/0/f"]["maxspeedKph"], 40.0);
    assert_eq!(arcs["seg-oak/0/f"]["roadFlags"], Value::Null);
    assert_eq!(arcs["seg-oak/1/f"]["roadFlags"], json!(["is_bridge"]));
    assert_eq!(ends(&arcs["seg-cross/0/f"]), ("c2", "c6"));

    // The footway: feet only, both ways.
    assert_eq!(flags(&arcs["seg-walk/0/f"]), FOOT);
    assert_eq!(flags(&arcs["seg-walk/0/r"]), FOOT);
    assert_eq!(arcs["seg-walk/0/f"]["class"], "footway");

    // A shape point stays in the geometry.
    assert_eq!(
        arcs["seg-south/0/f"]["geom"],
        "LINESTRING(-122.678 45.519,-122.679 45.519,-122.68 45.519)"
    );

    // F-09: rail was routed. It is not imported unless asked for.
    assert!(of("seg-rail").is_empty());
    assert_eq!(
        env.count(
            &store,
            "MATCH (j:Junction) WHERE j.key IN ['c11', 'c12'] RETURN count(j)"
        ),
        0
    );

    // F-35: a connector that is not in the data cuts the segment there.
    // The piece that ends on it is counted, not silently dropped, and
    // the rest of the segment is written.
    assert_eq!(of("seg-cut"), ["seg-cut/0/f", "seg-cut/0/r"]);
    assert_eq!(ends(&arcs["seg-cut/0/f"]), ("c7", "c13"));
    let w = warnings(&summary);
    assert!(
        w.contains("1 pieces of 1 segments were not written")
            && w.contains("segment 'seg-cut' at connector 'c-gone'"),
        "{w}"
    );
    assert_eq!(summary["details"]["lostPieces"], 1);
    assert_eq!(summary["details"]["pieces"], 10);
    assert_eq!(summary["details"]["cuts"]["onVertex"], 19);

    // Plain Cypher follows from the contract.
    assert!(
        env.count(
            &store,
            "MATCH p = (:Junction {key: 'c3'})-[:SEGMENT*1..5 {car: true}]->(:Junction {key: 'c2'}) \
             RETURN count(p)"
        ) > 0,
        "round the block"
    );

    // A re-run sends the same rows and creates nothing.
    let again = env.run_checked(PKG, &store, &args);
    assert_eq!(again["nodesCreated"], 0);
    assert_eq!(again["relationshipsCreated"], 0);
    assert_eq!(again["rowsSent"], summary["rowsSent"]);

    // --subtypes widens the import: the rail line and its two ends, for
    // no street mode.
    let rail = env.run_checked(
        PKG,
        &store,
        &[
            &transportation(),
            "--theme",
            "transportation",
            "--subtypes",
            "road,rail",
        ],
    );
    assert_eq!(rail["nodesCreated"], 2);
    assert_eq!(rail["relationshipsCreated"], 2);
    let arcs = self::arcs(&env, &store);
    assert_eq!(arcs.len(), 22);
    let line = &arcs["seg-rail/0/f"];
    assert_eq!(ends(line), ("c11", "c12"));
    assert_eq!(line["subtype"], "rail");
    assert_eq!(line["class"], "light_rail");
    assert_eq!(flags(line), (false, false, false));
    assert_eq!(flags(&arcs["seg-rail/0/r"]), (false, false, false));
    assert_eq!(
        env.count(&store, "MATCH (n:Connector:Junction) RETURN count(n)"),
        11
    );
}

#[test]
fn segment_nodes_are_written_when_asked() {
    let Some(env) = Env::new() else {
        return;
    };
    install(&env, PKG);
    let store = env.store("segment-nodes");
    let summary = env.run_checked(
        PKG,
        &store,
        &[
            &transportation(),
            "--theme",
            "transportation",
            "--segment-nodes",
        ],
    );
    assert_eq!(phase(&summary, "segment-nodes")["nodesCreated"], 9);
    assert_eq!(phase(&summary, "endpoints")["relationshipsCreated"], 19);
    assert_eq!(phase(&summary, "segments")["relationshipsCreated"], 20);
    let oak = env.query(
        &store,
        "MATCH (s:Segment {key: 'seg-oak'}) RETURN s.name AS name, s.class AS class, \
         s.subtype AS subtype, s.geomType AS t, round(s.lengthM) AS metres",
    );
    assert_eq!(
        oak[0],
        json!({"name": "Oak St", "class": "tertiary", "subtype": "road",
               "t": "LineString", "metres": 156.0})
    );
    let ends = env.query(
        &store,
        "MATCH (c:Connector)-[e:ENDPOINT]->(:Segment {key: 'seg-oak'}) \
         RETURN c.key AS c, e.at AS at ORDER BY e.at",
    );
    assert_eq!(
        ends,
        json!([{"c": "c5", "at": 0.0}, {"c": "c6", "at": 0.5}, {"c": "c7", "at": 1.0}])
    );
}

#[test]
fn geo_route_reads_the_network_with_no_extra_flags() {
    // F-09: an isochrone over the old one-directional graph reached 2
    // nodes, and it took `--node-label Connector` to get that far.
    let Some(env) = Env::new() else {
        return;
    };
    install(&env, PKG);
    install(&env, "geo-route");
    let store = env.store("route");
    env.run_checked(
        PKG,
        &store,
        &[&transportation(), "--theme", "transportation"],
    );

    // East along First Ave, and back.
    let pairs = env.path("pairs.csv");
    std::fs::write(&pairs, "fromKey,toKey\nc2,c3\nc3,c2\n").unwrap();
    let pairs = pairs.to_str().unwrap().to_string();
    let walk = env.run_checked(
        "geo-route",
        &store,
        &["--mode", "pairs", "--pairs", &pairs, "--steps"],
    );
    assert_eq!(walk["status"], "complete");
    assert_eq!(walk["skipped"], 0);
    let drive = env.run_checked(
        "geo-route",
        &store,
        &[
            "--mode",
            "pairs",
            "--pairs",
            &pairs,
            "--steps",
            "--profile",
            "drive",
        ],
    );
    assert_eq!(drive["skipped"], 0);
    let cost = |key: &str| -> f64 {
        let rows = env.query(
            &store,
            &format!("MATCH (p:RoutePath {{key: '{key}'}}) RETURN p.cost AS cost"),
        );
        rows[0]["cost"]
            .as_f64()
            .unwrap_or_else(|| panic!("no path {key}: {rows}"))
    };
    let via = |key: &str| -> Vec<String> {
        let rows = env.query(
            &store,
            &format!(
                "MATCH (:RoutePath {{key: '{key}'}})-[s:ROUTE_STEP]->(j:Junction) \
                 RETURN j.key AS j ORDER BY s.seq"
            ),
        );
        rows.as_array()
            .unwrap()
            .iter()
            .map(|r| r["j"].as_str().unwrap().to_string())
            .collect()
    };
    // On foot the one-way street is walked against the traffic.
    assert!((cost("route/c2/c3/walk/distance") - 78.1).abs() < 0.5);
    assert!((cost("route/c3/c2/walk/distance") - 78.1).abs() < 0.5);
    assert_eq!(via("route/c3/c2/walk/distance"), ["c3", "c2"]);
    // A car goes with it, and comes back round the block: East St,
    // South St, West St, Main St.
    assert!((cost("route/c2/c3/drive/distance") - 78.1).abs() < 0.5);
    assert_eq!(via("route/c2/c3/drive/distance"), ["c2", "c3"]);
    assert_eq!(
        via("route/c3/c2/drive/distance"),
        ["c3", "c9", "c10", "c1", "c2"]
    );
    assert!(
        (cost("route/c3/c2/drive/distance") - 456.7).abs() < 2.0,
        "{}",
        cost("route/c3/c2/drive/distance")
    );

    // An isochrone from the east end of First Ave: within 120 m a walker
    // reaches c2 (against the one-way), c7 (the footway) and c9; a car
    // only c9.
    for (profile, reached) in [
        ("walk", vec!["c2", "c3", "c7", "c9"]),
        ("drive", vec!["c3", "c9"]),
    ] {
        let iso = env.run_checked(
            "geo-route",
            &store,
            &[
                "--mode",
                "isochrone",
                "--origin",
                "c3",
                "--bands",
                "120",
                "--reachable",
                "--profile",
                profile,
            ],
        );
        assert_eq!(iso["status"], "complete", "{iso}");
        assert_eq!(
            sorted_strings(collected(
                &env,
                &store,
                &format!(
                    "MATCH (j:Junction)-[:REACHABLE]->(i:Isochrone {{profile: '{profile}'}}) \
                     RETURN collect(j.key) AS rows"
                )
            )),
            reached,
            "{profile}"
        );
    }
}

#[test]
fn network_windows_and_a_bbox_equal_one_run() {
    // F-50, F-35: the transportation theme ignored --bbox, --max-rows
    // and --offset, and read everything every time.
    let Some(env) = Env::new() else {
        return;
    };
    install(&env, PKG);
    let whole = env.store("whole");
    env.run_checked(
        PKG,
        &whole,
        &[&transportation(), "--theme", "transportation"],
    );
    let (junctions, arcs_whole) = graph(&env, &whole);
    assert_eq!((junctions.len(), arcs_whole.len()), (9, 20));

    // Nine road segments, three at a time.
    let parts = env.store("parts");
    let runs = run_to_completion(
        &env,
        &parts,
        &[
            &transportation(),
            "--theme",
            "transportation",
            "--max-rows",
            "4",
        ],
    );
    assert_eq!(runs.len(), 3, "4 + 4 + 1 of the nine road segments");
    assert_eq!(runs[0]["status"], "window");
    assert_eq!(runs[0]["nextOffset"], 4);
    assert_eq!(runs[0]["details"]["segmentsWritten"], 4);
    assert_eq!(runs[1]["nextOffset"], 8);
    assert_eq!(runs[2]["details"]["segmentsWritten"], 1);
    // A window reads only the connectors its own segments name.
    assert!(
        runs[2]["details"]["connectorsLoaded"].as_u64().unwrap() < 9,
        "{}",
        runs[2]
    );
    // The lost piece is reported by the window its segment falls in.
    let reporting: Vec<bool> = runs
        .iter()
        .map(|r| warnings(r).contains("seg-cut"))
        .collect();
    assert_eq!(reporting, [false, false, true]);
    let (junctions_parts, arcs_parts) = graph(&env, &parts);
    assert_eq!(junctions_parts, junctions, "the junction sets differ");
    assert_eq!(arcs_parts, arcs_whole, "the SEGMENT sets differ");

    // A bbox over the block's south side: the three streets that touch
    // it, and their four connectors — two of which lie outside the box,
    // because every arc must find both its ends.
    let south = env.store("south");
    let summary = env.run_checked(
        PKG,
        &south,
        &[
            &transportation(),
            "--theme",
            "transportation",
            "--bbox",
            "-122.6805,45.5185,-122.6775,45.5195",
        ],
    );
    assert_eq!(summary["details"]["segmentsWritten"], 3);
    assert_eq!(summary["details"]["connectorsLoaded"], 4);
    assert_eq!(junction_keys(&env, &south), ["c1", "c10", "c3", "c9"]);
    let arcs = arcs(&env, &south);
    assert_eq!(
        arcs.keys().collect::<Vec<_>>(),
        [
            "seg-east/0/f",
            "seg-east/0/r",
            "seg-south/0/f",
            "seg-south/0/r",
            "seg-west/0/f",
            "seg-west/0/r"
        ]
    );
    assert_eq!(summary["warnings"], json!([]));
}

#[test]
fn a_full_store_stops_cleanly_and_the_continuation_finishes_the_network() {
    // F-06, F-07: a run the store cuts short says so, reports what
    // landed and nothing else, and names where to resume.
    let Some(env) = Env::new() else {
        return;
    };
    install(&env, PKG);
    let whole = env.store("whole");
    env.run_checked(
        PKG,
        &whole,
        &[&transportation(), "--theme", "transportation"],
    );

    // Room for the junctions and not for the arcs.
    let store = env.store("small");
    let args = [&transportation() as &str, "--theme", "transportation"];
    let before = env.totals(&store);
    let stopped = env.run_json_env(
        PKG,
        &store,
        &args,
        &[("RELATE_LOGICAL_GRAPH_SIZE_LIMIT", "30000")],
    );
    env.assert_summary_matches_store(&store, before, &stopped);
    assert_eq!(stopped["status"], "capacity");
    assert_eq!(phase(&stopped, "junctions")["nodesCreated"], 9);
    assert_eq!(stopped["relationshipsCreated"], 0);
    assert_eq!(
        stopped["nextOffset"], 0,
        "the chunk did not land whole: resume at its first segment"
    );
    assert_eq!(stopped["details"]["segmentsWritten"], 0);
    let message = stopped["message"].as_str().unwrap();
    assert!(
        message.starts_with(
            "merged 9 junctions (9 created) and 0 SEGMENT arcs (0 created); 0 segments are complete"
        ),
        "{message}"
    );
    // Nothing the chunk would have reported is reported yet.
    assert_eq!(stopped["warnings"], json!([]));

    // The continuation, with room.
    let next = continuation_args(&stopped);
    let next: Vec<&str> = next.iter().map(String::as_str).collect();
    let finished = env.run_checked(PKG, &store, &next);
    assert_eq!(finished["status"], "complete");
    assert_eq!(finished["nodesCreated"], 0);
    assert_eq!(finished["relationshipsCreated"], 20);
    assert!(warnings(&finished).contains("seg-cut"), "{finished}");
    assert_eq!(graph(&env, &store), graph(&env, &whole));
}

// ---- flags ------------------------------------------------------------------

#[test]
fn what_cannot_be_done_is_refused_in_words() {
    let Some(env) = Env::new() else {
        return;
    };
    install(&env, PKG);
    let store = env.store("refused");
    let refused = |args: &[&str]| -> String {
        let out = env.run_raw(PKG, &store, args, &[]);
        assert!(!out.status.success(), "{args:?} should fail");
        String::from_utf8_lossy(&out.stderr).into_owned()
    };
    // An unknown theme names the ones there are.
    let e = refused(&[&places(), "--theme", "foundation"]);
    assert!(
        e.contains("unknown --theme 'foundation'")
            && e.contains("places, addresses, buildings, divisions, transportation"),
        "{e}"
    );
    let e = refused(&[&places()]);
    assert!(e.contains("--theme is required"), "{e}");
    // F-50: flags a theme does not read are errors, never ignored.
    let e = refused(&[&places(), "--theme", "places", "--segment-nodes"]);
    assert!(
        e.contains("--segment-nodes applies to --theme transportation"),
        "{e}"
    );
    let e = refused(&[&divisions(), "--theme", "divisions", "--max-rows", "2"]);
    assert!(e.contains("do not apply to --theme divisions"), "{e}");
    // `--connect-places` was declared and never read; it is gone.
    let out = env.run_raw(
        PKG,
        &store,
        &[&places(), "--theme", "places", "--connect-places"],
        &[],
    );
    assert!(
        !out.status.success(),
        "--connect-places is not a flag any more"
    );
    // `--release` reads the public bucket, so it needs a box and cannot be
    // combined with a path. Both are refused before any request is made.
    let e = refused(&["--theme", "places", "--release", "2026-11-18.0"]);
    assert!(e.contains("--release needs --bbox"), "{e}");
    let e = refused(&[
        &places(),
        "--theme",
        "places",
        "--release",
        "2026-11-18.0",
        "--bbox",
        "-122.7,45.5,-122.6,45.6",
    ]);
    assert!(e.contains("not both"), "{e}");
    // A places file is not a street network, and says what is.
    let e = refused(&[&places(), "--theme", "transportation"]);
    assert!(
        e.contains("has no type=segment/ directory") && e.contains("--segments"),
        "{e}"
    );
    // The wrong theme for a file is told from its columns.
    let e = refused(&[&places(), "--theme", "divisions"]);
    assert!(e.contains("is not divisions data"), "{e}");
    let e = refused(&["no/such/place.parquet", "--theme", "places"]);
    assert!(e.contains("no such file or directory"), "{e}");
    // Nothing was written by any of it but the records of the failed runs.
    assert!(
        !store.exists()
            || env.count(&store, "MATCH (n) WHERE NOT n:GeoImportRun RETURN count(n)") == 0
    );
}

#[test]
fn the_network_files_can_be_named_one_by_one() {
    let Some(env) = Env::new() else {
        return;
    };
    install(&env, PKG);
    let store = env.store("flags");
    let segments = fixture("overture/transportation/type=segment/part-00000.parquet");
    let connectors = fixture("overture/transportation/type=connector");
    let summary = env.run_checked(
        PKG,
        &store,
        &[
            "--theme",
            "transportation",
            "--segments",
            &segments,
            "--connectors",
            &connectors,
        ],
    );
    assert_eq!(phase(&summary, "junctions")["nodesCreated"], 9);
    assert_eq!(phase(&summary, "segments")["relationshipsCreated"], 20);
}
