//! `geo-import` end to end against the real host: one key / property /
//! CRS / clip / window policy for every format. Each test pins a finding
//! of the adversarial review (F-nn) and would have failed before the fix.
//! Every run goes through `run_checked`, which also asserts that the
//! summary's counters equal what appeared in the store.

use e2e::{fixture, Env};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};

const PKG: &str = "geo-import";

/// The `name` property of the four downtown buildings, sorted.
const BUILDING_NAMES: [&str; 4] = [
    "Alder House",
    "Morrison Block",
    "Pioneer Tower",
    "Yamhill Lofts",
];

/// One test at a time. Every test installs its own copy of the package
/// executable, and the operating system vets a freshly copied executable
/// the first time it runs; eleven of those at once can outlast the
/// host's ten-second wait for the child's first request.
static SERIAL: Mutex<()> = Mutex::new(());

fn env() -> Option<(MutexGuard<'static, ()>, Env)> {
    let serial = SERIAL
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let env = Env::new()?;
    env.install(PKG);
    Some((serial, env))
}

fn adversarial(name: &str) -> String {
    fixture(&format!("adversarial/{name}"))
}

fn rows(env: &Env, store: &Path, cypher: &str) -> Vec<Value> {
    env.query(store, cypher)
        .as_array()
        .cloned()
        .unwrap_or_else(|| panic!("no rows from {cypher}"))
}

/// A JSON array of strings (a summary's `warnings`, say).
fn texts(v: &Value) -> Vec<String> {
    v.as_array()
        .unwrap_or_else(|| panic!("not an array: {v}"))
        .iter()
        .map(|x| {
            x.as_str()
                .map(str::to_string)
                .unwrap_or_else(|| x.to_string())
        })
        .collect()
}

fn strings(rows: &[Value], column: &str) -> Vec<String> {
    rows.iter()
        .map(|r| match &r[column] {
            Value::String(s) => s.clone(),
            other => other.to_string(),
        })
        .collect()
}

/// The property names of every `label` node, minus the convention's own.
fn extra_props(env: &Env, store: &Path, label: &str) -> Vec<String> {
    const CONVENTION: &[&str] = &[
        "key",
        "loc",
        "geom",
        "geomType",
        "bbox",
        "srid",
        "sourceSrid",
        "lengthM",
        "areaM2",
        "perimeterM",
    ];
    let mut names: Vec<String> = Vec::new();
    for row in rows(
        env,
        store,
        &format!("MATCH (n:{label}) RETURN keys(n) AS k"),
    ) {
        for k in row["k"].as_array().expect("keys(n)") {
            let k = k.as_str().unwrap().to_string();
            if !CONVENTION.contains(&k.as_str()) && !names.contains(&k) {
                names.push(k);
            }
        }
    }
    names.sort();
    names
}

/// The arguments of the continuation a windowed or capacity-stopped run
/// printed: everything between `relate run geo-import` and `-d <store>`.
/// `--json` is dropped because `run_checked` adds its own.
fn continuation_args(summary: &Value) -> Vec<String> {
    let text = summary["continuation"]
        .as_str()
        .unwrap_or_else(|| panic!("no continuation in {summary}"));
    // A POSIX-shell split, enough for what `shell_quote` writes: bare
    // words and '…' with '\'' for an embedded quote.
    let mut words: Vec<String> = Vec::new();
    let mut cur = String::new();
    let mut in_word = false;
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\'' => {
                in_word = true;
                for q in chars.by_ref() {
                    if q == '\'' {
                        break;
                    }
                    cur.push(q);
                }
            }
            '\\' => {
                in_word = true;
                if let Some(n) = chars.next() {
                    cur.push(n);
                }
            }
            c if c.is_whitespace() => {
                if in_word {
                    words.push(std::mem::take(&mut cur));
                    in_word = false;
                }
            }
            c => {
                in_word = true;
                cur.push(c);
            }
        }
    }
    if in_word {
        words.push(cur);
    }
    assert_eq!(
        &words[..3],
        ["relate", "run", PKG],
        "the continuation is a full command: {text}"
    );
    let end = words
        .iter()
        .rposition(|w| w == "-d")
        .unwrap_or_else(|| panic!("the continuation ends with -d <store>: {text}"));
    words[3..end]
        .iter()
        .filter(|w| *w != "--json")
        .cloned()
        .collect()
}

/// Run, then keep following the printed continuation until the run says
/// it is complete. Returns every summary.
fn run_to_completion(env: &Env, store: &Path, args: &[&str]) -> Vec<Value> {
    let mut summaries = vec![env.run_checked(PKG, store, args)];
    for _ in 0..200 {
        let last = summaries.last().unwrap();
        if last["status"] != "window" {
            break;
        }
        let next = continuation_args(last);
        let next: Vec<&str> = next.iter().map(String::as_str).collect();
        summaries.push(env.run_checked(PKG, store, &next));
    }
    assert_eq!(
        summaries.last().unwrap()["status"],
        "complete",
        "the windows must end in a complete run"
    );
    summaries
}

fn total(summaries: &[Value], field: &str) -> i64 {
    summaries.iter().map(|s| s[field].as_i64().unwrap()).sum()
}

/// What a label holds, in a form two stores can be compared by.
fn contents(env: &Env, store: &Path, label: &str) -> Value {
    env.query(
        store,
        &format!(
            "MATCH (n:{label}) RETURN n.key AS k, n.geom AS g, n.bbox AS b, n.name AS name \
             ORDER BY k"
        ),
    )
}

/// A CSV of `n` points on a grid over downtown Portland in web-mercator
/// metres (EPSG:3857), with zero-padded ids. Every 70th row has no id (it
/// cannot be keyed) and every 90th has an unreadable x.
fn mercator_csv(env: &Env, name: &str, n: usize) -> PathBuf {
    let path = env.path(name);
    let mut text = String::from("id,name,x,y\n");
    for i in 0..n {
        let lon = -122.70 + (i % 100) as f64 * 0.0006;
        let lat = 45.50 + (i / 100) as f64 * 0.0006;
        let x = lon.to_radians() * 6_378_137.0;
        let y = lat.to_radians().tan().asinh() * 6_378_137.0;
        let id = if i % 70 == 69 {
            String::new()
        } else {
            format!("{i:05}")
        };
        let x = if i % 90 == 89 {
            "east".to_string()
        } else {
            format!("{x:.3}")
        };
        text.push_str(&format!("{id},point {i},{x},{y:.3}\n"));
    }
    std::fs::write(&path, text).unwrap();
    path
}

/// How many rows of a `mercator_csv` of `n` import, and how many do not.
fn mercator_expect(n: usize) -> (usize, usize) {
    let bad = (0..n).filter(|i| i % 70 == 69 || i % 90 == 89).count();
    (n - bad, bad)
}

/// F-20: `--key` and `--props` reach every format; the key is the named
/// column, only the named properties are stored, and the key column is
/// found even though `--props` leaves it out.
#[test]
fn key_and_props_apply_to_every_format() {
    let Some((_serial, env)) = env() else { return };

    // GeoJSON: the key is `name`, not the feature id; only `floors` is kept.
    let store = env.store("geojson");
    let s = env.run_checked(
        PKG,
        &store,
        &[
            &fixture("downtown-buildings.geojson"),
            "--label",
            "Building",
            "--key",
            "name",
            "--props",
            "floors",
        ],
    );
    assert_eq!(s["nodesCreated"], 4);
    let r = rows(
        &env,
        &store,
        "MATCH (n:Building) RETURN n.key AS k, n.floors AS f ORDER BY k",
    );
    assert_eq!(
        strings(&r, "k"),
        BUILDING_NAMES,
        "keys are the building names, not the feature ids b1..b4"
    );
    assert!(r.iter().all(|row| row["f"].is_i64()), "floors is stored");
    assert_eq!(extra_props(&env, &store, "Building"), ["floors"]);

    // CSV.
    let store = env.store("csv");
    env.run_checked(
        PKG,
        &store,
        &[
            &fixture("downtown-pois.csv"),
            "--label",
            "Place",
            "--key",
            "name",
            "--props",
            "kind",
        ],
    );
    let r = rows(&env, &store, "MATCH (n:Place) RETURN n.key AS k ORDER BY k");
    assert_eq!(
        strings(&r, "k"),
        [
            "Director Park",
            "Pioneer Courthouse",
            "Pioneer Square",
            "Powell's City of Books"
        ]
    );
    assert_eq!(extra_props(&env, &store, "Place"), ["kind"]);

    // GeoParquet: the review ran exactly this shape and both flags were
    // ignored (the `id` stayed the key and every column was kept).
    let store = env.store("parquet");
    let s = env.run_checked(
        PKG,
        &store,
        &[
            &adversarial("places.parquet"),
            "--label",
            "Place",
            "--key",
            "version",
            "--props",
            "confidence",
        ],
    );
    assert_eq!(s["nodesCreated"], 200);
    assert_eq!(s["details"]["format"], "GeoParquet");
    let r = rows(
        &env,
        &store,
        "MATCH (n:Place) WHERE n.key IN ['0', '7', '199'] RETURN n.key AS k ORDER BY k",
    );
    assert_eq!(strings(&r, "k"), ["0", "199", "7"], "the key is `version`");
    assert_eq!(
        env.count(
            &store,
            "MATCH (n:Place) WHERE n.key STARTS WITH 'place-' RETURN count(n) AS c"
        ),
        0,
        "not the native id"
    );
    assert_eq!(extra_props(&env, &store, "Place"), ["confidence"]);
}

/// F-20 for the formats the review found deaf to `--key` and `--props`:
/// GeoPackage (with `--layer`, in a projected CRS), FlatGeobuf (clipped
/// through its index) and GPX (segments kept apart, review §8.9).
#[test]
fn geopackage_flatgeobuf_and_gpx_follow_the_same_policy() {
    let Some((_serial, env)) = env() else { return };
    let store = env.store("formats");
    let sites = |label: &str| {
        rows(
            &env,
            &store,
            &format!(
                "MATCH (n:{label}) RETURN n.key AS k, n.loc.longitude AS x, n.loc.latitude AS y \
                 ORDER BY k"
            ),
        )
    };
    // Where the five sites really are (the fixtures hold the same points
    // in different formats and coordinate systems).
    let truth = [
        ("S-001", -122.6775, 45.5189),
        ("S-002", -122.6815, 45.5231),
        ("S-003", -122.6779, 45.5184),
        ("S-004", -122.6818, 45.5186),
        ("S-005", -122.5946, 45.5118),
    ];
    let assert_sites = |r: &[Value], expect: &[(&str, f64, f64)]| {
        assert_eq!(r.len(), expect.len(), "{r:?}");
        for (row, (key, lon, lat)) in r.iter().zip(expect) {
            assert_eq!(row["k"], *key);
            let (x, y) = (row["x"].as_f64().unwrap(), row["y"].as_f64().unwrap());
            assert!(
                (x - lon).abs() < 1e-4 && (y - lat).abs() < 1e-4,
                "{key}: stored ({x}, {y}), really at ({lon}, {lat})"
            );
        }
    };

    // GeoPackage: the default layer keys on the integer primary key …
    let s = env.run_checked(
        PKG,
        &store,
        &[&adversarial("sites.gpkg"), "--label", "Default"],
    );
    assert_eq!(s["details"]["layer"], "sites");
    let r = rows(
        &env,
        &store,
        "MATCH (n:Default) RETURN n.key AS k, n.open AS open ORDER BY n.fid",
    );
    assert_eq!(strings(&r, "k"), ["10", "20", "30", "40", "50"]);
    assert_eq!(r[0]["open"], true, "a BOOLEAN column is a boolean");
    // … and --layer picks the UTM one, which --key, --props and the
    // layer's own CRS all apply to.
    let s = env.run_checked(
        PKG,
        &store,
        &[
            &adversarial("sites.gpkg"),
            "--label",
            "Utm",
            "--layer",
            "sites_utm",
            "--key",
            "code",
            "--props",
            "name",
        ],
    );
    assert_eq!(s["details"]["layer"], "sites_utm");
    assert_eq!(s["details"]["sourceCrs"], "EPSG:32610");
    assert_sites(&sites("Utm"), &truth);
    assert_eq!(extra_props(&env, &store, "Utm"), ["name"]);
    let out = env.run_raw(
        PKG,
        &store,
        &[&adversarial("sites.gpkg"), "--layer", "no_such_layer"],
        &[],
    );
    assert!(!out.status.success());
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("sites, sites_utm"),
        "the layers are listed: {stderr}"
    );

    // FlatGeobuf, clipped: the packed index answers the box.
    let s = env.run_checked(
        PKG,
        &store,
        &[
            &adversarial("sites.fgb"),
            "--label",
            "Fgb",
            "--key",
            "code",
            "--props",
            "visitors",
            "--bbox",
            "-122.70,45.50,-122.66,45.54",
        ],
    );
    assert_eq!(s["details"]["reader"]["rowsScanned"], 4, "{s}");
    assert_eq!(s["details"]["reader"]["rowsClipped"], 1);
    assert_sites(&sites("Fgb"), &truth[..4]);
    assert_eq!(extra_props(&env, &store, "Fgb"), ["visitors"]);

    // GPX: keyed by name; a track with a pause is two lines, not one
    // line drawn across the gap.
    env.run_checked(
        PKG,
        &store,
        &[
            &adversarial("paused-track.gpx"),
            "--label",
            "Gpx",
            "--key",
            "name",
            "--props",
            "kind",
        ],
    );
    let r = rows(
        &env,
        &store,
        "MATCH (n:Gpx) RETURN n.key AS k, n.kind AS kind, n.geomType AS t, n.geom AS g, \
         n.lengthM AS len ORDER BY k",
    );
    assert_eq!(
        strings(&r, "k"),
        [
            "Pioneer Square",
            "Planned route",
            "Powell's City of Books",
            "Walk with a pause"
        ]
    );
    assert_eq!(r[3]["t"], "MultiLineString");
    assert_eq!(r[3]["kind"], "track");
    assert!(
        r[3]["g"].as_str().unwrap().contains("),("),
        "two segments: {}",
        r[3]["g"]
    );
    // Walked: about 144 m and 77 m. Bridging the pause would add 340 m.
    let walked = r[3]["len"].as_f64().unwrap();
    assert!((200.0..260.0).contains(&walked), "{walked} m");
    assert_eq!(extra_props(&env, &store, "Gpx"), ["kind"]);
}

/// F-11: nested GeoParquet columns reach the store — as JSON strings by
/// default, as `parent_child` properties with `--flatten` — and a flat
/// list stays a list.
#[test]
fn nested_parquet_columns_are_stored() {
    let Some((_serial, env)) = env() else { return };
    let store = env.store("nested");
    let s = env.run_checked(
        PKG,
        &store,
        &[&adversarial("places.parquet"), "--label", "Place"],
    );
    assert_eq!(s["nodesCreated"], 200);
    let json_props = texts(&s["details"]["jsonProps"]);
    assert!(json_props.contains(&"names".to_string()), "{s}");
    let r = rows(
        &env,
        &store,
        "MATCH (n:Place {key: 'place-0001'}) RETURN n.names AS names, n.categories AS cats, \
         n.kind AS kind, n.updated AS updated, n.id AS id",
    );
    let names: Value = serde_json::from_str(r[0]["names"].as_str().expect("a JSON string"))
        .expect("the names property parses as JSON");
    assert_eq!(names["primary"], "Place 1");
    assert_eq!(names["common"]["es"], "Lugar 1");
    assert_eq!(r[0]["cats"], serde_json::json!(["cafe", "coffee_shop"]));
    assert_eq!(r[0]["kind"], "cafe");
    assert_eq!(r[0]["updated"], "2026-11-18T00:00:01Z");
    assert_eq!(r[0]["id"], "place-0001");
    assert_eq!(
        env.count(
            &store,
            "MATCH (n:Place) WHERE n.names IS NOT NULL RETURN count(n) AS c"
        ),
        199,
        "every place but the one whose names struct is null"
    );
    // The covering bbox struct is geometry metadata, not a property.
    assert!(!extra_props(&env, &store, "Place").contains(&"src_bbox".to_string()));

    let flat = env.store("flat");
    env.run_checked(
        PKG,
        &flat,
        &[
            &adversarial("places.parquet"),
            "--label",
            "Place",
            "--flatten",
            "--props",
            "names_primary",
            "--props",
            "confidence",
        ],
    );
    let r = rows(
        &env,
        &flat,
        "MATCH (n:Place {key: 'place-0001'}) RETURN n.names_primary AS name",
    );
    assert_eq!(r[0]["name"], "Place 1");
    assert_eq!(
        extra_props(&env, &flat, "Place"),
        ["confidence", "names_primary"]
    );
}

/// W3.2: with `--bbox`, row groups outside the box are not read, and the
/// summary says how many were.
#[test]
fn a_bbox_prunes_parquet_row_groups() {
    let Some((_serial, env)) = env() else { return };
    let store = env.store("pruned");
    // Rows sit at lon -123 + i × 0.001; this box holds rows 60..=89, all
    // in the second of the four row groups.
    let s = env.run_checked(
        PKG,
        &store,
        &[
            &adversarial("places.parquet"),
            "--label",
            "Place",
            "--bbox",
            "-122.9405,44.9,-122.9105,45.1",
        ],
    );
    assert_eq!(s["nodesCreated"], 30);
    let reader = &s["details"]["reader"];
    assert_eq!(reader["rowGroups"], 4);
    assert_eq!(
        reader["rowGroupsRead"], 1,
        "three of four groups pruned: {s}"
    );
    assert_eq!(reader["rowsScanned"], 50);
    let r = rows(
        &env,
        &store,
        "MATCH (n:Place) RETURN min(n.key) AS lo, max(n.key) AS hi",
    );
    assert_eq!(r[0]["lo"], "place-0060");
    assert_eq!(r[0]["hi"], "place-0089");
}

/// F-15, F-16: a projected shapefile lands where it is, a lon/lat
/// `--bbox` selects from it, and an unreadable `.prj` is an error that
/// names `--srid` rather than a silent lon/lat.
#[test]
fn a_utm_shapefile_lands_in_the_right_place() {
    let Some((_serial, env)) = env() else { return };
    let positions = |store: &Path| {
        rows(
            &env,
            store,
            "MATCH (n:Site) RETURN n.key AS k, n.name AS name, n.loc.longitude AS x, \
             n.loc.latitude AS y, n.lon AS lon, n.lat AS lat, n.sourceSrid AS src ORDER BY k",
        )
    };
    let assert_placed = |r: &[Value]| {
        for row in r {
            let (x, y) = (row["x"].as_f64().unwrap(), row["y"].as_f64().unwrap());
            let (lon, lat) = (row["lon"].as_f64().unwrap(), row["lat"].as_f64().unwrap());
            assert!(
                (x - lon).abs() < 1e-4 && (y - lat).abs() < 1e-4,
                "{}: stored ({x}, {y}), really at ({lon}, {lat})",
                row["name"]
            );
        }
    };

    let store = env.store("utm");
    let s = env.run_checked(
        PKG,
        &store,
        &[
            &adversarial("utm10n-esri-prj.shp"),
            "--label",
            "Site",
            "--key",
            "site_id",
        ],
    );
    assert_eq!(s["nodesCreated"], 5);
    assert_eq!(s["skipped"], 0, "{s}");
    assert_eq!(s["details"]["crsSource"], "file");
    let r = positions(&store);
    assert_eq!(
        strings(&r, "k"),
        ["101", "102", "103", "104", "105"],
        "an integer DBF field keys as 101, not 101.0"
    );
    assert_placed(&r);

    // A lon/lat box against the projected file (the old code tested the
    // box against UTM metres and imported nothing).
    let clipped = env.store("utm-clipped");
    let s = env.run_checked(
        PKG,
        &clipped,
        &[
            &adversarial("utm10n-esri-prj.shp"),
            "--label",
            "Site",
            "--key",
            "site_id",
            "--bbox",
            "-122.70,45.50,-122.66,45.54",
        ],
    );
    assert_eq!(s["nodesCreated"], 4, "{s}");
    assert_eq!(s["details"]["outsideBbox"], 1);
    let r = positions(&clipped);
    assert!(!strings(&r, "name").contains(&"Mount Tabor".to_string()));
    assert_placed(&r);

    // An unrecognisable .prj: refuse, and say how to proceed.
    let unknown = env.store("unknown");
    let out = env.run_raw(
        PKG,
        &unknown,
        &[&adversarial("utm10n-unknown-prj.shp"), "--label", "Site"],
        &[],
    );
    assert!(!out.status.success(), "an unreadable .prj must not import");
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("--srid"), "{stderr}");
    assert_eq!(
        env.count(&unknown, "MATCH (n:Site) RETURN count(n) AS c"),
        0
    );
    let s = env.run_checked(
        PKG,
        &unknown,
        &[
            &adversarial("utm10n-unknown-prj.shp"),
            "--label",
            "Site",
            "--key",
            "site_id",
            "--srid",
            "32610",
        ],
    );
    assert_eq!(s["nodesCreated"], 5);
    assert_eq!(s["details"]["crsSource"], "flag");
    let r = positions(&unknown);
    assert_placed(&r);
    assert_eq!(r[0]["src"], 32610, "the source CRS is recorded");
}

/// F-14: NAD83 lon/lat is degrees and stays where it was.
#[test]
fn a_nad83_csv_stays_in_portland() {
    let Some((_serial, env)) = env() else { return };
    let store = env.store("nad83");
    let s = env.run_checked(
        PKG,
        &store,
        &[
            &adversarial("nad83.csv"),
            "--label",
            "Place",
            "--key",
            "name",
            "--srid",
            "4269",
        ],
    );
    assert_eq!(s["nodesCreated"], 4);
    assert_eq!(s["skipped"], 0, "{s}");
    let r = rows(
        &env,
        &store,
        "MATCH (n:Place) RETURN n.key AS k, n.loc.longitude AS x, n.loc.latitude AS y, \
         n.sourceSrid AS src ORDER BY k",
    );
    let expected = [
        ("Director Park", -122.6818, 45.5186),
        ("Pioneer Courthouse", -122.6779, 45.5184),
        ("Pioneer Square", -122.6775, 45.5189),
        ("Powell's City of Books", -122.6815, 45.5231),
    ];
    assert_eq!(r.len(), expected.len());
    for (row, (name, lon, lat)) in r.iter().zip(expected) {
        assert_eq!(row["k"], name);
        let (x, y) = (row["x"].as_f64().unwrap(), row["y"].as_f64().unwrap());
        assert!(
            (x - lon).abs() < 1e-4 && (y - lat).abs() < 1e-4,
            "{name}: ({x}, {y})"
        );
        assert_eq!(row["src"], 4269);
    }
}

/// F-22: `02134` is an identifier, not the number 2134.
#[test]
fn leading_zero_ids_survive() {
    let Some((_serial, env)) = env() else { return };
    let store = env.store("zips");
    env.run_checked(
        PKG,
        &store,
        &[
            &adversarial("leading-zero-ids.csv"),
            "--label",
            "Zip",
            "--key",
            "zip",
        ],
    );
    let r = rows(
        &env,
        &store,
        "MATCH (n:Zip) RETURN n.key AS k, n.zip AS zip, n.pop AS pop ORDER BY k",
    );
    assert_eq!(strings(&r, "k"), ["00501", "007", "02134", "97204"]);
    assert_eq!(r[2]["zip"], "02134", "the property keeps its zeros too");
    assert_eq!(r[1]["zip"], "007");
    assert_eq!(r[2]["pop"], 21000, "a real number is still a number");

    // --types makes the whole column text (97204 would otherwise be a
    // number, because that value does round-trip).
    let typed = env.store("zips-typed");
    env.run_checked(
        PKG,
        &typed,
        &[
            &adversarial("leading-zero-ids.csv"),
            "--label",
            "Zip",
            "--key",
            "zip",
            "--types",
            "zip:string,pop:float",
        ],
    );
    let r = rows(
        &env,
        &typed,
        "MATCH (n:Zip) RETURN n.zip AS zip, n.pop AS pop ORDER BY n.key",
    );
    assert_eq!(strings(&r, "zip"), ["00501", "007", "02134", "97204"]);
    assert!(r.iter().all(|row| row["zip"].is_string()));
    assert!(r.iter().all(|row| row["pop"].is_f64()), "{r:?}");
}

/// F-34: one undecodable feature is skipped, counted and named; the rest
/// import and the run succeeds. `--strict` fails instead.
#[test]
fn one_bad_feature_is_skipped_or_fails_under_strict() {
    let Some((_serial, env)) = env() else { return };
    let store = env.store("skips");
    let s = env.run_checked(
        PKG,
        &store,
        &[&adversarial("one-bad-feature.geojson"), "--label", "Thing"],
    );
    assert_eq!(s["status"], "complete");
    assert_eq!(s["skipped"], 1);
    assert_eq!(s["nodesCreated"], 3);
    let warnings = texts(&s["warnings"]);
    assert!(
        warnings.iter().any(|w| w.contains("feature 2")),
        "the skipped feature is named: {warnings:?}"
    );
    let r = rows(&env, &store, "MATCH (n:Thing) RETURN n.key AS k ORDER BY k");
    assert_eq!(strings(&r, "k"), ["good-1", "good-2", "good-3"]);

    let strict = env.store("strict");
    let out = env.run_raw(
        PKG,
        &strict,
        &[
            &adversarial("one-bad-feature.geojson"),
            "--label",
            "Thing",
            "--strict",
        ],
        &[],
    );
    assert!(!out.status.success(), "--strict must fail the run");
    assert!(String::from_utf8_lossy(&out.stderr).contains("--strict"));
}

/// Windows: a `--limit` sequence that follows each printed continuation
/// equals one unwindowed run. The flags are all non-default, so a
/// continuation that dropped `--key`, `--srid`, `--bbox` or a column flag
/// would import something else.
#[test]
fn windowed_runs_following_the_continuation_equal_one_run() {
    let Some((_serial, env)) = env() else { return };
    let csv = mercator_csv(&env, "grid.csv", 900);
    let csv = csv.to_str().unwrap();
    // Columns 0..=59 of each grid row (lon -122.70 .. -122.6646).
    let base = [
        csv,
        "--label",
        "Pt",
        "--key",
        "id",
        "--srid",
        "3857",
        "--lon-column",
        "x",
        "--lat-column",
        "y",
        "--bbox",
        "-122.7001,45.4999,-122.66455,45.5060",
        "--props",
        "name",
    ];
    let whole = env.store("whole");
    let one = env.run_checked(PKG, &whole, &base);
    assert_eq!(one["status"], "complete");
    // A row with an unreadable x never becomes a geometry, so it cannot
    // be tested against the box: it is reported wherever it is. A row
    // without an id is clipped first and reported only inside the box.
    let unreadable = |i: &usize| i % 90 == 89;
    let in_box = |i: &usize| i % 100 < 60;
    let expect_rows = (0..900usize)
        .filter(|i| in_box(i) && !unreadable(i) && i % 70 != 69)
        .count() as i64;
    let expect_skipped = (0..900usize)
        .filter(|i| unreadable(i) || (in_box(i) && i % 70 == 69))
        .count() as i64;
    assert_eq!(one["nodesCreated"], expect_rows, "{one}");
    assert_eq!(one["skipped"], expect_skipped, "{one}");
    assert_eq!(one["details"]["sourceCrs"], "EPSG:3857");

    let windowed = env.store("windowed");
    let mut args = base.to_vec();
    args.extend(["--limit", "130"]);
    let runs = run_to_completion(&env, &windowed, &args);
    assert!(runs.len() >= 4, "several windows: {}", runs.len());
    assert_eq!(total(&runs, "nodesCreated"), expect_rows);
    assert_eq!(
        total(&runs, "skipped"),
        expect_skipped,
        "every bad record is reported by exactly one window"
    );
    assert_eq!(
        contents(&env, &whole, "Pt"),
        contents(&env, &windowed, "Pt"),
        "the windows together equal the one run"
    );
    // Keys are the zero-padded ids, in every window.
    let r = rows(&env, &windowed, "MATCH (n:Pt) RETURN min(n.key) AS lo");
    assert_eq!(r[0]["lo"], "00000");
    assert_eq!(extra_props(&env, &windowed, "Pt"), ["name"]);
}

/// Idempotency: a second import creates nothing; and a source property
/// called `key` cannot hijack the merge key (F-02).
#[test]
fn reimport_creates_nothing() {
    let Some((_serial, env)) = env() else { return };
    let store = env.store("again");
    let args = [
        &fixture("downtown-buildings.geojson"),
        "--label",
        "Building",
    ];
    let first = env.run_checked(PKG, &store, &args);
    let second = env.run_checked(PKG, &store, &args);
    assert_eq!(first["nodesCreated"], 4);
    assert_eq!(second["nodesCreated"], 0, "a re-run merges");
    assert_eq!(second["rowsSent"], 4);

    let args = [&adversarial("key-property.geojson"), "--label", "Door"];
    let first = env.run_checked(PKG, &store, &args);
    assert_eq!(first["nodesCreated"], 3, "{first}");
    let warnings = texts(&first["warnings"]);
    assert!(
        warnings
            .iter()
            .any(|w| w.contains("'key'") && w.contains("src_key")),
        "{warnings:?}"
    );
    let second = env.run_checked(PKG, &store, &args);
    assert_eq!(second["nodesCreated"], 0, "{second}");
    assert_eq!(
        env.count(&store, "MATCH (n:Door) RETURN count(n) AS c"),
        3,
        "the same three nodes after two imports"
    );
    let r = rows(
        &env,
        &store,
        "MATCH (n:Door) RETURN n.src_key AS src, size(n.key) AS len ORDER BY n.name",
    );
    assert_eq!(
        strings(&r, "src"),
        ["front-door", "back-door", "front-door"]
    );
    assert!(r.iter().all(|row| row["len"] == 64), "content-hash keys");
}

/// A capacity stop: the store runs out of room mid-import; the run stops
/// cleanly, its summary is true, and the printed continuation finishes
/// the job once there is room.
#[test]
fn a_capacity_stop_resumes_from_the_continuation() {
    let Some((_serial, env)) = env() else { return };
    let n = 6000;
    let csv = mercator_csv(&env, "many.csv", n);
    let csv = csv.to_str().unwrap();
    let args = [
        csv,
        "--label",
        "Pt",
        "--key",
        "id",
        "--srid",
        "3857",
        "--lon-column",
        "x",
        "--lat-column",
        "y",
    ];
    let (expect_rows, expect_skipped) = mercator_expect(n);

    let whole = env.store("uninterrupted");
    let one = env.run_checked(PKG, &whole, &args);
    assert_eq!(one["status"], "complete");
    assert_eq!(one["nodesCreated"], expect_rows as i64);
    assert_eq!(one["skipped"], expect_skipped as i64);

    let store = env.store("cramped");
    let before = env.totals(&store);
    let stopped = env.run_json_env(
        PKG,
        &store,
        &args,
        &[("RELATE_LOGICAL_GRAPH_SIZE_LIMIT", "4mb")],
    );
    assert_eq!(stopped["status"], "capacity", "{stopped}");
    env.assert_summary_matches_store(&store, before, &stopped);
    let landed = stopped["nodesCreated"].as_i64().unwrap();
    assert!(
        landed > 0 && landed < expect_rows as i64,
        "the stop must fall mid-run to test anything: {landed} of {expect_rows}"
    );
    assert_eq!(
        env.count(&store, "MATCH (n:Pt) RETURN count(n) AS c"),
        landed
    );

    // Re-run from the printed continuation, without the limit.
    let next = continuation_args(&stopped);
    assert!(next.contains(&"--offset".to_string()), "{next:?}");
    let next: Vec<&str> = next.iter().map(String::as_str).collect();
    let resumed = env.run_checked(PKG, &store, &next);
    assert_eq!(resumed["status"], "complete", "{resumed}");
    assert_eq!(
        landed + resumed["nodesCreated"].as_i64().unwrap(),
        expect_rows as i64,
        "nothing written twice, nothing left out"
    );
    assert_eq!(
        stopped["skipped"].as_i64().unwrap() + resumed["skipped"].as_i64().unwrap(),
        expect_skipped as i64,
        "each bad record is reported by exactly one of the two runs"
    );
    for summary in [&one, &stopped, &resumed] {
        let rejected = &summary["details"]["rejections"];
        assert_eq!(rejected["total"], summary["skipped"]);
        assert!(rejected["entries"].as_array().unwrap().len() <= 20);
        assert_eq!(rejected["complete"], summary["status"] == "complete");
    }
    for (code, count) in one["details"]["rejections"]["counts"].as_object().unwrap() {
        let total = [&stopped, &resumed]
            .iter()
            .map(|run| {
                run["details"]["rejections"]["counts"][code]
                    .as_u64()
                    .unwrap_or(0)
            })
            .sum::<u64>();
        assert_eq!(count.as_u64(), Some(total), "{code}");
    }
    assert_eq!(
        contents(&env, &whole, "Pt"),
        contents(&env, &store, "Pt"),
        "stopped + resumed equals the uninterrupted import"
    );
}

/// Flags that used to be inert or impossible: `--no-point-index` (F-37),
/// `--layer` on a format without layers, a directory as the source, and a
/// remote path.
#[test]
fn flags_and_sources() {
    let Some((_serial, env)) = env() else { return };
    let point_indexes = |store: &Path, label: &str| {
        rows(&env, store, "SHOW INDEXES")
            .iter()
            .filter(|i| {
                i["type"] == "POINT"
                    && i["labelsOrTypes"]
                        .as_array()
                        .is_some_and(|l| l.iter().any(|x| x == label))
            })
            .count()
    };
    let with = env.store("indexed");
    env.run_checked(
        PKG,
        &with,
        &[&fixture("downtown-pois.csv"), "--label", "Place"],
    );
    assert_eq!(point_indexes(&with, "Place"), 1);
    let without = env.store("unindexed");
    env.run_checked(
        PKG,
        &without,
        &[
            &fixture("downtown-pois.csv"),
            "--label",
            "Place",
            "--no-point-index",
        ],
    );
    assert_eq!(
        point_indexes(&without, "Place"),
        0,
        "the index can be turned off"
    );

    // --layer on a CSV is an error, not an ignored flag.
    let out = env.run_raw(
        PKG,
        &with,
        &[&fixture("downtown-pois.csv"), "--layer", "pois"],
        &[],
    );
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("no layers"));

    // A remote path without --bbox is refused before any request is
    // made: a whole Overture theme is tens to hundreds of gigabytes.
    let out = env.run_raw(
        PKG,
        &with,
        &["s3://overturemaps-us-west-2/release/2026-11-18.0/theme=places/"],
        &[],
    );
    assert!(!out.status.success());
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("a remote read needs --bbox"), "{stderr}");

    // A directory of same-format files is one source, in sorted order.
    let dir = env.path("parts");
    std::fs::create_dir_all(dir.join("type=place")).unwrap();
    std::fs::write(
        dir.join("type=place/part-0002.csv"),
        "name,lon,lat\nc,-122.67,45.52\nd,-122.68,45.52\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("type=place/part-0001.csv"),
        "name,lon,lat\na,-122.65,45.52\nb,-122.66,45.52\n",
    )
    .unwrap();
    std::fs::write(dir.join("_SUCCESS"), "").unwrap();
    let parts = env.store("parts-store");
    let dir_arg = dir.to_str().unwrap();
    let s = env.run_checked(
        PKG,
        &parts,
        &[dir_arg, "--label", "Part", "--key", "name", "--limit", "3"],
    );
    assert_eq!(s["status"], "window");
    assert_eq!(s["details"]["reader"]["files"], 2);
    let r = rows(&env, &parts, "MATCH (n:Part) RETURN n.key AS k ORDER BY k");
    assert_eq!(
        strings(&r, "k"),
        ["a", "b", "c"],
        "part-0001 before part-0002"
    );
    let runs = run_to_completion(
        &env,
        &parts,
        &[dir_arg, "--label", "Part", "--key", "name", "--limit", "3"],
    );
    assert!(runs.len() >= 2);
    assert_eq!(env.count(&parts, "MATCH (n:Part) RETURN count(n) AS c"), 4);
}

/// `--attach`: a table with no geometry sets its values on the features
/// its rows name. Nothing is created, the geometry is untouched, a row
/// that names no node is skipped and counted, and windows equal one run.
#[test]
fn a_table_attaches_to_stored_features_by_key() {
    let Some((_serial, env)) = env() else { return };
    let table = fixture("downtown-building-stats.csv");
    let attach = |store: &Path, extra: &[&str]| {
        let mut args = vec![
            table.as_str(),
            "--label",
            "Building",
            "--attach",
            "--key",
            "building_id",
            "--types",
            "zip:string",
        ];
        args.extend(extra);
        env.run_checked(PKG, store, &args)
    };
    const SHAPE: &str = "MATCH (b:Building) RETURN b.key AS key, b.name AS name, \
                         b.residents AS residents, b.median_rent AS rent, b.zip AS zip, \
                         b.built AS built, b.geom AS geom, b.areaM2 AS area ORDER BY key";
    let read = |store: &Path| env.query(store, SHAPE);

    let store = env.store("attach");
    env.run_checked(
        PKG,
        &store,
        &[
            &fixture("downtown-buildings.geojson"),
            "--label",
            "Building",
        ],
    );
    let before = read(&store);
    let s = attach(&store, &[]);
    assert_eq!(s["status"], "complete", "{s}");
    assert_eq!(s["nodesCreated"], 0, "nothing is created");
    assert_eq!(s["rowsSent"], 3);
    assert_eq!(s["details"]["attached"], 3);
    assert_eq!(s["details"]["unmatched"], 1, "b9 names no building");
    assert_eq!(s["details"]["unreadable"], 1, "one row has no key");
    assert_eq!(s["skipped"], 2);
    assert_eq!(
        s["propertiesSet"], 11,
        "the host's count: an empty cell sets nothing"
    );
    let after = read(&store);
    assert_eq!(after.as_array().unwrap().len(), 4);
    for (b, a) in before
        .as_array()
        .unwrap()
        .iter()
        .zip(after.as_array().unwrap())
    {
        for kept in ["key", "name", "geom", "area"] {
            assert_eq!(b[kept], a[kept], "{kept} is untouched");
        }
    }
    assert_eq!(after[0]["residents"], 310);
    assert_eq!(after[0]["zip"], "97204", "--types keeps the text");
    assert_eq!(after[1]["residents"], 0);
    assert_eq!(
        after[1]["rent"],
        Value::Null,
        "an empty cell is no property"
    );
    assert_eq!(after[2]["rent"], 1675.5);
    assert_eq!(after[3]["residents"], Value::Null, "b4 has no row");

    // Windows, in rows of the table, add up to the one run.
    let windowed = env.store("attach-windowed");
    env.run_checked(
        PKG,
        &windowed,
        &[
            &fixture("downtown-buildings.geojson"),
            "--label",
            "Building",
        ],
    );
    let (mut offset, mut runs) = (0, 0);
    loop {
        let s = attach(
            &windowed,
            &["--limit", "2", "--offset", &offset.to_string()],
        );
        runs += 1;
        match s["nextOffset"].as_i64() {
            Some(next) if s["status"] == "window" && runs < 10 => offset = next,
            _ => break,
        }
    }
    assert!(runs >= 3, "five rows two at a time: {runs} runs");
    assert_eq!(read(&windowed), after);

    // A later row for the same key wins, and the run says so.
    let repeated = env.path("repeated.csv");
    std::fs::write(&repeated, "id,residents\nb1,1\nb1,2\n").unwrap();
    let s = env.run_checked(
        PKG,
        &store,
        &[
            repeated.to_str().unwrap(),
            "--label",
            "Building",
            "--attach",
            "--key",
            "id",
        ],
    );
    assert!(
        s["warnings"][0]
            .as_str()
            .unwrap()
            .contains("repeat the key"),
        "{s}"
    );
    assert_eq!(read(&store)[0]["residents"], 2);

    // Refusals: geometry flags, a missing key column, and --strict.
    for (extra, needle) in [
        (&["--bbox", "0,0,1,1"][..], "--bbox does not apply"),
        (&["--strict"][..], "--strict"),
    ] {
        let mut args = vec![
            table.as_str(),
            "--label",
            "Building",
            "--attach",
            "--key",
            "building_id",
        ];
        args.extend(extra);
        let out = env.run_raw(PKG, &store, &args, &[]);
        assert!(!out.status.success());
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(err.contains(needle), "{err}");
    }
    let out = env.run_raw(
        PKG,
        &store,
        &[
            table.as_str(),
            "--label",
            "Building",
            "--attach",
            "--key",
            "geoid",
        ],
        &[],
    );
    assert!(String::from_utf8_lossy(&out.stderr).contains("is not a column"));
}

/// A GBFS `station_information` feed is a JSON file of stations with
/// `lat` and `lon`: each becomes a point keyed on its `station_id`, and an
/// entry with no position is not a feature.
#[test]
fn a_gbfs_station_feed_imports_as_keyed_points() {
    let Some((_serial, env)) = env() else { return };
    let store = env.store("gbfs");
    let feed = fixture("gbfs/station_information.json");
    let s = env.run_checked(PKG, &store, &[&feed, "--label", "Station"]);
    assert_eq!(s["nodesCreated"], 4, "{s}");
    assert_eq!(
        s["skipped"], 0,
        "no position is no geometry, not a bad record"
    );
    let rows = env.query(
        &store,
        "MATCH (s:Station) RETURN s.key AS key, s.capacity AS capacity, s.geomType AS type, \
         s.loc.longitude AS lon, s.loc.latitude AS lat, s.rental_methods AS methods ORDER BY key",
    );
    assert_eq!(rows[0]["key"], "hub-alder");
    assert_eq!(rows[2]["key"], "hub-pioneer");
    assert_eq!(rows[2]["capacity"], 18);
    assert_eq!(rows[2]["type"], "Point");
    assert_eq!(rows[2]["lon"], -122.6775);
    assert_eq!(rows[2]["lat"], 45.5185);
    assert_eq!(rows[2]["methods"][1], "creditcard");
    // The feed is refreshed in place: a re-run merges on the station ids.
    let again = env.run_checked(PKG, &store, &[&feed, "--label", "Station"]);
    assert_eq!(again["nodesCreated"], 0);
    assert_eq!(again["rowsSent"], 4);
}

/// Issues #284 and #285: regions that reach the antimeridian, a pole or
/// every longitude are valid, and their stored boxes do not leave out
/// part of them.
#[test]
fn global_regions_validate_and_their_boxes_hold_them() {
    let Some((_serial, env)) = env() else { return };
    env.install("geo-describe");
    let store = env.store("global-regions");
    let file = e2e::fixture("geometry/global-regions.geojson");
    let flags = ["--label", "Region", "--key", "name"];
    let mut args = vec![file.as_str(), "--strict", "--validate"];
    args.extend(flags);
    let summary = env.run_checked("geo-import", &store, &args);
    assert_eq!(summary["rowsSent"], 10);
    assert_eq!(summary["details"]["rejections"]["total"], 0);

    // The pre-filter that docs/conventions.md gives, as a point test.
    let at = |lon: f64, lat: f64| {
        let found = rows(
            &env,
            &store,
            &format!(
                "MATCH (n:Region) WHERE n.bbox[1] <= {lat} AND n.bbox[3] >= {lat} \
                 AND ((n.bbox[0] <= n.bbox[2] AND n.bbox[0] <= {lon} AND n.bbox[2] >= {lon}) \
                  OR (n.bbox[0] > n.bbox[2] AND (n.bbox[0] <= {lon} OR n.bbox[2] >= {lon}))) \
                 RETURN n.key AS key ORDER BY key"
            ),
        );
        strings(&found, "key")
    };
    assert_eq!(at(0.0, -80.0), ["south-cap", "south-cap-sparse", "world"]);
    assert_eq!(at(0.0, 85.0), ["north-cap", "world"]);
    assert_eq!(at(0.0, -50.0), ["ocean-ring", "world"]);
    assert_eq!(at(-179.5, -17.0), ["across-line", "world"]);
    assert_eq!(at(-175.0, 68.0), ["arctic-coast", "world"]);

    // A description counts boxes across the line on both of its sides.
    env.query(
        &store,
        "CREATE (:Isle {key: 'a', loc: point({longitude: 179.5, latitude: -17.0}), \
                        bbox: [179.0, -18.0, -179.0, -16.0]}), \
                (:Isle {key: 'b', loc: point({longitude: 177.0, latitude: -18.5})})",
    );
    let described = env.run_checked("geo-describe", &store, &[]);
    let labels = described["details"]["labels"].as_array().unwrap();
    let extent = |label: &str| &labels.iter().find(|l| l["label"] == label).unwrap()["extent"];
    assert_eq!(*extent("Isle"), json!([177.0, -18.5, -179.0, -16.0]));
    assert_eq!(*extent("Region"), json!([-180.0, -90.0, 180.0, 90.0]));

    // A broken region still stops a strict run, and the rule is named.
    let broken = env.path("broken.geojson");
    std::fs::write(
        &broken,
        r#"{"type":"Feature","properties":{"name":"x"},"geometry":{"type":"Polygon","coordinates":[[[179,0],[-179,2],[-179,0],[179,2],[179,0]]]}}"#,
    )
    .unwrap();
    let mut args = vec![broken.to_str().unwrap(), "--strict", "--validate"];
    args.extend(flags);
    let out = env.run_raw("geo-import", &store, &args, &[]);
    assert!(!out.status.success());
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(
        err.contains("a ring crosses or touches itself (--strict)"),
        "{err}"
    );
}

/// The Cypher of the compatibility guide on importing features again, in
/// page order: the query that lists them, the query for their imports, and
/// the deletions before a pair join and before a join over a whole set. It
/// is read from the page so that the page is what is tested.
fn reimport_guide() -> [String; 4] {
    let page = e2e::workspace_root().join("examples/site/compatibility.qmd");
    let text = std::fs::read_to_string(page).unwrap();
    let section = text
        .split("\n## Features to import again\n")
        .nth(1)
        .and_then(|rest| rest.split("\n## ").next())
        .expect("the section of the upgrade query");
    let blocks: Vec<String> = section
        .split("```cypher\n")
        .skip(1)
        .map(|block| block.split("```").next().unwrap().to_string())
        .collect();
    blocks.try_into().expect("four blocks of Cypher")
}

/// Issue #319: a store written before #284 was fixed still holds boxes
/// that miss part of a feature. The documented query finds them, and
/// importing the layer again corrects them in place.
#[test]
fn the_upgrade_query_finds_features_to_import_again() {
    let Some((_serial, env)) = env() else { return };
    let store = env.store("borders-upgrade");

    // Three countries of the committed pack: one round the pole, one
    // across the antimeridian, one that is neither.
    let pack = e2e::workspace_root().join("web/public/stores/borders/n-Country.jsonl");
    let countries: Vec<Value> = std::fs::read_to_string(pack)
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str::<Value>(l).unwrap())
        .filter(|c| ["ATA", "FJI", "PRT"].contains(&c["key"].as_str().unwrap()))
        .collect();
    assert_eq!(countries.len(), 3);
    let mut csv = String::from("id,geom\n");
    for c in &countries {
        let (key, geom) = (c["key"].as_str().unwrap(), c["geom"].as_str().unwrap());
        csv += &format!("{key},\"{geom}\"\n");
    }
    let file = env.path("countries.csv");
    std::fs::write(&file, csv).unwrap();
    let import = [
        file.to_str().unwrap(),
        "--label",
        "Country",
        "--key",
        "id",
        "--wkt-column",
        "geom",
    ];
    env.run_checked(PKG, &store, &import);

    // Version 0.3.0 stored Antarctica like this in the borders pack. Its
    // other spatial properties were the same as now.
    env.query(
        &store,
        "MATCH (n:Country {key: 'ATA'}) \
         SET n.bbox = [0.868195, -90.0, -0.228637, -63.27066], \
             n.loc = point({longitude: -172.1664245, latitude: -76.63533}) \
         RETURN n.key AS key",
    );
    let [query, ..] = reimport_guide();
    let found = rows(&env, &store, &query);
    // Fiji is correct. The page says that the query lists such features.
    assert_eq!(strings(&found, "key"), ["ATA", "FJI"]);
    assert_eq!(found[0]["labels"], json!(["Country"]));

    let again = env.run_checked(PKG, &store, &import);
    assert_eq!(again["nodesCreated"], 0);
    let ata = "MATCH (n:Country {key: 'ATA'}) \
               RETURN n.bbox AS bbox, [n.loc.x, n.loc.y] AS loc";
    let ata = rows(&env, &store, ata);
    assert_eq!(ata[0]["bbox"], json!([-180.0, -90.0, 180.0, -63.27066]));
    let pack_ata = countries.iter().find(|c| c["key"] == "ATA").unwrap();
    assert_eq!(ata[0]["bbox"], pack_ata["bbox"]);
    assert_eq!(ata[0]["loc"], pack_ata["loc"]);

    // A box of four corners had no width before #284 was fixed. A query
    // for wide boxes alone would miss it.
    env.query(
        &store,
        "CREATE (n:Zone {key: 'box', srid: 4326, bbox: [180.0, -10.0, -180.0, 10.0]}) \
         RETURN n.key AS key",
    );
    let found = rows(&env, &store, &query);
    assert_eq!(strings(&found, "key"), ["ATA", "FJI", "box"]);

    // A belt with vertices within the stored precision of longitude 0, here
    // from adding up a step, had a box without width there. A point on that
    // meridian has such a box rightly.
    let steps = |from: f64, step: f64| {
        std::iter::successors(Some(from), move |x| Some(x + step)).take(3600)
    };
    let south = steps(-180.0, 0.1).map(|x| format!("{x} -10"));
    let north = steps(180.0, -0.1).map(|x| format!("{x} 10"));
    let ring: Vec<String> = south
        .chain(["180 -10".into()])
        .chain(north)
        .chain(["-180 10".into(), "-180 -10".into()])
        .collect();
    let belt = env.path("belt.csv");
    let csv = format!(
        "id,geom\nbelt,\"POLYGON(({}))\"\npin,POINT(0 5)\n",
        ring.join(",")
    );
    std::fs::write(&belt, csv).unwrap();
    let mut import = import;
    (import[0], import[2]) = (belt.to_str().unwrap(), "Belt");
    env.run_checked(PKG, &store, &import);
    env.query(
        &store,
        "MATCH (n:Belt {key: 'belt'}) \
         SET n.bbox = [0.0, -10.0, -0.0, 10.0], \
             n.loc = point({longitude: 180.0, latitude: 0.0}) \
         RETURN n.key AS key",
    );
    let found = rows(&env, &store, &query);
    assert_eq!(strings(&found, "key"), ["belt", "ATA", "FJI", "box"]);
    env.run_checked(PKG, &store, &import);
    let belt = rows(
        &env,
        &store,
        "MATCH (n:Belt {key: 'belt'}) RETURN n.bbox AS bbox, [n.loc.x, n.loc.y] AS loc",
    );
    assert_eq!(belt[0]["bbox"], json!([-180.0, -10.0, 180.0, 10.0]));
    assert_eq!(belt[0]["loc"], json!([0.0, 0.0]));
}

/// Issue #319: after the new import, the deletions of the compatibility
/// guide and the same joins give what a new store would hold. Deleting the
/// links of the listed feature alone would leave p1 with two nearest
/// neighbours, because its old one is not listed.
#[test]
fn joins_run_again_after_a_new_import_match_a_new_store() {
    let Some((_serial, env)) = env() else { return };
    env.install("geo-enrich");
    let ata = "POLYGON((-180 -90,180 -90,180 -65,60 -65,-60 -65,-180 -65,-180 -90))";
    let places = env.path("places.csv");
    let csv = format!("id,geom\nATA,\"{ata}\"\np1,POINT(10 -78)\np2,POINT(40 -78)\n");
    std::fs::write(&places, csv).unwrap();
    let zones = env.path("zones.csv");
    let world = "POLYGON((-180 -90,180 -90,180 90,-180 90,-180 -90))";
    std::fs::write(&zones, format!("id,geom\nworld,\"{world}\"\n")).unwrap();

    let import = |store: &Path| {
        for (file, label) in [(&places, "Place"), (&zones, "Zone")] {
            let file = file.to_str().unwrap();
            let args = [
                file,
                "--label",
                label,
                "--key",
                "id",
                "--wkt-column",
                "geom",
            ];
            env.run_checked(PKG, store, &args);
        }
    };
    let knn = ["--from", "Place", "--predicate", "knn", "--k", "1"];
    let within = ["--from", "Place", "--to", "Zone", "--predicate", "within"];
    let links = |store: &Path, kind: &str| {
        let cypher = format!(
            "MATCH (a:Place)-[r:{kind}]->(b) \
             RETURN a.key + ' ' + b.key AS link ORDER BY link"
        );
        strings(&rows(&env, store, &cypher), "link")
    };

    let fresh = env.store("joins-fresh");
    import(&fresh);
    env.run_checked("geo-enrich", &fresh, &knn);
    env.run_checked("geo-enrich", &fresh, &within);
    assert_eq!(links(&fresh, "NEAR"), ["ATA p1", "p1 ATA", "p2 p1"]);
    assert_eq!(
        links(&fresh, "WITHIN"),
        ["ATA world", "p1 world", "p2 world"]
    );

    // The store as it was: a representative point on the far side of the
    // pole, a zone read as a shape without width, and so no WITHIN at all.
    let store = env.store("joins-upgrade");
    import(&store);
    env.query(
        &store,
        "MATCH (n:Place {key: 'ATA'}) \
         SET n.bbox = [60.0, -90.0, -60.0, -65.0], \
             n.loc = point({longitude: -172.0, latitude: -66.0}) \
         RETURN n.key AS key",
    );
    env.query(
        &store,
        "MATCH (n:Zone {key: 'world'}) SET n.bbox = [180.0, -90.0, -180.0, 90.0] \
         RETURN n.key AS key",
    );
    env.run_checked("geo-enrich", &store, &knn);
    assert_eq!(links(&store, "NEAR"), ["ATA p2", "p1 p2", "p2 p1"]);

    let [query, imports, delete_pairs, delete_set] = reimport_guide();
    let found = rows(&env, &store, &query);
    assert_eq!(strings(&found, "key"), ["ATA", "world"]);
    assert_eq!(rows(&env, &store, &imports).len(), 2);
    import(&store);

    // A wrong link that the old build could have left at a listed feature.
    env.query(
        &store,
        "MATCH (a:Place {key: 'p1'}), (z:Zone {key: 'world'}) \
         CREATE (z)-[r:WITHIN]->(a) RETURN type(r) AS type",
    );
    env.query(&store, &delete_pairs);
    env.query(&store, &delete_set);
    assert_eq!(env.totals(&store).relationships, 0);
    env.run_checked("geo-enrich", &store, &knn);
    env.run_checked("geo-enrich", &store, &within);
    for kind in ["NEAR", "WITHIN"] {
        assert_eq!(links(&store, kind), links(&fresh, kind), "{kind}");
    }
}
