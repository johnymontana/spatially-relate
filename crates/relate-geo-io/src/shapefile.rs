//! The Shapefile reader: `.shp` + `.dbf` (+ optional `.prj`) via the
//! `shapefile` crate. Shapes map to `geo::Geometry` (a lone part collapses
//! to the single-part geometry; multiple outer rings become a
//! `MultiPolygon`), DBF attributes become props with their native types,
//! and the merge key is a chosen DBF field or the record index.

use geo::{Geometry, Rect};
use relate_geo::model::Feature;
use serde_json::{Map, Value};
use shapefile::dbase::{FieldValue, Record};
use shapefile::{Reader, Shape};
use std::io;
use std::path::PathBuf;

use crate::{in_clip, FeatureSource, Schema, Window};

pub struct ShapefileSource {
    path: PathBuf,
    /// The DBF field to use as the merge key (`--key`); falls back to the
    /// record index as a string.
    key_field: Option<String>,
}

impl ShapefileSource {
    pub fn new(path: impl Into<PathBuf>, key_field: Option<String>) -> Self {
        Self {
            path: path.into(),
            key_field,
        }
    }

    fn records(&mut self) -> io::Result<Vec<(Shape, Record)>> {
        let mut reader = Reader::from_path(&self.path).map_err(shape_err)?;
        reader.read().map_err(shape_err)
    }

    /// The `.prj` sidecar's EPSG code, when one can be guessed.
    fn prj_srid(&self) -> Option<i64> {
        let text = std::fs::read_to_string(self.path.with_extension("prj")).ok()?;
        relate_geo::crs::epsg_from_prj(&text).ok()
    }

    fn one(&self, idx: usize, shape: Shape, record: Record) -> io::Result<Option<Feature>> {
        if matches!(shape, Shape::NullShape) {
            return Ok(None); // a shape without geometry is not spatial
        }
        let geom = Geometry::try_from(shape)
            .map(collapse_multi)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e.to_string()))?;
        let mut props = Map::new();
        for (name, value) in record {
            if let Some(v) = field_value(&value) {
                props.insert(name, v);
            }
        }
        let key = self
            .key_field
            .as_ref()
            .and_then(|k| props.get(k).and_then(value_key))
            .unwrap_or_else(|| idx.to_string());
        if self.key_field.is_some() {
            if let Some(k) = &self.key_field {
                props.remove(k);
            }
        }
        Ok(Some(Feature {
            key,
            geometry: geom,
            props,
        }))
    }
}

fn shape_err(e: shapefile::Error) -> io::Error {
    match e {
        shapefile::Error::IoError(e) => e,
        other => io::Error::new(io::ErrorKind::InvalidData, other.to_string()),
    }
}

/// A single-part multi is stored as the plain geometry (a one-ring
/// polygon is a `Polygon`, not a `MultiPolygon` of one).
fn collapse_multi(g: Geometry<f64>) -> Geometry<f64> {
    match g {
        Geometry::MultiPoint(mut mp) if mp.0.len() == 1 => Geometry::Point(mp.0.remove(0)),
        Geometry::MultiLineString(mut mls) if mls.0.len() == 1 => {
            Geometry::LineString(mls.0.remove(0))
        }
        Geometry::MultiPolygon(mut mp) if mp.0.len() == 1 => Geometry::Polygon(mp.0.remove(0)),
        other => other,
    }
}

/// DBF values keep their types; nulls are skipped (no prop at all).
fn field_value(v: &FieldValue) -> Option<Value> {
    match v {
        FieldValue::Character(s) => s.clone().map(Value::String),
        FieldValue::Numeric(n) => n.map(Value::from),
        FieldValue::Logical(b) => b.map(Value::Bool),
        FieldValue::Float(f) => f.map(|f| Value::from(f64::from(f))),
        FieldValue::Integer(i) => Some(Value::from(*i)),
        FieldValue::Currency(f) => Some(Value::from(*f)),
        FieldValue::Double(f) => Some(Value::from(*f)),
        FieldValue::Memo(s) => Some(Value::String(s.clone())),
        // dbase formats these via FieldValue's Display impl.
        FieldValue::Date(Some(_)) | FieldValue::DateTime(_) => Some(Value::String(v.to_string())),
        FieldValue::Date(None) => None,
    }
}

fn value_key(v: &Value) -> Option<String> {
    match v {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

impl FeatureSource for ShapefileSource {
    fn schema(&mut self) -> io::Result<Schema> {
        let mut props = Vec::new();
        for (_, record) in self.records()? {
            for (name, _) in record {
                if !props.contains(&name) {
                    props.push(name);
                }
            }
        }
        Ok(Schema {
            props,
            srid: self.prj_srid(),
        })
    }

    fn bbox_hint(&self) -> Option<Rect> {
        None
    }

    fn read(
        &mut self,
        window: &Window,
    ) -> io::Result<Box<dyn Iterator<Item = io::Result<Feature>> + '_>> {
        let mut seen = 0usize;
        let mut emitted = 0usize;
        let mut out: Vec<io::Result<Feature>> = Vec::new();
        for (idx, row) in self.records()?.into_iter().enumerate() {
            let feat = match self.one(idx, row.0, row.1) {
                Ok(Some(f)) => f,
                Ok(None) => continue,
                Err(e) => {
                    out.push(Err(io::Error::new(
                        e.kind(),
                        format!("shapefile record {idx}: {e}"),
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
    use shapefile::dbase::{FieldValue, Record, TableWriterBuilder};
    use std::io::Write;

    fn tmp_dir() -> tempfile::TempDir {
        tempfile::tempdir().unwrap()
    }

    /// A two-record point shapefile with `name` and `pop` DBF fields.
    fn write_fixture(dir: &std::path::Path) -> PathBuf {
        let path = dir.join("cities.shp");
        let table = TableWriterBuilder::new()
            .add_character_field("name".try_into().unwrap(), 32)
            .add_numeric_field("pop".try_into().unwrap(), 12, 0);
        let mut writer = shapefile::Writer::from_path(&path, table).unwrap();
        let mut rec1 = Record::default();
        rec1.insert("name".into(), FieldValue::Character(Some("one".into())));
        rec1.insert("pop".into(), FieldValue::Numeric(Some(5000.0)));
        writer
            .write_shape_and_record(&shapefile::Point::new(-122.67, 45.52), &rec1)
            .unwrap();
        let mut rec2 = Record::default();
        rec2.insert("name".into(), FieldValue::Character(Some("two".into())));
        rec2.insert("pop".into(), FieldValue::Numeric(None));
        writer
            .write_shape_and_record(&shapefile::Point::new(9.0, 9.0), &rec2)
            .unwrap();
        std::fs::File::create(dir.join("cities.prj"))
            .unwrap()
            .write_all(br#"GEOGCS["GCS_WGS_1984",DATUM["D_WGS_1984"]]"#)
            .unwrap();
        path
    }

    #[test]
    fn reads_points_and_props() {
        let dir = tmp_dir();
        let path = write_fixture(dir.path());
        let mut src = ShapefileSource::new(&path, None);
        let schema = src.schema().unwrap();
        assert_eq!(schema.srid, Some(4326));
        assert!(schema.props.contains(&"name".to_string()));

        let rows: Vec<_> = src.read(&Window::default()).unwrap().collect();
        assert_eq!(rows.len(), 2);
        let a = rows[0].as_ref().unwrap();
        assert_eq!(a.key, "0"); // record index
        assert_eq!(a.props["name"], "one");
        assert_eq!(a.props["pop"], Value::from(5000.0));
        assert!(matches!(a.geometry, Geometry::Point(_)));
        let b = rows[1].as_ref().unwrap();
        assert!(!b.props.contains_key("pop"), "null dbf value skipped");
    }

    #[test]
    fn key_field_and_window() {
        let dir = tmp_dir();
        let path = write_fixture(dir.path());
        let mut src = ShapefileSource::new(&path, Some("name".into()));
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
        let a = rows[0].as_ref().unwrap();
        assert_eq!(a.key, "one");
        assert!(!a.props.contains_key("name"), "key field is consumed");
    }

    #[test]
    fn polygon_outer_and_inner_rings() {
        let dir = tmp_dir();
        let path = dir.path().join("poly.shp");
        let table = TableWriterBuilder::new();
        let mut writer = shapefile::Writer::from_path(&path, table).unwrap();
        let outer = vec![
            shapefile::Point::new(0.0, 0.0),
            shapefile::Point::new(4.0, 0.0),
            shapefile::Point::new(4.0, 4.0),
            shapefile::Point::new(0.0, 4.0),
        ];
        let hole = vec![
            shapefile::Point::new(1.0, 1.0),
            shapefile::Point::new(2.0, 1.0),
            shapefile::Point::new(2.0, 2.0),
        ];
        let polygon = shapefile::Polygon::with_rings(vec![
            shapefile::PolygonRing::Outer(outer),
            shapefile::PolygonRing::Inner(hole),
        ]);
        writer
            .write_shape_and_record(&polygon, &Record::default())
            .unwrap();
        drop(writer);

        let mut src = ShapefileSource::new(&path, None);
        let rows: Vec<_> = src.read(&Window::default()).unwrap().collect();
        assert_eq!(rows.len(), 1);
        let Geometry::Polygon(p) = &rows[0].as_ref().unwrap().geometry else {
            panic!("single outer ring must collapse to Polygon");
        };
        assert_eq!(p.interiors().len(), 1);
    }
}
