//! Remote GeoParquet reads.
//!
//! The hermetic tests serve Overture-shaped files from a tiny HTTP server
//! inside the test process (`src/remote/test_server.rs`) and count what
//! the reader asks for. One network test reads the real Overture bucket;
//! it is ignored by default and also needs an environment variable:
//!
//! ```sh
//! SPATIALLY_RELATE_NETWORK_TESTS=1 \
//!   cargo test -p relate-geo-io --test remote -- --ignored --nocapture
//! ```

#[allow(dead_code)]
#[path = "support/places.rs"]
mod places;
#[path = "../src/remote/test_server.rs"]
mod test_server;

use geo::{Coord, Rect};
use places::{write_places, PlacesFile};
use relate_geo_io::remote::{self, RemoteObject};
use relate_geo_io::{open, FeatureSource, ReadOptions, ReadStats};
use serde_json::{Map, Value};
use std::io;
use std::path::Path;
use test_server::Server;

type Row = (String, geo::Geometry<f64>, Map<String, Value>);

fn clip(x0: f64, x1: f64) -> Rect<f64> {
    Rect::new(Coord { x: x0, y: 44.0 }, Coord { x: x1, y: 46.0 })
}

fn rows(source: &mut dyn FeatureSource) -> Vec<Row> {
    source
        .features()
        .expect("features")
        .map(|f| {
            let f = f.expect("a feature");
            (f.key, f.geometry, f.props)
        })
        .collect()
}

/// Write a places file and return its bytes.
fn places_bytes(dir: &Path, name: &str, file: PlacesFile) -> (std::path::PathBuf, Vec<u8>) {
    let path = dir.join(name);
    write_places(&path, &file);
    let bytes = std::fs::read(&path).unwrap();
    (path, bytes)
}

/// The same read, locally and remotely.
fn both(local: &Path, url: &str, opts: &ReadOptions) -> (Vec<Row>, ReadStats, Vec<Row>, ReadStats) {
    let mut l = open(local, opts).unwrap();
    let local_rows = rows(l.as_mut());
    let local_stats = l.stats();
    let mut r = open(Path::new(url), opts).unwrap();
    let remote_rows = rows(r.as_mut());
    (local_rows, local_stats, remote_rows, r.stats())
}

/// The acceptance test in miniature: a clipped remote read returns what
/// the local read returns, for a small fraction of the file.
#[test]
fn a_clipped_remote_read_equals_the_local_read_for_a_fraction_of_the_bytes() {
    let dir = tempfile::tempdir().unwrap();
    // 150,000 points west to east, 30 row groups of 5,000.
    let (path, bytes) = places_bytes(
        dir.path(),
        "places.parquet",
        PlacesFile {
            rows: 150_000,
            row_group_size: 5_000,
            float32_bbox: true,
            ..PlacesFile::default()
        },
    );
    let size = bytes.len() as u64;
    let server = Server::start();
    server.put("/data/places.parquet", bytes);
    let url = server.url("/data/places.parquet");

    // Rows 64,000..=66,999: the tail of group 12 and the head of group 13.
    let opts = ReadOptions {
        clip: Some(clip(-59.0005, -56.0005)),
        ..Default::default()
    };
    let (local, local_stats, got, stats) = both(&path, &url, &opts);
    assert_eq!(local.len(), 3000);
    assert_eq!(got.len(), local.len());
    assert!(got == local, "the same features, in the same order");
    assert_eq!(got[0].0, "place-64000");
    assert_eq!(
        got[0].2["names"]["primary"], "Place 64000",
        "nested columns arrive intact"
    );

    // What it cost, as the server saw it and as the reader reports it.
    eprintln!(
        "{} requests, {} of {size} bytes: {:?}",
        stats.requests,
        stats.bytes_fetched,
        server.log()
    );
    assert_eq!(stats.requests, server.requests());
    assert_eq!(stats.bytes_fetched, server.body_bytes());
    assert_eq!(
        (stats.footer_requests, stats.footer_bytes > 0),
        (1, true),
        "the footer came with the tail, in one request"
    );
    assert_eq!(
        stats.requests,
        4,
        "the footer, the covering columns of each of the two row groups, and one merged \
         request for their data columns — not one request per page or per column: {:?}",
        server.log()
    );
    assert!(
        stats.bytes_fetched * 10 < size,
        "{} bytes fetched of a {size}-byte file",
        stats.bytes_fetched
    );
    for line in server.log() {
        assert!(
            line.starts_with("GET /data/places.parquet bytes="),
            "every request is a range request: {line}"
        );
    }
    assert_eq!(server.log()[0], "GET /data/places.parquet bytes=-262144");

    // The same pruning as the local reader, and what it means remotely.
    assert_eq!(stats.files, 1);
    assert_eq!(stats.files_read, Some(1));
    assert_eq!(stats.row_groups_total, Some(30));
    assert_eq!(stats.row_groups_read, local_stats.row_groups_read);
    assert_eq!(stats.row_groups_read, Some(2));
    assert_eq!(stats.row_groups_matched, Some(2));
    assert_eq!(stats.rows_scanned, 10_000);
    assert_eq!(stats.rows_clipped, 7_000);
    assert_eq!(stats.rows_scanned, local_stats.rows_scanned);
    assert_eq!(stats.rows_clipped, local_stats.rows_clipped);
    let json = stats.to_json();
    assert_eq!(json["requests"], stats.requests);
    assert_eq!(json["bytesFetched"], stats.bytes_fetched);
    assert_eq!(json["rowGroupsMatched"], 2);

    // A clip that misses the file costs the footer and nothing else.
    server.reset();
    let miss = ReadOptions {
        clip: Some(Rect::new(
            Coord { x: 100.0, y: 10.0 },
            Coord { x: 101.0, y: 11.0 },
        )),
        ..Default::default()
    };
    let mut src = open(Path::new(&url), &miss).unwrap();
    assert!(rows(src.as_mut()).is_empty());
    let s = src.stats();
    assert_eq!((s.requests, s.footer_requests), (1, 1));
    assert_eq!((s.row_groups_read, s.files_read), (Some(0), Some(0)));
}

/// The projection reaches the wire: with row groups large enough that
/// column chunks lie further apart than the coalescing gap, the columns
/// nobody asked for are not downloaded.
#[test]
fn a_projection_is_a_projection_on_the_wire() {
    let dir = tempfile::tempdir().unwrap();
    let (path, bytes) = places_bytes(
        dir.path(),
        "wide-groups.parquet",
        PlacesFile {
            rows: 80_000,
            row_group_size: 40_000,
            ..PlacesFile::default()
        },
    );
    let server = Server::start();
    server.put("/wide-groups.parquet", bytes);
    let url = server.url("/wide-groups.parquet");
    // Rows 1,000..=1,999, in the first of the two row groups.
    let all = ReadOptions {
        clip: Some(clip(-122.0005, -121.0005)),
        ..Default::default()
    };
    let narrow = ReadOptions {
        columns: Some(vec!["confidence".into()]),
        ..all.clone()
    };
    let (local, _, got, wide_stats) = both(&path, &url, &all);
    assert_eq!(got.len(), 1000);
    assert!(got == local);
    let (local, _, got, narrow_stats) = both(&path, &url, &narrow);
    assert!(got == local);
    assert_eq!(got[0].0, "place-1000", "the id still keys the feature");
    assert_eq!(got[0].2.keys().collect::<Vec<_>>(), ["confidence"]);
    let data = |s: &ReadStats| s.bytes_fetched - s.footer_bytes;
    assert!(
        data(&narrow_stats) * 2 < data(&wide_stats),
        "id, geometry and one property column cost less than half of everything: {} vs {}",
        data(&narrow_stats),
        data(&wide_stats)
    );
    assert!(narrow_stats.requests <= 6, "{:?}", server.log());
}

/// A footer larger than the first tail costs exactly one more request,
/// for exactly the missing bytes.
#[test]
fn a_large_footer_costs_two_requests() {
    let dir = tempfile::tempdir().unwrap();
    // 1,500 row groups: a footer well over the 256 KiB first tail.
    let (path, bytes) = places_bytes(
        dir.path(),
        "many-groups.parquet",
        PlacesFile {
            rows: 3_000,
            row_group_size: 2,
            ..PlacesFile::default()
        },
    );
    let size = bytes.len() as u64;
    let server = Server::start();
    server.put("/many-groups.parquet", bytes);
    let url = server.url("/many-groups.parquet");

    let mut src = open(Path::new(&url), &ReadOptions::default()).unwrap();
    let schema = src.schema().unwrap();
    assert_eq!(schema.format, "GeoParquet");
    assert_eq!(schema.feature_count, Some(3000));
    assert!(schema.column_names().contains(&"names".to_string()));
    let log = server.log();
    assert_eq!(log.len(), 2, "tail, then the front of the footer: {log:?}");
    assert_eq!(log[0], "GET /many-groups.parquet bytes=-262144");
    let front = log[1]
        .strip_prefix("GET /many-groups.parquet bytes=")
        .unwrap();
    let (first, last) = front.split_once('-').unwrap();
    let (first, last): (u64, u64) = (first.parse().unwrap(), last.parse().unwrap());
    assert_eq!(last + 1, size - 262_144, "it ends where the tail began");
    assert!(first > 0, "and starts at the footer, not at the file");
    // A second look at the schema asks for nothing.
    src.schema().unwrap();
    assert_eq!(server.requests(), 2);

    // Rows 10..=19 are five of the 1,500 row groups.
    src.set_clip(Some(clip(-122.9901, -122.9809)));
    let got = rows(src.as_mut());
    let mut local = open(&path, &ReadOptions::default()).unwrap();
    local.set_clip(Some(clip(-122.9901, -122.9809)));
    assert!(got == rows(local.as_mut()));
    assert_eq!(got.len(), 10);
    let s = src.stats();
    assert_eq!(s.footer_requests, 2, "the footer is not fetched again");
    assert_eq!(s.row_groups_total, Some(1500));
    assert_eq!(s.row_groups_read, Some(5));
    assert!(s.requests <= 6, "{:?}", server.log());
}

/// The guard: no clip, no stream — unless the caller says so.
#[test]
fn a_remote_read_without_a_clip_is_refused_unless_allowed() {
    let dir = tempfile::tempdir().unwrap();
    let (path, bytes) = places_bytes(dir.path(), "places.parquet", PlacesFile::default());
    let server = Server::start();
    server.put("/places.parquet", bytes);
    let url = server.url("/places.parquet");

    let mut src = open(Path::new(&url), &ReadOptions::default()).unwrap();
    assert_eq!(server.requests(), 0, "opening a URL asks for nothing");
    // The schema is always available.
    assert_eq!(src.schema().unwrap().feature_count, Some(1000));
    let err = src.features().err().expect("no clip: refused");
    assert_eq!(err.kind(), io::ErrorKind::InvalidInput);
    assert!(
        err.to_string()
            .contains("a remote read needs --bbox (or the caller must allow a full read)"),
        "{err}"
    );
    assert!(err.to_string().contains("/places.parquet"), "{err}");
    assert_eq!(server.requests(), 1, "refusing costs no request");

    // The importer sets the clip after the schema: then it streams.
    src.set_clip(Some(clip(-122.7501, -122.6509)));
    assert_eq!(rows(src.as_mut()).len(), 100);
    // ... and taking it away again is refused again.
    src.set_clip(None);
    assert!(src.features().is_err());

    // Allowed explicitly, a full read is the whole file, like the local one.
    let all = ReadOptions {
        allow_full_remote: true,
        ..Default::default()
    };
    let (local, _, got, stats) = both(&path, &url, &all);
    assert_eq!(got.len(), 1000);
    assert!(got == local);
    assert_eq!(stats.row_groups_read, Some(10));
    assert_eq!(stats.rows_scanned, 1000);

    // A local file is never subject to the guard.
    let mut local = open(&path, &ReadOptions::default()).unwrap();
    assert_eq!(rows(local.as_mut()).len(), 1000);
}

/// A file with no covering bbox column cannot be pruned: a clip would
/// not limit the download, so it is a full read and needs allowing.
#[test]
fn a_file_without_a_covering_column_is_a_full_read() {
    use arrow_array::{ArrayRef, BinaryArray, RecordBatch, StringArray};
    use std::sync::Arc;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("plain.parquet");
    let wkb = |x: f64, y: f64| {
        let mut b = vec![1u8];
        b.extend(1u32.to_le_bytes());
        b.extend(x.to_le_bytes());
        b.extend(y.to_le_bytes());
        b
    };
    let points: Vec<Vec<u8>> = (0..50).map(|i| wkb(f64::from(i), 1.0)).collect();
    let batch = RecordBatch::try_from_iter([
        (
            "id",
            Arc::new(StringArray::from_iter_values(
                (0..50).map(|i| format!("p{i}")),
            )) as ArrayRef,
        ),
        (
            "geometry",
            Arc::new(BinaryArray::from_iter_values(points.iter())) as ArrayRef,
        ),
    ])
    .unwrap();
    let mut writer = parquet::arrow::ArrowWriter::try_new(
        std::fs::File::create(&path).unwrap(),
        batch.schema(),
        None,
    )
    .unwrap();
    writer.write(&batch).unwrap();
    writer.close().unwrap();
    let server = Server::start();
    server.put("/plain.parquet", std::fs::read(&path).unwrap());
    let url = server.url("/plain.parquet");

    let clipped = ReadOptions {
        clip: Some(clip(9.5, 12.5)),
        ..Default::default()
    };
    let mut src = open(Path::new(&url), &clipped).unwrap();
    let err = src.features().err().expect("refused");
    assert!(err.to_string().contains("no covering bbox column"), "{err}");
    let allowed = ReadOptions {
        allow_full_remote: true,
        ..clipped
    };
    let mut src = open(Path::new(&url), &allowed).unwrap();
    assert_eq!(
        rows(src.as_mut()).len(),
        50,
        "everything is handed over; the caller's exact test clips"
    );
}

#[test]
fn a_missing_object_is_one_clear_error_and_a_dropped_connection_is_retried() {
    let dir = tempfile::tempdir().unwrap();
    let (_, bytes) = places_bytes(dir.path(), "places.parquet", PlacesFile::default());
    let server = Server::start();
    server.put("/places.parquet", bytes);
    let opts = ReadOptions {
        clip: Some(clip(-122.7501, -122.6509)),
        ..Default::default()
    };

    let missing = server.url("/nope/places.parquet");
    let mut src = open(Path::new(&missing), &opts).unwrap();
    let err = src.schema().expect_err("404");
    assert_eq!(err.kind(), io::ErrorKind::NotFound);
    assert!(err.to_string().contains("/nope/places.parquet"), "{err}");
    assert!(err.to_string().contains("404"), "{err}");
    assert_eq!(server.requests(), 1, "a 404 is not retried");
    let err = src.features().err().expect("404 again");
    assert_eq!(err.kind(), io::ErrorKind::NotFound);

    server.forbid("/secret.parquet");
    let err = open(Path::new(&server.url("/secret.parquet")), &opts)
        .unwrap()
        .schema()
        .expect_err("403");
    assert_eq!(err.kind(), io::ErrorKind::PermissionDenied);
    assert!(err.to_string().contains("/secret.parquet"), "{err}");
    assert!(err.to_string().contains("no credentials"), "{err}");

    // Not Parquet at all.
    server.put(
        "/junk.parquet",
        b"this is not a parquet file at all".to_vec(),
    );
    let err = open(Path::new(&server.url("/junk.parquet")), &opts)
        .unwrap()
        .schema()
        .expect_err("junk");
    assert!(err.to_string().contains("not a Parquet file"), "{err}");

    // The server drops the first connection and answers 503 once: the
    // read goes through on the third attempt.
    server.reset();
    server.drop_connections(1);
    server.fail_requests(1);
    let mut src = open(Path::new(&server.url("/places.parquet")), &opts).unwrap();
    assert_eq!(rows(src.as_mut()).len(), 100);
    let s = src.stats();
    assert_eq!(
        s.requests,
        server.requests() + 1,
        "the dropped attempt is counted by the reader; the server never saw a request"
    );
    assert!(server.log()[0].ends_with("bytes=-262144"));
}

/// Several objects are one stream: every footer is read, the files with
/// no row group in the clip are skipped on their footers alone.
#[test]
fn several_objects_are_one_stream_and_whole_files_are_skipped() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start();
    let mut objects = Vec::new();
    let mut local = Vec::new();
    // Rows start at x = -123 in every file; only the long one reaches
    // the clip at x ≈ -121.45.
    for (name, n) in [
        ("part-0.parquet", 1000),
        ("part-1.parquet", 3000),
        ("part-2.parquet", 500),
    ] {
        let (path, bytes) = places_bytes(
            dir.path(),
            name,
            PlacesFile {
                rows: n,
                ..PlacesFile::default()
            },
        );
        objects.push(RemoteObject {
            url: server.url(&format!("/theme=places/{name}")),
            size: bytes.len() as u64,
        });
        server.put(&format!("/theme=places/{name}"), bytes);
        local.push(path);
    }
    let window = clip(-121.5001, -121.4009); // rows 1500..=1599 of part-1
    let opts = ReadOptions {
        clip: Some(window),
        ..Default::default()
    };
    let mut src = remote::open_objects("places", &objects, &opts).unwrap();
    let schema = src.schema().unwrap();
    assert_eq!(schema.feature_count, None, "unknown without every footer");
    let got = rows(src.as_mut());
    let mut one = open(&local[1], &opts).unwrap();
    assert!(got == rows(one.as_mut()));
    assert_eq!(got.len(), 100);
    assert_eq!(got[0].0, "place-1500");

    let s = src.stats();
    assert_eq!(s.files, 3, "three footers");
    assert_eq!(s.files_read, Some(1), "one file with rows in the clip");
    assert!(
        (3..=6).contains(&s.footer_requests),
        "one or two requests per footer: {}",
        s.footer_requests
    );
    assert_eq!(s.row_groups_total, Some(10 + 30 + 5));
    assert_eq!(s.row_groups_read, Some(1));
    assert_eq!(s.row_groups_matched, Some(1));
    assert_eq!(s.requests, server.requests());
    let log = server.log();
    assert_eq!(
        log.iter()
            .filter(|l| l.contains("part-0") || l.contains("part-2"))
            .count(),
        2,
        "the skipped files cost their footers only: {log:?}"
    );

    // A second pass starts from the top (the first footer is kept).
    assert_eq!(rows(src.as_mut()).len(), 100);
    assert_eq!(src.stats().files, 3);

    // A full read, allowed, chains the files in the order given.
    let all = ReadOptions {
        allow_full_remote: true,
        ..Default::default()
    };
    let mut src = remote::open_objects("places", &objects, &all).unwrap();
    let got = rows(src.as_mut());
    assert_eq!(got.len(), 4500);
    assert_eq!(got[1000].0, "place-0000", "part-1 follows part-0");
    assert_eq!(src.stats().files_read, Some(3));

    // An object that fails names itself.
    let mut broken = objects.clone();
    broken[2].url = server.url("/theme=places/part-9.parquet");
    let mut src = remote::open_objects("places", &broken, &opts).unwrap();
    let err = src.features().err().expect("a missing part");
    assert!(err.to_string().contains("part-9.parquet"), "{err}");
    assert!(remote::open_objects("places", &[], &opts).is_err());
}

/// The real thing: downtown Portland places straight from the public
/// Overture bucket. Network-gated twice over (ignored, and an env var).
#[test]
#[ignore = "reads the public Overture bucket: set SPATIALLY_RELATE_NETWORK_TESTS=1"]
fn overture_places_for_downtown_portland() {
    if std::env::var("SPATIALLY_RELATE_NETWORK_TESTS").as_deref() != Ok("1") {
        eprintln!("skipping: set SPATIALLY_RELATE_NETWORK_TESTS=1 to read the Overture bucket");
        return;
    }
    let bbox = Rect::new(
        Coord {
            x: -122.70,
            y: 45.50,
        },
        Coord {
            x: -122.64,
            y: 45.54,
        },
    );
    let url = remote::overture_release_prefix("2026-11-18.0", "places", "place");
    assert_eq!(
        url,
        "s3://overturemaps-us-west-2/release/2026-11-18.0/theme=places/type=place/"
    );
    let started = std::time::Instant::now();
    let opts = ReadOptions {
        clip: Some(bbox),
        ..Default::default()
    };
    let mut src = open(Path::new(&url), &opts).unwrap();
    let features: Vec<_> = src
        .features()
        .unwrap()
        .map(|f| f.expect("a feature"))
        .collect();
    let stats = src.stats();
    eprintln!(
        "{} features in {:.2} s: {}",
        features.len(),
        started.elapsed().as_secs_f64(),
        stats.to_json()
    );

    // Three counts for this box and release, all checked against DuckDB
    // reading the same files:
    //
    // * 19,691 rows whose covering bbox intersects the box — what the
    //   reader's clip hint yields, and what DuckDB counts for
    //   `bbox.xmax >= w AND bbox.xmin <= e AND bbox.ymax >= s AND bbox.ymin <= n`;
    // * 19,690 points inside the box — what a package's exact test keeps;
    // * 19,689 rows for the recipe's `bbox.xmin BETWEEN … AND bbox.ymin
    //   BETWEEN …`. The covering bbox is float32, rounded outward: place
    //   429976cf… at x = -122.699997 is inside the box, but its xmin
    //   (-122.700012) is not, so that predicate drops a place it should keep.
    assert_eq!(features.len(), 19_691);
    let inside = features
        .iter()
        .filter(|f| {
            let geo::Geometry::Point(p) = &f.geometry else {
                panic!("places are points");
            };
            (-122.70..=-122.64).contains(&p.x()) && (45.50..=45.54).contains(&p.y())
        })
        .count();
    assert_eq!(inside, 19_690);
    let first = &features[0];
    assert!(!first.key.is_empty(), "the GERS id keys the feature");
    assert!(
        first.props["names"].is_object(),
        "the first feature carries a names object: {:?}",
        first.props.get("names")
    );
    assert!(first.props["names"]["primary"].is_string());

    // For this pinned collection, one of sixteen parts overlaps Portland.
    // If the index is offline the prefix listing still has to scan all parts.
    let index = stats.indexes.first().expect("release index decision");
    if index["fallback"].is_string() {
        assert_eq!(stats.files, 16);
        assert_eq!(stats.row_groups_total, Some(6912));
    } else {
        assert_eq!(index["candidates"], 1);
        assert_eq!(index["skippedFooters"], 15);
        assert_eq!(stats.files, 1);
        assert_eq!(stats.row_groups_total, Some(512));
        assert!(stats.footer_requests <= 2);
    }
    assert_eq!(stats.files_read, Some(1));
    assert!(stats.row_groups_read.unwrap() <= 12, "{stats:?}");
    assert!(stats.requests <= 16 * 2 + 16, "{stats:?}");
    assert!(
        stats.bytes_fetched < 120_000_000,
        "a few megabytes of data and the footers, of a 12 GB theme: {stats:?}"
    );
    assert_eq!(remote::overture_latest_release().unwrap().len(), 12);
}
