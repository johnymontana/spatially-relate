//! The FlatGeobuf reader: `FgbReader` with the packed R-tree index for
//! bbox windows (`select_bbox`), geometries via the crate's `geo_traits`
//! integration (zero-copy, converted with `geo_traits::to_geo`), columns
//! via the `geozero` property API it re-exports.

use flatgeobuf::geozero::{self, ColumnValue, PropertyProcessor};
use flatgeobuf::{FallibleStreamingIterator, FeatureProperties, FgbReader};
use geo::Rect;
use geo_traits::to_geo::ToGeoGeometry;
use relate_geo::model::Feature;
use serde_json::{Map, Value};
use std::fs::File;
use std::io::{self, BufReader};
use std::path::PathBuf;

use crate::{FeatureSource, Schema, Window};

pub struct FlatgeobufSource {
    path: PathBuf,
}

impl FlatgeobufSource {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }

    fn open(&self) -> io::Result<FgbReader<BufReader<File>>> {
        let f = File::open(&self.path)?;
        FgbReader::open(BufReader::new(f)).map_err(fgb_err)
    }

    fn one(feature: &flatgeobuf::FgbFeature) -> io::Result<Option<Feature>> {
        let geom = match feature.geometry_trait().map_err(fgb_err)? {
            Some(g) => g,
            None => return Ok(None), // a feature without geometry is not spatial
        };
        let Some(geom) = geom.try_to_geometry() else {
            return Ok(None); // empty point
        };
        let mut collector = PropCollector(Map::new());
        feature
            .process_properties(&mut collector)
            .map_err(|e| bad(e.to_string()))?;
        let mut props = collector.0;
        let key = ["id", "key"]
            .iter()
            .find_map(|k| props.get(*k).and_then(value_key))
            .unwrap_or_else(|| Feature::content_key(&geom));
        props.remove("id");
        props.remove("key");
        Ok(Some(Feature {
            key,
            geometry: geom,
            props,
        }))
    }
}

fn fgb_err(e: flatgeobuf::Error) -> io::Error {
    match e {
        flatgeobuf::Error::IO(e) => e,
        other => bad(other.to_string()),
    }
}

fn bad(text: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, text.into())
}

fn value_key(v: &Value) -> Option<String> {
    match v {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

/// Collects a feature's properties into the serde_json prop map.
struct PropCollector(Map<String, Value>);

impl PropertyProcessor for PropCollector {
    fn property(
        &mut self,
        _idx: usize,
        name: &str,
        value: &ColumnValue,
    ) -> geozero::error::Result<bool> {
        if let Some(v) = column_value(value) {
            self.0.insert(name.to_string(), v);
        }
        Ok(false)
    }
}

fn column_value(v: &ColumnValue) -> Option<Value> {
    match v {
        ColumnValue::Byte(i) => Some(Value::from(*i)),
        ColumnValue::UByte(i) => Some(Value::from(*i)),
        ColumnValue::Bool(b) => Some(Value::Bool(*b)),
        ColumnValue::Short(i) => Some(Value::from(*i)),
        ColumnValue::UShort(i) => Some(Value::from(*i)),
        ColumnValue::Int(i) => Some(Value::from(*i)),
        ColumnValue::UInt(i) => Some(Value::from(*i)),
        ColumnValue::Long(i) => Some(Value::from(*i)),
        ColumnValue::ULong(i) => Some(Value::from(*i)),
        ColumnValue::Float(f) => serde_json::Number::from_f64(f64::from(*f)).map(Value::Number),
        ColumnValue::Double(f) => serde_json::Number::from_f64(*f).map(Value::Number),
        ColumnValue::String(s) | ColumnValue::Json(s) | ColumnValue::DateTime(s) => {
            Some(Value::String((*s).to_string()))
        }
        ColumnValue::Binary(_) => None,
    }
}

impl FeatureSource for FlatgeobufSource {
    fn schema(&mut self) -> io::Result<Schema> {
        let fgb = self.open()?;
        let header = fgb.header();
        let props = header
            .columns()
            .map(|cols| cols.iter().map(|c| c.name().to_string()).collect())
            .unwrap_or_default();
        let srid = header.crs().and_then(|c| match c.code() {
            0 => None,
            code => Some(i64::from(code)),
        });
        Ok(Schema { props, srid })
    }

    fn bbox_hint(&self) -> Option<Rect> {
        let fgb = self.open().ok()?;
        let e = fgb.header().envelope()?;
        if e.len() < 4 {
            return None;
        }
        Some(Rect::new(
            geo::Coord {
                x: e.get(0),
                y: e.get(1),
            },
            geo::Coord {
                x: e.get(2),
                y: e.get(3),
            },
        ))
    }

    fn read(
        &mut self,
        window: &Window,
    ) -> io::Result<Box<dyn Iterator<Item = io::Result<Feature>> + '_>> {
        let fgb = self.open()?;
        let mut iter = match &window.bbox {
            Some(b) => fgb
                .select_bbox(b.min().x, b.min().y, b.max().x, b.max().y)
                .map_err(fgb_err)?,
            None => fgb.select_all().map_err(fgb_err)?,
        };
        let mut seen = 0usize;
        let mut emitted = 0usize;
        let mut out: Vec<io::Result<Feature>> = Vec::new();
        let mut idx = 0usize;
        loop {
            let next = iter.next().map_err(fgb_err);
            match next {
                Ok(Some(feature)) => {
                    idx += 1;
                    match Self::one(feature) {
                        Ok(Some(f)) => {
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
                            out.push(Ok(f));
                        }
                        Ok(None) => {}
                        Err(e) => out.push(Err(io::Error::new(
                            e.kind(),
                            format!("flatgeobuf feature {}: {e}", idx - 1),
                        ))),
                    }
                }
                Ok(None) => break,
                Err(e) => {
                    out.push(Err(e));
                    break;
                }
            }
        }
        Ok(Box::new(out.into_iter()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use flatgeobuf::geozero::{FeatureProcessor, GeozeroDatasource};
    use flatgeobuf::{ColumnType, FgbWriter, GeometryType};
    use geo::Geometry;
    use std::io::BufWriter;

    /// Streams one named point through the geozero processor API;
    /// `FgbWriter::add_feature` writes one feature per call.
    struct OnePoint {
        x: f64,
        y: f64,
        name: &'static str,
        pop: i64,
    }

    impl GeozeroDatasource for OnePoint {
        fn process<P: FeatureProcessor>(&mut self, p: &mut P) -> geozero::error::Result<()> {
            p.dataset_begin(Some("cities"))?;
            p.feature_begin(0)?;
            p.properties_begin()?;
            p.property(0, "name", &ColumnValue::String(self.name))?;
            p.property(1, "pop", &ColumnValue::Long(self.pop))?;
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

    fn write_fixture(dir: &std::path::Path) -> PathBuf {
        let path = dir.join("cities.fgb");
        let mut fgb = FgbWriter::create("cities", GeometryType::Point).unwrap();
        fgb.add_column("name", ColumnType::String, |_, _| {});
        fgb.add_column("pop", ColumnType::Long, |_, _| {});
        fgb.add_feature(OnePoint {
            x: -122.67,
            y: 45.52,
            name: "one",
            pop: 5000,
        })
        .unwrap();
        fgb.add_feature(OnePoint {
            x: 9.0,
            y: 9.0,
            name: "two",
            pop: 5001,
        })
        .unwrap();
        let mut out = BufWriter::new(File::create(&path).unwrap());
        fgb.write(&mut out).unwrap();
        path
    }

    #[test]
    fn reads_points_props_and_schema() {
        let dir = tempfile::tempdir().unwrap();
        let path = write_fixture(dir.path());
        let mut src = FlatgeobufSource::new(&path);
        let schema = src.schema().unwrap();
        assert_eq!(schema.props, vec!["name".to_string(), "pop".to_string()]);

        let bbox = src.bbox_hint().expect("writer computes a header envelope");
        assert!(bbox.min().x <= -122.67 && bbox.max().x >= 9.0);

        let rows: Vec<_> = src.read(&Window::default()).unwrap().collect();
        assert_eq!(rows.len(), 2);
        // Features come back Hilbert-sorted, not in write order.
        let mut names: Vec<_> = rows
            .iter()
            .map(|r| {
                r.as_ref().unwrap().props["name"]
                    .as_str()
                    .unwrap()
                    .to_string()
            })
            .collect();
        names.sort();
        assert_eq!(names, vec!["one".to_string(), "two".to_string()]);
        let a = rows
            .iter()
            .find(|r| r.as_ref().unwrap().props["name"] == "one")
            .unwrap();
        let a = a.as_ref().unwrap();
        assert_eq!(a.props["pop"], Value::from(5000));
        assert!(matches!(a.geometry, Geometry::Point(_)));
    }

    #[test]
    fn bbox_window_uses_the_index() {
        let dir = tempfile::tempdir().unwrap();
        let path = write_fixture(dir.path());
        let mut src = FlatgeobufSource::new(&path);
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
        assert_eq!(rows[0].as_ref().unwrap().props["name"], "one");
    }

    #[test]
    fn offset_and_limit_page() {
        let dir = tempfile::tempdir().unwrap();
        let path = write_fixture(dir.path());
        let mut src = FlatgeobufSource::new(&path);
        let rows: Vec<_> = src
            .read(&Window {
                bbox: None,
                offset: 1,
                limit: Some(1),
            })
            .unwrap()
            .collect();
        assert_eq!(rows.len(), 1);
        let name = rows[0].as_ref().unwrap().props["name"].as_str().unwrap();
        assert!(name == "one" || name == "two", "unexpected feature {name}");
    }
}
