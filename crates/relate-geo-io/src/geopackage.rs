//! The GeoPackage reader: SQLite via rusqlite (bundled). The layer comes
//! from `gpkg_contents` ([`ReadOptions::layer`], else the first features
//! table), the geometry column from `gpkg_geometry_columns`, the CRS from
//! `gpkg_spatial_ref_sys`, and geometries are GeoPackage binary headers
//! over standard WKB (module `wkb`). The integer primary key is the
//! native feature id.
//!
//! The same read-only queries run against a file or an in-memory SQLite
//! image. Rows stream in pages of [`PAGE`] by primary key. When the blob
//! header carries an envelope, the clip hint is answered from it without
//! decoding the geometry.

use geo::Rect;
use relate_geo::crs::Crs;
use relate_geo::model::Feature;
use rusqlite::config::DbConfig;
use rusqlite::types::Value as Sql;
use rusqlite::{Connection, OpenFlags};
use serde_json::{Map, Value};
use std::collections::VecDeque;
use std::io;
use std::path::PathBuf;

use crate::wkb::parse_wkb;
use crate::{
    bad_record, fatal, rects_intersect, Column, ColumnType, FeatureIter, FeatureSource,
    ReadOptions, ReadStats, Schema,
};

/// Rows fetched per query.
const PAGE: usize = 1000;

pub struct GpkgSource {
    database: Database,
    opts: ReadOptions,
    stats: ReadStats,
}

enum Database {
    Path(PathBuf),
    Upload(Connection),
}

/// Free a file handle after each pass, including when enumerating the
/// schemas of a directory of GeoPackages. An upload already owns its
/// one connection and does not need to copy the database for each pass.
enum Reader<'a> {
    File(Connection),
    Memory(&'a Connection),
}

impl std::ops::Deref for Reader<'_> {
    type Target = Connection;

    fn deref(&self) -> &Connection {
        match self {
            Self::File(conn) => conn,
            Self::Memory(conn) => conn,
        }
    }
}

impl Database {
    fn connect(&self) -> io::Result<Reader<'_>> {
        match self {
            Self::Path(path) => Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)
                .map(Reader::File)
                .map_err(sql_err),
            Self::Upload(conn) => Ok(Reader::Memory(conn)),
        }
    }
}

/// What the GeoPackage metadata tables say about the chosen layer.
struct LayerInfo {
    table: String,
    geom_column: String,
    srs_id: i64,
    /// The integer primary-key column, when the table declares one.
    pk_column: Option<String>,
    /// `(name, declared type)` of every column, in table order.
    columns: Vec<(String, String)>,
}

impl GpkgSource {
    pub fn new(path: impl Into<PathBuf>, opts: &ReadOptions) -> Self {
        Self {
            database: Database::Path(path.into()),
            opts: opts.clone(),
            stats: ReadStats::default(),
        }
    }

    /// Load a self-contained database image once. SQLite owns the copy
    /// until the source drops. The caller can discard the upload immediately.
    pub fn from_bytes(bytes: &[u8], opts: &ReadOptions) -> io::Result<Self> {
        if !bytes.starts_with(b"SQLite format 3\0") || bytes.len() < 100 {
            return Err(fatal("not a GeoPackage: missing SQLite header"));
        }
        // sqlite3_deserialize cannot read a WAL or its uncheckpointed pages.
        if bytes[18] == 2 || bytes[19] == 2 {
            return Err(fatal(
                "GeoPackage uploads need a standalone SQLite file. Checkpoint the WAL and switch journal_mode to DELETE before uploading",
            ));
        }
        let mut conn = Connection::open_in_memory().map_err(sql_err)?;
        conn.set_db_config(DbConfig::SQLITE_DBCONFIG_TRUSTED_SCHEMA, false)
            .map_err(sql_err)?;
        conn.deserialize_read_exact(rusqlite::MAIN_DB, bytes, bytes.len(), true)
            .map_err(sql_err)?;
        Ok(Self {
            database: Database::Upload(conn),
            opts: opts.clone(),
            stats: ReadStats::default(),
        })
    }

    /// Enumerate feature tables without scanning the first one or assuming
    /// a coordinate system for it. A different layer may be selected later.
    pub fn layer_names(&self) -> io::Result<Vec<String>> {
        let conn = self.database.connect()?;
        Self::layers(&conn)
    }

    fn layers(conn: &Connection) -> io::Result<Vec<String>> {
        let mut stmt = conn
            .prepare(
                "SELECT table_name FROM gpkg_contents \
                 WHERE data_type = 'features' ORDER BY rowid",
            )
            .map_err(|e| fatal(format!("not a GeoPackage (no gpkg_contents): {e}")))?;
        let names = stmt
            .query_map([], |r| r.get::<_, String>(0))
            .map_err(sql_err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(sql_err)?;
        Ok(names)
    }

    fn layer(&self, conn: &Connection) -> io::Result<LayerInfo> {
        let layers = Self::layers(conn)?;
        let table = match &self.opts.layer {
            Some(l) => {
                if !layers.contains(l) {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidInput,
                        format!(
                            "the GeoPackage has no features layer '{l}' (layers: {})",
                            layers.join(", ")
                        ),
                    ));
                }
                l.clone()
            }
            None => layers
                .first()
                .cloned()
                .ok_or_else(|| fatal("the GeoPackage has no features layer"))?,
        };
        let (geom_column, srs_id): (String, i64) = conn
            .query_row(
                "SELECT column_name, srs_id FROM gpkg_geometry_columns \
                 WHERE table_name = ?1",
                [&table],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .map_err(|e| match e {
                rusqlite::Error::QueryReturnedNoRows => fatal(format!(
                    "GeoPackage layer '{table}' is not in gpkg_geometry_columns"
                )),
                other => sql_err(other),
            })?;
        let mut stmt = conn
            .prepare(&format!("PRAGMA table_info(\"{}\")", ident(&table)))
            .map_err(sql_err)?;
        let info = stmt
            .query_map([], |r| {
                Ok((
                    r.get::<_, String>(1)?,
                    r.get::<_, Option<String>>(2)?.unwrap_or_default(),
                    r.get::<_, i64>(5)?,
                ))
            })
            .map_err(sql_err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(sql_err)?;
        if !info.iter().any(|(name, _, _)| name == &geom_column) {
            return Err(fatal(format!(
                "GeoPackage layer '{table}' has no '{geom_column}' column, though \
                 gpkg_geometry_columns names it"
            )));
        }
        let pks: Vec<&(String, String, i64)> = info.iter().filter(|(_, _, pk)| *pk > 0).collect();
        let pk_column = match pks.as_slice() {
            [(name, ty, _)] if ty.to_ascii_uppercase().contains("INT") => Some(name.clone()),
            _ => None,
        };
        Ok(LayerInfo {
            table,
            geom_column,
            srs_id,
            pk_column,
            columns: info.into_iter().map(|(n, t, _)| (n, t)).collect(),
        })
    }

    /// The layer's CRS from `gpkg_spatial_ref_sys`.
    fn crs(conn: &Connection, info: &LayerInfo) -> io::Result<Option<Crs>> {
        // 0 and -1 are the spec's "undefined geographic / cartesian".
        if info.srs_id == 0 || info.srs_id == -1 {
            return Ok(None);
        }
        let row: Option<(Option<String>, Option<i64>, Option<String>)> = conn
            .query_row(
                "SELECT organization, organization_coordsys_id, definition \
                 FROM gpkg_spatial_ref_sys WHERE srs_id = ?1",
                [info.srs_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .ok();
        let unknown = |what: String| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                format!(
                    "GeoPackage layer '{}' is in a coordinate system this reader does not \
                     recognise ({what}); pass --srid <EPSG code>",
                    info.table
                ),
            )
        };
        match row {
            Some((Some(org), Some(code), _)) if org.eq_ignore_ascii_case("EPSG") && code > 0 => {
                Ok(Some(Crs::from_epsg(Some(code))))
            }
            Some((_, _, Some(def))) if !def.trim().is_empty() && def.trim() != "undefined" => {
                relate_geo::crs::crs_from_prj(&def)
                    .map(Some)
                    .map_err(|_| unknown(format!("srs_id {}", info.srs_id)))
            }
            None if info.srs_id == 4326 => Ok(Some(Crs::Wgs84)),
            _ => Err(unknown(format!("srs_id {}", info.srs_id))),
        }
    }
}

fn sql_err(e: rusqlite::Error) -> io::Error {
    fatal(format!("GeoPackage: {e}"))
}

/// Double-quote a SQLite identifier.
fn ident(name: &str) -> String {
    name.replace('"', "\"\"")
}

fn column_type(declared: &str) -> Option<ColumnType> {
    let d = declared.to_ascii_uppercase();
    if d.contains("BOOL") {
        Some(ColumnType::Bool)
    } else if d.contains("INT") {
        Some(ColumnType::Int)
    } else if d.contains("REAL") || d.contains("DOUB") || d.contains("FLOA") {
        Some(ColumnType::Float)
    } else if d.contains("CHAR") || d.contains("TEXT") || d.contains("DATE") {
        Some(ColumnType::String)
    } else {
        None
    }
}

/// A SQLite value as a prop; NULLs and BLOBs are no property.
fn sql_value(v: &Sql, boolean: bool) -> Option<Value> {
    match v {
        Sql::Null | Sql::Blob(_) => None,
        Sql::Integer(i) if boolean => Some(Value::Bool(*i != 0)),
        Sql::Integer(i) => Some(Value::from(*i)),
        Sql::Real(f) => serde_json::Number::from_f64(*f).map(Value::Number),
        Sql::Text(s) => Some(Value::String(s.clone())),
    }
}

/// A parsed GeoPackage binary header.
struct GpkgBlob<'a> {
    /// The envelope `[minx, maxx, miny, maxy]`, when the header has one.
    envelope: Option<[f64; 4]>,
    /// The header's "empty geometry" flag.
    empty: bool,
    wkb: &'a [u8],
}

/// Parse the GeoPackage binary header (spec §2.1.3); every length is
/// checked, and nothing here panics on a short or odd blob.
fn gpkg_blob(blob: &[u8]) -> Result<GpkgBlob<'_>, String> {
    if blob.len() < 8 {
        return Err(format!(
            "GPKG geometry: {} bytes is too short for a header",
            blob.len()
        ));
    }
    if blob[0] != b'G' || blob[1] != b'P' {
        return Err("GPKG geometry: bad magic (expected 'GP')".into());
    }
    let flags = blob[3];
    if flags & 0b0010_0000 != 0 {
        return Err("GPKG geometry: extended geometry types are not supported".into());
    }
    let little = flags & 1 == 1;
    let envelope_doubles = match (flags >> 1) & 0x07 {
        0 => 0,
        1 => 4,
        2 | 3 => 6,
        4 => 8,
        code => return Err(format!("GPKG geometry: bad envelope code {code}")),
    };
    let start = 8 + envelope_doubles * 8;
    if blob.len() < start {
        return Err("GPKG geometry: truncated header".into());
    }
    let envelope = (envelope_doubles >= 4).then(|| {
        let mut e = [0f64; 4];
        for (i, slot) in e.iter_mut().enumerate() {
            let mut b = [0u8; 8];
            b.copy_from_slice(&blob[8 + i * 8..16 + i * 8]);
            *slot = if little {
                f64::from_le_bytes(b)
            } else {
                f64::from_be_bytes(b)
            };
        }
        e
    });
    Ok(GpkgBlob {
        envelope: envelope.filter(|e| e.iter().all(|v| v.is_finite())),
        empty: flags & 0b0001_0000 != 0,
        wkb: &blob[start..],
    })
}

impl FeatureSource for GpkgSource {
    fn schema(&mut self) -> io::Result<Schema> {
        let conn = self.database.connect()?;
        let info = self.layer(&conn)?;
        let crs = match &self.opts.assume_crs {
            Some(c) => Some(c.clone()),
            None => Self::crs(&conn, &info)?,
        };
        let columns = info
            .columns
            .iter()
            .filter(|(n, _)| n != &info.geom_column)
            .map(|(n, t)| Column {
                name: n.clone(),
                ty: column_type(t),
            })
            .collect();
        // Both are optional metadata; a missing table or a NULL is "unknown".
        let feature_count = conn
            .query_row(
                "SELECT feature_count FROM gpkg_ogr_contents WHERE table_name = ?1",
                [&info.table],
                |r| r.get::<_, Option<i64>>(0),
            )
            .ok()
            .flatten()
            .and_then(|c| u64::try_from(c).ok());
        let extent = conn
            .query_row(
                "SELECT min_x, min_y, max_x, max_y FROM gpkg_contents WHERE table_name = ?1",
                [&info.table],
                |r| {
                    Ok((
                        r.get::<_, Option<f64>>(0)?,
                        r.get::<_, Option<f64>>(1)?,
                        r.get::<_, Option<f64>>(2)?,
                        r.get::<_, Option<f64>>(3)?,
                    ))
                },
            )
            .ok()
            .and_then(|e| match e {
                (Some(a), Some(b), Some(c), Some(d)) if a <= c && b <= d => Some(Rect::new(
                    geo::Coord { x: a, y: b },
                    geo::Coord { x: c, y: d },
                )),
                _ => None,
            });
        Ok(Schema {
            format: "GeoPackage",
            columns,
            crs,
            feature_count,
            extent,
            layer: Some(info.table.clone()),
            layers: Self::layers(&conn)?,
        })
    }

    fn set_clip(&mut self, clip: Option<Rect<f64>>) {
        self.opts.clip = clip;
    }

    fn set_columns(&mut self, columns: Option<Vec<String>>) {
        self.opts.columns = columns;
    }

    fn features(&mut self) -> io::Result<FeatureIter<'_>> {
        let conn = self.database.connect()?;
        let info = self.layer(&conn)?;
        let geom_idx = info
            .columns
            .iter()
            .position(|(n, _)| n == &info.geom_column)
            .ok_or_else(|| fatal("GeoPackage: the geometry column vanished"))?;
        let pk_idx = info
            .pk_column
            .as_ref()
            .and_then(|pk| info.columns.iter().position(|(n, _)| n == pk));
        // Page by primary key when there is one (a keyset scan); a table
        // without one pages by offset.
        let table = ident(&info.table);
        let sql = match &info.pk_column {
            Some(pk) => format!(
                "SELECT * FROM \"{table}\" WHERE \"{pk}\" > ?1 ORDER BY \"{pk}\" LIMIT {PAGE}",
                pk = ident(pk)
            ),
            None => format!("SELECT * FROM \"{table}\" LIMIT {PAGE} OFFSET ?1"),
        };
        // (keep, boolean) per column.
        let plan: Vec<(bool, bool)> = info
            .columns
            .iter()
            .enumerate()
            .map(|(i, (name, ty))| {
                (
                    i != geom_idx && self.opts.wants(name),
                    column_type(ty) == Some(ColumnType::Bool),
                )
            })
            .collect();
        let names: Vec<String> = info.columns.iter().map(|(n, _)| n.clone()).collect();
        let clip = self.opts.clip;
        self.stats = ReadStats {
            files: 1,
            ..ReadStats::default()
        };
        let stats = &mut self.stats;
        let mut page: VecDeque<Vec<Sql>> = VecDeque::new();
        // The keyset cursor (last primary key) or the row offset.
        let mut cursor: i64 = if info.pk_column.is_some() {
            i64::MIN
        } else {
            0
        };
        let mut exhausted = false;
        let mut done = false;
        let iter = std::iter::from_fn(move || loop {
            if done {
                return None;
            }
            if page.is_empty() {
                if exhausted {
                    return None;
                }
                let fetched = (|| -> rusqlite::Result<Vec<Vec<Sql>>> {
                    let mut stmt = conn.prepare_cached(&sql)?;
                    let n = stmt.column_count();
                    let rows =
                        stmt.query_map([cursor], |r| (0..n).map(|i| r.get::<_, Sql>(i)).collect())?;
                    rows.collect()
                })();
                match fetched {
                    Ok(rows) => {
                        if rows.len() < PAGE {
                            exhausted = true;
                        }
                        if pk_idx.is_none() {
                            cursor += rows.len() as i64;
                        }
                        page = rows.into();
                    }
                    Err(e) => {
                        done = true;
                        return Some(Err(sql_err(e)));
                    }
                }
                continue;
            }
            let row = page.pop_front()?;
            stats.rows_scanned += 1;
            let pk = pk_idx.and_then(|i| match row.get(i) {
                Some(Sql::Integer(v)) => Some(*v),
                _ => None,
            });
            if let Some(v) = pk {
                cursor = v;
            }
            let label = match pk {
                Some(v) => format!("row {v}"),
                None => format!("row #{}", stats.rows_scanned),
            };
            let blob = match row.get(geom_idx) {
                Some(Sql::Blob(b)) => b,
                Some(Sql::Null) | None => {
                    stats.rows_without_geometry += 1;
                    continue;
                }
                Some(_) => {
                    return Some(Err(bad_record(format!(
                        "{label}: the geometry column does not hold a blob"
                    ))))
                }
            };
            let parsed = match gpkg_blob(blob) {
                Ok(p) => p,
                Err(e) => return Some(Err(bad_record(format!("{label}: {e}")))),
            };
            if parsed.empty {
                stats.rows_without_geometry += 1;
                continue;
            }
            if let (Some(clip), Some([minx, maxx, miny, maxy])) = (&clip, parsed.envelope) {
                let env = Rect::new(
                    geo::Coord { x: minx, y: miny },
                    geo::Coord { x: maxx, y: maxy },
                );
                if !rects_intersect(&env, clip) {
                    stats.rows_clipped += 1;
                    continue;
                }
            }
            let geometry = match parse_wkb(parsed.wkb) {
                Ok(g) => g,
                Err(e) => return Some(Err(bad_record(format!("{label}: {e}")))),
            };
            let mut props = Map::new();
            for (i, cell) in row.iter().enumerate() {
                let (Some((keep, boolean)), Some(name)) = (plan.get(i), names.get(i)) else {
                    continue;
                };
                if !keep {
                    continue;
                }
                if let Some(v) = sql_value(cell, *boolean) {
                    props.insert(name.clone(), v);
                }
            }
            return Some(Ok(Feature {
                key: pk.map(|v| v.to_string()).unwrap_or_default(),
                geometry,
                props,
            }));
        });
        Ok(Box::new(iter))
    }

    fn stats(&self) -> ReadStats {
        self.stats.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use geo::Geometry;
    use serde_json::json;

    fn wkb_point(x: f64, y: f64) -> Vec<u8> {
        let mut b = vec![1u8];
        b.extend(1u32.to_le_bytes());
        b.extend(x.to_le_bytes());
        b.extend(y.to_le_bytes());
        b
    }

    /// A little-endian WKB point under a GPKG header, with or without an
    /// envelope.
    fn gpkg_point(x: f64, y: f64, envelope: bool) -> Vec<u8> {
        let flags = if envelope { 0b0000_0011 } else { 0b0000_0001 };
        let mut b = vec![0x47, 0x50, 0x00, flags];
        b.extend(4326i32.to_le_bytes());
        if envelope {
            for v in [x, x, y, y] {
                b.extend(v.to_le_bytes());
            }
        }
        b.extend(wkb_point(x, y));
        b
    }

    const DDL: &str = "CREATE TABLE gpkg_spatial_ref_sys (
           srs_name TEXT NOT NULL, srs_id INTEGER PRIMARY KEY,
           organization TEXT, organization_coordsys_id INTEGER,
           definition TEXT NOT NULL, description TEXT);
         INSERT INTO gpkg_spatial_ref_sys VALUES
           ('WGS 84', 4326, 'EPSG', 4326, 'GEOGCS[\"WGS 84\"]', 'none'),
           ('UTM 10N', 32610, 'epsg', 32610, 'PROJCS[\"x\"]', 'none'),
           ('Undefined', -1, 'NONE', -1, 'undefined', 'none'),
           ('Local', 900001, 'ACME', 7, 'LOCAL_CS[\"site grid\"]', 'none'),
           ('NAD83 by text', 900002, 'NONE', 0,
            'GEOGCS[\"GCS_North_American_1983\",DATUM[\"D_North_American_1983\",SPHEROID[\"GRS_1980\",6378137.0,298.257222101]],PRIMEM[\"Greenwich\",0.0],UNIT[\"Degree\",0.0174532925199433]]', 'none');
         CREATE TABLE gpkg_contents (
           table_name TEXT PRIMARY KEY, data_type TEXT NOT NULL,
           identifier TEXT, description TEXT,
           last_change TEXT, min_x DOUBLE, min_y DOUBLE,
           max_x DOUBLE, max_y DOUBLE, srs_id INTEGER);
         CREATE TABLE gpkg_geometry_columns (
           table_name TEXT NOT NULL, column_name TEXT NOT NULL,
           geometry_type_name TEXT NOT NULL, srs_id INTEGER NOT NULL,
           z TINYINT NOT NULL, m TINYINT NOT NULL,
           PRIMARY KEY (table_name, column_name));";

    fn add_layer(conn: &Connection, table: &str, srs_id: i64) {
        conn.execute_batch(&format!(
            "CREATE TABLE \"{table}\" (
               fid INTEGER PRIMARY KEY, name TEXT, pop INTEGER, open BOOLEAN, geom BLOB);
             INSERT INTO gpkg_contents VALUES
               ('{table}', 'features', '{table}', '', '2026-01-01', -123, 9, 9, 46, {srs_id});
             INSERT INTO gpkg_geometry_columns VALUES
               ('{table}', 'geom', 'POINT', {srs_id}, 0, 0);"
        ))
        .unwrap();
    }

    fn write_fixture(dir: &std::path::Path) -> PathBuf {
        let path = dir.join("cities.gpkg");
        let conn = Connection::open(&path).unwrap();
        conn.execute_batch(DDL).unwrap();
        add_layer(&conn, "cities", 4326);
        let mut stmt = conn
            .prepare("INSERT INTO cities (fid, name, pop, open, geom) VALUES (?, ?, ?, ?, ?)")
            .unwrap();
        stmt.execute(rusqlite::params![
            7,
            "one",
            5000,
            1,
            gpkg_point(-122.67, 45.52, true)
        ])
        .unwrap();
        stmt.execute(rusqlite::params![
            8,
            "two",
            rusqlite::types::Null,
            0,
            gpkg_point(9.0, 9.0, true)
        ])
        .unwrap();
        path
    }

    fn rows(src: &mut GpkgSource) -> Vec<io::Result<Feature>> {
        src.features().unwrap().collect()
    }

    #[test]
    fn reads_rows_props_and_keys() {
        let dir = tempfile::tempdir().unwrap();
        let path = write_fixture(dir.path());
        let mut src = GpkgSource::new(&path, &ReadOptions::default());
        let schema = src.schema().unwrap();
        assert_eq!(schema.crs, Some(Crs::Wgs84));
        assert_eq!(schema.column_names(), ["fid", "name", "pop", "open"]);
        assert_eq!(schema.columns[2].ty, Some(ColumnType::Int));
        assert_eq!(schema.layer.as_deref(), Some("cities"));
        assert_eq!(schema.layers, ["cities"]);
        assert!(schema.extent.is_some());

        let rows = rows(&mut src);
        assert_eq!(rows.len(), 2);
        let a = rows[0].as_ref().unwrap();
        assert_eq!(a.key, "7", "the integer primary key is the native id");
        assert_eq!(a.props["name"], "one");
        assert_eq!(a.props["pop"], json!(5000));
        assert_eq!(a.props["open"], json!(true), "BOOLEAN columns are bools");
        let Geometry::Point(p) = a.geometry else {
            panic!("point expected");
        };
        assert_eq!((p.x(), p.y()), (-122.67, 45.52));
        let b = rows[1].as_ref().unwrap();
        assert!(!b.props.contains_key("pop"), "SQL NULL is no property");
        assert_eq!(b.props["open"], json!(false));
    }

    #[test]
    fn layers_are_chosen_by_name_and_listed_when_wrong() {
        let dir = tempfile::tempdir().unwrap();
        let path = write_fixture(dir.path());
        let conn = Connection::open(&path).unwrap();
        add_layer(&conn, "towns", 32610);
        conn.execute(
            "INSERT INTO towns (fid, name, geom) VALUES (1, 'utm', ?)",
            [gpkg_point(525_260.0, 5_041_100.0, false)],
        )
        .unwrap();
        drop(conn);
        let opts = |layer: &str| ReadOptions {
            layer: Some(layer.into()),
            ..Default::default()
        };
        let mut towns = GpkgSource::new(&path, &opts("towns"));
        let schema = towns.schema().unwrap();
        assert_eq!(
            schema.crs,
            Some(Crs::Epsg(32610)),
            "organization is case-blind"
        );
        assert_eq!(schema.layers, ["cities", "towns"]);
        assert_eq!(rows(&mut towns).len(), 1);
        // The default is the first layer.
        let mut first = GpkgSource::new(&path, &ReadOptions::default());
        assert_eq!(rows(&mut first).len(), 2);
        let err = GpkgSource::new(&path, &opts("nope")).schema().unwrap_err();
        assert!(err.to_string().contains("layers: cities, towns"), "{err}");
    }

    #[test]
    fn the_crs_is_declared_undeclared_or_an_error() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("crs.gpkg");
        let conn = Connection::open(&path).unwrap();
        conn.execute_batch(DDL).unwrap();
        add_layer(&conn, "undefined", -1);
        add_layer(&conn, "local", 900001);
        add_layer(&conn, "by_text", 900002);
        add_layer(&conn, "dangling", 31370);
        drop(conn);
        let schema = |layer: &str, assume: Option<Crs>| {
            GpkgSource::new(
                &path,
                &ReadOptions {
                    layer: Some(layer.into()),
                    assume_crs: assume,
                    ..Default::default()
                },
            )
            .schema()
        };
        assert_eq!(schema("undefined", None).unwrap().crs, None);
        assert_eq!(
            schema("by_text", None).unwrap().crs,
            Some(Crs::Epsg(4269)),
            "a definition without an EPSG authority is read structurally"
        );
        for layer in ["local", "dangling"] {
            let err = schema(layer, None).unwrap_err();
            assert!(err.to_string().contains("--srid"), "{layer}: {err}");
            // The caller's assertion bypasses the unreadable declaration.
            assert_eq!(
                schema(layer, Some(Crs::Epsg(2269))).unwrap().crs,
                Some(Crs::Epsg(2269))
            );
        }
    }

    #[test]
    fn rows_stream_in_pages() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("many.gpkg");
        let conn = Connection::open(&path).unwrap();
        conn.execute_batch(DDL).unwrap();
        add_layer(&conn, "pts", 4326);
        conn.execute_batch("BEGIN").unwrap();
        {
            let mut stmt = conn
                .prepare("INSERT INTO pts (fid, name, geom) VALUES (?, ?, ?)")
                .unwrap();
            // Sparse, unordered keys: the keyset scan must not skip or repeat.
            for i in (0..2500i64).rev() {
                stmt.execute(rusqlite::params![
                    i * 3 + 1,
                    format!("p{i}"),
                    gpkg_point(i as f64 * 0.001, 1.0, true)
                ])
                .unwrap();
            }
        }
        conn.execute_batch("COMMIT").unwrap();
        drop(conn);
        let mut src = GpkgSource::new(&path, &ReadOptions::default());
        {
            let mut it = src.features().unwrap();
            assert_eq!(it.next().unwrap().unwrap().key, "1");
        }
        assert_eq!(
            src.stats().rows_scanned,
            1,
            "one row looked at, one page fetched"
        );
        let keys: Vec<i64> = src
            .features()
            .unwrap()
            .map(|f| f.unwrap().key.parse().unwrap())
            .collect();
        assert_eq!(keys.len(), 2500);
        assert!(keys.windows(2).all(|w| w[0] < w[1]));

        // The clip hint is answered from the header envelope.
        src.set_clip(Some(Rect::new(
            geo::Coord { x: 0.0, y: 0.0 },
            geo::Coord { x: 0.0995, y: 2.0 },
        )));
        assert_eq!(src.features().unwrap().count(), 100);
        assert_eq!(src.stats().rows_clipped, 2400);
        assert_eq!(src.stats().rows_scanned, 2500);
    }

    #[test]
    fn a_table_without_a_primary_key_pages_by_offset() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("nopk.gpkg");
        let conn = Connection::open(&path).unwrap();
        conn.execute_batch(DDL).unwrap();
        conn.execute_batch(
            "CREATE TABLE pts (name TEXT, geom BLOB);
             INSERT INTO gpkg_contents VALUES
               ('pts', 'features', 'pts', '', '2026-01-01', NULL, NULL, NULL, NULL, 4326);
             INSERT INTO gpkg_geometry_columns VALUES ('pts', 'geom', 'POINT', 4326, 0, 0);
             BEGIN;",
        )
        .unwrap();
        {
            let mut stmt = conn
                .prepare("INSERT INTO pts (name, geom) VALUES (?, ?)")
                .unwrap();
            for i in 0..2100 {
                stmt.execute(rusqlite::params![
                    format!("p{i}"),
                    gpkg_point(1.0, 2.0, false)
                ])
                .unwrap();
            }
        }
        conn.execute_batch("COMMIT").unwrap();
        drop(conn);
        let mut src = GpkgSource::new(&path, &ReadOptions::default());
        let all = rows(&mut src);
        assert_eq!(all.len(), 2100);
        assert_eq!(
            all[0].as_ref().unwrap().key,
            "",
            "no primary key, no native id"
        );
        assert_eq!(all[2099].as_ref().unwrap().props["name"], "p2099");
        assert!(src.schema().unwrap().extent.is_none());
    }

    #[test]
    fn bad_blobs_are_error_items_not_panics() {
        let dir = tempfile::tempdir().unwrap();
        let path = write_fixture(dir.path());
        let conn = Connection::open(&path).unwrap();
        let mut truncated_wkb = gpkg_point(1.0, 2.0, false);
        truncated_wkb.truncate(truncated_wkb.len() - 3);
        // Declares an envelope the blob is too short to hold.
        let short_header = vec![0x47, 0x50, 0x00, 0b0000_0011, 0, 0, 0, 0, 1, 2, 3];
        let mut empty = gpkg_point(0.0, 0.0, false);
        empty[3] |= 0b0001_0000;
        let blobs: Vec<Vec<u8>> = vec![
            b"junk".to_vec(),
            b"GP".to_vec(),
            truncated_wkb,
            short_header,
            vec![0x47, 0x50, 0x00, 0b0000_1011, 0, 0, 0, 0],
            empty,
        ];
        for (i, blob) in blobs.iter().enumerate() {
            conn.execute(
                "INSERT INTO cities (fid, name, geom) VALUES (?, 'bad', ?)",
                rusqlite::params![100 + i as i64, blob],
            )
            .unwrap();
        }
        conn.execute(
            "INSERT INTO cities (fid, name, geom) VALUES (200, 'text', 'POINT(1 2)')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO cities (fid, name, geom) VALUES (201, 'null', NULL)",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO cities (fid, name, geom) VALUES (202, 'good', ?)",
            [gpkg_point(3.0, 4.0, false)],
        )
        .unwrap();
        drop(conn);
        let mut src = GpkgSource::new(&path, &ReadOptions::default());
        let rows = rows(&mut src);
        // 2 good + 5 bad blobs + 1 text geometry + the last good one; the
        // empty and the NULL geometry are not features.
        assert_eq!(rows.len(), 9);
        assert_eq!(rows.iter().filter(|r| r.is_ok()).count(), 3);
        for r in rows.iter().filter_map(|r| r.as_ref().err()) {
            assert!(crate::is_record_error(r), "{r}");
            assert!(r.to_string().starts_with("row 1") || r.to_string().starts_with("row 200"));
        }
        assert_eq!(rows[8].as_ref().unwrap().key, "202");
        assert_eq!(src.stats().rows_without_geometry, 2);
    }

    #[test]
    fn a_file_that_is_not_a_geopackage_says_so() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("plain.gpkg");
        Connection::open(&path)
            .unwrap()
            .execute_batch("CREATE TABLE t (a)")
            .unwrap();
        let err = GpkgSource::new(&path, &ReadOptions::default())
            .schema()
            .unwrap_err();
        assert!(err.to_string().contains("not a GeoPackage"), "{err}");
    }
}
