//! The byte door: [`open_bytes`] reads a file's bytes held in memory with
//! the same reader [`open`] gives its path — one test per format over a
//! committed `fixtures/` file, asserting the bytes read what the path
//! reads.

use relate_geo_io::{open, open_bytes, Feature, FeatureSource, Format, ReadOptions};
use std::path::{Path, PathBuf};

fn fixture(rel: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures")
        .join(rel)
}

fn read(path: &Path) -> Vec<u8> {
    std::fs::read(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

fn features(source: &mut dyn FeatureSource) -> Vec<Feature> {
    source
        .features()
        .unwrap()
        .collect::<Result<Vec<_>, _>>()
        .unwrap()
}

/// `Feature` has no `PartialEq`; this projection does.
fn comparable(features: &[Feature]) -> Vec<(String, geo::Geometry<f64>, serde_json::Value)> {
    features
        .iter()
        .map(|f| {
            (
                f.key.clone(),
                f.geometry.clone(),
                serde_json::Value::Object(f.props.clone()),
            )
        })
        .collect()
}

/// The bytes read exactly what the path reads.
fn same_as_path(path: &Path, format: Format, sidecars: Vec<(String, Vec<u8>)>) {
    let mut from_path = open(path, &ReadOptions::default()).unwrap();
    let mut from_bytes = open_bytes(format, read(path), sidecars, &ReadOptions::default()).unwrap();
    let via_path = features(from_path.as_mut());
    assert!(
        !via_path.is_empty(),
        "the fixture holds features: {}",
        path.display()
    );
    assert_eq!(
        comparable(&via_path),
        comparable(&features(from_bytes.as_mut())),
        "{}",
        path.display()
    );
}

#[test]
fn geojson_from_bytes() {
    let path = fixture("downtown-buildings.geojson");
    same_as_path(&path, Format::GeoJson, Vec::new());
    let mut src = open_bytes(
        Format::GeoJson,
        read(&path),
        Vec::new(),
        &ReadOptions::default(),
    )
    .unwrap();
    assert_eq!(src.schema().unwrap().format, "GeoJSON");
}

#[test]
fn csv_from_bytes() {
    let path = fixture("downtown-pois.csv");
    same_as_path(&path, Format::Csv, Vec::new());
    let mut src = open_bytes(
        Format::Csv,
        read(&path),
        Vec::new(),
        &ReadOptions::default(),
    )
    .unwrap();
    assert_eq!(src.schema().unwrap().column_names(), ["name", "kind"]);
}

#[test]
fn shapefile_from_bytes_with_named_sidecars() {
    let dir = fixture("adversarial");
    let shp = dir.join("utm10n-esri-prj.shp");
    let sidecars: Vec<(String, Vec<u8>)> = ["shx", "dbf", "prj"]
        .iter()
        .map(|ext| {
            let name = format!("utm10n-esri-prj.{ext}");
            (name.clone(), read(&dir.join(&name)))
        })
        .collect();
    same_as_path(&shp, Format::Shapefile, sidecars.clone());
    // The CRS comes from the named `.prj` buffer: what the path reads.
    let crs_on_disk = open(&shp, &ReadOptions::default())
        .unwrap()
        .schema()
        .unwrap()
        .crs;
    let mut src = open_bytes(
        Format::Shapefile,
        read(&shp),
        sidecars.clone(),
        &ReadOptions::default(),
    )
    .unwrap();
    let schema = src.schema().unwrap();
    assert_eq!(schema.crs, crs_on_disk);
    assert!(schema.crs.is_some() && !schema.columns.is_empty());
    // Without the `.dbf` buffer there are shapes and no attributes, and
    // without `.shx` no count — as on disk.
    let shp_only = sidecars
        .iter()
        .filter(|(name, _)| name.ends_with(".prj"))
        .cloned()
        .collect();
    let mut src = open_bytes(
        Format::Shapefile,
        read(&shp),
        shp_only,
        &ReadOptions::default(),
    )
    .unwrap();
    let schema = src.schema().unwrap();
    assert!(schema.columns.is_empty() && schema.feature_count.is_none());
    assert!(!features(src.as_mut()).is_empty());
}

#[test]
fn flatgeobuf_from_bytes() {
    let path = fixture("adversarial/sites.fgb");
    same_as_path(&path, Format::FlatGeobuf, Vec::new());
    let mut src = open_bytes(
        Format::FlatGeobuf,
        read(&path),
        Vec::new(),
        &ReadOptions::default(),
    )
    .unwrap();
    assert_eq!(src.schema().unwrap().format, "FlatGeobuf");
}

#[test]
fn geoparquet_from_bytes() {
    let path = fixture("adversarial/places.parquet");
    same_as_path(&path, Format::GeoParquet, Vec::new());
    let mut src = open_bytes(
        Format::GeoParquet,
        read(&path),
        Vec::new(),
        &ReadOptions::default(),
    )
    .unwrap();
    assert_eq!(src.schema().unwrap().format, "GeoParquet");
}

#[test]
fn gpx_from_bytes() {
    let path = fixture("adversarial/paused-track.gpx");
    same_as_path(&path, Format::Gpx, Vec::new());
    let mut src = open_bytes(
        Format::Gpx,
        read(&path),
        Vec::new(),
        &ReadOptions::default(),
    )
    .unwrap();
    assert_eq!(src.schema().unwrap().format, "GPX");
}

#[test]
fn a_geopackage_cannot_be_read_from_bytes() {
    let err = open_bytes(
        Format::GeoPackage,
        read(&fixture("adversarial/sites.gpkg")),
        Vec::new(),
        &ReadOptions::default(),
    )
    .err()
    .unwrap();
    assert_eq!(err.kind(), std::io::ErrorKind::Unsupported);
    assert!(err.to_string().contains("SQLite"), "{err}");
}
