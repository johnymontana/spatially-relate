//! The GeoPackage reader: SQLite via rusqlite (bundled). The layer comes
//! from `gpkg_contents` (a `layer` argument, else the first features
//! table), the geometry column and SRID from `gpkg_geometry_columns`, and
//! geometries are GPKG binary headers over standard WKB (crate `wkb`).
//! The merge key is the integer rowid/PK when the table has one, else a
//! content key.

use geo::Rect;
use relate_geo::model::Feature;
use rusqlite::{Connection, OpenFlags};
use serde_json::{Map, Value};
use std::io;
use std::path::PathBuf;

use crate::wkb::parse_wkb;
use crate::{in_clip, FeatureSource, Schema, Window};

pub struct GpkgSource {
    path: PathBuf,
    /// The layer (table) to read; `None` takes the first features table
    /// of `gpkg_contents`.
    layer: Option<String>,
}

/// What the GeoPackage metadata tables say about the chosen layer.
struct LayerInfo {
    table: String,
    geom_column: String,
    srid: Option<i64>,
    /// The integer primary-key column, when the table declares one.
    pk_column: Option<String>,
}

impl GpkgSource {
    pub fn new(path: impl Into<PathBuf>, layer: Option<String>) -> Self {
        Self {
            path: path.into(),
            layer,
        }
    }

    fn connect(&self) -> io::Result<Connection> {
        Connection::open_with_flags(&self.path, OpenFlags::SQLITE_OPEN_READ_ONLY).map_err(sql_err)
    }

    fn layer(&self, conn: &Connection) -> io::Result<LayerInfo> {
        let table = match &self.layer {
            Some(l) => {
                let found: bool = conn
                    .query_row(
                        "SELECT COUNT(*) > 0 FROM gpkg_contents \
                         WHERE table_name = ?1 AND data_type = 'features'",
                        [l],
                        |r| r.get(0),
                    )
                    .map_err(sql_err)?;
                if !found {
                    return Err(bad(format!(
                        "geopackage has no features layer '{l}' in gpkg_contents"
                    )));
                }
                l.clone()
            }
            None => conn
                .query_row(
                    "SELECT table_name FROM gpkg_contents \
                     WHERE data_type = 'features' ORDER BY rowid LIMIT 1",
                    [],
                    |r| r.get(0),
                )
                .map_err(|e| match e {
                    rusqlite::Error::QueryReturnedNoRows => {
                        bad("geopackage has no features layer in gpkg_contents")
                    }
                    other => sql_err(other),
                })?,
        };
        let (geom_column, srid): (String, i64) = conn
            .query_row(
                "SELECT column_name, srs_id FROM gpkg_geometry_columns \
                 WHERE table_name = ?1",
                [&table],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .map_err(|e| match e {
                rusqlite::Error::QueryReturnedNoRows => bad(format!(
                    "geopackage layer '{table}' is not in gpkg_geometry_columns"
                )),
                other => sql_err(other),
            })?;
        let pk_column = integer_pk(conn, &table)?;
        Ok(LayerInfo {
            table,
            geom_column,
            srid: Some(srid),
            pk_column,
        })
    }

    fn load(&self) -> io::Result<(LayerInfo, Vec<String>, Vec<Row>)> {
        let conn = self.connect()?;
        let info = self.layer(&conn)?;
        let mut stmt = conn
            .prepare(&format!("SELECT * FROM \"{}\"", ident(&info.table)))
            .map_err(sql_err)?;
        let names: Vec<String> = stmt.column_names().iter().map(|s| s.to_string()).collect();
        let rows = stmt
            .query_map([], |r| {
                let mut cells = Vec::with_capacity(names.len());
                for i in 0..names.len() {
                    cells.push(r.get::<_, rusqlite::types::Value>(i)?);
                }
                Ok(Row { cells })
            })
            .map_err(sql_err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(sql_err)?;
        Ok((info, names, rows))
    }

    fn one(&self, info: &LayerInfo, names: &[String], row: &Row) -> io::Result<Option<Feature>> {
        let geom_idx = names.iter().position(|n| n == &info.geom_column).unwrap();
        let blob = match &row.cells[geom_idx] {
            rusqlite::types::Value::Blob(b) => b,
            rusqlite::types::Value::Null => return Ok(None),
            _ => return Err(bad("geopackage geometry column is not a blob")),
        };
        let wkb = strip_gpkg_header(blob)?;
        let geom = parse_wkb(wkb).map_err(|e| bad(format!("geopackage geometry: {e}")))?;
        let mut props = Map::new();
        for (i, name) in names.iter().enumerate() {
            if i == geom_idx {
                continue;
            }
            if let Some(v) = sql_value(&row.cells[i]) {
                props.insert(name.clone(), v);
            }
        }
        let key = info
            .pk_column
            .as_ref()
            .and_then(|pk| names.iter().position(|n| n == pk))
            .and_then(|i| sql_value(&row.cells[i]))
            .and_then(|v| match v {
                Value::Number(n) => Some(n.to_string()),
                Value::String(s) => Some(s),
                _ => None,
            })
            .unwrap_or_else(|| Feature::content_key(&geom));
        if let Some(pk) = &info.pk_column {
            props.remove(pk);
        }
        Ok(Some(Feature {
            key,
            geometry: geom,
            props,
        }))
    }
}

/// One row of the layer table, materialized.
struct Row {
    cells: Vec<rusqlite::types::Value>,
}

fn sql_err(e: rusqlite::Error) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, e.to_string())
}

fn bad(text: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, text.into())
}

/// Double-quote a SQLite identifier.
fn ident(name: &str) -> String {
    name.replace('"', "\"\"")
}

/// The single INTEGER PRIMARY KEY column, if the table has one.
fn integer_pk(conn: &Connection, table: &str) -> io::Result<Option<String>> {
    let mut stmt = conn
        .prepare(&format!("PRAGMA table_info(\"{}\")", ident(table)))
        .map_err(sql_err)?;
    let cols = stmt
        .query_map([], |r| {
            Ok((
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, i64>(5)?,
            ))
        })
        .map_err(sql_err)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(sql_err)?;
    Ok(cols
        .into_iter()
        .find(|(_, ty, pk)| *pk > 0 && ty.eq_ignore_ascii_case("integer"))
        .map(|(name, _, _)| name))
}

/// A SQLite value as a prop; NULLs and BLOBs (except the geometry) are
/// skipped.
fn sql_value(v: &rusqlite::types::Value) -> Option<Value> {
    use rusqlite::types::Value as V;
    match v {
        V::Null => None,
        V::Integer(i) => Some(Value::from(*i)),
        V::Real(f) => serde_json::Number::from_f64(*f).map(Value::Number),
        V::Text(s) => Some(Value::String(s.clone())),
        V::Blob(_) => None,
    }
}

/// Strip the GPKG binary geometry header; returns the WKB tail.
fn strip_gpkg_header(blob: &[u8]) -> io::Result<&[u8]> {
    if blob.len() < 8 || blob[0] != 0x47 || blob[1] != 0x50 {
        return Err(bad("GPKG geometry: bad magic (expected 'GP')"));
    }
    let flags = blob[3];
    let envelope_len = match (flags >> 1) & 0x07 {
        0 => 0,
        1 => 32,
        2 | 3 => 48,
        4 => 64,
        code => return Err(bad(format!("GPKG geometry: bad envelope code {code}"))),
    };
    let start = 8 + envelope_len;
    if blob.len() < start {
        return Err(bad("GPKG geometry: truncated header"));
    }
    Ok(&blob[start..])
}

impl FeatureSource for GpkgSource {
    fn schema(&mut self) -> io::Result<Schema> {
        let conn = self.connect()?;
        let info = self.layer(&conn)?;
        let stmt = conn
            .prepare(&format!("SELECT * FROM \"{}\" LIMIT 0", ident(&info.table)))
            .map_err(sql_err)?;
        let props = stmt
            .column_names()
            .into_iter()
            .filter(|n| *n != info.geom_column)
            .map(|s| s.to_string())
            .collect();
        Ok(Schema {
            props,
            srid: info.srid,
        })
    }

    fn bbox_hint(&self) -> Option<Rect> {
        None
    }

    fn read(
        &mut self,
        window: &Window,
    ) -> io::Result<Box<dyn Iterator<Item = io::Result<Feature>> + '_>> {
        let (info, names, rows) = self.load()?;
        let mut seen = 0usize;
        let mut emitted = 0usize;
        let mut out: Vec<io::Result<Feature>> = Vec::new();
        for (idx, row) in rows.iter().enumerate() {
            let feat = match self.one(&info, &names, row) {
                Ok(Some(f)) => f,
                Ok(None) => continue,
                Err(e) => {
                    out.push(Err(io::Error::new(
                        e.kind(),
                        format!("geopackage row {idx}: {e}"),
                    )));
                    continue;
                }
            };
            if !in_clip(&feat, window) {
                continue;
            }
            seen += 1;
            if seen <= window.offset {
                continue;
            }
            if let Some(limit) = window.limit {
                if emitted >= limit {
                    break;
                }
            }
            emitted += 1;
            out.push(Ok(feat));
        }
        Ok(Box::new(out.into_iter()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use geo::Geometry;

    /// A little-endian WKB point under a minimal GPKG header (no envelope).
    fn gpkg_point(x: f64, y: f64) -> Vec<u8> {
        let mut b = vec![0x47, 0x50, 0x00, 0x01]; // magic, version, LE flags
        b.extend(4326i32.to_le_bytes());
        b.push(1u8);
        b.extend(1u32.to_le_bytes());
        b.extend(x.to_le_bytes());
        b.extend(y.to_le_bytes());
        b
    }

    fn write_fixture(dir: &std::path::Path) -> PathBuf {
        let path = dir.join("cities.gpkg");
        let conn = Connection::open(&path).unwrap();
        conn.execute_batch(
            "CREATE TABLE gpkg_spatial_ref_sys (
               srs_name TEXT NOT NULL, srs_id INTEGER PRIMARY KEY,
               organization TEXT, organization_coordsys_id INTEGER,
               definition TEXT NOT NULL, description TEXT);
             INSERT INTO gpkg_spatial_ref_sys VALUES
               ('WGS 84', 4326, 'EPSG', 4326, 'GEOGCS[\"WGS 84\"]', 'none');
             CREATE TABLE gpkg_contents (
               table_name TEXT PRIMARY KEY, data_type TEXT NOT NULL,
               identifier TEXT, description TEXT,
               last_change TEXT, min_x DOUBLE, min_y DOUBLE,
               max_x DOUBLE, max_y DOUBLE, srs_id INTEGER);
             CREATE TABLE gpkg_geometry_columns (
               table_name TEXT NOT NULL, column_name TEXT NOT NULL,
               geometry_type_name TEXT NOT NULL, srs_id INTEGER NOT NULL,
               z TINYINT NOT NULL, m TINYINT NOT NULL,
               PRIMARY KEY (table_name, column_name));
             CREATE TABLE cities (
               id INTEGER PRIMARY KEY, name TEXT, pop INTEGER, geom BLOB);
             INSERT INTO gpkg_contents VALUES
               ('cities', 'features', 'cities', '', '2026-01-01', NULL, NULL, NULL, NULL, 4326);
             INSERT INTO gpkg_geometry_columns VALUES
               ('cities', 'geom', 'POINT', 4326, 0, 0);",
        )
        .unwrap();
        let mut stmt = conn
            .prepare("INSERT INTO cities (id, name, pop, geom) VALUES (?, ?, ?, ?)")
            .unwrap();
        stmt.execute(rusqlite::params![
            7,
            "one",
            5000,
            gpkg_point(-122.67, 45.52)
        ])
        .unwrap();
        stmt.execute(rusqlite::params![
            8,
            "two",
            rusqlite::types::Null,
            gpkg_point(9.0, 9.0)
        ])
        .unwrap();
        path
    }

    #[test]
    fn reads_rows_props_and_keys() {
        let dir = tempfile::tempdir().unwrap();
        let path = write_fixture(dir.path());
        let mut src = GpkgSource::new(&path, None);
        let schema = src.schema().unwrap();
        assert_eq!(schema.srid, Some(4326));
        assert!(schema.props.contains(&"name".to_string()));
        assert!(!schema.props.contains(&"geom".to_string()));

        let rows: Vec<_> = src.read(&Window::default()).unwrap().collect();
        assert_eq!(rows.len(), 2);
        let a = rows[0].as_ref().unwrap();
        assert_eq!(a.key, "7"); // integer PK
        assert_eq!(a.props["name"], "one");
        assert_eq!(a.props["pop"], Value::from(5000));
        assert!(!a.props.contains_key("id"), "PK consumed as key");
        let Geometry::Point(p) = a.geometry else {
            panic!("point expected");
        };
        assert_eq!((p.x(), p.y()), (-122.67, 45.52));
        let b = rows[1].as_ref().unwrap();
        assert!(!b.props.contains_key("pop"), "SQL NULL skipped");
    }

    #[test]
    fn window_and_layer_choice() {
        let dir = tempfile::tempdir().unwrap();
        let path = write_fixture(dir.path());
        let mut src = GpkgSource::new(&path, Some("cities".into()));
        let clip = Window::parse_bbox("-180,-90,0,90").unwrap();
        let rows: Vec<_> = src
            .read(&Window {
                bbox: Some(clip),
                offset: 0,
                limit: None,
            })
            .unwrap()
            .collect();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].as_ref().unwrap().key, "7");

        let mut missing = GpkgSource::new(&path, Some("nope".into()));
        assert!(missing.schema().is_err());
    }

    #[test]
    fn bad_geometry_is_an_error_item_not_a_panic() {
        let dir = tempfile::tempdir().unwrap();
        let path = write_fixture(dir.path());
        Connection::open(&path)
            .unwrap()
            .execute(
                "UPDATE cities SET geom = ? WHERE id = 8",
                [b"junk".as_slice()],
            )
            .unwrap();
        let mut src = GpkgSource::new(&path, None);
        let rows: Vec<_> = src.read(&Window::default()).unwrap().collect();
        assert_eq!(rows.len(), 2);
        assert!(rows[0].is_ok());
        assert!(rows[1].is_err());
    }
}
