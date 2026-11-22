//! Regenerates the binary fixtures under `fixtures/adversarial/` (the
//! shapefiles, the GeoParquet file, the GeoPackage and the FlatGeobuf). The text fixtures there are
//! hand-written. Run from the workspace root:
//!
//! ```sh
//! cargo run -p relate-geo-io --example make_fixtures -- fixtures/adversarial
//! ```

use flatgeobuf::geozero::{self, ColumnValue, FeatureProcessor, GeozeroDatasource};
use flatgeobuf::{ColumnType, FgbCrs, FgbWriter, FgbWriterOptions, GeometryType};
use shapefile::dbase::{FieldValue, Record, TableWriterBuilder};
use std::path::Path;

#[path = "../tests/support/places.rs"]
mod places;

/// Downtown Portland points: name, lon, lat (WGS 84), and the same point
/// in UTM zone 10N metres (EPSG:32610), computed independently of this
/// repository with the Krüger series.
const POINTS: &[(&str, f64, f64, f64, f64)] = &[
    (
        "Pioneer Square",
        -122.6775,
        45.5189,
        525_187.460,
        5_040_646.819,
    ),
    (
        "Powell's City of Books",
        -122.6815,
        45.5231,
        524_873.207,
        5_041_112.182,
    ),
    (
        "Pioneer Courthouse",
        -122.6779,
        45.5184,
        525_156.442,
        5_040_591.145,
    ),
    (
        "Director Park",
        -122.6818,
        45.5186,
        524_851.759,
        5_040_612.150,
    ),
    (
        "Mount Tabor",
        -122.5946,
        45.5118,
        531_665.984,
        5_039_887.372,
    ),
];

/// What ArcGIS writes for WGS 84 / UTM zone 10N: no AUTHORITY clause, and
/// `WGS_1984` in the datum name (review F-15 read this as lon/lat).
const ESRI_UTM10N: &str = r#"PROJCS["WGS_1984_UTM_Zone_10N",GEOGCS["GCS_WGS_1984",DATUM["D_WGS_1984",SPHEROID["WGS_1984",6378137.0,298.257223563]],PRIMEM["Greenwich",0.0],UNIT["Degree",0.0174532925199433]],PROJECTION["Transverse_Mercator"],PARAMETER["False_Easting",500000.0],PARAMETER["False_Northing",0.0],PARAMETER["Central_Meridian",-123.0],PARAMETER["Scale_Factor",0.9996],PARAMETER["Latitude_Of_Origin",0.0],UNIT["Meter",1.0]]"#;

/// A `.prj` no reader can place on the earth.
const UNKNOWN_PRJ: &str = r#"LOCAL_CS["Site grid (unknown origin)",LOCAL_DATUM["Unknown",0],UNIT["Meter",1.0],AXIS["X",EAST],AXIS["Y",NORTH]]"#;

fn utm_shapefile(dir: &Path, stem: &str, prj: &str) {
    let table = TableWriterBuilder::new()
        .add_character_field("name".try_into().unwrap(), 40)
        .add_numeric_field("site_id".try_into().unwrap(), 8, 0)
        .add_numeric_field("lon".try_into().unwrap(), 14, 7)
        .add_numeric_field("lat".try_into().unwrap(), 14, 7);
    let mut writer = shapefile::Writer::from_path(dir.join(format!("{stem}.shp")), table).unwrap();
    for (i, (name, lon, lat, x, y)) in POINTS.iter().enumerate() {
        let mut rec = Record::default();
        rec.insert("name".into(), FieldValue::Character(Some((*name).into())));
        rec.insert(
            "site_id".into(),
            FieldValue::Numeric(Some(101.0 + i as f64)),
        );
        rec.insert("lon".into(), FieldValue::Numeric(Some(*lon)));
        rec.insert("lat".into(), FieldValue::Numeric(Some(*lat)));
        writer
            .write_shape_and_record(&shapefile::Point::new(*x, *y), &rec)
            .unwrap();
    }
    drop(writer);
    std::fs::write(dir.join(format!("{stem}.prj")), prj).unwrap();
}

/// A GeoPackage binary point: header (little-endian, no envelope) + WKB.
fn gpkg_point(srs_id: i32, x: f64, y: f64) -> Vec<u8> {
    let mut b = vec![b'G', b'P', 0x00, 0x01];
    b.extend(srs_id.to_le_bytes());
    b.push(1u8);
    b.extend(1u32.to_le_bytes());
    b.extend(x.to_le_bytes());
    b.extend(y.to_le_bytes());
    b
}

/// Two layers of the same five points: `sites` in WGS 84 and `sites_utm`
/// in UTM zone 10N (EPSG:32610), so `--layer` changes both what is read
/// and how it must be reprojected.
fn geopackage(path: &Path) {
    let _ = std::fs::remove_file(path);
    let conn = rusqlite::Connection::open(path).unwrap();
    conn.execute_batch(
        "PRAGMA application_id = 1196444487;
         PRAGMA user_version = 10300;
         CREATE TABLE gpkg_spatial_ref_sys (
           srs_name TEXT NOT NULL, srs_id INTEGER PRIMARY KEY,
           organization TEXT NOT NULL, organization_coordsys_id INTEGER NOT NULL,
           definition TEXT NOT NULL, description TEXT);
         INSERT INTO gpkg_spatial_ref_sys VALUES
           ('Undefined cartesian SRS', -1, 'NONE', -1, 'undefined', NULL),
           ('Undefined geographic SRS', 0, 'NONE', 0, 'undefined', NULL),
           ('WGS 84 geodetic', 4326, 'EPSG', 4326, 'GEOGCS[\"WGS 84\"]', NULL),
           ('WGS 84 / UTM zone 10N', 32610, 'EPSG', 32610, 'PROJCS[\"WGS 84 / UTM zone 10N\"]', NULL);
         CREATE TABLE gpkg_contents (
           table_name TEXT NOT NULL PRIMARY KEY, data_type TEXT NOT NULL,
           identifier TEXT UNIQUE, description TEXT DEFAULT '',
           last_change DATETIME NOT NULL DEFAULT '2026-11-18T00:00:00.000Z',
           min_x DOUBLE, min_y DOUBLE, max_x DOUBLE, max_y DOUBLE, srs_id INTEGER);
         CREATE TABLE gpkg_geometry_columns (
           table_name TEXT NOT NULL, column_name TEXT NOT NULL,
           geometry_type_name TEXT NOT NULL, srs_id INTEGER NOT NULL,
           z TINYINT NOT NULL, m TINYINT NOT NULL,
           PRIMARY KEY (table_name, column_name));",
    )
    .unwrap();
    for (table, srs_id) in [("sites", 4326), ("sites_utm", 32610)] {
        conn.execute_batch(&format!(
            "CREATE TABLE {table} (
               fid INTEGER PRIMARY KEY AUTOINCREMENT NOT NULL,
               geom POINT, name TEXT, code TEXT, visitors INTEGER, open BOOLEAN);
             INSERT INTO gpkg_contents (table_name, data_type, identifier, srs_id)
               VALUES ('{table}', 'features', '{table}', {srs_id});
             INSERT INTO gpkg_geometry_columns VALUES ('{table}', 'geom', 'POINT', {srs_id}, 0, 0);"
        ))
        .unwrap();
        for (i, (name, lon, lat, x, y)) in POINTS.iter().enumerate() {
            let (px, py) = if srs_id == 4326 {
                (*lon, *lat)
            } else {
                (*x, *y)
            };
            conn.execute(
                &format!(
                    "INSERT INTO {table} (fid, geom, name, code, visitors, open) \
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6)"
                ),
                rusqlite::params![
                    10 * (i as i64 + 1),
                    gpkg_point(srs_id, px, py),
                    name,
                    format!("S-{:03}", i + 1),
                    1000 * (i as i64 + 1),
                    i % 2 == 0
                ],
            )
            .unwrap();
        }
    }
}

/// One point feature for the FlatGeobuf writer.
struct FgbPoint {
    x: f64,
    y: f64,
    name: &'static str,
    code: String,
    visitors: i64,
}

impl GeozeroDatasource for FgbPoint {
    fn process<P: FeatureProcessor>(&mut self, p: &mut P) -> geozero::error::Result<()> {
        p.dataset_begin(Some("sites"))?;
        p.feature_begin(0)?;
        p.properties_begin()?;
        p.property(0, "name", &ColumnValue::String(self.name))?;
        p.property(1, "code", &ColumnValue::String(&self.code))?;
        p.property(2, "visitors", &ColumnValue::Long(self.visitors))?;
        p.properties_end()?;
        p.geometry_begin()?;
        p.point_begin(0)?;
        p.xy(self.x, self.y, 0)?;
        p.point_end(0)?;
        p.geometry_end()?;
        p.feature_end(0)?;
        p.dataset_end()
    }
}

/// The five points in WGS 84, with the CRS in the header and an index.
fn flatgeobuf(path: &Path) {
    let options = FgbWriterOptions {
        crs: FgbCrs {
            org: Some("EPSG"),
            code: 4326,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut fgb = FgbWriter::create_with_options("sites", GeometryType::Point, options).unwrap();
    fgb.add_column("name", ColumnType::String, |_, _| {});
    fgb.add_column("code", ColumnType::String, |_, _| {});
    fgb.add_column("visitors", ColumnType::Long, |_, _| {});
    for (i, (name, lon, lat, _, _)) in POINTS.iter().enumerate() {
        fgb.add_feature(FgbPoint {
            x: *lon,
            y: *lat,
            name,
            code: format!("S-{:03}", i + 1),
            visitors: 1000 * (i as i64 + 1),
        })
        .unwrap();
    }
    let mut out = std::io::BufWriter::new(std::fs::File::create(path).unwrap());
    fgb.write(&mut out).unwrap();
}

fn main() {
    let dir = std::env::args()
        .nth(1)
        .expect("usage: make_fixtures <fixtures/adversarial>");
    let dir = Path::new(&dir);
    std::fs::create_dir_all(dir).unwrap();
    utm_shapefile(dir, "utm10n-esri-prj", ESRI_UTM10N);
    utm_shapefile(dir, "utm10n-unknown-prj", UNKNOWN_PRJ);
    places::write_places(
        &dir.join("places.parquet"),
        &places::PlacesFile {
            rows: 200,
            row_group_size: 50,
            float32_bbox: true,
            ..places::PlacesFile::default()
        },
    );
    geopackage(&dir.join("sites.gpkg"));
    flatgeobuf(&dir.join("sites.fgb"));
    println!("wrote the binary fixtures to {}", dir.display());
}
