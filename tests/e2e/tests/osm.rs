//! `osm-to-graph` against the real host, over synthetic PBF fixtures:
//! the committed contract network (`fixtures/osm/contract.osm.pbf`) and a
//! street grid generated here. Skips without a relate binary.
//!
//! Each test names the review finding it would have failed on.

use e2e::{fixture, Env};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::Path;

/// The package's fixture generator (std-only, included by path so the
/// harness links no package).
#[allow(dead_code)]
#[path = "../../../extensions/osm-to-graph/src/fixture.rs"]
mod osm_fixture;

const PKG: &str = "osm-to-graph";

fn contract() -> String {
    fixture("osm/contract.osm.pbf")
}

/// Every row of a query as one collected list. `relate query` prints at
/// most 100 rows when it detects an agent harness, so anything that may
/// be longer is aggregated into a single row here.
fn collected(env: &Env, store: &Path, query: &str) -> Vec<Value> {
    let rows = env.query(store, query);
    let rows = rows.as_array().unwrap();
    assert_eq!(rows.len(), 1, "one aggregated row from: {query}");
    rows[0]["rows"]
        .as_array()
        .unwrap_or_else(|| panic!("no `rows` list from: {query}"))
        .clone()
}

/// Every `SEGMENT` of a store, keyed by its key.
fn arcs(env: &Env, store: &Path) -> BTreeMap<String, Value> {
    let rows = collected(
        env,
        store,
        "MATCH (a:Junction)-[s:SEGMENT]->(b:Junction) \
         RETURN collect({key: s.key, a: a.key, b: b.key, foot: s.foot, bike: s.bike, \
                car: s.car, oneway: s.oneway, class: s.class, highway: s.highway, \
                subtype: s.subtype, sourceKey: s.sourceKey, name: s.name, \
                maxspeedKph: s.maxspeedKph, lengthM: s.lengthM, geom: s.geom, \
                bbox: s.bbox}) AS rows",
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
    let mut keys: Vec<String> = collected(
        env,
        store,
        "MATCH (j:Junction) RETURN collect(j.key) AS rows",
    )
    .iter()
    .map(|k| k.as_str().unwrap().to_string())
    .collect();
    keys.sort();
    keys
}

fn phase<'a>(summary: &'a Value, name: &str) -> &'a Value {
    summary["phases"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["name"] == name)
        .unwrap_or_else(|| panic!("no phase {name}: {summary}"))
}

#[test]
fn the_contract_network_is_written_per_direction_of_travel() {
    let Some(env) = Env::new() else {
        return;
    };
    env.install(PKG);
    let store = env.store("contract");
    let summary = env.run_checked(PKG, &store, &[&contract()]);
    assert_eq!(summary["status"], "complete");
    assert_eq!(summary["skipped"], 0);
    assert_eq!(summary["warnings"], json!([]));

    // Exact counts, from the host and in the store.
    assert_eq!(phase(&summary, "junctions")["nodesCreated"], 13);
    assert_eq!(phase(&summary, "segments")["relationshipsCreated"], 27);
    assert_eq!(env.count(&store, "MATCH (j:Junction) RETURN count(j)"), 13);
    assert_eq!(
        env.count(&store, "MATCH ()-[s:SEGMENT]->() RETURN count(s)"),
        27
    );
    assert_eq!(
        junction_keys(&env, &store),
        ["n1", "n12", "n13", "n20", "n22", "n3", "n31", "n33", "n4", "n5", "n6", "n8", "n9"]
    );
    let message = summary["message"].as_str().unwrap();
    assert!(
        message
            .starts_with("merged 13 junctions (13 created) and 27 segments (27 created) from 11"),
        "{message}"
    );

    // F-57: a junction carries the whole geometry convention.
    let j = env.query(
        &store,
        "MATCH (j:Junction {key: 'n3'}) RETURN j.geom AS geom, j.geomType AS t, j.bbox AS bbox, \
         j.srid AS srid, j.loc.longitude AS lon, j.loc.latitude AS lat",
    );
    assert_eq!(
        j[0],
        json!({"geom": "POINT(-122.678 45.521)", "t": "Point", "srid": 4326,
               "bbox": [-122.678, 45.521, -122.678, 45.521], "lon": -122.678, "lat": 45.521})
    );

    let arcs = arcs(&env, &store);
    assert_eq!(arcs.len(), 27);
    let of = |way: &str| -> Vec<&str> {
        arcs.keys()
            .filter(|k| k.starts_with(&format!("{way}/")))
            .map(String::as_str)
            .collect()
    };
    const ALL: (bool, bool, bool) = (true, true, true);
    const FOOT: (bool, bool, bool) = (true, false, false);

    // A two-way street: both directions, for everyone, with the
    // contract's properties.
    assert_eq!(of("w100"), ["w100/0/f", "w100/0/r"]);
    let main = &arcs["w100/0/f"];
    assert_eq!(ends(main), ("n1", "n3"));
    assert_eq!(flags(main), ALL);
    assert_eq!(ends(&arcs["w100/0/r"]), ("n3", "n1"));
    assert_eq!(flags(&arcs["w100/0/r"]), ALL);
    assert_eq!(main["sourceKey"], "w100");
    assert_eq!(main["class"], "residential");
    assert_eq!(main["highway"], "residential");
    assert_eq!(main["subtype"], "road");
    assert_eq!(main["name"], "Main Street");
    assert_eq!(main["oneway"], false);
    assert!((main["maxspeedKph"].as_f64().unwrap() - 48.28).abs() < 0.01);
    assert!((main["lengthM"].as_f64().unwrap() - 156.0).abs() < 1.0);
    // The shape point (node 2) stays in the geometry, which runs in the
    // direction of travel.
    assert_eq!(
        main["geom"],
        "LINESTRING(-122.68 45.521,-122.679 45.521,-122.678 45.521)"
    );
    assert_eq!(
        arcs["w100/0/r"]["geom"],
        "LINESTRING(-122.678 45.521,-122.679 45.521,-122.68 45.521)"
    );
    assert_eq!(main["bbox"], json!([-122.68, 45.521, -122.678, 45.521]));

    // A one-way street keeps a reverse arc for walkers only (F-55: the
    // old code applied the drive one-way to everyone).
    assert_eq!(ends(&arcs["w101/0/f"]), ("n8", "n3"));
    assert_eq!(flags(&arcs["w101/0/f"]), ALL);
    assert_eq!(ends(&arcs["w101/0/r"]), ("n3", "n8"));
    assert_eq!(flags(&arcs["w101/0/r"]), FOOT);
    assert_eq!(arcs["w101/0/r"]["oneway"], true);

    // F-18: oneway=-1. The way is digitised 4 -> 9; cars run 9 -> 4, so
    // the only car arc is the one against the digitised direction.
    assert_eq!(of("w102"), ["w102/0/f", "w102/0/r"]);
    assert_eq!(ends(&arcs["w102/0/f"]), ("n4", "n9"));
    assert_eq!(flags(&arcs["w102/0/f"]), FOOT);
    assert_eq!(ends(&arcs["w102/0/r"]), ("n9", "n4"));
    assert_eq!(flags(&arcs["w102/0/r"]), ALL);
    assert_eq!(
        env.count(
            &store,
            "MATCH (:Junction {key: 'n4'})-[s:SEGMENT {car: true}]->(:Junction {key: 'n9'}) \
             RETURN count(s)"
        ),
        0,
        "nobody drives Pine Lane southbound"
    );

    // The footway and the steps: feet only.
    for key in ["w103/0/f", "w103/0/r", "w106/0/f", "w106/0/r"] {
        assert_eq!(flags(&arcs[key]), FOOT, "{key}");
    }
    assert_eq!(arcs["w103/0/f"]["class"], "footway");
    assert_eq!(arcs["w106/0/f"]["class"], "steps");

    // F-55: the private road is not routable: no arcs, and its far end
    // is not even a junction.
    assert!(of("w104").is_empty());
    assert_eq!(
        env.count(&store, "MATCH (j:Junction {key: 'n14'}) RETURN count(j)"),
        0
    );

    // The motorway: one arc, cars only, with a zone speed limit parsed
    // (F-55: only `50` and `30 mph` used to be read).
    assert_eq!(of("w105"), ["w105/0/f"]);
    assert_eq!(flags(&arcs["w105/0/f"]), (false, false, true));
    assert_eq!(arcs["w105/0/f"]["maxspeedKph"], 120.0);
    assert_eq!(arcs["w105/0/f"]["oneway"], true);

    // A one-way street bicycles may use both ways.
    assert_eq!(flags(&arcs["w107/0/f"]), ALL);
    assert_eq!(ends(&arcs["w107/0/r"]), ("n1", "n12"));
    assert_eq!(flags(&arcs["w107/0/r"]), (true, true, false));

    // The roundabout: a closed way, one-way by implication, split where
    // East Road joins it.
    assert_eq!(of("w108"), ["w108/0/f", "w108/0/r", "w108/1/f", "w108/1/r"]);
    assert_eq!(ends(&arcs["w108/0/f"]), ("n5", "n31"));
    assert_eq!(ends(&arcs["w108/1/f"]), ("n31", "n5"));
    assert_eq!(flags(&arcs["w108/0/f"]), ALL);
    assert_eq!(flags(&arcs["w108/0/r"]), FOOT);

    // The T-intersection in the middle of Main Street (east) splits it.
    assert_eq!(of("w110"), ["w110/0/f", "w110/0/r", "w110/1/f", "w110/1/r"]);
    assert_eq!(ends(&arcs["w110/0/f"]), ("n3", "n4"));
    assert_eq!(ends(&arcs["w110/1/f"]), ("n4", "n5"));

    // Plain Cypher follows from the contract: a legal drive from the
    // south-west corner to the far side of the roundabout exists...
    assert!(
        env.count(
            &store,
            "MATCH p = (:Junction {key: 'n6'})-[:SEGMENT*1..8 {car: true}]->(:Junction {key: 'n33'}) \
             RETURN count(p)"
        ) > 0
    );
    // ... but nobody drives onto the steps' landing, and walkers get there.
    assert_eq!(
        env.count(
            &store,
            "MATCH p = (:Junction {key: 'n6'})-[:SEGMENT*1..8 {car: true}]->(:Junction {key: 'n13'}) \
             RETURN count(p)"
        ),
        0
    );
    assert!(
        env.count(
            &store,
            "MATCH p = (:Junction {key: 'n6'})-[:SEGMENT*1..8 {foot: true}]->(:Junction {key: 'n13'}) \
             RETURN count(p)"
        ) > 0
    );

    // F-19, F-37: nothing optional is written unasked.
    assert_eq!(
        env.count(&store, "MATCH ()-[r:NO_TURN|ONLY_TURN]->() RETURN count(r)"),
        0
    );
    assert_eq!(env.count(&store, "MATCH (p:Place) RETURN count(p)"), 0);

    // A re-run sends the same rows and creates nothing.
    let again = env.run_checked(PKG, &store, &[&contract()]);
    assert_eq!(again["nodesCreated"], 0);
    assert_eq!(again["relationshipsCreated"], 0);
    assert_eq!(again["rowsSent"], summary["rowsSent"]);
    assert_eq!(env.count(&store, "MATCH (j:Junction) RETURN count(j)"), 13);
    assert_eq!(
        env.count(&store, "MATCH ()-[s:SEGMENT]->() RETURN count(s)"),
        27
    );
}

/// Write the grid fixture and return its path and way count.
fn write_grid(env: &Env, n: usize) -> (String, usize) {
    let osm = osm_fixture::grid(n);
    let path = env.path(&format!("grid-{n}.osm.pbf"));
    osm.write(&path).unwrap();
    (path.display().to_string(), osm.ways.len())
}

/// The whole street graph of a store as comparable lines.
fn graph(env: &Env, store: &Path) -> (Vec<String>, Vec<String>) {
    let arcs = arcs(env, store)
        .into_iter()
        .map(|(key, a)| {
            format!(
                "{key} {}>{} {:?} {} {}",
                a["a"],
                a["b"],
                flags(&a),
                a["lengthM"],
                a["geom"]
            )
        })
        .collect();
    (junction_keys(env, store), arcs)
}

#[test]
fn windows_write_exactly_the_graph_one_run_writes() {
    // F-17: junctions used to be computed per window, so a way crossing a
    // way of another window was never split there. F-33: the cursor used
    // to mix segment rows into a way ordinal.
    let Some(env) = Env::new() else {
        return;
    };
    env.install(PKG);
    let (pbf, ways) = write_grid(&env, 60);
    assert!(ways > 3_000);

    let whole = env.store("whole");
    let summary = env.run_checked(PKG, &whole, &[&pbf]);
    assert_eq!(summary["status"], "complete");
    assert_eq!(summary["nextOffset"], Value::Null);
    assert_eq!(summary["details"]["waysSelected"], ways);
    let (junctions, arcs_whole) = graph(&env, &whole);
    assert_eq!(junctions.len(), 3_600, "every crossing, and no shape node");
    assert_eq!(arcs_whole.len(), 2 * 2 * 60 * 59);

    // The same file in four windows, each started where the previous
    // run's summary says.
    let size = ways.div_ceil(4);
    let size_arg = size.to_string();
    let parts = env.store("parts");
    let mut offset = 0usize;
    let mut runs = 0;
    loop {
        let offset_arg = offset.to_string();
        let s = env.run_checked(
            PKG,
            &parts,
            &[&pbf, "--max-ways", &size_arg, "--offset", &offset_arg],
        );
        runs += 1;
        let Some(next) = s["nextOffset"].as_u64() else {
            assert_eq!(s["status"], "complete");
            assert_eq!(s["continuation"], Value::Null);
            break;
        };
        assert_eq!(s["status"], "window");
        assert_eq!(next as usize, offset + size, "the cursor is a way ordinal");
        assert_eq!(s["details"]["waysWritten"], size);
        // The continuation is the whole command for the next window.
        let continuation = s["continuation"].as_str().unwrap();
        assert!(
            continuation.ends_with(&format!(
                "{pbf} --max-ways {size} --json --offset {next} -d <store>"
            )),
            "{continuation}"
        );
        offset = next as usize;
    }
    assert_eq!(runs, 4);

    let (junctions_parts, arcs_parts) = graph(&env, &parts);
    assert_eq!(junctions_parts.len(), junctions.len());
    assert_eq!(arcs_parts.len(), arcs_whole.len());
    assert!(junctions_parts == junctions, "the junction sets differ");
    assert!(
        arcs_parts == arcs_whole,
        "the SEGMENT sets differ: windows split ways differently from one run"
    );

    // Re-running a window in the middle creates nothing.
    let offset_arg = size.to_string();
    let again = env.run_checked(
        PKG,
        &parts,
        &[&pbf, "--max-ways", &size_arg, "--offset", &offset_arg],
    );
    assert_eq!(again["nodesCreated"], 0);
    assert_eq!(again["relationshipsCreated"], 0);
}

#[test]
fn a_full_store_stops_at_a_way_and_the_continuation_finishes_the_graph() {
    // F-33, F-06: a run that the store cuts short says so, reports what
    // landed, and names the way to resume from.
    let Some(env) = Env::new() else {
        return;
    };
    env.install(PKG);
    let (pbf, ways) = write_grid(&env, 60);
    let whole = env.store("whole");
    env.run_checked(PKG, &whole, &[&pbf]);

    let store = env.store("small");
    let before = env.totals(&store);
    let stopped = env.run_json_env(
        PKG,
        &store,
        &[&pbf],
        &[("RELATE_LOGICAL_GRAPH_SIZE_LIMIT", "6mb")],
    );
    assert_eq!(stopped["status"], "capacity", "{stopped}");
    env.assert_summary_matches_store(&store, before, &stopped);
    let next = stopped["nextOffset"].as_u64().unwrap() as usize;
    assert!(next > 0 && next < ways, "{next}");
    assert_eq!(stopped["details"]["waysWritten"], next);
    let sent = phase(&stopped, "segments")["rowsSent"].as_u64().unwrap();
    assert!(sent > 0 && sent < 14_160, "{sent}");

    // With room again, the continuation's offset completes the import.
    let offset_arg = next.to_string();
    let rest = env.run_checked(PKG, &store, &[&pbf, "--offset", &offset_arg]);
    assert_eq!(rest["status"], "complete");
    assert!(graph(&env, &store) == graph(&env, &whole));
}

#[test]
fn turn_restrictions_are_opt_in_and_typed() {
    // F-19: everything used to be NO_TURN, conditional ones included.
    // F-37: the flag defaulted to true and could not be turned off.
    let Some(env) = Env::new() else {
        return;
    };
    env.install(PKG);
    let store = env.store("turns");
    let off = env.run_checked(PKG, &store, &[&contract()]);
    assert_eq!(off["warnings"], json!([]));
    assert_eq!(
        env.count(&store, "MATCH ()-[r:NO_TURN|ONLY_TURN]->() RETURN count(r)"),
        0
    );

    let on = env.run_checked(PKG, &store, &[&contract(), "--turn-restrictions"]);
    assert_eq!(phase(&on, "no-turns")["relationshipsCreated"], 1);
    assert_eq!(phase(&on, "only-turns")["relationshipsCreated"], 1);
    let rows = env.query(
        &store,
        "MATCH (a:Junction)-[r:NO_TURN|ONLY_TURN]->(b:Junction) \
         RETURN type(r) AS type, r.key AS key, a.key AS a, b.key AS b, r.via AS via, \
                r.fromWay AS fromWay, r.toWay AS toWay, r.kind AS kind ORDER BY key",
    );
    assert_eq!(
        rows,
        json!([
            {"type": "NO_TURN", "key": "r900", "a": "n8", "b": "n1", "via": "n3",
             "fromWay": "w101", "toWay": "w100", "kind": "no_left_turn"},
            {"type": "ONLY_TURN", "key": "r901", "a": "n1", "b": "n4", "via": "n3",
             "fromWay": "w100", "toWay": "w110", "kind": "only_straight_on"},
        ])
    );
    // The conditional restriction and the via-way one are reported, not
    // stored as if they always applied.
    let warnings = on["warnings"].as_array().unwrap();
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    let warning = warnings[0].as_str().unwrap();
    assert!(
        warning.contains("2 turn restrictions were not stored"),
        "{warning}"
    );
    assert!(warning.contains("1 conditional"), "{warning}");
    assert!(warning.contains("1 with a via way"), "{warning}");
    assert_eq!(on["details"]["turnRestrictionsNotStored"]["conditional"], 1);
    assert!(on["message"]
        .as_str()
        .unwrap()
        .contains("2 turn restrictions (2 created)"));

    env.install("geo-route");
    let trip = env.run_checked(
        "geo-route",
        &store,
        &[
            "--mode",
            "waypoints",
            "--request",
            r#"{"stops":["n1","n3","n4"]}"#,
            "--profile",
            "drive",
            "--turns",
        ],
    );
    let policy = &trip["details"]["diagnostics"]["turnCoverage"];
    assert_eq!(policy["complete"], false);
    assert_eq!(
        policy["applied"].as_u64().unwrap() + policy["unresolved"].as_u64().unwrap(),
        2
    );
    assert_eq!(trip["details"]["result"]["ok"], true);
    // The from- and to-way keys are the arcs' sourceKey.
    assert_eq!(
        env.count(
            &store,
            "MATCH (a)-[r:NO_TURN]->(b) \
             MATCH (a)-[f:SEGMENT {sourceKey: r.fromWay}]->(:Junction {key: r.via}) \
             MATCH (:Junction {key: r.via})-[t:SEGMENT {sourceKey: r.toWay}]->(b) \
             RETURN count(*)"
        ),
        1
    );
    // Simulate a clipped exit in this imported store. The turn still has
    // its original members, although the permitted directed arc is gone.
    env.query(
        &store,
        "MATCH (:Junction {key:'n3'})-[s:SEGMENT]->(:Junction {key:'n4'}) DELETE s",
    );
    let clipped = env.run_checked(
        "geo-route",
        &store,
        &[
            "--mode",
            "waypoints",
            "--request",
            r#"{"stops":["n1","n3","n4"]}"#,
            "--profile",
            "drive",
            "--turns",
            "--coverage",
            "clipped",
        ],
    );
    let d = &clipped["details"]["diagnostics"];
    assert!(d["turnCoverage"]["unresolved"].as_u64().unwrap() >= 1);
    assert_eq!(d["coverage"], "clipped");
    assert_eq!(clipped["details"]["result"]["ok"], false);
}

#[test]
fn places_are_tagged_nodes_chosen_by_key() {
    // F-50: `--tags` was declared and ignored. F-57: places carried only
    // `loc`. F-02: a source tag named `key` must not replace the merge key.
    let Some(env) = Env::new() else {
        return;
    };
    env.install(PKG);
    let store = env.store("places");
    let s = env.run_checked(PKG, &store, &[&contract(), "--pois"]);
    assert_eq!(phase(&s, "places")["nodesCreated"], 3);
    let rows = env.query(
        &store,
        "MATCH (p:Place) RETURN p.key AS key, p.name AS name, p.amenity AS amenity, \
         p.shop AS shop, p.tourism AS tourism, p.geom AS geom, p.geomType AS t, \
         p.src_key AS src_key, p.loc.longitude AS lon ORDER BY key",
    );
    assert_eq!(
        rows,
        json!([
            {"key": "n40", "name": "Corner Cafe", "amenity": "cafe", "shop": null,
             "tourism": null, "geom": "POINT(-122.6785 45.5212)", "t": "Point",
             "src_key": "a source tag named like the merge key", "lon": -122.6785},
            {"key": "n41", "name": "Oak Bakery", "amenity": null, "shop": "bakery",
             "tourism": null, "geom": "POINT(-122.6775 45.5208)", "t": "Point",
             "src_key": null, "lon": -122.6775},
            {"key": "n42", "name": null, "amenity": null, "shop": null,
             "tourism": "viewpoint", "geom": "POINT(-122.6755 45.521)", "t": "Point",
             "src_key": null, "lon": -122.6755},
        ])
    );
    assert!(s["message"]
        .as_str()
        .unwrap()
        .contains("3 places (3 created)"));

    // `--tags` picks the keys: only the memorial is new.
    let s = env.run_checked(PKG, &store, &[&contract(), "--tags", "historic"]);
    assert_eq!(phase(&s, "places")["rowsSent"], 1);
    assert_eq!(phase(&s, "places")["nodesCreated"], 1);
    assert_eq!(
        env.count(
            &store,
            "MATCH (p:Place {key: 'n43', historic: 'memorial'}) RETURN count(p)"
        ),
        1
    );
    // The traffic signal on junction 3 is nobody's place.
    assert_eq!(env.count(&store, "MATCH (p:Place) RETURN count(p)"), 4);
}

#[test]
fn bbox_network_and_no_simplify_choose_what_is_written() {
    let Some(env) = Env::new() else {
        return;
    };
    env.install(PKG);

    // F-50: `--bbox` used to leave ways alone. A box around the middle
    // of the motorway selects that way only, and keeps it whole.
    let store = env.store("bbox");
    let s = env.run_checked(
        PKG,
        &store,
        &[
            &contract(),
            "--bbox",
            "-122.6795,45.5225,-122.6785,45.5235",
            "--pois",
        ],
    );
    assert_eq!(s["details"]["waysSelected"], 1);
    assert_eq!(junction_keys(&env, &store), ["n20", "n22"]);
    assert_eq!(arcs(&env, &store).keys().collect::<Vec<_>>(), ["w105/0/f"]);
    assert_eq!(env.count(&store, "MATCH (p:Place) RETURN count(p)"), 0);

    // `--network drive` leaves out the footway and the steps, and still
    // writes who else may use what it imports.
    let store = env.store("drive");
    let s = env.run_checked(PKG, &store, &[&contract(), "--network", "drive"]);
    assert_eq!(s["details"]["waysSelected"], 9);
    let drive = arcs(&env, &store);
    assert!(!drive
        .keys()
        .any(|k| k.starts_with("w103/") || k.starts_with("w106/")));
    assert_eq!(flags(&drive["w101/0/r"]), (true, false, false));
    assert_eq!(drive.len(), 23);

    // F-37: simplification can be turned off (`--simplify false` was a
    // usage error). Every node of a selected way becomes a junction, and
    // no junction of the simplified graph is lost.
    let store = env.store("raw");
    let s = env.run_checked(PKG, &store, &[&contract(), "--no-simplify"]);
    assert_eq!(phase(&s, "junctions")["nodesCreated"], 19);
    assert_eq!(phase(&s, "segments")["relationshipsCreated"], 38);
    let raw = junction_keys(&env, &store);
    for key in [
        "n1", "n12", "n13", "n20", "n22", "n3", "n31", "n33", "n4", "n5", "n6", "n8", "n9",
    ] {
        assert!(raw.iter().any(|k| k == key), "{key} is missing");
    }
    assert!(raw.iter().any(|k| k == "n2"), "shape points are junctions");

    // A bad flag value is an error, not a default.
    let out = env.run_raw(
        PKG,
        &env.store("bad"),
        &[&contract(), "--network", "fly"],
        &[],
    );
    assert!(!out.status.success());
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("invalid --network 'fly'"),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}
