//! `geo-enrich` against the real host. The nodes are created with plain
//! Cypher in the geometry-as-properties convention, so these tests depend
//! on no importer. Every run goes through `run_checked`, which asserts
//! that the summary's counters equal what appeared in the store.

use e2e::Env;
use serde_json::Value;
use std::path::{Path, PathBuf};

/// One convention node: a key, a WKT geometry and its representative
/// point.
struct Feat<'a> {
    key: &'a str,
    wkt: &'a str,
    lon: f64,
    lat: f64,
}

fn create(env: &Env, store: &Path, label: &str, feats: &[Feat]) {
    let rows: Vec<String> = feats
        .iter()
        .map(|f| {
            format!(
                "{{key: '{}', geom: '{}', lon: {}, lat: {}}}",
                f.key, f.wkt, f.lon, f.lat
            )
        })
        .collect();
    env.query(
        store,
        &format!(
            "UNWIND [{}] AS f CREATE (n:{label} {{key: f.key, geom: f.geom, srid: 4326}}) \
             SET n.loc = point({{longitude: f.lon, latitude: f.lat}})",
            rows.join(",")
        ),
    );
}

fn square(x0: f64, y0: f64, size: f64) -> String {
    let (x1, y1) = (x0 + size, y0 + size);
    format!("POLYGON(({x0} {y0},{x1} {y0},{x1} {y1},{x0} {y1},{x0} {y0}))")
}

fn setup(name: &str) -> Option<(Env, PathBuf)> {
    let env = Env::new()?;
    env.install("geo-enrich");
    let store = env.store(name);
    Some((env, store))
}

fn pairs(env: &Env, store: &Path, cypher: &str) -> Vec<(String, String)> {
    let rows = env.query(store, cypher);
    rows.as_array()
        .unwrap()
        .iter()
        .map(|r| {
            (
                r["a"].as_str().unwrap().to_string(),
                r["b"].as_str().unwrap().to_string(),
            )
        })
        .collect()
}

/// The review's F-01: a self-join on an asymmetric predicate used to be
/// written smaller-key-to-larger, which stored `outer WITHIN inner`.
#[test]
fn asymmetric_self_joins_keep_their_direction() {
    let Some((env, store)) = setup("nested") else {
        return;
    };
    let (outer, inner) = (square(0.0, 0.0, 10.0), square(2.0, 2.0, 2.0));
    create(
        &env,
        &store,
        "Zone",
        &[
            Feat {
                key: "a_outer",
                wkt: &outer,
                lon: 5.0,
                lat: 5.0,
            },
            Feat {
                key: "z_inner",
                wkt: &inner,
                lon: 3.0,
                lat: 3.0,
            },
        ],
    );
    let s = env.run_checked(
        "geo-enrich",
        &store,
        &["--from", "Zone", "--predicate", "within"],
    );
    assert_eq!(s["relationshipsCreated"], 1);
    assert_eq!(
        pairs(
            &env,
            &store,
            "MATCH (a:Zone)-[:WITHIN]->(b:Zone) RETURN a.key AS a, b.key AS b"
        ),
        vec![("z_inner".to_string(), "a_outer".to_string())],
        "the inner zone is within the outer one, not the reverse"
    );
    env.run_checked(
        "geo-enrich",
        &store,
        &["--from", "Zone", "--predicate", "contains"],
    );
    assert_eq!(
        pairs(
            &env,
            &store,
            "MATCH (a:Zone)-[:CONTAINS]->(b:Zone) RETURN a.key AS a, b.key AS b"
        ),
        vec![("a_outer".to_string(), "z_inner".to_string())]
    );
}

#[test]
fn symmetric_self_joins_write_one_relationship_per_pair() {
    let Some((env, store)) = setup("touch") else {
        return;
    };
    // Three unit squares in a row: b-a and a-c share an edge.
    let (a, b, c) = (
        square(1.0, 0.0, 1.0),
        square(0.0, 0.0, 1.0),
        square(2.0, 0.0, 1.0),
    );
    create(
        &env,
        &store,
        "Block",
        &[
            Feat {
                key: "a",
                wkt: &a,
                lon: 1.5,
                lat: 0.5,
            },
            Feat {
                key: "b",
                wkt: &b,
                lon: 0.5,
                lat: 0.5,
            },
            Feat {
                key: "c",
                wkt: &c,
                lon: 2.5,
                lat: 0.5,
            },
        ],
    );
    // The dry run and the real run must agree on the number (F-07: the
    // old dry run counted every pair twice).
    let dry = env.run_checked(
        "geo-enrich",
        &store,
        &["--from", "Block", "--predicate", "touches", "--dry-run"],
    );
    assert_eq!(dry["status"], "dry-run");
    assert_eq!(dry["details"]["pairs"], 2);
    let search = &dry["details"]["search"];
    // Three identity hits, four non-identity directions, two unique pairs.
    assert_eq!(search["candidates"], 7);
    assert_eq!(search["refinements"], 4);
    assert_eq!(search["method"], "expanded bbox + tolerant touches");
    assert_eq!(search["sampleTruncated"], false);
    // A dry run shows what it found: the pairs, by key, smaller key first
    // on a symmetric self-join.
    let sample = dry["details"]["samplePairs"].as_array().unwrap();
    assert_eq!(sample.len(), 2, "{dry}");
    for pair in sample {
        let (a, b) = (pair[0].as_str().unwrap(), pair[1].as_str().unwrap());
        assert!(a < b, "{pair}");
    }
    let s = env.run_checked(
        "geo-enrich",
        &store,
        &[
            "--from",
            "Block",
            "--predicate",
            "touches",
            "--props",
            "sharedBoundaryM",
        ],
    );
    assert_eq!(s["rowsSent"], 2);
    assert_eq!(s["relationshipsCreated"], 2);
    assert_eq!(
        pairs(
            &env,
            &store,
            "MATCH (a:Block)-[:TOUCHES]->(b:Block) RETURN a.key AS a, b.key AS b ORDER BY a, b"
        ),
        vec![
            ("a".to_string(), "b".to_string()),
            ("a".to_string(), "c".to_string())
        ],
        "smaller key to larger"
    );
    // One degree of latitude of shared edge is about 110.6 km.
    let m = env.query(
        &store,
        "MATCH ()-[r:TOUCHES]->() RETURN min(r.sharedBoundaryM) AS m",
    );
    let m = m[0]["m"].as_f64().unwrap();
    assert!((m - 110_574.0).abs() / m < 0.01, "{m}");
    // A re-run creates nothing; --directed adds the reverse of each.
    let again = env.run_checked(
        "geo-enrich",
        &store,
        &["--from", "Block", "--predicate", "touches"],
    );
    assert_eq!(again["rowsSent"], 2);
    assert_eq!(again["relationshipsCreated"], 0);
    let both = env.run_checked(
        "geo-enrich",
        &store,
        &["--from", "Block", "--predicate", "touches", "--directed"],
    );
    assert_eq!(both["rowsSent"], 4);
    assert_eq!(both["relationshipsCreated"], 2);
}

/// The review's F-03: at 60°N the point 0.012° east is 668 m away and the
/// point 0.008° north is 892 m away; degree-space ranking chose the
/// northern one.
#[test]
fn nearest_neighbours_are_ranked_in_metres() {
    let Some((env, store)) = setup("knn") else {
        return;
    };
    create(
        &env,
        &store,
        "Origin",
        &[Feat {
            key: "origin",
            wkt: "POINT(0 60)",
            lon: 0.0,
            lat: 60.0,
        }],
    );
    create(
        &env,
        &store,
        "Target",
        &[
            Feat {
                key: "east_668m",
                wkt: "POINT(0.012 60)",
                lon: 0.012,
                lat: 60.0,
            },
            Feat {
                key: "north_892m",
                wkt: "POINT(0 60.008)",
                lon: 0.0,
                lat: 60.008,
            },
            Feat {
                key: "south_892m",
                wkt: "POINT(0 59.992)",
                lon: 0.0,
                lat: 59.992,
            },
        ],
    );
    env.run_checked(
        "geo-enrich",
        &store,
        &[
            "--from",
            "Origin",
            "--to",
            "Target",
            "--predicate",
            "knn",
            "--k",
            "1",
            "--props",
            "distanceM",
        ],
    );
    let rows = env.query(
        &store,
        "MATCH (:Origin)-[r:NEAR]->(t:Target) RETURN t.key AS t, r.distanceM AS m, r.rank AS rank",
    );
    assert_eq!(rows.as_array().unwrap().len(), 1);
    assert_eq!(rows[0]["t"], "east_668m");
    assert_eq!(rows[0]["rank"], 1);
    assert!(
        (rows[0]["m"].as_f64().unwrap() - 668.0).abs() < 5.0,
        "{rows}"
    );

    // kNN is not symmetric: a self-join writes k relationships out of
    // every node, each with its own rank (the old code merged the two
    // directions of a pair onto one relationship).
    let s = env.run_checked(
        "geo-enrich",
        &store,
        &["--from", "Target", "--predicate", "knn", "--k", "1"],
    );
    assert_eq!(s["relationshipsCreated"], 3);
    let rows = env.query(
        &store,
        "MATCH (a:Target)-[r:NEAR]->(b:Target) RETURN count(r) AS c, min(r.rank) AS lo, max(r.rank) AS hi",
    );
    assert_eq!(rows[0]["c"], 3);
    assert_eq!(
        (&rows[0]["lo"], &rows[0]["hi"]),
        (&Value::from(1), &Value::from(1))
    );
}

/// A grid of points 0.001° apart (about 111 m north-south, 78 m
/// east-west at 45.5°N).
fn grid(env: &Env, store: &Path, label: &str, n: i64) {
    env.query(
        store,
        &format!(
            "UNWIND range(0, {}) AS i WITH i, i / {n} AS x, i % {n} AS y \
             CREATE (p:{label} {{key: 'p' + toString(1000000 + i), srid: 4326}}) \
             SET p.loc = point({{longitude: -122.68 + x * 0.001, latitude: 45.5 + y * 0.001}})",
            n * n - 1
        ),
    );
}

fn near_pairs(env: &Env, store: &Path) -> Vec<(String, String)> {
    pairs(
        env,
        store,
        "MATCH (a)-[:NEAR]->(b) RETURN a.key AS a, b.key AS b ORDER BY a, b",
    )
}

/// The review's F-30: a windowed sequence must equal one run, and the
/// cursor must make progress.
#[test]
fn from_side_windows_equal_one_run() {
    let Some((env, whole)) = setup("whole") else {
        return;
    };
    grid(&env, &whole, "P", 6);
    let args = [
        "--from",
        "P",
        "--predicate",
        "dwithin",
        "--distance-m",
        "120",
        "--props",
        "distanceM",
    ];
    let full = env.run_checked("geo-enrich", &whole, &args);
    assert_eq!(full["status"], "complete");
    // Each point's east/west neighbours (78 m) and north/south
    // neighbours (111 m) are in range; diagonals (136 m) are not:
    // 2 * 6 * 5 = 60 unordered pairs.
    assert_eq!(full["relationshipsCreated"], 60);

    let windowed = env.store("windowed");
    grid(&env, &windowed, "P", 6);
    let mut cursor = 0i64;
    let mut runs = 0;
    loop {
        let c = cursor.to_string();
        let mut a: Vec<&str> = args.to_vec();
        a.extend(["--from-limit", "10", "--from-cursor", &c]);
        let s = env.run_checked("geo-enrich", &windowed, &a);
        runs += 1;
        match s["nextOffset"].as_i64() {
            Some(next) => {
                assert_eq!(s["status"], "window");
                assert!(
                    next > cursor,
                    "the cursor must advance: {next} after {cursor}"
                );
                let cont = s["continuation"].as_str().unwrap();
                assert!(cont.contains("--distance-m 120"), "{cont}");
                assert!(cont.contains("--props distanceM"), "{cont}");
                assert!(cont.contains(&format!("--from-cursor {next}")), "{cont}");
                cursor = next;
            }
            None => {
                assert_eq!(s["status"], "complete");
                break;
            }
        }
        assert!(runs < 10, "the windows do not terminate");
    }
    assert!(
        runs >= 4,
        "36 nodes in windows of 10 take four runs, took {runs}"
    );
    assert_eq!(near_pairs(&env, &whole), near_pairs(&env, &windowed));
}

/// The review's F-06: a run that stops because the store is full must
/// say so with the true count, and a re-run with room must finish.
#[test]
fn a_capacity_stop_is_reported_and_resumable() {
    let Some((env, whole)) = setup("cap-whole") else {
        return;
    };
    // 400 points, every pair within 5 km: 79,800 relationships.
    let args = [
        "--from",
        "P",
        "--predicate",
        "dwithin",
        "--distance-m",
        "5000",
    ];
    grid(&env, &whole, "P", 20);
    let full = env.run_checked("geo-enrich", &whole, &args);
    assert_eq!(full["relationshipsCreated"], 79_800);

    let capped = env.store("capped");
    grid(&env, &capped, "P", 20);
    let before = env.totals(&capped);
    let s = env.run_json_env(
        "geo-enrich",
        &capped,
        &args,
        &[("RELATE_LOGICAL_GRAPH_SIZE_LIMIT", "2mb")],
    );
    assert_eq!(s["status"], "capacity", "{s}");
    let written = s["relationshipsCreated"].as_i64().unwrap();
    assert!(written > 0 && written < 79_800, "{s}");
    assert!(
        s["nextOffset"].is_i64(),
        "a capacity stop names where to resume: {s}"
    );
    env.assert_summary_matches_store(&capped, before, &s);

    // With room again, continuing from the cursor completes the join.
    let cursor = s["nextOffset"].as_i64().unwrap().to_string();
    let mut a: Vec<&str> = args.to_vec();
    a.extend(["--from-cursor", &cursor]);
    let rest = env.run_checked("geo-enrich", &capped, &a);
    assert_eq!(rest["status"], "complete");
    assert_eq!(
        env.count(&capped, "MATCH ()-[r:NEAR]->() RETURN count(r) AS c"),
        79_800
    );
}

/// The review's F-23: independently digitised neighbours 2 cm apart are
/// adjacent; walls 40 cm apart are not.
#[test]
fn touches_has_a_tolerance() {
    let Some((env, store)) = setup("tolerance") else {
        return;
    };
    // Squares about 78 m wide; `gap` and `far` are offsets in degrees of
    // longitude (0.0000003° is about 2 cm, 0.000005° about 40 cm).
    let a = square(-122.680, 45.500, 0.001);
    let b = square(-122.679 + 0.000_000_3, 45.500, 0.001);
    let c = square(-122.678 + 0.000_005_3, 45.500, 0.001);
    create(
        &env,
        &store,
        "Lot",
        &[
            Feat {
                key: "a",
                wkt: &a,
                lon: -122.6795,
                lat: 45.5005,
            },
            Feat {
                key: "b",
                wkt: &b,
                lon: -122.6785,
                lat: 45.5005,
            },
            Feat {
                key: "c",
                wkt: &c,
                lon: -122.6775,
                lat: 45.5005,
            },
        ],
    );
    // Exact DE-9IM: nobody touches.
    let exact = env.run_checked(
        "geo-enrich",
        &store,
        &[
            "--from",
            "Lot",
            "--predicate",
            "touches",
            "--tolerance-m",
            "0",
            "--type",
            "EXACT",
        ],
    );
    assert_eq!(exact["relationshipsCreated"], 0);
    // The default 5 cm tolerance: a-b only, sharing about 111 m.
    env.run_checked(
        "geo-enrich",
        &store,
        &[
            "--from",
            "Lot",
            "--predicate",
            "touches",
            "--props",
            "sharedBoundaryM",
        ],
    );
    let rows = env.query(
        &store,
        "MATCH (x:Lot)-[r:TOUCHES]->(y:Lot) RETURN x.key AS a, y.key AS b, r.sharedBoundaryM AS m",
    );
    assert_eq!(rows.as_array().unwrap().len(), 1, "{rows}");
    assert_eq!(
        (&rows[0]["a"], &rows[0]["b"]),
        (&Value::from("a"), &Value::from("b"))
    );
    assert!(
        (rows[0]["m"].as_f64().unwrap() - 111.0).abs() < 2.0,
        "{rows}"
    );
}

/// The review's F-52: a radius join between a parcel and a river should
/// measure edge to edge, not centroid to midpoint.
#[test]
fn dwithin_can_measure_between_geometries() {
    let Some((env, store)) = setup("geometry") else {
        return;
    };
    // A parcel about 78 m x 111 m, and a north-south line about 100 m
    // east of its east wall (0.00128° of longitude at 45.5°N).
    let parcel = square(-122.680, 45.500, 0.001);
    create(
        &env,
        &store,
        "Parcel",
        &[Feat {
            key: "parcel",
            wkt: &parcel,
            lon: -122.6795,
            lat: 45.5005,
        }],
    );
    create(
        &env,
        &store,
        "River",
        &[Feat {
            key: "river",
            wkt: "LINESTRING(-122.67772 45.49,-122.67772 45.52)",
            lon: -122.67772,
            lat: 45.505,
        }],
    );
    let args = [
        "--from",
        "Parcel",
        "--to",
        "River",
        "--predicate",
        "dwithin",
        "--distance-m",
        "120",
        "--props",
        "distanceM",
    ];
    // Between representative points the two are ~520 m apart.
    let points = env.run_checked("geo-enrich", &store, &args);
    assert_eq!(points["relationshipsCreated"], 0);
    let mut a = args.to_vec();
    a.push("--geometry");
    let edges = env.run_checked("geo-enrich", &store, &a);
    assert_eq!(edges["relationshipsCreated"], 1);
    let rows = env.query(&store, "MATCH ()-[r:NEAR]->() RETURN r.distanceM AS m");
    assert!(
        (rows[0]["m"].as_f64().unwrap() - 100.0).abs() < 2.0,
        "{rows}"
    );
}

#[test]
fn lattice_and_mesh_counts_are_the_hosts() {
    let Some((env, store)) = setup("lattice") else {
        return;
    };
    grid(&env, &store, "P", 5);
    let h3 = env.run_checked(
        "geo-enrich",
        &store,
        &["--from", "P", "--predicate", "h3", "--res", "10"],
    );
    assert_eq!(h3["status"], "complete");
    let cells = env.count(&store, "MATCH (c:H3Cell) RETURN count(c) AS c");
    assert_eq!(h3["details"]["cells"], cells);
    assert_eq!(
        env.count(
            &store,
            "MATCH (:P)-[r:IN_CELL]->(:H3Cell) RETURN count(r) AS c"
        ),
        25
    );
    let mesh = env.run_checked(
        "geo-enrich",
        &store,
        &["--from", "P", "--predicate", "delaunay"],
    );
    // A triangulated 5x5 grid: 40 grid edges plus 16 diagonals.
    assert_eq!(mesh["relationshipsCreated"], 56);
    // A lattice is a property of the whole set: windows are refused.
    let out = env.run_raw(
        "geo-enrich",
        &store,
        &["--from", "P", "--predicate", "h3", "--from-limit", "5"],
        &[],
    );
    assert!(!out.status.success());
}

#[test]
fn filters_are_validated_and_applied() {
    let Some((env, store)) = setup("filters") else {
        return;
    };
    grid(&env, &store, "P", 4);
    // A hostile fragment never reaches the host.
    let out = env.run_raw(
        "geo-enrich",
        &store,
        &[
            "--from",
            "P",
            "--predicate",
            "dwithin",
            "--distance-m",
            "120",
            "--from-where",
            "true) DETACH DELETE n //",
        ],
        &[],
    );
    assert!(!out.status.success());
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("--from-where"),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(env.count(&store, "MATCH (n:P) RETURN count(n) AS c"), 16);
    // --bbox keeps only the western two columns on the from-side (8
    // nodes); relationships still reach across to their neighbours.
    let s = env.run_checked(
        "geo-enrich",
        &store,
        &[
            "--from",
            "P",
            "--predicate",
            "knn",
            "--k",
            "1",
            "--bbox",
            "-122.6805,45.4995,-122.6785,45.5035",
        ],
    );
    assert_eq!(s["details"]["fromNodes"], 8);
    assert_eq!(s["relationshipsCreated"], 8);
}

#[test]
fn proposals_and_complete_replacement_preserve_manual_assertions() {
    let Some((env, store)) = setup("scope") else {
        return;
    };
    env.query(&store, "CREATE (a:A {key:'left',frame:'Lab',geom:'POLYGON((0 0,10 0,10 10,0 10,0 0))'}), (b:B {key:'right',frame:'Lab',geom:'POLYGON((2 0,12 0,12 10,2 10,2 0))'}), (a)-[:NEAR]->(b)");
    let result = env.run_checked(
        "geo-enrich",
        &store,
        &["--from", "A", "--to", "B", "--predicate", "match"],
    );
    assert_eq!(result["recorded"], false);
    let proposal = &result["details"]["matches"][0];
    assert_eq!(proposal["outcome"], "unique");
    assert!((proposal["candidates"][0]["score"].as_f64().unwrap() - 2. / 3.).abs() < 1e-8);
    let run = |revision, count, facts: &str| {
        let scope =
            serde_json::json!({"owner":"roads","operation":"test","version":"1","partition":"tile",
            "expectedRevision":revision,"complete":true,"fromCount":count,"toCount":count,
            "factCount":count,"datasets":{"roads":"v1"},"parameters":"near"})
            .to_string();
        env.run_checked(
            "geo-enrich",
            &store,
            &[
                "--from",
                "A",
                "--to",
                "B",
                "--predicate",
                "facts",
                "--scope",
                &scope,
                "--facts",
                facts,
            ],
        )
    };
    let f = r#"[{"from":"left","to":"right","predicate":"NEAR"}]"#;
    assert_eq!(run(0, 1, f)["relationshipsCreated"], 1);
    assert_eq!(run(1, 1, f)["rowsSent"], 0);
    assert_eq!(run(1, 0, "[]")["relationshipsDeleted"], 1);
    assert_eq!(
        env.count(&store, "MATCH (:A)-[:NEAR]->(:B) RETURN count(*) AS n"),
        1
    );
}

#[test]
fn filtered_self_join_owns_pairs_across_source_windows() {
    let Some((env, store)) = setup("filtered") else {
        return;
    };
    // Insert Z first to make cursor order disagree with canonical key order.
    create(
        &env,
        &store,
        "Site",
        &[
            Feat {
                key: "Z",
                wkt: "POINT(0.0005 0)",
                lon: 0.0005,
                lat: 0.,
            },
            Feat {
                key: "A",
                wkt: "POINT(0 0)",
                lon: 0.,
                lat: 0.,
            },
        ],
    );
    let base = [
        "--from",
        "Site",
        "--predicate",
        "dwithin",
        "--distance-m",
        "100",
    ];
    let run = |args: &[&str]| {
        let mut flags = base.to_vec();
        flags.extend(args);
        env.run_checked("geo-enrich", &store, &flags)
    };
    for filter in [
        vec![],
        vec!["--from-where", "n.key = 'A'"],
        vec!["--from-where", "n.key = 'Z'"],
        vec!["--to-where", "n.key = 'A'"],
        vec!["--from-where", "n.key = 'Z'", "--to-where", "n.key = 'A'"],
        vec!["--bbox", "0.0004,-0.001,0.0006,0.001"],
    ] {
        let preview = run(&[filter.as_slice(), &["--dry-run"]].concat());
        assert_eq!(
            preview["details"]["samplePairs"],
            serde_json::json!([["A", "Z"]]),
            "{filter:?}"
        );
    }
    let directed = run(&["--directed", "--from-where", "n.key = 'Z'", "--dry-run"]);
    assert_eq!(
        directed["details"]["samplePairs"],
        serde_json::json!([["Z", "A"]])
    );
    assert!(near_pairs(&env, &store).is_empty());
    // M and Z satisfy both predicates, A is target-only. Each pair has
    // exactly one eligible owner even if the reverse lies on another page.
    create(
        &env,
        &store,
        "Site",
        &[Feat {
            key: "M",
            wkt: "POINT(0.0002 0)",
            lon: 0.0002,
            lat: 0.,
        }],
    );
    let filters = ["--from-where", "n.key <> 'A'", "--to-where", "n.key <> 'B'"];
    let reference = run(&[&filters[..], &["--directed", "--dry-run"]].concat());
    assert_eq!(reference["details"]["pairs"], 4);
    let paged = |cursor: &str| {
        run(&[
            &filters[..],
            &["--from-limit", "1", "--from-cursor", cursor],
        ]
        .concat())
    };
    let first = paged("0");
    assert_eq!(first["details"]["pairs"], 1);
    let cursor = first["nextOffset"].as_i64().unwrap().to_string();
    let second = paged(&cursor);
    assert_eq!(second["details"]["pairs"], 2);
    assert_eq!(paged(&cursor)["relationshipsCreated"], 0);
    assert_eq!(
        near_pairs(&env, &store),
        [("A", "M"), ("A", "Z"), ("M", "Z")].map(|(a, b)| (a.to_string(), b.to_string()))
    );
}

fn seam_setup(name: &str) -> Option<(Env, PathBuf)> {
    let (env, store) = setup(name)?;
    env.install("geo-import");
    env.run_checked(
        "geo-import",
        &store,
        &[
            &e2e::fixture("antimeridian.csv"),
            "--label",
            "Site",
            "--key",
            "id",
        ],
    );
    Some((env, store))
}

#[test]
fn seam_topology_survives_geojson_cut_and_reimport() {
    let Some((env, store)) = seam_setup("seam-topology") else {
        return;
    };
    env.install("geo-export");
    let out = env.path("seam.geojson");
    let out = out.to_str().unwrap();
    env.run_checked(
        "geo-export",
        &store,
        &["--label", "Site", "--where", "n.key = 'zone'", "--out", out],
    );
    let export: Value = serde_json::from_slice(&std::fs::read(out).unwrap()).unwrap();
    for (label, path) in [
        ("Cut", e2e::fixture("antimeridian-cut.geojson")),
        ("Back", out.to_string()),
    ] {
        env.run_checked(
            "geo-import",
            &store,
            &[&path, "--label", label, "--key", "id"],
        );
    }
    let points = "n.key IN ['east','west','zero','minus','plus']";
    for target in ["Site", "Cut", "Back"] {
        let flags = [
            "--from",
            "Site",
            "--from-where",
            points,
            "--to",
            target,
            "--to-where",
            "n.key = 'zone'",
            "--predicate",
            "within",
        ];
        let mut preview = flags.to_vec();
        preview.push("--dry-run");
        let result = env.run_checked("geo-enrich", &store, &preview);
        let mut samples: Vec<_> = result["details"]["samplePairs"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| p[0].as_str().unwrap())
            .collect();
        samples.sort();
        assert_eq!(samples, ["east", "minus", "plus", "west"], "{target}");
        preview.extend(["--bbox", "179,-1,-179,1"]);
        assert_eq!(
            env.run_checked("geo-enrich", &store, &preview)["details"]["pairs"],
            4
        );
        assert_eq!(
            env.run_checked("geo-enrich", &store, &flags)["relationshipsCreated"],
            4
        );
        let covers = [
            "--from",
            target,
            "--from-where",
            "n.key = 'zone'",
            "--to",
            "Site",
            "--to-where",
            points,
            "--predicate",
            "covers",
        ];
        assert_eq!(
            env.run_checked("geo-enrich", &store, &covers)["relationshipsCreated"],
            4
        );
        assert_eq!(pairs(&env,&store,&format!("MATCH (a:Site)-[:WITHIN]->(b:{target})-[:COVERS]->(a) RETURN a.key AS a,b.key AS b ORDER BY a.key")),
        samples.iter().map(|s|(s.to_string(),"zone".into())).collect::<Vec<_>>());
    }
    assert_eq!(export["features"][0]["geometry"]["type"], "MultiPolygon");
}

#[test]
fn seam_distance_measures_the_short_way_in_either_direction() {
    let Some((env, store)) = seam_setup("seam-distance") else {
        return;
    };
    for (a, b) in [("pin", "track"), ("track", "pin")] {
        let from = format!("n.key = '{a}'");
        let to = format!("n.key = '{b}'");
        let run = |radius: &str, dry: bool| {
            let mut flags = vec![
                "--from",
                "Site",
                "--from-where",
                &from,
                "--to-where",
                &to,
                "--directed",
                "--predicate",
                "dwithin",
                "--distance-m",
                radius,
                "--geometry",
                "--props",
                "distanceM",
            ];
            if dry {
                flags.push("--dry-run");
            }
            env.run_checked("geo-enrich", &store, &flags)
        };
        assert_eq!(run("10", true)["details"]["pairs"], 0);
        assert_eq!(
            run("100", true)["details"]["samplePairs"],
            serde_json::json!([[a, b]])
        );
        assert_eq!(run("100", false)["relationshipsCreated"], 1);
        let rows = env.query(&store,&format!("MATCH (:Site {{key:'{a}'}})-[r:NEAR]->(:Site {{key:'{b}'}}) RETURN r.distanceM AS m"));
        assert!((rows[0]["m"].as_f64().unwrap() - 22.263898).abs() < 0.001);
    }
}

/// ADR 0080: regions around a pole join like any other, and neither ±180°
/// nor the pole is a boundary. The browser suite expects the same answers.
#[test]
fn circumpolar_regions_join_their_neighbours() {
    let Some((env, store)) = setup("circumpolar") else {
        return;
    };
    env.install("geo-import");
    env.run_checked(
        "geo-import",
        &store,
        &[
            &e2e::fixture("circumpolar.csv"),
            "--label",
            "Area",
            "--key",
            "id",
            "--strict",
        ],
    );
    let regions = "n.kind = 'region'";
    let sides = ["--from", "Area", "--from-where", regions, "--to-where"];
    let mut touches = sides.to_vec();
    touches.extend([regions, "--predicate", "touches"]);
    touches.extend(["--props", "sharedBoundaryM", "--props", "overlapAreaM2"]);
    env.run_checked("geo-enrich", &store, &touches);
    let rows = env.query(
        &store,
        "MATCH (a:Area)-[r:TOUCHES]->(b:Area) RETURN a.key AS a, b.key AS b, \
         r.sharedBoundaryM AS m, r.overlapAreaM2 AS o ORDER BY a.key, b.key",
    );
    // Parallels and meridians of the WGS 84 ellipsoid, where the shared
    // line has no slanted part.
    let expected = [
        ("arctic", "siberia", None),
        // 152° along 65° north, over ±180°. The belt closes on 0°.
        ("boreal", "siberia", Some(7_170_681.0)),
        ("cape", "pacific", None),
        ("cape", "southern", Some(1_435_034.0)),
        ("east-ice", "southern", None),
        // 124° along 83° south, 8° of 56° west and 13° of the antimeridian.
        ("east-ice", "west-ice", Some(4_032_188.0)),
        // 101° along 56° south and 6° of the antimeridian.
        ("pacific", "southern", Some(6_969_384.0)),
        ("southern", "west-ice", None),
    ];
    let rows = rows.as_array().unwrap();
    assert_eq!(rows.len(), expected.len(), "{rows:?}");
    for (row, (a, b, length)) in rows.iter().zip(expected) {
        assert_eq!((&row["a"], &row["b"]), (&a.into(), &b.into()));
        let m = row["m"].as_f64().unwrap();
        assert!(
            length.is_none_or(|l: f64| (m / l - 1.0).abs() < 1e-4),
            "{row}"
        );
        assert!(m > 0.0 && row["o"].as_f64().unwrap() < 1e6, "{row}");
    }
    // The browser suite expects this measured length too, within the
    // tolerance of tests/parity/README.md.
    assert_eq!(rows[1]["a"], "boreal");
    let m = rows[1]["m"].as_f64().unwrap();
    assert!((m / 7_170_677.748_166 - 1.0).abs() < 1e-8, "{m}");

    let mut within = sides.to_vec();
    within[3] = "n.kind <> 'region'";
    within.extend([regions, "--predicate", "within"]);
    env.run_checked("geo-enrich", &store, &within);
    let found = pairs(
        &env,
        &store,
        "MATCH (a:Area)-[:WITHIN]->(b:Area) RETURN a.key AS a, b.key AS b ORDER BY a.key",
    );
    let expected = [
        ("cap", "arctic"),
        ("pin-arctic-seam", "arctic"),
        ("pin-boreal-cut", "boreal"),
        ("pin-boreal-seam", "boreal"),
        ("pin-east-ice", "east-ice"),
        ("pin-north-pole", "arctic"),
        ("pin-south-pole", "east-ice"),
        ("pin-southern", "southern"),
        ("pin-southern-seam", "southern"),
        ("pin-west-ice", "west-ice"),
    ];
    assert_eq!(found, expected.map(|(a, b)| (a.to_string(), b.to_string())));

    // Distances still need one local projection.
    let out = env.run_raw(
        "geo-enrich",
        &store,
        &[
            "--from",
            "Area",
            "--predicate",
            "dwithin",
            "--geometry",
            "--distance-m",
            "5",
        ],
        &[],
    );
    assert!(!out.status.success());
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("east-ice") && stderr.contains("180°"),
        "{stderr}"
    );
}

/// One belt closed on four meridians goes through a strict, validated
/// import and gives the same DE-9IM pairs, shared lengths and overlap areas.
#[test]
fn a_belt_joins_the_same_wherever_it_closes() {
    let Some((env, store)) = setup("belts") else {
        return;
    };
    env.install("geo-import");
    let forms = [
        ("at-180", -180.0),
        ("at-0", 0.0),
        ("at-37.5", 37.5),
        ("at-120w", -120.0),
    ];
    let mut csv = String::from("id,kind,wkt\n");
    for (key, at) in forms {
        let x = |i: u32| {
            let x = at + 7.5 * f64::from(i);
            if x > 180.0 {
                x - 360.0
            } else {
                x
            }
        };
        let south = (0..=48).map(|i| format!("{} -60", x(i)));
        let north = (0..=48).rev().map(|i| format!("{} -50", x(i)));
        let ring: Vec<String> = south.chain(north).chain([format!("{at} -60")]).collect();
        csv.push_str(&format!("{key},belt,\"POLYGON(({}))\"\n", ring.join(",")));
    }
    csv.push_str(
        "north-0,other,\"POLYGON((-10 -50,10 -50,10 -40,-10 -40,-10 -50))\"\n\
         north-180,other,\"POLYGON((170 -50,-170 -50,-170 -40,170 -40,170 -50))\"\n\
         over-37,other,\"POLYGON((30 -55,45 -55,45 -40,30 -40,30 -55))\"\n\
         over-120w,other,\"POLYGON((-130 -70,-110 -70,-110 -55,-130 -55,-130 -70))\"\n\
         belt,other,\"POLYGON((90 -70,180 -70,-90 -70,0 -70,90 -70,90 -60,0 -60,-90 -60,180 -60,90 -60,90 -70))\"\n\
         pin-0,other,POINT(0 -55)\n\
         pin-180,other,POINT(-180 -55)\n\
         pin-37,other,POINT(37.5 -55)\n\
         pin-120w,other,POINT(-120 -55)\n\
         pin-out,other,POINT(0 -49)\n",
    );
    let file = env.path("belts.csv");
    std::fs::write(&file, csv).unwrap();
    let file = file.to_str().unwrap();
    let args = [
        file,
        "--label",
        "Area",
        "--key",
        "id",
        "--strict",
        "--validate",
    ];
    let summary = env.run_checked("geo-import", &store, &args);
    assert_eq!(summary["rowsSent"], 14);
    assert_eq!(summary["details"]["rejections"]["total"], 0);
    let boxes = env.query(
        &store,
        "MATCH (n:Area {kind: 'belt'}) RETURN n.key AS key, n.bbox AS bbox",
    );
    let boxes = boxes.as_array().unwrap();
    assert_eq!(boxes.len(), forms.len());
    for b in boxes {
        assert_eq!(
            b["bbox"],
            serde_json::json!([-180.0, -60.0, 180.0, -50.0]),
            "{b}"
        );
    }

    let join = |to: &str, predicate: &str| {
        let mut args = vec!["--from", "Area", "--from-where", "n.kind = 'belt'"];
        args.extend(["--to-where", to, "--predicate", predicate]);
        args.extend(["--props", "sharedBoundaryM", "--props", "overlapAreaM2"]);
        env.run_checked("geo-enrich", &store, &args);
        let rel = predicate.to_uppercase();
        let rows = env.query(
            &store,
            &format!(
                "MATCH (a:Area {{kind: 'belt'}})-[r:{rel}]-(b:Area {{kind: 'other'}}) \
                 RETURN a.key AS a, b.key AS b, r.sharedBoundaryM AS m, r.overlapAreaM2 AS o \
                 ORDER BY b.key"
            ),
        );
        rows.as_array().unwrap().clone()
    };
    let others = "n.kind = 'other'";
    for (predicate, expected) in [
        ("touches", vec!["belt", "north-0", "north-180"]),
        ("overlaps", vec!["over-120w", "over-37"]),
        ("contains", vec!["pin-0", "pin-120w", "pin-180", "pin-37"]),
    ] {
        let rows = join(others, predicate);
        let of = |form: &str| -> Vec<&Value> { rows.iter().filter(|r| r["a"] == form).collect() };
        let first = of(forms[0].0);
        for (form, _) in forms {
            let found = of(form);
            let keys: Vec<&str> = found.iter().map(|r| r["b"].as_str().unwrap()).collect();
            assert_eq!(keys, expected, "{form} {predicate}");
            for (row, wanted) in found.iter().zip(&first) {
                for measure in ["m", "o"] {
                    match (row[measure].as_f64(), wanted[measure].as_f64()) {
                        (Some(a), Some(b)) => {
                            assert!((a - b).abs() <= 1e-8 * b.abs().max(1.0), "{row} {wanted}")
                        }
                        (a, b) => assert_eq!((a, predicate), (b, "contains"), "{row}"),
                    }
                }
            }
        }
    }
    join("n.kind = 'belt'", "equals");
    let equal = "MATCH (:Area {kind: 'belt'})-[r:EQUALS]->(:Area {kind: 'belt'}) RETURN count(r)";
    assert_eq!(env.count(&store, equal), 6);

    // The guide's exception: the representative point lies opposite the
    // closing meridian, so distances between those points differ.
    let points = env.query(
        &store,
        "MATCH (n:Area {kind: 'belt'}) RETURN n.key AS key, n.loc.longitude AS x",
    );
    for (key, at) in forms {
        let row = points.as_array().unwrap().iter().find(|r| r["key"] == key);
        let x = row.unwrap()["x"].as_f64().unwrap();
        assert!(((x - at).abs() - 180.0).abs() < 1e-6, "{key} {x}");
    }
    env.run_checked(
        "geo-enrich",
        &store,
        &[
            "--from",
            "Area",
            "--from-where",
            "n.kind = 'belt'",
            "--to-where",
            others,
            "--predicate",
            "dwithin",
            "--distance-m",
            "1000",
        ],
    );
    let near = env.query(
        &store,
        "MATCH (a:Area {kind: 'belt'})-[:NEAR]-(b:Area) RETURN a.key AS a, b.key AS b ORDER BY a",
    );
    assert_eq!(
        near,
        serde_json::json!([{ "a": "at-0", "b": "pin-180" }, { "a": "at-180", "b": "pin-0" }])
    );
}

/// Two parts of a region at least 180° wide that share a side on 30° are
/// an invalid multipolygon. Validation refuses it. Without validation the
/// join reads one region, and a pin on that side is inside.
#[test]
fn parts_that_share_a_side_are_refused_or_join_as_one() {
    let Some((env, store)) = setup("shared-side") else {
        return;
    };
    env.install("geo-import");
    let file = env.path("parts.csv");
    std::fs::write(
        &file,
        "id,wkt\n\
         parts,\"MULTIPOLYGON(((-100 0,0 0,30 0,30 20,0 20,-100 20,-100 0)),((30 10,100 10,100 30,30 30,30 10)))\"\n\
         shared,POINT(30 15)\n\
         side,POINT(30 5)\n",
    )
    .unwrap();
    let args = [file.to_str().unwrap(), "--label", "Part", "--key", "id"];
    let validated = |strict: bool| {
        let mut args = args.to_vec();
        args.push("--validate");
        args.extend(strict.then_some("--strict"));
        args
    };
    let out = env.run_raw("geo-import", &store, &validated(true), &[]);
    assert!(!out.status.success());
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(
        err.contains("two parts of a multipolygon share an edge"),
        "{err}"
    );
    let summary = env.run_checked("geo-import", &store, &validated(false));
    assert_eq!(summary["details"]["rejections"]["total"], 1, "{summary}");
    assert_eq!(env.count(&store, "MATCH (n:Part) RETURN count(n)"), 2);

    env.run_checked("geo-import", &store, &args);
    for (predicate, expected) in [("within", "shared"), ("touches", "side")] {
        env.run_checked(
            "geo-enrich",
            &store,
            &["--from", "Part", "--predicate", predicate],
        );
        let found = env.query(
            &store,
            &format!(
                "MATCH (a:Part)-[:{}]-(:Part {{key: 'parts'}}) RETURN a.key AS a",
                predicate.to_uppercase()
            ),
        );
        assert_eq!(found, serde_json::json!([{ "a": expected }]), "{predicate}");
    }
}
