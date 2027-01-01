//! `geo-export` end to end against the real host. Review finding F-24:
//! the old exporter wrote `{"key": …}` as each feature's only property,
//! ignored `--props`, and exported nothing for a label whose nodes carry
//! `loc` without `geom`. Every run goes through `run_checked`, which also
//! proves that an export writes nothing to the store.

use e2e::{fixture, Env};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};

const PKG: &str = "geo-export";

/// One test at a time (see `import.rs`: freshly copied executables are
/// vetted on first run, and several at once can outlast the host's wait).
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

fn rows(env: &Env, store: &Path, cypher: &str) -> Vec<Value> {
    env.query(store, cypher)
        .as_array()
        .cloned()
        .unwrap_or_else(|| panic!("no rows from {cypher}"))
}

/// A store holding the four downtown buildings.
fn buildings(env: &Env, name: &str) -> PathBuf {
    let store = env.store(name);
    let s = env.run_checked(
        "geo-import",
        &store,
        &[
            &fixture("downtown-buildings.geojson"),
            "--label",
            "Building",
        ],
    );
    assert_eq!(s["nodesCreated"], 4);
    store
}

/// Run an export through `run_checked` and return the summary.
fn export(env: &Env, store: &Path, out: &Path, args: &[&str]) -> Value {
    let mut full: Vec<&str> = args.to_vec();
    full.extend(["--out", out.to_str().unwrap()]);
    let s = env.run_checked(PKG, store, &full);
    assert_eq!(s["status"], "complete", "{s}");
    assert_eq!(s["recorded"], false, "an export stores no run record: {s}");
    s
}

/// The features of an exported GeoJSON `FeatureCollection`.
fn features(path: &Path) -> Vec<Value> {
    let text = std::fs::read_to_string(path).unwrap();
    let v: Value = serde_json::from_str(&text)
        .unwrap_or_else(|e| panic!("{} is not JSON ({e}):\n{text}", path.display()));
    assert_eq!(v["type"], "FeatureCollection");
    for f in v["features"].as_array().unwrap() {
        assert_eq!(f["type"], "Feature");
    }
    v["features"].as_array().unwrap().clone()
}

/// The feature whose `id` is `key`.
fn by_id<'a>(features: &'a [Value], key: &str) -> &'a Value {
    features
        .iter()
        .find(|f| f["id"] == key)
        .unwrap_or_else(|| panic!("no feature with id {key}"))
}

/// A CSV file as header + records.
fn csv(path: &Path) -> (Vec<String>, Vec<Vec<String>>) {
    let text = std::fs::read_to_string(path).unwrap();
    let mut lines = text.lines().map(split_csv_line);
    let header = lines.next().expect("a header");
    (header, lines.collect())
}

/// Split one CSV line (quotes doubled inside quoted cells; no embedded
/// newlines in these fixtures).
fn split_csv_line(line: &str) -> Vec<String> {
    let mut cells = Vec::new();
    let mut cur = String::new();
    let mut quoted = false;
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' if quoted && chars.peek() == Some(&'"') => {
                cur.push('"');
                chars.next();
            }
            '"' => quoted = !quoted,
            ',' if !quoted => cells.push(std::mem::take(&mut cur)),
            other => cur.push(other),
        }
    }
    cells.push(cur);
    cells
}

/// F-24: every scalar property is exported, with its type; the
/// convention's geometry columns are the feature's geometry instead.
#[test]
fn properties_are_exported() {
    let Some((_serial, env)) = env() else { return };
    let store = buildings(&env, "props");
    env.query(
        &store,
        "MATCH (n:Building {key: 'b1'}) SET n.listed = true, n.height = 120.5, \
         n.tags = ['office', 'tower']",
    );
    let before = env.totals(&store);
    let out = env.path("buildings.geojson");
    let s = export(&env, &store, &out, &["--label", "Building"]);
    assert_eq!(
        env.totals(&store),
        before,
        "the store is unchanged by an export"
    );
    assert_eq!(
        env.count(&store, "MATCH (r:GeoImportRun) RETURN count(r) AS c"),
        1,
        "only the import recorded a run"
    );
    assert_eq!(s["details"]["features"], 4);
    assert_eq!(s["details"]["format"], "geojson");
    assert_eq!(
        s["details"]["bytes"].as_u64().unwrap(),
        std::fs::metadata(&out).unwrap().len()
    );
    assert!(
        s["message"]
            .as_str()
            .unwrap()
            .starts_with("exported 4 features from :Building"),
        "{s}"
    );

    let feats = features(&out);
    assert_eq!(feats.len(), 4, "the headline counts what is in the file");
    let b1 = by_id(&feats, "b1");
    let p = &b1["properties"];
    // The old code exported only `key`.
    assert_eq!(p["name"], "Pioneer Tower");
    assert_eq!(p["floors"], json!(42), "a number stays a number");
    assert_eq!(p["listed"], json!(true), "a boolean stays a boolean");
    assert_eq!(p["height"], json!(120.5));
    assert_eq!(p["tags"], json!(["office", "tower"]), "a list is an array");
    assert_eq!(p["key"], "b1");
    assert!(
        p["areaM2"].as_f64().unwrap() > 8000.0,
        "measures ride along"
    );
    for geometry_column in ["loc", "geom", "bbox", "srid", "geomType"] {
        assert!(
            p.get(geometry_column).is_none(),
            "{geometry_column} is the geometry, not a property"
        );
    }
    assert_eq!(b1["geometry"]["type"], "Polygon");
    assert_eq!(
        b1["geometry"]["coordinates"][0][0],
        json!([-122.678, 45.518])
    );
    assert_eq!(
        b1["geometry"]["coordinates"][0].as_array().unwrap().len(),
        5
    );
}

/// F-24 / F-50: `--props` was declared and did nothing.
#[test]
fn props_restricts_and_no_props_leaves_the_key() {
    let Some((_serial, env)) = env() else { return };
    let store = buildings(&env, "restrict");
    let out = env.path("named.geojson");
    export(
        &env,
        &store,
        &out,
        &["--label", "Building", "--props", "floors"],
    );
    for f in features(&out) {
        let mut names: Vec<&String> = f["properties"].as_object().unwrap().keys().collect();
        names.sort();
        assert_eq!(names, ["floors", "key"], "{f}");
    }
    let out = env.path("bare.geojson");
    export(&env, &store, &out, &["--label", "Building", "--no-props"]);
    let feats = features(&out);
    assert_eq!(feats.len(), 4);
    for f in &feats {
        assert_eq!(f["properties"], json!({"key": f["id"]}));
        assert_eq!(f["geometry"]["type"], "Polygon");
    }
    // A name that matches nothing is said, not silently empty.
    let out = env.path("typo.geojson");
    let s = export(
        &env,
        &store,
        &out,
        &["--label", "Building", "--props", "flors"],
    );
    let warnings = s["warnings"].to_string();
    assert!(warnings.contains("flors"), "{warnings}");
    // The two cannot be combined.
    let refused = env.run_raw(
        PKG,
        &store,
        &[
            "--label",
            "Building",
            "--props",
            "name",
            "--no-props",
            "--out",
            env.path("x.geojson").to_str().unwrap(),
        ],
        &[],
    );
    assert!(!refused.status.success());
}

/// F-24: `--label Connector` exported 0 features because its nodes have
/// `loc` but no `geom`.
#[test]
fn a_loc_only_label_exports_points() {
    let Some((_serial, env)) = env() else { return };
    let store = env.store("loconly");
    env.query(
        &store,
        "UNWIND range(0, 4) AS i \
         CREATE (c:Connector {key: 'c' + toString(i), rank: i}) \
         SET c.loc = point({longitude: -122.68 + i * 0.001, latitude: 45.52})",
    );
    env.query(&store, "CREATE (:Connector {key: 'nowhere'})");
    let out = env.path("connectors.geojson");
    let s = export(&env, &store, &out, &["--label", "Connector"]);
    let feats = features(&out);
    assert_eq!(feats.len(), 5, "the old exporter wrote 0 features here");
    assert_eq!(s["details"]["features"], 5);
    let c2 = by_id(&feats, "c2");
    assert_eq!(c2["geometry"]["type"], "Point");
    let xy = c2["geometry"]["coordinates"].as_array().unwrap();
    assert!((xy[0].as_f64().unwrap() + 122.678).abs() < 1e-9, "{xy:?}");
    assert!((xy[1].as_f64().unwrap() - 45.52).abs() < 1e-9, "{xy:?}");
    assert_eq!(c2["properties"], json!({"key": "c2", "rank": 2}));
    // The node with neither geom nor loc is counted, not exported.
    assert_eq!(s["details"]["withoutGeometry"], 1);
    assert!(
        s["warnings"].to_string().contains("neither geom nor loc"),
        "{s}"
    );
}

/// Three hand-made street arcs between junctions, one relationship type
/// without geometry beside them.
fn street(env: &Env, name: &str) -> PathBuf {
    let store = env.store(name);
    // Literal coordinates, so the expected output is exact.
    env.query(
        &store,
        "UNWIND [['j0', -122.68], ['j1', -122.679], ['j2', -122.678], ['j3', -122.677]] AS p \
         CREATE (j:Junction {key: p[0]}) \
         SET j.loc = point({longitude: p[1], latitude: 45.52})",
    );
    env.query(
        &store,
        "UNWIND [ \
           {a: 'j0', b: 'j1', key: 'w1/0/f', car: true, \
            geom: 'LINESTRING(-122.68 45.52,-122.679 45.52)', \
            bbox: [-122.68, 45.52, -122.679, 45.52]}, \
           {a: 'j1', b: 'j2', key: 'w1/1/f', car: true, \
            geom: 'LINESTRING(-122.679 45.52,-122.678 45.52)', \
            bbox: [-122.679, 45.52, -122.678, 45.52]}, \
           {a: 'j2', b: 'j3', key: 'w1/2/f', car: false, \
            geom: 'LINESTRING(-122.678 45.52,-122.677 45.52)', \
            bbox: [-122.678, 45.52, -122.677, 45.52]}] AS row \
         MATCH (a:Junction {key: row.a}), (b:Junction {key: row.b}) \
         CREATE (a)-[s:SEGMENT {key: row.key, sourceKey: 'w1', class: 'residential', \
                 lengthM: 78.2, car: row.car, foot: true}]->(b) \
         SET s.geom = row.geom, s.bbox = row.bbox",
    );
    env.query(
        &store,
        "MATCH (a:Junction {key: 'j0'}), (b:Junction {key: 'j3'}) \
         CREATE (a)-[:NEAR {distanceM: 234.5}]->(b)",
    );
    store
}

/// A relationship whose own box crosses the antimeridian is found from
/// either side of it, and not from the far side of the globe.
#[test]
fn a_bbox_finds_relationships_across_the_antimeridian() {
    let Some((_serial, env)) = env() else { return };
    let store = env.store("ferry");
    env.query(
        &store,
        "CREATE (:Port {key: 'a', loc: point({longitude: 179.0, latitude: -17.0})}) \
         -[:FERRY {key: 'f', geom: 'LINESTRING(179 -17,-179 -17)', \
                   bbox: [179.0, -17.0, -179.0, -17.0]}]-> \
         (:Port {key: 'b', loc: point({longitude: -179.0, latitude: -17.0})})",
    );
    for (i, (bbox, found)) in [
        ("179.2,-18,180,-16", 1),
        ("-180,-18,-179.2,-16", 1),
        ("-10,-18,10,-16", 0),
        ("179.2,0,180,1", 0),
    ]
    .into_iter()
    .enumerate()
    {
        let out = env.path(&format!("ferry-{i}.geojson"));
        export(&env, &store, &out, &["--rel-type", "FERRY", "--bbox", bbox]);
        assert_eq!(features(&out).len(), found, "{bbox}");
    }
}

#[test]
fn relationships_with_geometry_export_as_lines() {
    let Some((_serial, env)) = env() else { return };
    let store = street(&env, "arcs");
    let out = env.path("segments.geojson");
    let s = export(&env, &store, &out, &["--rel-type", "SEGMENT"]);
    assert_eq!(s["details"]["features"], 3);
    assert_eq!(s["details"]["relType"], "SEGMENT");
    let feats = features(&out);
    assert_eq!(feats.len(), 3);
    let arc = by_id(&feats, "w1/1/f");
    assert_eq!(arc["geometry"]["type"], "LineString");
    assert_eq!(
        arc["geometry"]["coordinates"],
        json!([[-122.679, 45.52], [-122.678, 45.52]])
    );
    assert_eq!(
        arc["properties"],
        json!({
            "key": "w1/1/f", "sourceKey": "w1", "class": "residential", "lengthM": 78.2,
            "car": true, "foot": true, "from": "j1", "to": "j2"
        }),
        "the relationship's properties plus its endpoint keys"
    );
    assert_eq!(by_id(&feats, "w1/2/f")["properties"]["car"], json!(false));

    // Filters work on `r`.
    let out = env.path("drivable.geojson");
    export(
        &env,
        &store,
        &out,
        &["--rel-type", "SEGMENT", "--where", "r.car = true"],
    );
    assert_eq!(features(&out).len(), 2);
    // The bbox is tested against the relationship's own bbox.
    let out = env.path("west.geojson");
    export(
        &env,
        &store,
        &out,
        &[
            "--rel-type",
            "SEGMENT",
            "--bbox",
            "-122.6805,45.51,-122.6795,45.53",
        ],
    );
    let ids: Vec<Value> = features(&out).iter().map(|f| f["id"].clone()).collect();
    assert_eq!(ids, [json!("w1/0/f")]);

    // A relationship without geom is counted, or drawn between its
    // endpoints when asked.
    let out = env.path("near.geojson");
    let s = export(&env, &store, &out, &["--rel-type", "NEAR"]);
    assert_eq!(features(&out).len(), 0);
    assert_eq!(s["details"]["withoutGeometry"], 1);
    assert!(s["warnings"].to_string().contains("--rels-as-lines"), "{s}");
    let out = env.path("near-lines.geojson");
    export(
        &env,
        &store,
        &out,
        &["--rel-type", "NEAR", "--rels-as-lines"],
    );
    let feats = features(&out);
    assert_eq!(feats.len(), 1);
    assert!(
        feats[0].get("id").is_none(),
        "a NEAR relationship has no key"
    );
    assert_eq!(
        feats[0]["geometry"]["coordinates"],
        json!([[-122.68, 45.52], [-122.677, 45.52]])
    );
    assert_eq!(
        feats[0]["properties"],
        json!({"distanceM": 234.5, "from": "j0", "to": "j3"})
    );

    // Exactly one of --label / --rel-type.
    let both = env.run_raw(
        PKG,
        &store,
        &[
            "--label",
            "Junction",
            "--rel-type",
            "SEGMENT",
            "--out",
            env.path("both.geojson").to_str().unwrap(),
        ],
        &[],
    );
    assert!(!both.status.success());
    assert!(String::from_utf8_lossy(&both.stderr).contains("exactly one"));
}

#[test]
fn where_bbox_and_limit_select_features() {
    let Some((_serial, env)) = env() else { return };
    let store = buildings(&env, "filters");
    let ids = |path: &Path| -> Vec<String> {
        let mut ids: Vec<String> = features(path)
            .iter()
            .map(|f| f["id"].as_str().unwrap().to_string())
            .collect();
        ids.sort();
        ids
    };
    let out = env.path("tall.geojson");
    let s = export(
        &env,
        &store,
        &out,
        &["--label", "Building", "--where", "n.floors >= 12"],
    );
    assert_eq!(ids(&out), ["b1", "b2"]);
    assert_eq!(s["details"]["features"], 2);

    // The box selects on `loc`; b4 (around -122.67875, 45.51725) is the
    // only building whose representative point lies in it. The value
    // starts with '-' and is passed after a space.
    let out = env.path("corner.geojson");
    export(
        &env,
        &store,
        &out,
        &[
            "--label",
            "Building",
            "--bbox",
            "-122.6795,45.5165,-122.6782,45.5178",
        ],
    );
    assert_eq!(ids(&out), ["b4"]);

    // Both at once.
    let out = env.path("both.geojson");
    export(
        &env,
        &store,
        &out,
        &[
            "--label",
            "Building",
            "--where",
            "n.floors < 40",
            "--bbox",
            "-122.6781,45.5179,-122.6759,45.5201",
        ],
    );
    assert_eq!(ids(&out), ["b2", "b3"]);

    let out = env.path("two.geojson");
    let s = export(&env, &store, &out, &["--label", "Building", "--limit", "2"]);
    assert_eq!(features(&out).len(), 2);
    assert_eq!(s["details"]["features"], 2);
    assert_eq!(s["details"]["limitReached"], true);
    assert!(s["message"].as_str().unwrap().contains("--limit"), "{s}");

    // A filter that matches nothing writes a valid, empty collection and
    // says so.
    let out = env.path("none.geojson");
    let s = export(
        &env,
        &store,
        &out,
        &["--label", "Building", "--where", "n.floors > 1000"],
    );
    assert_eq!(features(&out).len(), 0);
    assert!(s["warnings"].to_string().contains("nothing matched"), "{s}");

    // A fragment that is not a predicate is refused before any read.
    let refused = env.run_raw(
        PKG,
        &store,
        &[
            "--label",
            "Building",
            "--where",
            "true) DETACH DELETE n //",
            "--out",
            env.path("evil.geojson").to_str().unwrap(),
        ],
        &[],
    );
    assert!(!refused.status.success());
    assert!(!env.path("evil.geojson").exists());
    assert_eq!(
        env.count(&store, "MATCH (n:Building) RETURN count(n) AS c"),
        4
    );
}

#[test]
fn csv_has_a_wkt_column_and_one_column_per_property() {
    let Some((_serial, env)) = env() else { return };
    let store = buildings(&env, "csv");
    // A property only one node has, on the last node read: the header
    // must still carry it.
    env.query(
        &store,
        "MATCH (n:Building {key: 'b4'}) SET n.zip = '02134', n.listed = true, n.tags = ['a', 'b']",
    );
    let out = env.path("buildings.csv");
    let s = export(&env, &store, &out, &["--label", "Building"]);
    assert_eq!(s["details"]["format"], "csv", "chosen by the extension");
    assert_eq!(s["details"]["features"], 4);
    let (header, records) = csv(&out);
    assert_eq!(
        header,
        [
            "key",
            "geom",
            "areaM2",
            "floors",
            "listed",
            "name",
            "perimeterM",
            "tags",
            "zip"
        ]
    );
    assert_eq!(records.len(), 4);
    let col = |name: &str| header.iter().position(|h| h == name).unwrap();
    let b1 = records.iter().find(|r| r[0] == "b1").unwrap();
    assert_eq!(
        b1[col("geom")],
        "POLYGON((-122.678 45.518,-122.677 45.518,-122.677 45.519,-122.678 45.519,-122.678 45.518))"
    );
    assert_eq!(b1[col("name")], "Pioneer Tower");
    assert_eq!(b1[col("floors")], "42");
    assert_eq!(b1[col("zip")], "", "absent is an empty cell");
    let b4 = records.iter().find(|r| r[0] == "b4").unwrap();
    assert_eq!(b4[col("zip")], "02134");
    assert_eq!(b4[col("listed")], "true");
    assert_eq!(b4[col("tags")], "[\"a\",\"b\"]", "a list is JSON text");
    assert!(s["warnings"].as_array().unwrap().is_empty(), "{s}");

    // --format overrides the extension; --props narrows the columns.
    let out = env.path("narrow.txt");
    export(
        &env,
        &store,
        &out,
        &["--label", "Building", "--format", "csv", "--props", "name"],
    );
    let (header, records) = csv(&out);
    assert_eq!(header, ["key", "geom", "name"]);
    assert_eq!(records.len(), 4);

    // Newline-delimited GeoJSON: one feature per line.
    let out = env.path("buildings.geojsonl");
    let s = export(&env, &store, &out, &["--label", "Building"]);
    assert_eq!(s["details"]["format"], "geojsonl");
    let text = std::fs::read_to_string(&out).unwrap();
    let lines: Vec<Value> = text
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(lines.len(), 4);
    assert!(lines.iter().all(|f| f["type"] == "Feature"));
    assert!(lines.iter().any(|f| f["properties"]["zip"] == "02134"));

    // An extension that names no format needs --format.
    let unknown = env.run_raw(
        PKG,
        &store,
        &[
            "--label",
            "Building",
            "--out",
            env.path("x.dat").to_str().unwrap(),
        ],
        &[],
    );
    assert!(!unknown.status.success());
    assert!(String::from_utf8_lossy(&unknown.stderr).contains("--format"));
}

/// Export, then `geo-import --key key` into a fresh store: the same
/// keys, the same `geom` strings, the same scalar properties.
#[test]
fn the_round_trip_reproduces_keys_geometries_and_properties() {
    let Some((_serial, env)) = env() else { return };
    let store = buildings(&env, "source");
    env.query(
        &store,
        "MATCH (n:Building {key: 'b2'}) SET n.listed = true, n.height = 61.5, \
         n.tags = ['shop', 'office'], n.zip = '02134'",
    );
    // Points too: the POI file has no ids, so its keys are content hashes.
    env.run_checked(
        "geo-import",
        &store,
        &[&fixture("downtown-pois.csv"), "--label", "Poi"],
    );
    const SHAPE: &str = "RETURN n.key AS key, n.geom AS geom, n.geomType AS geomType, \
                         n.bbox AS bbox, n.name AS name, n.floors AS floors, n.listed AS listed, \
                         n.height AS height, n.tags AS tags, n.zip AS zip, n.kind AS kind, \
                         n.areaM2 AS areaM2 ORDER BY key";
    let read = |store: &Path, label: &str| rows(&env, store, &format!("MATCH (n:{label}) {SHAPE}"));

    for (format, file) in [
        ("geojson", "rt.geojson"),
        ("csv", "rt.csv"),
        ("geoparquet", "rt.parquet"),
    ] {
        let back = env.store(&format!("back-{format}"));
        for label in ["Building", "Poi"] {
            let out = env.path(&format!("{label}-{file}"));
            let summary = export(&env, &store, &out, &["--label", label]);
            assert_eq!(
                summary["details"]["format"], format,
                "chosen by the extension"
            );
            let mut args = vec![out.to_str().unwrap(), "--label", label, "--key", "key"];
            if format == "csv" {
                // CSV has no types of its own: say which text is text.
                args.extend(["--types", "zip:string"]);
            }
            let s = env.run_checked("geo-import", &back, &args);
            assert_eq!(s["skipped"], 0, "{s}");
        }
        let (a, b) = (read(&store, "Building"), read(&back, "Building"));
        assert_eq!(a.len(), 4);
        for (x, y) in a.iter().zip(&b) {
            for column in [
                "key", "geom", "geomType", "bbox", "name", "floors", "height", "zip",
            ] {
                assert_eq!(x[column], y[column], "{format}: {column} of {}", x["key"]);
            }
            assert!(
                (x["areaM2"].as_f64().unwrap() - y["areaM2"].as_f64().unwrap()).abs() < 1e-6,
                "{format}: the measure is recomputed from the same geometry"
            );
            if format == "geojson" {
                // JSON keeps booleans and lists; CSV has only text for
                // them (the README's round-trip caveats).
                assert_eq!(x["listed"], y["listed"]);
                assert_eq!(x["tags"], y["tags"]);
            } else if format == "geoparquet" {
                // Typed columns keep a boolean; a list is JSON text.
                assert_eq!(x["listed"], y["listed"]);
                if x["key"] == "b2" {
                    assert_eq!(y["tags"], "[\"shop\",\"office\"]");
                }
            } else if x["key"] == "b2" {
                assert_eq!(y["listed"], "true");
                assert_eq!(y["tags"], "[\"shop\",\"office\"]");
            }
        }
        let (a, b) = (read(&store, "Poi"), read(&back, "Poi"));
        assert_eq!(a.len(), 4);
        for (x, y) in a.iter().zip(&b) {
            for column in ["key", "geom", "geomType", "bbox", "name", "kind"] {
                assert_eq!(x[column], y[column], "{format}: {column} of {}", x["name"]);
            }
        }
    }
}

#[test]
fn an_existing_file_is_not_overwritten_unless_asked() {
    let Some((_serial, env)) = env() else { return };
    let store = buildings(&env, "overwrite");
    let out = env.path("keep.geojson");
    std::fs::write(&out, "precious").unwrap();
    let refused = env.run_raw(
        PKG,
        &store,
        &["--label", "Building", "--out", out.to_str().unwrap()],
        &[],
    );
    assert!(!refused.status.success());
    let err = String::from_utf8_lossy(&refused.stderr);
    assert!(
        err.contains("already exists") && err.contains("--overwrite"),
        "{err}"
    );
    assert_eq!(std::fs::read_to_string(&out).unwrap(), "precious");
    assert!(
        !env.path("keep.geojson.partial").exists(),
        "a refused export leaves nothing behind"
    );

    let before = env.totals(&store);
    let s = export(&env, &store, &out, &["--label", "Building", "--overwrite"]);
    assert_eq!(features(&out).len(), 4);
    assert_eq!(s["details"]["features"], 4);
    assert!(!env.path("keep.geojson.partial").exists());
    // A failed export, a refused one and a successful one: none wrote to
    // the store, and none recorded a run.
    assert_eq!(env.totals(&store), before);
    assert_eq!(
        env.count(
            &store,
            "MATCH (r:GeoImportRun) WHERE r.tool = 'geo-export' RETURN count(r) AS c"
        ),
        0
    );

    // --out is required.
    let missing = env.run_raw(PKG, &store, &["--label", "Building"], &[]);
    assert!(!missing.status.success());
    assert!(String::from_utf8_lossy(&missing.stderr).contains("--out"));
}
