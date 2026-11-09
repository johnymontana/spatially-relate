//! The GeoParquet reader: local files only, via the parquet arrow
//! reader. The geometry column comes from the file's `geo` key-value
//! metadata (encoding `WKB`, decoded with the crate's `wkb` module), with
//! a `geometry`/`geom` column fallback. A declared `covering.bbox` struct
//! answers window clips without decoding the geometry. Primitive columns
//! become props; an `id`/`key` column becomes the merge key.

use arrow_array::cast::AsArray;
use arrow_array::{Array, RecordBatch, StructArray};
use arrow_schema::DataType;
use geo::Rect;
use parquet::arrow::arrow_reader::ParquetRecordBatchReaderBuilder;
use relate_geo::model::Feature;
use serde_json::{Map, Value};
use std::fs::File;
use std::io;
use std::path::PathBuf;

use crate::wkb::parse_wkb;
use crate::{in_clip, FeatureSource, Schema, Window};

pub struct GeoparquetSource {
    path: PathBuf,
}

/// The `geo` metadata, reduced to what the reader needs.
struct GeoMeta {
    geom_column: String,
    srid: Option<i64>,
    /// `(struct column, xmin field, ymin field, xmax field, ymax field)`
    covering: Option<(String, String, String, String, String)>,
}

impl GeoparquetSource {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }

    fn check_local(&self) -> io::Result<()> {
        let s = self.path.to_string_lossy();
        for scheme in ["http://", "https://", "s3://", "gs://"] {
            if s.starts_with(scheme) {
                return Err(io::Error::new(
                    io::ErrorKind::Unsupported,
                    format!("remote GeoParquet sources are not supported yet: {s}"),
                ));
            }
        }
        Ok(())
    }

    fn builder(&self) -> io::Result<ParquetRecordBatchReaderBuilder<File>> {
        self.check_local()?;
        let f = File::open(&self.path)?;
        ParquetRecordBatchReaderBuilder::try_new(f).map_err(parquet_err)
    }

    fn geo_meta(&self, builder: &ParquetRecordBatchReaderBuilder<File>) -> io::Result<GeoMeta> {
        let kv = builder.metadata().file_metadata().key_value_metadata();
        let geo_json = kv.and_then(|kvs| {
            kvs.iter()
                .find(|kv| kv.key == "geo")
                .and_then(|kv| kv.value.clone())
        });
        let schema = builder.schema().clone();
        if let Some(text) = geo_json {
            let parsed: Value = serde_json::from_str(&text)
                .map_err(|e| bad(format!("geoparquet 'geo' metadata: {e}")))?;
            let primary = parsed["primary_column"].as_str().map(|s| s.to_string());
            let columns = &parsed["columns"];
            let geom_column = primary
                .filter(|p| schema.column_with_name(p).is_some())
                .or_else(|| {
                    columns.as_object().and_then(|c| {
                        c.iter()
                            .find(|(_, v)| v["encoding"].as_str() == Some("WKB"))
                            .map(|(k, _)| k.clone())
                    })
                })
                .ok_or_else(|| bad("geoparquet 'geo' metadata names no WKB column"))?;
            let col_meta = &columns[&geom_column];
            let srid = crs_code(&col_meta["crs"]);
            let covering = parse_covering(&col_meta["covering"]["bbox"]);
            return Ok(GeoMeta {
                geom_column,
                srid,
                covering,
            });
        }
        // No `geo` key: fall back to a `geometry`/`geom` Binary column.
        let geom_column = ["geometry", "geom"]
            .iter()
            .find(|name| {
                schema.column_with_name(name).is_some_and(|(_, f)| {
                    matches!(f.data_type(), DataType::Binary | DataType::LargeBinary)
                })
            })
            .map(|s| s.to_string())
            .ok_or_else(|| {
                bad("geoparquet: no 'geo' metadata and no geometry/geom binary column")
            })?;
        Ok(GeoMeta {
            geom_column,
            srid: Some(4326),
            covering: None,
        })
    }

    fn one(&self, batch: &RecordBatch, row: usize, geom_idx: usize) -> io::Result<Option<Feature>> {
        let geom_col = batch.column(geom_idx);
        if geom_col.is_null(row) {
            return Ok(None);
        }
        let bytes = binary_at(geom_col.as_ref(), row)
            .ok_or_else(|| bad("geoparquet geometry column is not binary"))?;
        let geom = parse_wkb(bytes).map_err(|e| bad(format!("geoparquet WKB: {e}")))?;
        let mut props = Map::new();
        for (i, field) in batch.schema().fields().iter().enumerate() {
            if i == geom_idx {
                continue;
            }
            if let Some(v) = cell(batch.column(i).as_ref(), field.data_type(), row) {
                props.insert(field.name().clone(), v);
            }
        }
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

fn parquet_err(e: parquet::errors::ParquetError) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, e.to_string())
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

/// An EPSG code from the PROJJSON `crs` member; absent/null means the
/// GeoParquet default (WGS 84 lon/lat).
fn crs_code(crs: &Value) -> Option<i64> {
    match crs {
        Value::Null => Some(4326),
        Value::Object(_) => crs["id"]["code"].as_i64(),
        _ => None,
    }
}

/// `covering.bbox` is a map of `xmin`/`ymin`/`xmax`/`ymax` to
/// `[column, field]` paths.
fn parse_covering(bbox: &Value) -> Option<(String, String, String, String, String)> {
    let path = |key: &str| -> Option<(String, String)> {
        let arr = bbox[key].as_array()?;
        Some((
            arr.first()?.as_str()?.to_string(),
            arr.get(1)?.as_str()?.to_string(),
        ))
    };
    let (col, xmin) = path("xmin")?;
    let (_, ymin) = path("ymin")?;
    let (_, xmax) = path("xmax")?;
    let (_, ymax) = path("ymax")?;
    Some((col, xmin, ymin, xmax, ymax))
}

fn binary_at(col: &dyn Array, row: usize) -> Option<&[u8]> {
    if let Some(a) = col.as_binary_opt::<i32>() {
        return Some(a.value(row));
    }
    if let Some(a) = col.as_binary_opt::<i64>() {
        return Some(a.value(row));
    }
    None
}

/// A primitive column cell as a prop value; complex/nested/null → None.
fn cell(col: &dyn Array, ty: &DataType, row: usize) -> Option<Value> {
    if col.is_null(row) {
        return None;
    }
    match ty {
        DataType::Utf8 => Some(Value::from(col.as_string::<i32>().value(row))),
        DataType::LargeUtf8 => Some(Value::from(col.as_string::<i64>().value(row))),
        DataType::Int32 => Some(Value::from(
            col.as_primitive::<arrow_array::types::Int32Type>()
                .value(row),
        )),
        DataType::Int64 => Some(Value::from(
            col.as_primitive::<arrow_array::types::Int64Type>()
                .value(row),
        )),
        DataType::UInt32 => Some(Value::from(
            col.as_primitive::<arrow_array::types::UInt32Type>()
                .value(row),
        )),
        DataType::UInt64 => Some(Value::from(
            col.as_primitive::<arrow_array::types::UInt64Type>()
                .value(row),
        )),
        DataType::Float32 => serde_json::Number::from_f64(f64::from(
            col.as_primitive::<arrow_array::types::Float32Type>()
                .value(row),
        ))
        .map(Value::Number),
        DataType::Float64 => serde_json::Number::from_f64(
            col.as_primitive::<arrow_array::types::Float64Type>()
                .value(row),
        )
        .map(Value::Number),
        DataType::Boolean => Some(Value::Bool(col.as_boolean().value(row))),
        _ => None,
    }
}

/// A covering-bbox row as a rect, when the struct column is present.
fn covering_rect(
    batch: &RecordBatch,
    covering: &(String, String, String, String, String),
    row: usize,
) -> Option<Rect<f64>> {
    let (col_name, xmin, ymin, xmax, ymax) = covering;
    let (col_idx, _) = batch.schema().column_with_name(col_name)?;
    let s = batch
        .column(col_idx)
        .as_any()
        .downcast_ref::<StructArray>()?;
    if s.is_null(row) {
        return None;
    }
    let f = |name: &str| -> Option<f64> {
        let child = s.column_by_name(name)?;
        let v = child.as_primitive::<arrow_array::types::Float64Type>();
        if v.is_null(row) {
            None
        } else {
            Some(v.value(row))
        }
    };
    Some(Rect::new(
        geo::Coord {
            x: f(xmin)?,
            y: f(ymin)?,
        },
        geo::Coord {
            x: f(xmax)?,
            y: f(ymax)?,
        },
    ))
}

impl FeatureSource for GeoparquetSource {
    fn schema(&mut self) -> io::Result<Schema> {
        let builder = self.builder()?;
        let meta = self.geo_meta(&builder)?;
        let props = builder
            .schema()
            .fields()
            .iter()
            .filter(|f| f.name() != &meta.geom_column)
            .map(|f| f.name().clone())
            .collect();
        Ok(Schema {
            props,
            srid: meta.srid,
        })
    }

    fn bbox_hint(&self) -> Option<Rect> {
        None
    }

    fn read(
        &mut self,
        window: &Window,
    ) -> io::Result<Box<dyn Iterator<Item = io::Result<Feature>> + '_>> {
        let builder = self.builder()?;
        let meta = self.geo_meta(&builder)?;
        let (geom_idx, _) = builder
            .schema()
            .column_with_name(&meta.geom_column)
            .ok_or_else(|| bad(format!("geoparquet: no '{}' column", meta.geom_column)))?;
        let reader = builder.build().map_err(parquet_err)?;
        let mut seen = 0usize;
        let mut emitted = 0usize;
        let mut out: Vec<io::Result<Feature>> = Vec::new();
        'batches: for batch in reader {
            let batch = match batch {
                Ok(b) => b,
                Err(e) => {
                    out.push(Err(parquet_err(e.into())));
                    break;
                }
            };
            for row in 0..batch.num_rows() {
                // A covering bbox can reject the row without decoding WKB.
                let mut covering_decided = false;
                if let (Some(clip), Some(cov)) = (&window.bbox, &meta.covering) {
                    if let Some(r) = covering_rect(&batch, cov, row) {
                        covering_decided = true;
                        if r.max().x < clip.min().x
                            || r.min().x > clip.max().x
                            || r.max().y < clip.min().y
                            || r.min().y > clip.max().y
                        {
                            continue;
                        }
                    }
                }
                let feat = match self.one(&batch, row, geom_idx) {
                    Ok(Some(f)) => f,
                    Ok(None) => continue,
                    Err(e) => {
                        out.push(Err(io::Error::new(
                            e.kind(),
                            format!("geoparquet row {row}: {e}"),
                        )));
                        continue;
                    }
                };
                if !covering_decided && !in_clip(&feat, window) {
                    continue;
                }
                seen += 1;
                if seen <= window.offset {
                    continue;
                }
                if let Some(limit) = window.limit {
                    if emitted >= limit {
                        break 'batches;
                    }
                }
                emitted += 1;
                out.push(Ok(feat));
            }
        }
        Ok(Box::new(out.into_iter()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use arrow_array::{BinaryArray, Float64Array, Int64Array, StringArray};
    use arrow_schema::{Field, Schema as ArrowSchema};
    use geo::Geometry;
    use parquet::arrow::ArrowWriter;
    use parquet::file::metadata::KeyValue;
    use std::sync::Arc;

    fn wkb_point(x: f64, y: f64) -> Vec<u8> {
        let mut b = vec![1u8];
        b.extend(1u32.to_le_bytes());
        b.extend(x.to_le_bytes());
        b.extend(y.to_le_bytes());
        b
    }

    fn write_fixture(dir: &std::path::Path, geo_meta: Option<String>) -> PathBuf {
        let path = dir.join("cities.parquet");
        let schema = Arc::new(ArrowSchema::new(vec![
            Field::new("id", DataType::Utf8, false),
            Field::new("name", DataType::Utf8, false),
            Field::new("pop", DataType::Int64, true),
            Field::new("geometry", DataType::Binary, false),
        ]));
        let batch = RecordBatch::try_new(
            schema.clone(),
            vec![
                Arc::new(StringArray::from(vec!["a", "b"])),
                Arc::new(StringArray::from(vec!["one", "two"])),
                Arc::new(Int64Array::from(vec![Some(5000), None])),
                Arc::new(BinaryArray::from_vec(vec![
                    &wkb_point(-122.67, 45.52),
                    &wkb_point(9.0, 9.0),
                ])),
            ],
        )
        .unwrap();
        let file = File::create(&path).unwrap();
        let mut writer = ArrowWriter::try_new(file, schema, None).unwrap();
        if let Some(meta) = geo_meta {
            writer.append_key_value_metadata(KeyValue {
                key: "geo".into(),
                value: Some(meta),
            });
        }
        writer.write(&batch).unwrap();
        writer.close().unwrap();
        path
    }

    const GEO_JSON: &str = r#"{
        "version": "1.0.0",
        "primary_column": "geometry",
        "columns": {"geometry": {"encoding": "WKB", "geometry_types": ["Point"], "crs": null}}
    }"#;

    #[test]
    fn reads_rows_via_geo_metadata() {
        let dir = tempfile::tempdir().unwrap();
        let path = write_fixture(dir.path(), Some(GEO_JSON.into()));
        let mut src = GeoparquetSource::new(&path);
        let schema = src.schema().unwrap();
        assert_eq!(schema.srid, Some(4326));
        assert!(!schema.props.contains(&"geometry".to_string()));

        let rows: Vec<_> = src.read(&Window::default()).unwrap().collect();
        assert_eq!(rows.len(), 2);
        let a = rows[0].as_ref().unwrap();
        assert_eq!(a.key, "a");
        assert_eq!(a.props["name"], "one");
        assert_eq!(a.props["pop"], Value::from(5000));
        assert!(!a.props.contains_key("id"), "key column is consumed");
        let Geometry::Point(p) = &a.geometry else {
            panic!("point expected");
        };
        assert_eq!((p.x(), p.y()), (-122.67, 45.52));
        let b = rows[1].as_ref().unwrap();
        assert!(!b.props.contains_key("pop"), "arrow null skipped");
    }

    #[test]
    fn falls_back_to_a_geometry_column_without_metadata() {
        let dir = tempfile::tempdir().unwrap();
        let path = write_fixture(dir.path(), None);
        let mut src = GeoparquetSource::new(&path);
        let rows: Vec<_> = src.read(&Window::default()).unwrap().collect();
        assert_eq!(rows.len(), 2);
    }

    #[test]
    fn window_pages() {
        let dir = tempfile::tempdir().unwrap();
        let path = write_fixture(dir.path(), Some(GEO_JSON.into()));
        let mut src = GeoparquetSource::new(&path);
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
        assert_eq!(rows[0].as_ref().unwrap().key, "a");
    }

    #[test]
    fn covering_bbox_clips_without_decoding() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("covered.parquet");
        let bbox_struct = DataType::Struct(
            vec![
                Field::new("xmin", DataType::Float64, true),
                Field::new("ymin", DataType::Float64, true),
                Field::new("xmax", DataType::Float64, true),
                Field::new("ymax", DataType::Float64, true),
            ]
            .into(),
        );
        let schema = Arc::new(ArrowSchema::new(vec![
            Field::new("geometry", DataType::Binary, false),
            Field::new("bbox", bbox_struct.clone(), true),
        ]));
        let bbox_values = StructArray::from(vec![
            (
                Arc::new(Field::new("xmin", DataType::Float64, true)),
                Arc::new(Float64Array::from(vec![-122.67, 9.0])) as Arc<dyn Array>,
            ),
            (
                Arc::new(Field::new("ymin", DataType::Float64, true)),
                Arc::new(Float64Array::from(vec![45.52, 9.0])) as Arc<dyn Array>,
            ),
            (
                Arc::new(Field::new("xmax", DataType::Float64, true)),
                Arc::new(Float64Array::from(vec![-122.67, 9.0])) as Arc<dyn Array>,
            ),
            (
                Arc::new(Field::new("ymax", DataType::Float64, true)),
                Arc::new(Float64Array::from(vec![45.52, 9.0])) as Arc<dyn Array>,
            ),
        ]);
        let batch = RecordBatch::try_new(
            schema.clone(),
            vec![
                Arc::new(BinaryArray::from_vec(vec![
                    &wkb_point(-122.67, 45.52),
                    &wkb_point(9.0, 9.0),
                ])),
                Arc::new(bbox_values),
            ],
        )
        .unwrap();
        let geo = r#"{
            "version": "1.1.0",
            "primary_column": "geometry",
            "columns": {"geometry": {
                "encoding": "WKB", "crs": null,
                "covering": {"bbox": {
                    "xmin": ["bbox", "xmin"], "ymin": ["bbox", "ymin"],
                    "xmax": ["bbox", "xmax"], "ymax": ["bbox", "ymax"]
                }}
            }}
        }"#;
        let file = File::create(&path).unwrap();
        let mut writer = ArrowWriter::try_new(file, schema, None).unwrap();
        writer.append_key_value_metadata(KeyValue {
            key: "geo".into(),
            value: Some(geo.into()),
        });
        writer.write(&batch).unwrap();
        writer.close().unwrap();

        let mut src = GeoparquetSource::new(&path);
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
        let Geometry::Point(p) = &rows[0].as_ref().unwrap().geometry else {
            panic!("point expected");
        };
        assert_eq!((p.x(), p.y()), (-122.67, 45.52));
    }

    #[test]
    fn remote_paths_are_a_clear_error() {
        let mut src = GeoparquetSource::new("https://example.com/cities.parquet");
        let err = src.schema().unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::Unsupported);
        assert!(err.to_string().contains("not supported yet"));
    }
}
