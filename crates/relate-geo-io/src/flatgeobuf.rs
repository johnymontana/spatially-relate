//! The FlatGeobuf reader: `FgbReader`, one feature at a time. With a clip
//! hint and a packed R-tree index in the file, only the features the
//! index returns are read (`select_bbox`); without an index the whole
//! file streams and the caller's exact clip does the work. Geometries
//! convert through the crate's `geo_traits` integration, columns through
//! the `geozero` property API it re-exports. The CRS comes from the
//! header. FlatGeobuf has no feature id, so there is no native key.

use flatgeobuf::geozero::{self, ColumnValue, PropertyProcessor};
use flatgeobuf::{FallibleStreamingIterator, FeatureProperties, FgbReader};
use geo::Rect;
use geo_traits::to_geo::ToGeoGeometry;
use relate_geo::crs::Crs;
use relate_geo::model::Feature;
use serde_json::{Map, Value};
use std::io;

use crate::{
    bad_record, fatal, Column, ColumnType, FeatureIter, FeatureSource, Input, ReadOptions,
    ReadSeek, ReadStats, Schema,
};

pub struct FlatgeobufSource {
    input: Input,
    opts: ReadOptions,
    stats: ReadStats,
}

impl FlatgeobufSource {
    pub fn new(path: impl Into<std::path::PathBuf>, opts: &ReadOptions) -> Self {
        Self {
            input: Input::Path(path.into()),
            opts: opts.clone(),
            stats: ReadStats::default(),
        }
    }

    /// A FlatGeobuf file held in memory (see [`crate::open_bytes`]).
    pub fn from_bytes(bytes: Vec<u8>, opts: &ReadOptions) -> Self {
        Self {
            input: Input::Bytes(bytes.into()),
            opts: opts.clone(),
            stats: ReadStats::default(),
        }
    }

    fn open(&self) -> io::Result<FgbReader<Box<dyn ReadSeek>>> {
        FgbReader::open(self.input.cursor()?).map_err(fgb_err)
    }
}

/// One feature; `Ok(None)` when it has no geometry.
fn one(feature: &flatgeobuf::FgbFeature, opts: &ReadOptions) -> Result<Option<Feature>, String> {
    let geom = match feature.geometry_trait().map_err(|e| e.to_string())? {
        Some(g) => g,
        None => return Ok(None),
    };
    let Some(geometry) = geom.try_to_geometry() else {
        return Ok(None); // an empty point
    };
    let mut collector = PropCollector {
        props: Map::new(),
        opts,
    };
    feature
        .process_properties(&mut collector)
        .map_err(|e| e.to_string())?;
    Ok(Some(Feature {
        key: String::new(),
        geometry,
        props: collector.props,
    }))
}

fn fgb_err(e: flatgeobuf::Error) -> io::Error {
    fatal(format!("FlatGeobuf: {e}"))
}

/// Collects a feature's properties into the serde_json prop map.
struct PropCollector<'a> {
    props: Map<String, Value>,
    opts: &'a ReadOptions,
}

impl PropertyProcessor for PropCollector<'_> {
    fn property(
        &mut self,
        _idx: usize,
        name: &str,
        value: &ColumnValue,
    ) -> geozero::error::Result<bool> {
        if self.opts.wants(name) {
            if let Some(v) = column_value(value) {
                self.props.insert(name.to_string(), v);
            }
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
        ColumnValue::String(s) | ColumnValue::DateTime(s) => Some(Value::String((*s).to_string())),
        // A JSON column is a nested value: hand it over as one.
        ColumnValue::Json(s) => {
            Some(serde_json::from_str(s).unwrap_or_else(|_| Value::String((*s).to_string())))
        }
        ColumnValue::Binary(_) => None,
    }
}

fn column_type(t: flatgeobuf::ColumnType) -> Option<ColumnType> {
    use flatgeobuf::ColumnType as T;
    Some(match t {
        T::Bool => ColumnType::Bool,
        T::Byte | T::UByte | T::Short | T::UShort | T::Int | T::UInt | T::Long | T::ULong => {
            ColumnType::Int
        }
        T::Float | T::Double => ColumnType::Float,
        T::String | T::DateTime => ColumnType::String,
        T::Json => ColumnType::Nested,
        _ => return None,
    })
}

/// The header's CRS: none declared is `None`; an EPSG code (or a WKT the
/// kernel can read) is that CRS; anything else is an error.
fn header_crs(header: &flatgeobuf::Header) -> io::Result<Option<Crs>> {
    let Some(crs) = header.crs() else {
        return Ok(None);
    };
    let org = crs.org().unwrap_or("");
    if crs.code() > 0 && (org.is_empty() || org.eq_ignore_ascii_case("EPSG")) {
        return Ok(Some(Crs::from_epsg(Some(i64::from(crs.code())))));
    }
    if org.eq_ignore_ascii_case("OGC") && crs.code_string().is_some_and(|c| c.contains("CRS84")) {
        return Ok(Some(Crs::Wgs84));
    }
    if let Some(wkt) = crs.wkt().filter(|w| !w.trim().is_empty()) {
        if let Ok(c) = relate_geo::crs::crs_from_prj(wkt) {
            return Ok(Some(c));
        }
    }
    if crs.code() == 0 && org.is_empty() && crs.wkt().is_none() && crs.name().is_none() {
        return Ok(None); // an empty CRS table declares nothing
    }
    Err(io::Error::new(
        io::ErrorKind::InvalidData,
        format!(
            "the FlatGeobuf header declares a coordinate system this reader does not recognise \
             ({}); pass --srid <EPSG code>",
            crs.name()
                .map(str::to_string)
                .unwrap_or_else(|| format!("{org}:{}", crs.code()))
        ),
    ))
}

impl FeatureSource for FlatgeobufSource {
    fn schema(&mut self) -> io::Result<Schema> {
        let fgb = self.open()?;
        let header = fgb.header();
        let columns = header
            .columns()
            .map(|cols| {
                cols.iter()
                    .map(|c| Column {
                        name: c.name().to_string(),
                        ty: column_type(c.type_()),
                    })
                    .collect()
            })
            .unwrap_or_default();
        let crs = match &self.opts.assume_crs {
            Some(c) => Some(c.clone()),
            None => header_crs(&header)?,
        };
        let extent = header.envelope().and_then(|e| {
            (e.len() >= 4 && e.iter().take(4).all(|v| v.is_finite())).then(|| {
                Rect::new(
                    geo::Coord {
                        x: e.get(0),
                        y: e.get(1),
                    },
                    geo::Coord {
                        x: e.get(2),
                        y: e.get(3),
                    },
                )
            })
        });
        Ok(Schema {
            format: "FlatGeobuf",
            columns,
            crs,
            feature_count: (header.features_count() > 0).then(|| header.features_count()),
            extent,
            ..Schema::default()
        })
    }

    fn set_clip(&mut self, clip: Option<Rect<f64>>) {
        self.opts.clip = clip;
    }

    fn set_columns(&mut self, columns: Option<Vec<String>>) {
        self.opts.columns = columns;
    }

    fn features(&mut self) -> io::Result<FeatureIter<'_>> {
        let fgb = self.open()?;
        let header = fgb.header();
        let (total, indexed) = (
            header.features_count(),
            header.index_node_size() > 0 && header.features_count() > 0,
        );
        self.stats = ReadStats {
            files: 1,
            ..ReadStats::default()
        };
        let mut iter = match (&self.opts.clip, indexed) {
            (Some(b), true) => {
                let iter = fgb
                    .select_bbox(b.min().x, b.min().y, b.max().x, b.max().y)
                    .map_err(fgb_err)?;
                // The index answered for every feature it did not return.
                if let Some(selected) = iter.features_count() {
                    self.stats.rows_clipped = total.saturating_sub(selected as u64);
                }
                iter
            }
            _ => fgb.select_all().map_err(fgb_err)?,
        };
        let opts = &self.opts;
        let stats = &mut self.stats;
        let mut done = false;
        Ok(Box::new(std::iter::from_fn(move || loop {
            if done {
                return None;
            }
            let feature = match iter.next() {
                Ok(Some(f)) => f,
                Ok(None) => {
                    done = true;
                    return None;
                }
                Err(e) => {
                    done = true;
                    return Some(Err(fgb_err(e)));
                }
            };
            stats.rows_scanned += 1;
            match one(feature, opts) {
                Ok(Some(f)) => return Some(Ok(f)),
                Ok(None) => stats.rows_without_geometry += 1,
                Err(e) => {
                    return Some(Err(bad_record(format!(
                        "FlatGeobuf feature {}: {e}",
                        stats.rows_scanned
                    ))))
                }
            }
        })))
    }

    fn stats(&self) -> ReadStats {
        self.stats.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use flatgeobuf::geozero::{FeatureProcessor, GeozeroDatasource};
    use flatgeobuf::{ColumnType as FgbColumn, FgbCrs, FgbWriter, FgbWriterOptions, GeometryType};
    use geo::Geometry;
    use std::fs::File;
    use std::io::BufWriter;
    use std::path::PathBuf;

    /// Streams one named point through the geozero processor API;
    /// `FgbWriter::add_feature` writes one feature per call.
    struct OnePoint {
        x: f64,
        y: f64,
        name: String,
        pop: i64,
    }

    impl GeozeroDatasource for OnePoint {
        fn process<P: FeatureProcessor>(&mut self, p: &mut P) -> geozero::error::Result<()> {
            p.dataset_begin(Some("cities"))?;
            p.feature_begin(0)?;
            p.properties_begin()?;
            p.property(0, "name", &ColumnValue::String(&self.name))?;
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

    fn write(dir: &std::path::Path, points: &[(f64, f64)], options: FgbWriterOptions) -> PathBuf {
        let path = dir.join("cities.fgb");
        let mut fgb =
            FgbWriter::create_with_options("cities", GeometryType::Point, options).unwrap();
        fgb.add_column("name", FgbColumn::String, |_, _| {});
        fgb.add_column("pop", FgbColumn::Long, |_, _| {});
        for (i, (x, y)) in points.iter().enumerate() {
            fgb.add_feature(OnePoint {
                x: *x,
                y: *y,
                name: format!("p{i}"),
                pop: 5000 + i as i64,
            })
            .unwrap();
        }
        let mut out = BufWriter::new(File::create(&path).unwrap());
        fgb.write(&mut out).unwrap();
        path
    }

    fn write_fixture(dir: &std::path::Path) -> PathBuf {
        write(
            dir,
            &[(-122.67, 45.52), (9.0, 9.0)],
            FgbWriterOptions::default(),
        )
    }

    #[test]
    fn reads_points_props_and_schema() {
        let dir = tempfile::tempdir().unwrap();
        let path = write_fixture(dir.path());
        let mut src = FlatgeobufSource::new(&path, &ReadOptions::default());
        let schema = src.schema().unwrap();
        assert_eq!(schema.column_names(), ["name", "pop"]);
        assert_eq!(schema.columns[1].ty, Some(ColumnType::Int));
        assert_eq!(schema.feature_count, Some(2));
        let bbox = schema
            .extent
            .expect("the writer computes a header envelope");
        assert!(bbox.min().x <= -122.67 && bbox.max().x >= 9.0);

        let rows: Vec<_> = src.features().unwrap().collect();
        assert_eq!(rows.len(), 2);
        // Features come back Hilbert-sorted, not in write order.
        let a = rows
            .iter()
            .map(|r| r.as_ref().unwrap())
            .find(|f| f.props["name"] == "p0")
            .unwrap();
        assert_eq!(a.key, "", "FlatGeobuf has no feature id");
        assert_eq!(a.props["pop"], Value::from(5000));
        assert!(matches!(a.geometry, Geometry::Point(_)));
    }

    #[test]
    fn the_header_crs_is_read_or_left_undeclared() {
        let dir = tempfile::tempdir().unwrap();
        let path = write_fixture(dir.path());
        assert_eq!(
            FlatgeobufSource::new(&path, &ReadOptions::default())
                .schema()
                .unwrap()
                .crs,
            None,
            "no CRS in the header: undeclared"
        );
        let with = |crs: FgbCrs<'static>| {
            let d = tempfile::tempdir().unwrap();
            let p = write(
                d.path(),
                &[(1.0, 2.0)],
                FgbWriterOptions {
                    crs,
                    ..Default::default()
                },
            );
            FlatgeobufSource::new(&p, &ReadOptions::default()).schema()
        };
        assert_eq!(
            with(FgbCrs {
                code: 32610,
                ..Default::default()
            })
            .unwrap()
            .crs,
            Some(Crs::Epsg(32610))
        );
        assert_eq!(
            with(FgbCrs {
                org: Some("EPSG"),
                code: 4326,
                ..Default::default()
            })
            .unwrap()
            .crs,
            Some(Crs::Wgs84)
        );
        let err = with(FgbCrs {
            org: Some("ACME"),
            code: 7,
            name: Some("Site grid"),
            ..Default::default()
        })
        .unwrap_err();
        assert!(err.to_string().contains("--srid"), "{err}");
    }

    #[test]
    fn the_clip_hint_uses_the_index_and_the_stream_is_lazy() {
        let dir = tempfile::tempdir().unwrap();
        let points: Vec<(f64, f64)> = (0..3000).map(|i| (f64::from(i) * 0.01, 1.0)).collect();
        let path = write(dir.path(), &points, FgbWriterOptions::default());
        let mut src = FlatgeobufSource::new(&path, &ReadOptions::default());
        {
            let mut it = src.features().unwrap();
            assert!(it.next().unwrap().is_ok());
        }
        assert_eq!(src.stats().rows_scanned, 1, "nothing was read ahead");
        assert_eq!(src.features().unwrap().count(), 3000);

        src.set_clip(Some(Rect::new(
            geo::Coord { x: -1.0, y: 0.0 },
            geo::Coord { x: 0.995, y: 2.0 },
        )));
        let hits = src.features().unwrap().count();
        assert_eq!(hits, 100);
        let stats = src.stats();
        assert_eq!(stats.rows_scanned, 100, "only the indexed hits were read");
        assert_eq!(stats.rows_clipped, 2900);
    }

    #[test]
    fn without_an_index_the_clip_hint_is_ignored() {
        let dir = tempfile::tempdir().unwrap();
        let path = write(
            dir.path(),
            &[(-122.67, 45.52), (9.0, 9.0)],
            FgbWriterOptions {
                write_index: false,
                ..Default::default()
            },
        );
        let opts = ReadOptions {
            clip: Some(Rect::new(
                geo::Coord {
                    x: -180.0,
                    y: -90.0,
                },
                geo::Coord { x: 0.0, y: 90.0 },
            )),
            columns: Some(vec!["pop".into()]),
            ..Default::default()
        };
        let mut src = FlatgeobufSource::new(&path, &opts);
        let rows: Vec<_> = src.features().unwrap().collect();
        // A hint may be ignored: both rows arrive, the caller clips.
        assert_eq!(rows.len(), 2);
        let f = rows[0].as_ref().unwrap();
        assert!(!f.props.contains_key("name"), "the projection hint applies");
        assert!(f.props.contains_key("pop"));
    }
}
