//! The GeoParquet writer for `geo-export`: a `key` column, a WKB
//! `geometry` column, then one typed column per property, with the `geo`
//! file metadata of GeoParquet 1.1.
//!
//! Like the CSV writer, the caller names the property columns up front
//! and a property that is not among them is listed by
//! [`GeoParquetWriter::finish`]. A column's type is fixed from the first
//! batch of rows: all booleans, all integers, numbers, else text. Lists
//! and objects are written as JSON text. A later value that does not fit
//! its column's type is written as null and counted, so the caller can
//! name the column: a typed file cannot hold it, and the export says so.

use arrow_array::builder::{BinaryBuilder, BooleanBuilder, Float64Builder, Int64Builder};
use arrow_array::{ArrayRef, RecordBatch, StringArray};
use arrow_schema::{DataType, Field, Schema};
use geo::{BoundingRect, Geometry};
use parquet::arrow::ArrowWriter;
use parquet::basic::{Compression, ZstdLevel};
use parquet::file::metadata::KeyValue;
use parquet::file::properties::WriterProperties;
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::io::{self, Write};
use std::sync::Arc;

use crate::wkb::to_wkb;

/// The two columns every export starts with.
pub const FIXED_COLUMNS: [&str; 2] = ["key", "geometry"];

/// Rows held before a batch is encoded; also the rows a column's type is
/// decided from.
const BATCH: usize = 8192;

/// What the coordinates of the file are.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileCrs {
    /// Longitude and latitude. GeoParquet's default (OGC:CRS84): no `crs` key.
    Wgs84,
    /// Metres in a local frame: `"crs": null`, GeoParquet's undefined CRS.
    Undefined,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Bool,
    Int,
    Float,
    Text,
}

impl Kind {
    fn data_type(self) -> DataType {
        match self {
            Self::Bool => DataType::Boolean,
            Self::Int => DataType::Int64,
            Self::Float => DataType::Float64,
            Self::Text => DataType::Utf8,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Bool => "boolean",
            Self::Int => "integer",
            Self::Float => "number",
            Self::Text => "text",
        }
    }

    /// The narrowest kind that holds every value given.
    fn of<'a>(values: impl Iterator<Item = &'a Value>) -> Self {
        let mut kind: Option<Self> = None;
        for v in values {
            let this = match v {
                Value::Null => continue,
                Value::Bool(_) => Self::Bool,
                Value::Number(n) if n.is_i64() => Self::Int,
                Value::Number(_) => Self::Float,
                _ => Self::Text,
            };
            kind = Some(match (kind, this) {
                (None, k) => k,
                (Some(a), b) if a == b => a,
                (Some(Self::Int), Self::Float) | (Some(Self::Float), Self::Int) => Self::Float,
                _ => return Self::Text,
            });
        }
        kind.unwrap_or(Self::Text)
    }
}

struct Row {
    key: Option<String>,
    wkb: Vec<u8>,
    props: Map<String, Value>,
}

/// What [`GeoParquetWriter::finish`] reports beside the writer.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Report {
    /// Property names that were offered but are not columns.
    pub dropped: Vec<String>,
    /// Values written as null because they did not fit their column:
    /// column, its type, how many.
    pub misfits: Vec<(String, &'static str, u64)>,
}

/// A GeoParquet writer fed one feature at a time.
pub struct GeoParquetWriter<W: Write + Send> {
    out: Option<W>,
    writer: Option<ArrowWriter<W>>,
    columns: Vec<String>,
    kinds: Vec<Kind>,
    schema: Option<Arc<Schema>>,
    pending: Vec<Row>,
    written: u64,
    dropped: BTreeSet<String>,
    misfits: BTreeMap<usize, u64>,
    bbox: Option<[f64; 4]>,
    geometry_types: BTreeSet<&'static str>,
    crs: FileCrs,
}

fn other(e: impl std::fmt::Display) -> io::Error {
    io::Error::other(e.to_string())
}

fn type_name(g: &Geometry<f64>) -> &'static str {
    match g {
        Geometry::Point(_) => "Point",
        Geometry::Line(_) | Geometry::LineString(_) => "LineString",
        Geometry::Polygon(_) | Geometry::Rect(_) | Geometry::Triangle(_) => "Polygon",
        Geometry::MultiPoint(_) => "MultiPoint",
        Geometry::MultiLineString(_) => "MultiLineString",
        Geometry::MultiPolygon(_) => "MultiPolygon",
        Geometry::GeometryCollection(_) => "GeometryCollection",
    }
}

impl<W: Write + Send> GeoParquetWriter<W> {
    /// Start a file with these property columns. `key` and `geometry`
    /// among them are ignored (they are already there), and so are repeats.
    pub fn new(w: W, columns: &[String], crs: FileCrs) -> Self {
        let mut cols: Vec<String> = Vec::with_capacity(columns.len());
        for c in columns {
            if !FIXED_COLUMNS.contains(&c.as_str()) && !cols.contains(c) {
                cols.push(c.clone());
            }
        }
        Self {
            out: Some(w),
            writer: None,
            columns: cols,
            kinds: Vec::new(),
            schema: None,
            pending: Vec::new(),
            written: 0,
            dropped: BTreeSet::new(),
            misfits: BTreeMap::new(),
            bbox: None,
            geometry_types: BTreeSet::new(),
            crs,
        }
    }

    /// Write one row. A `key` entry in `props` is not written twice.
    pub fn write(
        &mut self,
        key: Option<&str>,
        geometry: &Geometry<f64>,
        props: &Map<String, Value>,
    ) -> io::Result<()> {
        for name in props.keys() {
            if !FIXED_COLUMNS.contains(&name.as_str()) && !self.columns.contains(name) {
                self.dropped.insert(name.clone());
            }
        }
        if let Some(r) = geometry.bounding_rect() {
            let b = self
                .bbox
                .get_or_insert([r.min().x, r.min().y, r.max().x, r.max().y]);
            *b = [
                b[0].min(r.min().x),
                b[1].min(r.min().y),
                b[2].max(r.max().x),
                b[3].max(r.max().y),
            ];
        }
        self.geometry_types.insert(type_name(geometry));
        self.pending.push(Row {
            key: key.map(str::to_string),
            wkb: to_wkb(geometry),
            props: props.clone(),
        });
        self.written += 1;
        if self.pending.len() >= BATCH {
            self.flush_batch()?;
        }
        Ok(())
    }

    /// Rows written so far.
    pub fn written(&self) -> u64 {
        self.written
    }

    fn start(&mut self) -> io::Result<()> {
        self.kinds = self
            .columns
            .iter()
            .map(|c| Kind::of(self.pending.iter().filter_map(|r| r.props.get(c))))
            .collect();
        let mut fields = vec![
            Field::new("key", DataType::Utf8, true),
            Field::new("geometry", DataType::Binary, false),
        ];
        fields.extend(
            self.columns
                .iter()
                .zip(&self.kinds)
                .map(|(c, k)| Field::new(c, k.data_type(), true)),
        );
        let schema = Arc::new(Schema::new(fields));
        let props = WriterProperties::builder()
            .set_compression(Compression::ZSTD(ZstdLevel::default()))
            .build();
        let out = self.out.take().expect("started once");
        self.writer = Some(ArrowWriter::try_new(out, schema.clone(), Some(props)).map_err(other)?);
        self.schema = Some(schema);
        Ok(())
    }

    fn flush_batch(&mut self) -> io::Result<()> {
        if self.writer.is_none() {
            self.start()?;
        }
        let rows = std::mem::take(&mut self.pending);
        let keys: StringArray = rows.iter().map(|r| r.key.as_deref()).collect();
        let mut geometry = BinaryBuilder::new();
        for r in &rows {
            geometry.append_value(&r.wkb);
        }
        let mut arrays: Vec<ArrayRef> = vec![Arc::new(keys), Arc::new(geometry.finish())];
        for (i, (column, kind)) in self.columns.iter().zip(&self.kinds).enumerate() {
            let values = rows
                .iter()
                .map(|r| r.props.get(column).filter(|v| !v.is_null()));
            let mut misfit = 0u64;
            let array: ArrayRef = match kind {
                Kind::Bool => {
                    let mut b = BooleanBuilder::new();
                    for v in values {
                        let fit = v.and_then(Value::as_bool);
                        misfit += u64::from(v.is_some() && fit.is_none());
                        b.append_option(fit);
                    }
                    Arc::new(b.finish())
                }
                Kind::Int => {
                    let mut b = Int64Builder::new();
                    for v in values {
                        let fit = v.and_then(Value::as_i64);
                        misfit += u64::from(v.is_some() && fit.is_none());
                        b.append_option(fit);
                    }
                    Arc::new(b.finish())
                }
                Kind::Float => {
                    let mut b = Float64Builder::new();
                    for v in values {
                        let fit = v.and_then(Value::as_f64);
                        misfit += u64::from(v.is_some() && fit.is_none());
                        b.append_option(fit);
                    }
                    Arc::new(b.finish())
                }
                Kind::Text => Arc::new(
                    values
                        .map(|v| {
                            v.map(|v| match v {
                                Value::String(s) => s.clone(),
                                other => other.to_string(),
                            })
                        })
                        .collect::<StringArray>(),
                ),
            };
            if misfit > 0 {
                *self.misfits.entry(i).or_default() += misfit;
            }
            arrays.push(array);
        }
        let schema = self.schema.clone().expect("started");
        let batch = RecordBatch::try_new(schema, arrays).map_err(other)?;
        self.writer
            .as_mut()
            .expect("started")
            .write(&batch)
            .map_err(other)
    }

    /// Encode what is pending, write the `geo` metadata and hand the
    /// writer back with what could not be kept.
    pub fn finish(mut self) -> io::Result<(W, Report)> {
        self.flush_batch()?;
        let mut column = json!({
            "encoding": "WKB",
            "geometry_types": self.geometry_types.iter().collect::<Vec<_>>(),
        });
        if let Some(b) = self.bbox {
            column["bbox"] = json!(b);
        }
        if self.crs == FileCrs::Undefined {
            column["crs"] = Value::Null;
        }
        let geo = json!({
            "version": "1.1.0",
            "primary_column": "geometry",
            "columns": {"geometry": column},
        });
        let mut writer = self.writer.take().expect("flushed");
        writer.append_key_value_metadata(KeyValue::new("geo".to_string(), geo.to_string()));
        let out = writer.into_inner().map_err(other)?;
        let report = Report {
            dropped: self.dropped.into_iter().collect(),
            misfits: self
                .misfits
                .into_iter()
                .map(|(i, n)| (self.columns[i].clone(), self.kinds[i].name(), n))
                .collect(),
        };
        Ok((out, report))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geoparquet::GeoparquetSource;
    use crate::{FeatureSource, ReadOptions};
    use geo::{point, polygon};

    fn props(v: Value) -> Map<String, Value> {
        v.as_object().unwrap().clone()
    }

    /// What is written is what the reader hands back: keys, 2D geometry,
    /// typed values, and WGS 84 by default.
    #[test]
    fn a_file_reads_back_through_the_reader() {
        let columns: Vec<String> = ["name", "floors", "height", "open", "tags", "geometry"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        let mut w = GeoParquetWriter::new(Vec::new(), &columns, FileCrs::Wgs84);
        w.write(
            Some("a"),
            &point!(x: -122.68, y: 45.52).into(),
            &props(
                json!({"name": "A", "floors": 3, "height": 9.5, "open": true,
                          "tags": ["x", "y"], "extra": 1}),
            ),
        )
        .unwrap();
        w.write(
            Some("b"),
            &polygon![(x: 0.0, y: 0.0), (x: 1.0, y: 0.0), (x: 1.0, y: 1.0), (x: 0.0, y: 0.0)]
                .into(),
            &props(json!({"name": "B", "floors": 4, "height": 12, "open": null})),
        )
        .unwrap();
        assert_eq!(w.written(), 2);
        let (bytes, report) = w.finish().unwrap();
        assert_eq!(report.dropped, ["extra"]);
        assert!(report.misfits.is_empty());

        let mut source = GeoparquetSource::from_bytes("export", bytes, &ReadOptions::default());
        let schema = source.schema().unwrap();
        assert_eq!(schema.crs, Some(relate_geo::crs::Crs::Wgs84));
        let features: Vec<_> = source.features().unwrap().map(Result::unwrap).collect();
        assert_eq!(features.len(), 2);
        assert_eq!(features[0].props["key"], json!("a"));
        assert_eq!(
            features[0].geometry,
            Geometry::from(point!(x: -122.68, y: 45.52))
        );
        assert_eq!(features[0].props["floors"], json!(3));
        assert_eq!(features[0].props["height"], json!(9.5));
        assert_eq!(features[0].props["open"], json!(true));
        assert_eq!(features[0].props["tags"], json!("[\"x\",\"y\"]"));
        assert_eq!(features[1].props["height"], json!(12.0));
        assert!(features[1].props.get("open").is_none_or(Value::is_null));
        assert!(matches!(features[1].geometry, Geometry::Polygon(_)));
    }

    /// A column's type is fixed by the first batch. A later value that
    /// does not fit is null in the file and counted by column.
    #[test]
    fn a_value_that_does_not_fit_its_column_is_counted() {
        let columns = vec!["n".to_string()];
        let mut w = GeoParquetWriter::new(Vec::new(), &columns, FileCrs::Undefined);
        let here: Geometry<f64> = point!(x: 1.0, y: 2.0).into();
        for i in 0..BATCH as i64 {
            w.write(None, &here, &props(json!({"n": i}))).unwrap();
        }
        w.write(None, &here, &props(json!({"n": "seven"}))).unwrap();
        w.write(None, &here, &props(json!({"n": 1.5}))).unwrap();
        let (bytes, report) = w.finish().unwrap();
        assert_eq!(report.misfits, [("n".to_string(), "integer", 2)]);
        // An undefined CRS is refused by the reader until one is named.
        let text = String::from_utf8_lossy(&bytes);
        assert!(text.contains(r#""crs":null"#));
    }

    #[test]
    fn mixed_first_batches_choose_the_widest_type() {
        let v = |values: Value| Kind::of(values.as_array().unwrap().iter());
        assert_eq!(v(json!([1, 2, null])), Kind::Int);
        assert_eq!(v(json!([1, 2.5])), Kind::Float);
        assert_eq!(v(json!([true, false])), Kind::Bool);
        assert_eq!(v(json!([1, "a"])), Kind::Text);
        assert_eq!(v(json!([[1], {"a": 1}])), Kind::Text);
        assert_eq!(v(json!([null])), Kind::Text);
    }
}
