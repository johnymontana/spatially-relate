//! The GeoParquet reader, built on the `parquet` crate's arrow reader.
//!
//! * **Streaming.** One record batch is decoded at a time; nothing is
//!   collected.
//! * **Row-group pruning.** With a clip hint and a covering bbox column (a
//!   struct with `xmin`/`ymin`/`xmax`/`ymax` leaves — declared as the
//!   GeoParquet 1.1 `covering.bbox`, or simply a top-level `bbox` struct as
//!   in Overture extracts), the row-group statistics of those four leaves
//!   decide which row groups are read at all. Inside the surviving groups
//!   a row filter tests each row's bbox before any other column is
//!   decoded. `float` and `double` leaves both work. The clip is a hint:
//!   rows whose bbox is null are kept, and the caller does the exact test.
//! * **Projection.** Only the geometry column, the id column and the
//!   requested property columns ([`ReadOptions::columns`]) are decoded; the
//!   covering column only feeds the filter. The covering column is
//!   geometry metadata, not a property, and is not yielded unless asked
//!   for by name.
//! * **Nested columns arrive intact**: struct → JSON object (null fields
//!   omitted), list → array, map → object with string keys, dictionary →
//!   its value, decimal → number (or string when it would lose digits),
//!   timestamp/date/time → ISO-8601 string. Binary values other than the
//!   geometry are omitted.
//! * **CRS** from the `geo` metadata: no `crs` key is OGC:CRS84 (WGS 84)
//!   per the specification; a PROJJSON object with an `id` gives its EPSG
//!   code; an explicit `null` is "undeclared"; anything else is an error
//!   naming `--srid`. A file with no `geo` metadata at all is read through
//!   its `geometry`/`geom` binary column with the CRS undeclared.
//! * **Native id**: an `id` column (else `fid`) of string or integer type.
//!
//! File access goes through a [`ChunkReader`] factory
//! ([`GeoparquetSource::from_opener`]); [`GeoparquetSource::new`] supplies
//! `std::fs::File`. A remote reader (HTTP range requests) plugs in there:
//! the footer is fetched once and cached, pruning and projection then
//! decide which byte ranges the decoder asks the `ChunkReader` for.

use arrow_array::cast::AsArray;
use arrow_array::types::*;
use arrow_array::{Array, BooleanArray, RecordBatch, RecordBatchReader};
use arrow_schema::{ArrowError, DataType, TimeUnit};
use geo::Rect;
use parquet::arrow::arrow_reader::{
    ArrowPredicateFn, ArrowReaderMetadata, ArrowReaderOptions, ParquetRecordBatchReader,
    ParquetRecordBatchReaderBuilder, RowFilter,
};
use parquet::arrow::ProjectionMask;
use parquet::file::metadata::{ParquetMetaData, RowGroupMetaData};
use parquet::file::reader::ChunkReader;
use parquet::file::statistics::Statistics;
use relate_geo::crs::Crs;
use relate_geo::model::Feature;
use serde_json::{Map, Value};
use std::fs::File;
use std::io;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use crate::wkb::parse_wkb;
use crate::{
    bad_record, fatal, rects_intersect, Column, ColumnType, FeatureIter, FeatureSource,
    ReadOptions, ReadStats, Schema,
};

/// A GeoParquet file read through `R`.
pub struct GeoparquetSource<R: ChunkReader + 'static = File> {
    label: String,
    opener: Box<dyn Fn() -> io::Result<R>>,
    opts: ReadOptions,
    /// The footer, loaded once.
    meta: Option<ArrowReaderMetadata>,
    counters: Arc<Counters>,
    row_groups: Option<(u64, u64)>,
    files: u64,
    require_geometry: bool,
    /// Read only these row groups, in ascending order (`None`: all).
    groups: Option<Vec<usize>>,
}

/// Counters shared with the row filter (which must be `Send + 'static`).
#[derive(Default)]
pub(crate) struct Counters {
    pub(crate) scanned: AtomicU64,
    pub(crate) clipped: AtomicU64,
    pub(crate) without_geometry: AtomicU64,
}

/// A covering bbox column: the struct column and its four leaves.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Covering {
    column: String,
    xmin: String,
    ymin: String,
    xmax: String,
    ymax: String,
}

/// What the footer says about the layout of the file.
pub(crate) struct Layout {
    pub(crate) geom_column: String,
    /// The declared CRS, or why it could not be understood.
    pub(crate) crs: Result<Option<Crs>, String>,
    pub(crate) covering: Option<Covering>,
    pub(crate) id_column: Option<String>,
    pub(crate) extent: Option<Rect<f64>>,
}

impl GeoparquetSource<File> {
    /// A local file.
    pub fn new(path: impl Into<PathBuf>, opts: &ReadOptions) -> Self {
        let path: PathBuf = path.into();
        Self::from_opener(path.display().to_string(), move || File::open(&path), opts)
    }
}

impl GeoparquetSource<bytes::Bytes> {
    /// An in-memory file (see [`crate::open_bytes`]): the whole GeoParquet
    /// as one buffer. `Bytes` is a `ChunkReader`, so the decoder still
    /// fetches only what the pruning and the projection ask for.
    pub fn from_bytes(label: impl Into<String>, bytes: Vec<u8>, opts: &ReadOptions) -> Self {
        let bytes = bytes::Bytes::from(bytes);
        Self::from_opener(label, move || Ok(bytes.clone()), opts)
    }
}

impl<R: ChunkReader + 'static> GeoparquetSource<R> {
    /// A source over any [`ChunkReader`]. `opener` is called once per
    /// pass over the data (the footer is read once and cached); `label`
    /// names the source in messages. This is the seam for remote reads:
    /// supply a reader that answers `get_bytes`/`get_read` with range
    /// requests.
    pub fn from_opener(
        label: impl Into<String>,
        opener: impl Fn() -> io::Result<R> + 'static,
        opts: &ReadOptions,
    ) -> Self {
        Self {
            label: label.into(),
            opener: Box::new(opener),
            opts: opts.clone(),
            meta: None,
            counters: Arc::new(Counters::default()),
            row_groups: None,
            files: 0,
            require_geometry: false,
            groups: None,
        }
    }

    /// Yield a row without geometry as a record error that names it. By
    /// default it is passed over and only counted in the stats.
    pub fn require_geometry(&mut self) {
        self.require_geometry = true;
    }

    /// Read only these row groups, in ascending order (`None`: all). The
    /// clip still prunes among them.
    pub fn set_row_groups(&mut self, groups: Option<Vec<usize>>) {
        self.groups = groups;
    }

    /// The row groups whose box statistics meet every one of `boxes`. One
    /// without such statistics may hold anything and is among them.
    pub fn row_groups_meeting(&mut self, boxes: &[Rect<f64>]) -> io::Result<Vec<usize>> {
        let meta = self.metadata()?;
        let layout = self.layout(&meta)?;
        let parquet = meta.metadata();
        let leaves = layout.covering.and_then(|c| covering_leaves(parquet, &c));
        Ok((0..parquet.num_row_groups())
            .filter(|&i| {
                leaves
                    .and_then(|l| row_group_box(parquet.row_group(i), l))
                    .is_none_or(|b| boxes.iter().all(|r| rects_intersect(&b, r)))
            })
            .collect())
    }

    /// The number of rows the footer states.
    pub fn num_rows(&mut self) -> io::Result<u64> {
        let rows = self.metadata()?.metadata().file_metadata().num_rows();
        Ok(rows.max(0) as u64)
    }

    /// The row groups a pass may read, before the clip.
    fn allowed(&self, parquet: &ParquetMetaData) -> Vec<usize> {
        let total = parquet.num_row_groups();
        match &self.groups {
            Some(groups) => groups.iter().copied().filter(|g| *g < total).collect(),
            None => (0..total).collect(),
        }
    }

    fn metadata(&mut self) -> io::Result<ArrowReaderMetadata> {
        if let Some(m) = &self.meta {
            return Ok(m.clone());
        }
        let reader = (self.opener)()?;
        let meta = ArrowReaderMetadata::load(&reader, ArrowReaderOptions::new())
            .map_err(|e| fatal(format!("{}: not a Parquet file: {e}", self.label)))?;
        self.meta = Some(meta.clone());
        Ok(meta)
    }

    /// One entry of the footer's key-value metadata.
    pub fn key_value(&mut self, key: &str) -> io::Result<Option<String>> {
        Ok(self
            .metadata()?
            .metadata()
            .file_metadata()
            .key_value_metadata()
            .and_then(|kvs| kvs.iter().find(|kv| kv.key == key))
            .and_then(|kv| kv.value.clone()))
    }

    /// Every top-level column of the file, the geometry and the covering
    /// included ([`FeatureSource::schema`] lists the properties only).
    /// A type with no property form, such as binary, is `None`.
    pub fn file_columns(&mut self) -> io::Result<Vec<Column>> {
        Ok(self
            .metadata()?
            .schema()
            .fields()
            .iter()
            .map(|f| Column {
                name: f.name().clone(),
                ty: column_type(f.data_type()),
            })
            .collect())
    }

    fn layout(&self, meta: &ArrowReaderMetadata) -> io::Result<Layout> {
        layout_of(meta)
    }

    /// Whether the GeoParquet layout identifies all four bounding-box
    /// leaves. A native remote clip must retain the full-read guard.
    pub fn has_covering(&mut self) -> io::Result<bool> {
        let meta = self.metadata()?;
        Ok(self
            .layout(&meta)?
            .covering
            .as_ref()
            .and_then(|c| covering_leaves(meta.metadata(), c))
            .is_some())
    }

    /// The byte ranges of the file that [`Self::features`] will ask the
    /// [`ChunkReader`] for, given the clip and projection currently set:
    /// the projected column chunks of the row groups the clip leaves
    /// (the covering column's chunks among them, when the clip filters
    /// rows). The footer is not part of it — `schema()` already read it.
    /// A remote caller fetches exactly these ranges before streaming;
    /// a local caller never needs them.
    pub fn data_ranges(&mut self) -> io::Result<Vec<std::ops::Range<u64>>> {
        Ok(self.data_plan()?.ranges)
    }

    /// [`Self::data_ranges`] with the row groups behind them: how many
    /// the file has and how many the clip's statistics leave. A caller
    /// reading many part files drops the ones that leave none, and can
    /// weigh a read (the ranges' bytes) before it fetches any of it.
    pub fn data_plan(&mut self) -> io::Result<DataPlan> {
        let meta = self.metadata()?;
        let layout = self.layout(&meta)?;
        let parquet_meta = meta.metadata();
        let descr = parquet_meta.file_metadata().schema_descr_ptr();
        let mask = projection_mask(&meta, &layout, &self.opts);
        let mut leaves: Vec<usize> = (0..descr.num_columns())
            .filter(|leaf| mask.leaf_included(*leaf))
            .collect();
        let allowed = self.allowed(parquet_meta);
        let groups: Vec<usize> = match self.opts.clip.and_then(|clip| {
            let covering = layout.covering.clone()?;
            let leaves = covering_leaves(parquet_meta, &covering)?;
            Some((clip, leaves))
        }) {
            Some((clip, covering)) => {
                for leaf in covering {
                    if !leaves.contains(&leaf) {
                        leaves.push(leaf);
                    }
                }
                allowed
                    .into_iter()
                    .filter(|&i| {
                        row_group_box(parquet_meta.row_group(i), covering)
                            .is_none_or(|b| rects_intersect(&b, &clip))
                    })
                    .collect()
            }
            None => allowed,
        };
        let mut ranges: Vec<std::ops::Range<u64>> = groups
            .iter()
            .flat_map(|rg| {
                leaves.iter().map(move |leaf| {
                    let (start, len) = parquet_meta.row_group(*rg).column(*leaf).byte_range();
                    start..start + len
                })
            })
            .collect();
        ranges.sort_by_key(|r| (r.start, r.end));
        ranges.dedup();
        Ok(DataPlan {
            rows: groups
                .iter()
                .map(|&i| parquet_meta.row_group(i).num_rows().max(0) as u64)
                .sum(),
            uncompressed_bytes: groups
                .iter()
                .map(|&i| {
                    leaves
                        .iter()
                        .map(|&l| {
                            parquet_meta
                                .row_group(i)
                                .column(l)
                                .uncompressed_size()
                                .max(0) as u64
                        })
                        .sum::<u64>()
                })
                .sum(),
            ranges,
            row_groups: parquet_meta.num_row_groups() as u64,
            row_groups_read: groups.len() as u64,
            groups,
        })
    }

    /// The stream behind [`FeatureSource::features`], which holds no
    /// borrow of the source.
    pub(crate) fn rows(&mut self) -> io::Result<Rows> {
        let meta = self.metadata()?;
        let layout = self.layout(&meta)?;
        let parquet_meta = meta.metadata().clone();
        let descr = parquet_meta.file_metadata().schema_descr_ptr();

        // Projection: geometry, id, and the wanted property columns.
        let mask = projection_mask(&meta, &layout, &self.opts);
        let mut builder =
            ParquetRecordBatchReaderBuilder::new_with_metadata((self.opener)()?, meta.clone())
                .with_projection(mask);

        // Pruning and the row filter, when there is a clip and a covering.
        self.counters = Arc::new(Counters::default());
        let total = parquet_meta.num_row_groups() as u64;
        let mut read = total;
        let mut filtered = false;
        let clip_plan = self.opts.clip.and_then(|clip| {
            let covering = layout.covering.clone()?;
            let leaves = covering_leaves(&parquet_meta, &covering)?;
            Some((clip, covering, leaves))
        });
        if let Some((clip, covering, leaves)) = clip_plan {
            let keep: Vec<usize> = self
                .allowed(&parquet_meta)
                .into_iter()
                .filter(|&i| {
                    row_group_box(parquet_meta.row_group(i), leaves)
                        .is_none_or(|b| rects_intersect(&b, &clip))
                })
                .collect();
            read = keep.len() as u64;
            let counters = self.counters.clone();
            let predicate = ArrowPredicateFn::new(
                ProjectionMask::leaves(&descr, leaves),
                move |batch: RecordBatch| -> Result<BooleanArray, ArrowError> {
                    let mask = clip_mask(&batch, &covering, &clip);
                    counters
                        .scanned
                        .fetch_add(batch.num_rows() as u64, Ordering::Relaxed);
                    counters
                        .clipped
                        .fetch_add(mask.false_count() as u64, Ordering::Relaxed);
                    Ok(mask)
                },
            );
            builder = builder
                .with_row_groups(keep)
                .with_row_filter(RowFilter::new(vec![Box::new(predicate)]));
            filtered = true;
        } else if self.groups.is_some() {
            let keep = self.allowed(&parquet_meta);
            read = keep.len() as u64;
            builder = builder.with_row_groups(keep);
        }
        self.row_groups = Some((total, read));
        self.files = 1;

        let reader = builder
            .build()
            .map_err(|e| fatal(format!("{}: {e}", self.label)))?;
        let mut rows = Rows::new(reader, &layout, &self.opts, self.counters.clone(), filtered)?;
        rows.require_geometry = self.require_geometry;
        Ok(rows)
    }
}

/// What a read of one GeoParquet file will fetch
/// ([`GeoparquetSource::data_plan`]).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct DataPlan {
    /// Upper bound before exact clipping and source filters.
    pub rows: u64,
    /// Selected uncompressed page lengths, not an estimate of peak memory.
    pub uncompressed_bytes: u64,
    /// The byte ranges the decode will ask for, sorted, without repeats.
    pub ranges: Vec<std::ops::Range<u64>>,
    /// Row groups in the file.
    pub row_groups: u64,
    /// Row groups the clip's statistics leave (all of them without a
    /// clip or a covering column).
    pub row_groups_read: u64,
    /// … and their indices.
    pub groups: Vec<usize>,
}

impl DataPlan {
    /// The bytes of the ranges.
    pub fn bytes(&self) -> u64 {
        self.ranges.iter().map(|r| r.end - r.start).sum()
    }
}

/// The layout a footer describes: geometry column, CRS, covering, id.
pub(crate) fn layout_of(meta: &ArrowReaderMetadata) -> io::Result<Layout> {
    let schema = meta.schema();
    let geo_text = meta
        .metadata()
        .file_metadata()
        .key_value_metadata()
        .and_then(|kvs| kvs.iter().find(|kv| kv.key == "geo"))
        .and_then(|kv| kv.value.clone());
    let binary = |name: &str| {
        schema.column_with_name(name).is_some_and(|(_, f)| {
            matches!(
                f.data_type(),
                DataType::Binary | DataType::LargeBinary | DataType::BinaryView
            )
        })
    };
    let (geom_column, crs, declared_covering, extent) = match geo_text {
        Some(text) => {
            let geo: Value = serde_json::from_str(&text)
                .map_err(|e| fatal(format!("the GeoParquet 'geo' metadata is not JSON: {e}")))?;
            let columns = geo["columns"].as_object();
            let geom_column = geo["primary_column"]
                .as_str()
                .filter(|p| schema.column_with_name(p).is_some())
                .map(str::to_string)
                .or_else(|| {
                    columns?
                        .keys()
                        .find(|k| schema.column_with_name(k).is_some())
                        .cloned()
                })
                .ok_or_else(|| {
                    fatal("the GeoParquet 'geo' metadata names no geometry column of the file")
                })?;
            let col = &geo["columns"][&geom_column];
            if let Some(enc) = col["encoding"].as_str() {
                if !enc.eq_ignore_ascii_case("WKB") {
                    return Err(fatal(format!(
                        "GeoParquet geometry encoding '{enc}' is not supported (WKB only)"
                    )));
                }
            }
            if !binary(&geom_column) {
                return Err(fatal(format!(
                    "the GeoParquet geometry column '{geom_column}' is not a binary column"
                )));
            }
            (
                geom_column,
                crs_from_geo(col),
                parse_covering(&col["covering"]["bbox"]),
                extent_from_geo(&col["bbox"]),
            )
        }
        // No `geo` key: a `geometry`/`geom` binary column, CRS unknown.
        None => {
            let geom_column = ["geometry", "geom", "wkb_geometry"]
                .into_iter()
                .find(|n| binary(n))
                .ok_or_else(|| {
                    fatal("not GeoParquet: no 'geo' metadata and no binary geometry/geom column")
                })?;
            (geom_column.to_string(), Ok(None), None, None)
        }
    };
    // A declared covering wins; otherwise a conventional top-level
    // `bbox` struct with the four leaves is one (Overture extracts
    // written by DuckDB keep the column but drop the declaration).
    let conventional = Covering {
        column: "bbox".into(),
        xmin: "xmin".into(),
        ymin: "ymin".into(),
        xmax: "xmax".into(),
        ymax: "ymax".into(),
    };
    let covering = declared_covering
        .into_iter()
        .chain([conventional])
        .find(|c| covering_leaves(meta.metadata(), c).is_some());
    let id_column = ["id", "fid"]
        .into_iter()
        .find(|n| {
            schema.column_with_name(n).is_some_and(|(_, f)| {
                matches!(
                    f.data_type(),
                    DataType::Utf8
                        | DataType::LargeUtf8
                        | DataType::Utf8View
                        | DataType::Int32
                        | DataType::Int64
                        | DataType::UInt32
                        | DataType::UInt64
                )
            })
        })
        .map(str::to_string);
    Ok(Layout {
        geom_column,
        crs,
        covering,
        id_column,
        extent,
    })
}

/// The CRS a `geo` column entry declares.
fn crs_from_geo(col: &Value) -> Result<Option<Crs>, String> {
    let Some(crs) = col.get("crs") else {
        return Ok(Some(Crs::Wgs84)); // absent: OGC:CRS84 per the spec
    };
    let by_id = |authority: &str, code: &str| -> Option<Crs> {
        let (authority, code) = (authority.to_ascii_uppercase(), code.to_ascii_uppercase());
        match authority.as_str() {
            "EPSG" => code.parse::<i64>().ok().map(|c| Crs::from_epsg(Some(c))),
            "OGC" => match code.as_str() {
                "CRS84" => Some(Crs::Wgs84),
                "CRS83" => Some(Crs::Epsg(4269)),
                "CRS27" => Some(Crs::Epsg(4267)),
                _ => None,
            },
            _ => None,
        }
    };
    match crs {
        Value::Null => Ok(None), // explicitly unknown
        Value::Object(obj) => {
            let id = &obj.get("id").cloned().unwrap_or(Value::Null);
            let code = match &id["code"] {
                Value::String(s) => Some(s.clone()),
                Value::Number(n) => Some(n.to_string()),
                _ => None,
            };
            if let (Some(a), Some(c)) = (id["authority"].as_str(), code) {
                if let Some(crs) = by_id(a, &c) {
                    return Ok(Some(crs));
                }
            }
            let name = obj.get("name").and_then(Value::as_str).unwrap_or("");
            if id.is_null() && matches!(name, "WGS 84" | "WGS 84 (CRS84)" | "WGS84") {
                return Ok(Some(Crs::Wgs84));
            }
            Err(if name.is_empty() {
                "an unnamed PROJJSON object".to_string()
            } else {
                name.to_string()
            })
        }
        Value::String(s) => {
            if let Some((a, c)) = s.split_once(':') {
                if let Some(crs) = by_id(a, c) {
                    return Ok(Some(crs));
                }
            }
            relate_geo::crs::crs_from_prj(s)
                .map(Some)
                .map_err(|_| s.chars().take(60).collect())
        }
        other => Err(other.to_string()),
    }
}

fn unknown_crs(label: &str, what: &str) -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        format!(
            "{label}: the GeoParquet metadata declares a coordinate system this reader does not \
             recognise ({what}); pass --srid <EPSG code>"
        ),
    )
}

/// `covering.bbox` maps `xmin`/`ymin`/`xmax`/`ymax` to `[column, field]`.
fn parse_covering(bbox: &Value) -> Option<Covering> {
    let path = |key: &str| -> Option<(String, String)> {
        let arr = bbox[key].as_array()?;
        Some((
            arr.first()?.as_str()?.to_string(),
            arr.get(1)?.as_str()?.to_string(),
        ))
    };
    let (column, xmin) = path("xmin")?;
    let (c2, ymin) = path("ymin")?;
    let (c3, xmax) = path("xmax")?;
    let (c4, ymax) = path("ymax")?;
    (c2 == column && c3 == column && c4 == column).then_some(Covering {
        column,
        xmin,
        ymin,
        xmax,
        ymax,
    })
}

/// The `bbox` of a `geo` column entry: `[xmin, ymin, xmax, ymax]`, or
/// the six-number form with z in the middle.
fn extent_from_geo(bbox: &Value) -> Option<Rect<f64>> {
    let v: Vec<f64> = bbox.as_array()?.iter().filter_map(Value::as_f64).collect();
    let (x0, y0, x1, y1) = match v.len() {
        4 => (v[0], v[1], v[2], v[3]),
        6 => (v[0], v[1], v[3], v[4]),
        _ => return None,
    };
    (x0 <= x1 && y0 <= y1)
        .then(|| Rect::new(geo::Coord { x: x0, y: y0 }, geo::Coord { x: x1, y: y1 }))
}

/// The parquet leaf-column indexes of a covering's `[xmin, ymin, xmax,
/// ymax]`, when all four exist as float or double leaves.
pub(crate) fn covering_leaves(meta: &ParquetMetaData, c: &Covering) -> Option<[usize; 4]> {
    let schema = meta.file_metadata().schema_descr();
    let find = |leaf: &str| {
        schema.columns().iter().position(|col| {
            let parts = col.path().parts();
            parts.len() == 2
                && parts[0] == c.column
                && parts[1] == leaf
                && matches!(
                    col.physical_type(),
                    parquet::basic::Type::FLOAT | parquet::basic::Type::DOUBLE
                )
        })
    };
    Some([
        find(&c.xmin)?,
        find(&c.ymin)?,
        find(&c.xmax)?,
        find(&c.ymax)?,
    ])
}

/// The box that bounds every row of a row group, from the statistics of
/// the covering leaves; `None` when the statistics cannot vouch for
/// every row (missing, or some bboxes are null).
pub(crate) fn row_group_box(rg: &RowGroupMetaData, leaves: [usize; 4]) -> Option<Rect<f64>> {
    let stat = |leaf: usize, want_min: bool| -> Option<f64> {
        let stats = rg.column(leaf).statistics()?;
        if stats.null_count_opt() != Some(0) {
            return None;
        }
        let v = match stats {
            Statistics::Float(s) => f64::from(*if want_min { s.min_opt()? } else { s.max_opt()? }),
            Statistics::Double(s) => *if want_min { s.min_opt()? } else { s.max_opt()? },
            _ => return None,
        };
        v.is_finite().then_some(v)
    };
    let (xmin, ymin) = (stat(leaves[0], true)?, stat(leaves[1], true)?);
    let (xmax, ymax) = (stat(leaves[2], false)?, stat(leaves[3], false)?);
    (xmin <= xmax && ymin <= ymax).then(|| {
        Rect::new(
            geo::Coord { x: xmin, y: ymin },
            geo::Coord { x: xmax, y: ymax },
        )
    })
}

/// The row filter: which rows of a batch of covering bboxes intersect
/// the clip. Rows without a complete bbox are kept.
pub(crate) fn clip_mask(batch: &RecordBatch, c: &Covering, clip: &Rect<f64>) -> BooleanArray {
    let n = batch.num_rows();
    let keep_all = || BooleanArray::from(vec![true; n]);
    let Some(col) = batch.column_by_name(&c.column) else {
        return keep_all();
    };
    let Some(s) = col.as_struct_opt() else {
        return keep_all();
    };
    let leaf = |name: &str| -> Option<Vec<Option<f64>>> {
        let child = s.column_by_name(name)?;
        match child.data_type() {
            DataType::Float32 => Some(
                child
                    .as_primitive::<Float32Type>()
                    .iter()
                    .map(|v| v.map(f64::from))
                    .collect(),
            ),
            DataType::Float64 => Some(child.as_primitive::<Float64Type>().iter().collect()),
            _ => None,
        }
    };
    let (Some(xmin), Some(ymin), Some(xmax), Some(ymax)) =
        (leaf(&c.xmin), leaf(&c.ymin), leaf(&c.xmax), leaf(&c.ymax))
    else {
        return keep_all();
    };
    (0..n)
        .map(|i| {
            if s.is_null(i) {
                return Some(true);
            }
            match (xmin[i], ymin[i], xmax[i], ymax[i]) {
                (Some(x0), Some(y0), Some(x1), Some(y1)) => Some(
                    !(x1 < clip.min().x
                        || x0 > clip.max().x
                        || y1 < clip.min().y
                        || y0 > clip.max().y),
                ),
                _ => Some(true),
            }
        })
        .collect()
}

fn column_type(ty: &DataType) -> Option<ColumnType> {
    use DataType::*;
    Some(match ty {
        Boolean => ColumnType::Bool,
        Int8 | Int16 | Int32 | Int64 | UInt8 | UInt16 | UInt32 | UInt64 => ColumnType::Int,
        Float16 | Float32 | Float64 | Decimal128(_, _) | Decimal256(_, _) => ColumnType::Float,
        Utf8 | LargeUtf8 | Utf8View | Timestamp(_, _) | Date32 | Date64 | Time32(_) | Time64(_) => {
            ColumnType::String
        }
        Struct(_) | List(_) | LargeList(_) | FixedSizeList(_, _) | Map(_, _) => ColumnType::Nested,
        Dictionary(_, value) => return column_type(value),
        _ => return None,
    })
}

fn number(f: f64) -> Value {
    serde_json::Number::from_f64(f)
        .map(Value::Number)
        .unwrap_or(Value::Null)
}

/// One arrow cell as a JSON value; `None` for a null (or a type with no
/// JSON form, such as binary).
pub fn value_at(array: &dyn Array, row: usize) -> Option<Value> {
    if array.is_null(row) {
        return None;
    }
    macro_rules! prim {
        ($t:ty) => {
            Value::from(array.as_primitive::<$t>().value(row))
        };
    }
    let list = |items: Arc<dyn Array>| {
        Value::Array(
            (0..items.len())
                .map(|i| value_at(items.as_ref(), i).unwrap_or(Value::Null))
                .collect(),
        )
    };
    let stamp = |dt: Option<String>, tz: bool| {
        dt.map(|s| Value::String(if tz { format!("{s}Z") } else { s }))
    };
    const ISO: &str = "%Y-%m-%dT%H:%M:%S%.f";
    Some(match array.data_type() {
        DataType::Null => return None,
        DataType::Boolean => Value::Bool(array.as_boolean().value(row)),
        DataType::Int8 => prim!(Int8Type),
        DataType::Int16 => prim!(Int16Type),
        DataType::Int32 => prim!(Int32Type),
        DataType::Int64 => prim!(Int64Type),
        DataType::UInt8 => prim!(UInt8Type),
        DataType::UInt16 => prim!(UInt16Type),
        DataType::UInt32 => prim!(UInt32Type),
        DataType::UInt64 => prim!(UInt64Type),
        DataType::Float16 => number(f64::from(array.as_primitive::<Float16Type>().value(row))),
        DataType::Float32 => {
            // The shortest decimal that names this f32, not its f64 tail.
            let v = array.as_primitive::<Float32Type>().value(row);
            number(v.to_string().parse::<f64>().unwrap_or(f64::from(v)))
        }
        DataType::Float64 => number(array.as_primitive::<Float64Type>().value(row)),
        DataType::Utf8 => Value::from(array.as_string::<i32>().value(row)),
        DataType::LargeUtf8 => Value::from(array.as_string::<i64>().value(row)),
        DataType::Utf8View => Value::from(array.as_string_view().value(row)),
        DataType::Struct(_) => {
            let s = array.as_struct();
            let mut obj = Map::new();
            for (field, col) in s.fields().iter().zip(s.columns()) {
                if let Some(v) = value_at(col.as_ref(), row) {
                    obj.insert(field.name().clone(), v);
                }
            }
            Value::Object(obj)
        }
        DataType::List(_) => list(array.as_list::<i32>().value(row)),
        DataType::LargeList(_) => list(array.as_list::<i64>().value(row)),
        DataType::FixedSizeList(_, _) => list(array.as_fixed_size_list().value(row)),
        DataType::Map(_, _) => {
            let entries = array.as_map().value(row);
            let (keys, values) = (entries.column(0), entries.column(1));
            let mut obj = Map::new();
            for i in 0..entries.len() {
                let key = match value_at(keys.as_ref(), i) {
                    Some(Value::String(s)) => s,
                    Some(other) => other.to_string(),
                    None => continue,
                };
                obj.insert(key, value_at(values.as_ref(), i).unwrap_or(Value::Null));
            }
            Value::Object(obj)
        }
        DataType::Dictionary(_, _) => {
            let dict = array.as_any_dictionary();
            let key = value_at(dict.keys(), row)?.as_u64()? as usize;
            let values = dict.values();
            if key >= values.len() {
                return None;
            }
            return value_at(values.as_ref(), key);
        }
        DataType::Decimal128(precision, scale) => {
            let v = array.as_primitive::<Decimal128Type>().value(row);
            let text = Decimal128Type::format_decimal(v, *precision, *scale);
            if *scale <= 0 {
                match text.parse::<i64>() {
                    Ok(i) => Value::from(i),
                    Err(_) => Value::String(text),
                }
            } else if *precision <= 15 {
                text.parse::<f64>()
                    .map(number)
                    .unwrap_or(Value::String(text))
            } else {
                Value::String(text)
            }
        }
        DataType::Decimal256(precision, scale) => {
            let v = array.as_primitive::<Decimal256Type>().value(row);
            Value::String(Decimal256Type::format_decimal(v, *precision, *scale))
        }
        DataType::Timestamp(unit, tz) => {
            let dt = match unit {
                TimeUnit::Second => array
                    .as_primitive::<TimestampSecondType>()
                    .value_as_datetime(row),
                TimeUnit::Millisecond => array
                    .as_primitive::<TimestampMillisecondType>()
                    .value_as_datetime(row),
                TimeUnit::Microsecond => array
                    .as_primitive::<TimestampMicrosecondType>()
                    .value_as_datetime(row),
                TimeUnit::Nanosecond => array
                    .as_primitive::<TimestampNanosecondType>()
                    .value_as_datetime(row),
            };
            return stamp(dt.map(|d| d.format(ISO).to_string()), tz.is_some());
        }
        DataType::Date32 => {
            return array
                .as_primitive::<Date32Type>()
                .value_as_date(row)
                .map(|d| Value::String(d.to_string()))
        }
        DataType::Date64 => {
            return array
                .as_primitive::<Date64Type>()
                .value_as_date(row)
                .map(|d| Value::String(d.to_string()))
        }
        DataType::Time32(unit) => {
            let t = match unit {
                TimeUnit::Second => array.as_primitive::<Time32SecondType>().value_as_time(row),
                _ => array
                    .as_primitive::<Time32MillisecondType>()
                    .value_as_time(row),
            };
            return t.map(|t| Value::String(t.to_string()));
        }
        DataType::Time64(unit) => {
            let t = match unit {
                TimeUnit::Microsecond => array
                    .as_primitive::<Time64MicrosecondType>()
                    .value_as_time(row),
                _ => array
                    .as_primitive::<Time64NanosecondType>()
                    .value_as_time(row),
            };
            return t.map(|t| Value::String(t.to_string()));
        }
        // Binary, intervals, durations, unions, run-end encodings: no
        // faithful JSON form, so no property.
        _ => return None,
    })
}

fn binary_at(col: &dyn Array, row: usize) -> Option<&[u8]> {
    match col.data_type() {
        DataType::Binary => Some(col.as_binary::<i32>().value(row)),
        DataType::LargeBinary => Some(col.as_binary::<i64>().value(row)),
        DataType::BinaryView => Some(col.as_binary_view().value(row)),
        _ => None,
    }
}

/// Whether a top-level field is a property column (not the geometry, not
/// binary, and not the covering unless it was asked for by name).
fn is_property(name: &str, ty: &DataType, layout: &Layout, opts: &ReadOptions) -> bool {
    if name == layout.geom_column || column_type(ty).is_none() {
        return false;
    }
    if layout.covering.as_ref().is_some_and(|c| c.column == name) {
        return opts
            .columns
            .as_ref()
            .is_some_and(|c| c.iter().any(|x| x == name));
    }
    true
}

/// Use exactly the same Parquet leaf mask to plan ranges and decode
/// them. Literal top-level names take precedence over dotted paths.
/// A path into a list of structs omits the physical list and item wrappers.
pub(crate) fn projection_mask(
    meta: &ArrowReaderMetadata,
    layout: &Layout,
    opts: &ReadOptions,
) -> ProjectionMask {
    let schema = meta.schema();
    let descr = meta.metadata().file_metadata().schema_descr();
    let roots = schema
        .fields()
        .iter()
        .enumerate()
        .filter(|(_, f)| {
            let name = f.name();
            name == &layout.geom_column
                || layout.id_column.as_deref() == Some(name.as_str())
                || (opts.wants(name) && is_property(name, f.data_type(), layout, opts))
        })
        .map(|(i, _)| i);
    let mut mask = ProjectionMask::roots(descr, roots);
    let Some(wanted) = &opts.columns else {
        return mask;
    };
    for name in wanted {
        let Some((root, tail)) = name.split_once('.') else {
            continue;
        };
        if schema.column_with_name(name).is_some() {
            continue;
        }
        let Some((_, field)) = schema.column_with_name(root) else {
            continue;
        };
        if !is_property(root, field.data_type(), layout, opts) {
            continue;
        }
        let is_list = match field.data_type() {
            DataType::Struct(_) => false,
            DataType::List(inner)
            | DataType::LargeList(inner)
            | DataType::FixedSizeList(inner, _)
                if matches!(inner.data_type(), DataType::Struct(_)) =>
            {
                true
            }
            _ => continue,
        };
        let leaves = descr.columns().iter().enumerate().filter_map(|(i, col)| {
            let path = col.path().parts();
            if path.first()?.as_str() != root {
                return None;
            }
            let nested = if is_list && path.get(1)?.as_str() == "list" {
                path.get(3..)?
            } else {
                path.get(1..)?
            };
            // Compare whole path components, including a list-valued
            // leaf's descendants, without treating dots as a wildcard.
            let mut parts = nested.iter();
            tail.split('.')
                .all(|key| parts.next().is_some_and(|p| p == key))
                .then_some(i)
        });
        mask.union(&ProjectionMask::leaves(descr, leaves));
    }
    mask
}

/// What a footer says about the source, as the reader contract's schema.
pub(crate) fn schema_of(
    meta: &ArrowReaderMetadata,
    layout: &Layout,
    opts: &ReadOptions,
    label: &str,
) -> io::Result<Schema> {
    let crs = match &opts.assume_crs {
        Some(c) => Some(c.clone()),
        None => layout
            .crs
            .clone()
            .map_err(|what| unknown_crs(label, &what))?,
    };
    let no_hint = ReadOptions::default();
    let columns = meta
        .schema()
        .fields()
        .iter()
        .filter(|f| is_property(f.name(), f.data_type(), layout, &no_hint))
        .map(|f| Column {
            name: f.name().clone(),
            ty: column_type(f.data_type()),
        })
        .collect();
    Ok(Schema {
        format: "GeoParquet",
        columns,
        crs,
        feature_count: u64::try_from(meta.metadata().file_metadata().num_rows()).ok(),
        extent: layout.extent,
        ..Schema::default()
    })
}

/// The batch-by-batch feature stream.
pub(crate) struct Rows {
    reader: ParquetRecordBatchReader,
    batch: Option<RecordBatch>,
    row: usize,
    geom_idx: usize,
    id_idx: Option<usize>,
    /// `(batch column index, property name)`.
    props: Vec<(usize, String)>,
    counters: Arc<Counters>,
    /// Whether the row filter already counts scanned rows.
    filtered: bool,
    /// Rows handed to the decoder so far (for error labels).
    seen: u64,
    done: bool,
    /// A row without geometry is a record error, not a row to pass over.
    require_geometry: bool,
}

impl Rows {
    /// The feature stream over a built reader. `filtered` says the rows
    /// were already counted as scanned by a row filter (or a selection).
    pub(crate) fn new(
        reader: ParquetRecordBatchReader,
        layout: &Layout,
        opts: &ReadOptions,
        counters: Arc<Counters>,
        filtered: bool,
    ) -> io::Result<Self> {
        let out = reader.schema();
        let index = |name: &str| out.column_with_name(name).map(|(i, _)| i);
        let geom_idx = index(&layout.geom_column)
            .ok_or_else(|| fatal("GeoParquet: the geometry column was not decoded"))?;
        let props = out
            .fields()
            .iter()
            .enumerate()
            .filter(|(_, f)| {
                (opts.wants(f.name())
                    || opts.columns.as_ref().is_some_and(|names| {
                        names
                            .iter()
                            .any(|n| n.split_once('.').is_some_and(|(root, _)| root == f.name()))
                    }))
                    && is_property(f.name(), f.data_type(), layout, opts)
            })
            .map(|(i, f)| (i, f.name().clone()))
            .collect();
        Ok(Self {
            reader,
            batch: None,
            row: 0,
            geom_idx,
            id_idx: layout.id_column.as_deref().and_then(index),
            props,
            counters,
            filtered,
            seen: 0,
            done: false,
            require_geometry: false,
        })
    }
}

impl Iterator for Rows {
    type Item = io::Result<Feature>;

    fn next(&mut self) -> Option<Self::Item> {
        loop {
            if self.done {
                return None;
            }
            let exhausted = self.batch.as_ref().is_none_or(|b| self.row >= b.num_rows());
            if exhausted {
                match self.reader.next() {
                    None => {
                        self.done = true;
                        return None;
                    }
                    Some(Err(e)) => {
                        self.done = true;
                        return Some(Err(fatal(format!("GeoParquet: {e}"))));
                    }
                    Some(Ok(batch)) => {
                        if !self.filtered {
                            self.counters
                                .scanned
                                .fetch_add(batch.num_rows() as u64, Ordering::Relaxed);
                        }
                        self.batch = Some(batch);
                        self.row = 0;
                        continue;
                    }
                }
            }
            let batch = self.batch.as_ref()?;
            let row = self.row;
            self.row += 1;
            self.seen += 1;
            let key = self
                .id_idx
                .and_then(|i| value_at(batch.column(i).as_ref(), row))
                .map(|v| match v {
                    Value::String(s) => s,
                    other => other.to_string(),
                })
                .unwrap_or_default();
            let label = || {
                if key.is_empty() {
                    format!("GeoParquet row #{}", self.seen)
                } else {
                    format!("GeoParquet row '{key}'")
                }
            };
            let geom_col = batch.column(self.geom_idx);
            if geom_col.is_null(row) {
                self.counters
                    .without_geometry
                    .fetch_add(1, Ordering::Relaxed);
                if self.require_geometry {
                    return Some(Err(bad_record(format!("{}: it has no geometry", label()))));
                }
                continue;
            }
            let Some(bytes) = binary_at(geom_col.as_ref(), row) else {
                self.done = true;
                return Some(Err(fatal("GeoParquet: the geometry column is not binary")));
            };
            let geometry = match parse_wkb(bytes) {
                Ok(g) => g,
                Err(e) => return Some(Err(bad_record(format!("{}: {e}", label())))),
            };
            let mut props = Map::new();
            for (i, name) in &self.props {
                if let Some(v) = value_at(batch.column(*i).as_ref(), row) {
                    props.insert(name.clone(), v);
                }
            }
            return Some(Ok(Feature {
                key,
                geometry,
                props,
            }));
        }
    }
}

impl<R: ChunkReader + 'static> FeatureSource for GeoparquetSource<R> {
    fn schema(&mut self) -> io::Result<Schema> {
        let meta = self.metadata()?;
        let layout = self.layout(&meta)?;
        schema_of(&meta, &layout, &self.opts, &self.label)
    }

    fn set_clip(&mut self, clip: Option<Rect<f64>>) {
        self.opts.clip = clip;
    }

    fn set_columns(&mut self, columns: Option<Vec<String>>) {
        self.opts.columns = columns;
    }

    fn features(&mut self) -> io::Result<FeatureIter<'_>> {
        Ok(Box::new(self.rows()?))
    }

    fn stats(&self) -> ReadStats {
        ReadStats {
            files: self.files,
            rows_scanned: self.counters.scanned.load(Ordering::Relaxed),
            rows_without_geometry: self.counters.without_geometry.load(Ordering::Relaxed),
            rows_clipped: self.counters.clipped.load(Ordering::Relaxed),
            row_groups_total: self.row_groups.map(|(t, _)| t),
            row_groups_read: self.row_groups.map(|(_, r)| r),
            ..ReadStats::default()
        }
    }
}

#[cfg(test)]
#[path = "../tests/support/places.rs"]
mod support;

#[cfg(test)]
mod tests {
    use super::support::{write_places, PlacesFile};
    use super::*;
    use geo::Geometry;
    use serde_json::json;

    fn file(dir: &std::path::Path, f: PlacesFile) -> PathBuf {
        let path = dir.join("places.parquet");
        write_places(&path, &f);
        path
    }

    fn rows(src: &mut dyn FeatureSource) -> Vec<Feature> {
        src.features().unwrap().map(|f| f.unwrap()).collect()
    }

    #[test]
    fn reads_rows_with_the_id_as_the_native_key() {
        let dir = tempfile::tempdir().unwrap();
        let path = file(dir.path(), PlacesFile::default());
        let mut src = GeoparquetSource::new(&path, &ReadOptions::default());
        let schema = src.schema().unwrap();
        assert_eq!(schema.format, "GeoParquet");
        assert_eq!(schema.crs, Some(Crs::Wgs84), "no crs key is OGC:CRS84");
        assert_eq!(schema.feature_count, Some(1000));
        let names = schema.column_names();
        assert!(names.contains(&"names".to_string()));
        assert!(!names.contains(&"geometry".to_string()));
        assert!(
            !names.contains(&"bbox".to_string()),
            "the covering is not a property"
        );
        assert!(
            !names.contains(&"blob".to_string()),
            "binary has no property form"
        );

        let all = rows(&mut src);
        assert_eq!(all.len(), 1000);
        let a = &all[0];
        assert_eq!(a.key, "place-0000");
        assert_eq!(
            a.props["id"], "place-0000",
            "all properties, the id included"
        );
        assert_eq!(a.props["confidence"], json!(0.5));
        assert_eq!(a.props["version"], json!(0));
        let Geometry::Point(p) = &a.geometry else {
            panic!("point expected");
        };
        assert_eq!((p.x(), p.y()), (-123.0, 45.0));
        assert!(!a.props.contains_key("bbox"));
        assert!(!a.props.contains_key("blob"));
        // Row 3 has a null confidence: no property at all.
        assert!(!all[3].props.contains_key("confidence"));
        let stats = src.stats();
        assert_eq!(stats.rows_scanned, 1000);
        assert_eq!(stats.row_groups_total, Some(10));
        assert_eq!(stats.row_groups_read, Some(10));
    }

    /// Review F-11: nested columns reach the caller as JSON values.
    #[test]
    fn nested_columns_arrive_as_json_values() {
        let dir = tempfile::tempdir().unwrap();
        let path = file(dir.path(), PlacesFile::default());
        let mut src = GeoparquetSource::new(&path, &ReadOptions::default());
        let all = rows(&mut src);
        let a = &all[1];
        assert_eq!(
            a.props["names"],
            json!({"primary": "Place 1", "common": {"en": "Place 1", "es": "Lugar 1"}}),
            "a struct is an object, a map inside it an object with string keys"
        );
        assert_eq!(a.props["categories"], json!(["cafe", "coffee_shop"]));
        assert_eq!(
            a.props["addresses"],
            json!([{"freeform": "1 Main St", "locality": "Portland"}]),
            "a list of structs is an array of objects"
        );
        assert_eq!(a.props["kind"], "cafe", "a dictionary is its value");
        assert_eq!(a.props["price"], json!(1.25), "a decimal is a number");
        assert_eq!(a.props["updated"], "2026-11-18T00:00:01Z");
        // Row 0: a null struct field is omitted; an empty list is empty.
        assert_eq!(
            all[0].props["names"],
            json!({"primary": "Place 0", "common": {}})
        );
        assert_eq!(all[0].props["categories"], json!([]));
        // Row 2 has a null `names` struct: no property.
        assert!(!all[2].props.contains_key("names"));
    }

    /// W3.2: row groups whose bbox statistics miss the clip are not read.
    #[test]
    fn row_groups_are_pruned_on_the_covering_statistics() {
        for (float32, declared) in [(false, true), (true, true), (false, false), (true, false)] {
            let dir = tempfile::tempdir().unwrap();
            let path = file(
                dir.path(),
                PlacesFile {
                    float32_bbox: float32,
                    declare_covering: declared,
                    ..PlacesFile::default()
                },
            );
            let mut src = GeoparquetSource::new(&path, &ReadOptions::default());
            // Rows sit at x = -123 + i * 0.001, 100 per row group. The
            // clip covers rows 250..=349: groups 2 and 3.
            src.set_clip(Some(Rect::new(
                geo::Coord {
                    x: -122.7501,
                    y: 44.0,
                },
                geo::Coord {
                    x: -122.6509,
                    y: 46.0,
                },
            )));
            let hits = rows(&mut src);
            let ctx = format!("float32={float32} declared={declared}");
            assert_eq!(hits.len(), 100, "{ctx}");
            assert_eq!(hits[0].key, "place-0250", "{ctx}");
            assert_eq!(hits[99].key, "place-0349", "{ctx}");
            let stats = src.stats();
            assert_eq!(stats.row_groups_total, Some(10), "{ctx}");
            assert_eq!(
                stats.row_groups_read,
                Some(2),
                "{ctx}: 8 of 10 groups pruned"
            );
            assert_eq!(stats.rows_scanned, 200, "{ctx}");
            assert_eq!(stats.rows_clipped, 100, "{ctx}");

            // A clip that misses the file reads no row group at all.
            src.set_clip(Some(Rect::new(
                geo::Coord { x: 10.0, y: 10.0 },
                geo::Coord { x: 11.0, y: 11.0 },
            )));
            assert!(rows(&mut src).is_empty());
            assert_eq!(src.stats().row_groups_read, Some(0), "{ctx}");
            assert_eq!(src.stats().rows_scanned, 0, "{ctx}");

            // Without a clip everything is read.
            src.set_clip(None);
            assert_eq!(rows(&mut src).len(), 1000);
            assert_eq!(src.stats().row_groups_read, Some(10), "{ctx}");
        }
    }

    #[test]
    fn null_bboxes_are_kept_and_block_pruning() {
        let dir = tempfile::tempdir().unwrap();
        let path = file(
            dir.path(),
            PlacesFile {
                null_bbox_every: Some(50),
                ..PlacesFile::default()
            },
        );
        let mut src = GeoparquetSource::new(&path, &ReadOptions::default());
        src.set_clip(Some(Rect::new(
            geo::Coord {
                x: -122.7501,
                y: 44.0,
            },
            geo::Coord {
                x: -122.6509,
                y: 46.0,
            },
        )));
        let hits = rows(&mut src);
        // 100 in the box (two of them with a null bbox) plus the other 18
        // rows whose bbox is null: the reader cannot rule them out, so the
        // caller's exact test gets to.
        assert_eq!(hits.len(), 118);
        assert_eq!(
            src.stats().row_groups_read,
            Some(10),
            "statistics that skip nulls cannot vouch for a row group"
        );
    }

    #[test]
    fn the_projection_hint_limits_what_is_decoded() {
        let dir = tempfile::tempdir().unwrap();
        let path = file(dir.path(), PlacesFile::default());
        let opts = ReadOptions {
            columns: Some(vec!["confidence".into(), "no_such_column".into()]),
            ..Default::default()
        };
        let mut src = GeoparquetSource::new(&path, &opts);
        let all = rows(&mut src);
        let a = &all[0];
        assert_eq!(a.key, "place-0000", "the id still keys the feature");
        assert_eq!(
            a.props.keys().collect::<Vec<_>>(),
            ["confidence"],
            "only the requested column is a property"
        );
        // The covering column is yielded when asked for by name.
        let opts = ReadOptions {
            columns: Some(vec!["bbox".into()]),
            ..Default::default()
        };
        let all = rows(&mut GeoparquetSource::new(&path, &opts));
        assert!(all[0].props["bbox"].is_object());
    }

    #[test]
    fn dotted_paths_prune_struct_and_list_siblings_before_fetch() {
        let dir = tempfile::tempdir().unwrap();
        let path = file(dir.path(), PlacesFile::default());
        let mut source = GeoparquetSource::new(&path, &ReadOptions::default());
        source.set_columns(Some(vec!["names".into(), "addresses".into()]));
        let bytes = |src: &mut GeoparquetSource<std::fs::File>| {
            src.data_ranges()
                .unwrap()
                .iter()
                .map(|r| r.end - r.start)
                .sum::<u64>()
        };
        let broad = bytes(&mut source);
        source.set_columns(Some(vec![
            "names.primary".into(),
            "addresses.locality".into(),
        ]));
        assert!(bytes(&mut source) < broad);
        let features = rows(&mut source);
        assert_eq!(features[1].key, "place-0001");
        assert_eq!(features[1].props["names"], json!({"primary":"Place 1"}));
        assert_eq!(
            features[1].props["addresses"],
            json!([{"locality":"Portland"}])
        );
        assert!(!features[2].props.contains_key("names"));
    }

    #[test]
    fn batches_stream() {
        let dir = tempfile::tempdir().unwrap();
        let path = file(
            dir.path(),
            PlacesFile {
                rows: 6000,
                ..PlacesFile::default()
            },
        );
        let mut src = GeoparquetSource::new(&path, &ReadOptions::default());
        {
            let mut it = src.features().unwrap();
            assert_eq!(it.next().unwrap().unwrap().key, "place-0000");
        }
        let scanned = src.stats().rows_scanned;
        assert!(
            (1..=1024).contains(&scanned),
            "one batch was decoded, not the 6000-row file ({scanned} rows)"
        );
    }

    #[test]
    fn the_crs_comes_from_the_geo_metadata() {
        let crs_of = |crs: Option<&str>| {
            let dir = tempfile::tempdir().unwrap();
            let path = file(
                dir.path(),
                PlacesFile {
                    rows: 2,
                    crs: crs.map(str::to_string),
                    ..PlacesFile::default()
                },
            );
            let declared = GeoparquetSource::new(&path, &ReadOptions::default()).schema();
            let assumed = GeoparquetSource::new(
                &path,
                &ReadOptions {
                    assume_crs: Some(Crs::Epsg(2269)),
                    ..Default::default()
                },
            )
            .schema()
            .unwrap()
            .crs;
            assert_eq!(
                assumed,
                Some(Crs::Epsg(2269)),
                "the caller's CRS always wins"
            );
            declared.map(|s| s.crs)
        };
        assert_eq!(crs_of(None).unwrap(), Some(Crs::Wgs84));
        assert_eq!(
            crs_of(Some("null")).unwrap(),
            None,
            "explicit null: undeclared"
        );
        assert_eq!(
            crs_of(Some(
                r#"{"type":"ProjectedCRS","name":"WGS 84 / UTM zone 10N","id":{"authority":"EPSG","code":32610}}"#
            ))
            .unwrap(),
            Some(Crs::Epsg(32610))
        );
        assert_eq!(
            crs_of(Some(
                r#"{"type":"GeographicCRS","name":"WGS 84 (CRS84)","id":{"authority":"OGC","code":"CRS84"}}"#
            ))
            .unwrap(),
            Some(Crs::Wgs84)
        );
        assert_eq!(
            crs_of(Some(r#"{"type":"GeographicCRS","name":"WGS 84"}"#)).unwrap(),
            Some(Crs::Wgs84)
        );
        assert_eq!(
            crs_of(Some(r#""EPSG:3857""#)).unwrap(),
            Some(Crs::Epsg(3857))
        );
        let err = crs_of(Some(r#"{"type":"EngineeringCRS","name":"Site grid"}"#)).unwrap_err();
        assert!(err.to_string().contains("--srid"), "{err}");
        assert!(err.to_string().contains("Site grid"), "{err}");
    }

    #[test]
    fn a_file_without_geo_metadata_is_read_with_the_crs_undeclared() {
        let dir = tempfile::tempdir().unwrap();
        let path = file(
            dir.path(),
            PlacesFile {
                rows: 5,
                geo_metadata: false,
                ..PlacesFile::default()
            },
        );
        let mut src = GeoparquetSource::new(&path, &ReadOptions::default());
        assert_eq!(src.schema().unwrap().crs, None);
        assert_eq!(rows(&mut src).len(), 5);
    }

    #[test]
    fn a_bad_geometry_is_one_error_and_the_stream_carries_on() {
        let dir = tempfile::tempdir().unwrap();
        let path = file(
            dir.path(),
            PlacesFile {
                rows: 10,
                bad_wkb_at: Some(4),
                null_geometry_at: Some(6),
                ..PlacesFile::default()
            },
        );
        let mut src = GeoparquetSource::new(&path, &ReadOptions::default());
        let items: Vec<_> = src.features().unwrap().collect();
        assert_eq!(items.len(), 9, "the null geometry is not a feature");
        let errors: Vec<_> = items.iter().filter_map(|r| r.as_ref().err()).collect();
        assert_eq!(errors.len(), 1);
        assert!(crate::is_record_error(errors[0]));
        assert!(
            errors[0].to_string().contains("place-0004"),
            "{}",
            errors[0]
        );
        assert_eq!(items[8].as_ref().unwrap().key, "place-0009");
        assert_eq!(src.stats().rows_without_geometry, 1);

        // A source whose schema requires a geometry names the row instead.
        src.require_geometry();
        let items: Vec<_> = src.features().unwrap().collect();
        assert_eq!(items.len(), 10);
        let e = items[6].as_ref().unwrap_err();
        assert!(crate::is_record_error(e));
        assert!(e.to_string().contains("'place-0006'"), "{e}");
        assert_eq!(src.stats().rows_without_geometry, 1);
    }

    /// The remote-read seam: any `ChunkReader` will do.
    #[test]
    fn any_chunk_reader_can_back_the_source() {
        let dir = tempfile::tempdir().unwrap();
        let path = file(dir.path(), PlacesFile::default());
        let bytes = bytes::Bytes::from(std::fs::read(&path).unwrap());
        let opens = Arc::new(AtomicU64::new(0));
        let counter = opens.clone();
        let mut src = GeoparquetSource::from_opener(
            "memory://places",
            move || {
                counter.fetch_add(1, Ordering::Relaxed);
                Ok(bytes.clone())
            },
            &ReadOptions::default(),
        );
        assert_eq!(src.schema().unwrap().feature_count, Some(1000));
        assert_eq!(rows(&mut src).len(), 1000);
        assert_eq!(
            opens.load(Ordering::Relaxed),
            2,
            "one open for the footer (cached), one for the pass"
        );
    }

    /// A remote caller that fetches exactly `data_ranges` before it
    /// streams never misses: every `get_bytes` of the decode pass lands
    /// in one of the planned ranges.
    #[test]
    fn data_ranges_cover_every_read_of_the_pass() {
        use parquet::file::reader::{ChunkReader, Length};
        use std::ops::Range;
        use std::sync::Mutex;

        /// Serves the whole file, and records every range asked for.
        #[derive(Clone)]
        struct Recorded {
            bytes: bytes::Bytes,
            asked: Arc<Mutex<Vec<Range<u64>>>>,
        }
        impl Length for Recorded {
            fn len(&self) -> u64 {
                self.bytes.len() as u64
            }
        }
        impl ChunkReader for Recorded {
            type T = std::io::Cursor<bytes::Bytes>;
            fn get_read(&self, start: u64) -> parquet::errors::Result<Self::T> {
                Ok(std::io::Cursor::new(self.bytes.slice(start as usize..)))
            }
            fn get_bytes(
                &self,
                start: u64,
                length: usize,
            ) -> parquet::errors::Result<bytes::Bytes> {
                self.asked
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .push(start..start + length as u64);
                ChunkReader::get_bytes(&self.bytes, start, length)
            }
        }

        let dir = tempfile::tempdir().unwrap();
        let path = file(dir.path(), PlacesFile::default());
        let asked: Arc<Mutex<Vec<Range<u64>>>> = Arc::new(Mutex::new(Vec::new()));
        let mut src = GeoparquetSource::from_opener(
            "recorded",
            {
                let bytes = bytes::Bytes::from(std::fs::read(&path).unwrap());
                let asked = asked.clone();
                move || {
                    Ok(Recorded {
                        bytes: bytes.clone(),
                        asked: asked.clone(),
                    })
                }
            },
            &ReadOptions::default(),
        );
        src.set_clip(Some(Rect::new(
            geo::Coord {
                x: -122.7501,
                y: 44.0,
            },
            geo::Coord {
                x: -122.6509,
                y: 46.0,
            },
        )));
        src.set_columns(Some(vec!["confidence".into()]));
        let ranges = src.data_ranges().unwrap();
        assert!(!ranges.is_empty());
        // Only the decode pass is judged: the footer reads above were the
        // remote caller's `open`, not the stream.
        asked.lock().unwrap_or_else(|e| e.into_inner()).clear();
        let hits = rows(&mut src);
        assert_eq!(hits.len(), 100);
        assert_eq!(
            hits[0].key, "place-0250",
            "the clip did what it was expected to"
        );
        // Every range the decode pass asked for sits inside one planned
        // range (the footer was read before, by `data_ranges`/`schema`).
        for r in asked.lock().unwrap_or_else(|e| e.into_inner()).iter() {
            assert!(
                ranges.iter().any(|p| p.start <= r.start && r.end <= p.end),
                "read {r:?} outside every planned range {ranges:?}"
            );
        }

        // The plan names the row groups behind the ranges, and weighs
        // them; a clip that leaves no row group plans nothing, so a
        // caller reading many part files drops such a file on its footer.
        let plan = src.data_plan().unwrap();
        assert_eq!(plan.ranges, ranges);
        assert_eq!(
            plan.bytes(),
            ranges.iter().map(|r| r.end - r.start).sum::<u64>()
        );
        assert!(plan.row_groups_read > 0 && plan.row_groups_read <= plan.row_groups);
        src.set_clip(Some(Rect::new(
            geo::Coord { x: 10.0, y: 10.0 },
            geo::Coord { x: 11.0, y: 11.0 },
        )));
        let elsewhere = src.data_plan().unwrap();
        assert_eq!(
            (elsewhere.row_groups, elsewhere.row_groups_read),
            (plan.row_groups, 0)
        );
        assert!(elsewhere.ranges.is_empty() && elsewhere.bytes() == 0);
    }

    #[test]
    fn not_parquet_and_wrong_encodings_say_so() {
        let dir = tempfile::tempdir().unwrap();
        let junk = dir.path().join("junk.parquet");
        std::fs::write(&junk, b"this is not a parquet file at all").unwrap();
        let err = GeoparquetSource::new(&junk, &ReadOptions::default())
            .schema()
            .unwrap_err();
        assert!(err.to_string().contains("not a Parquet file"), "{err}");
        let path = file(
            dir.path(),
            PlacesFile {
                rows: 2,
                encoding: "point".into(),
                ..PlacesFile::default()
            },
        );
        let err = GeoparquetSource::new(&path, &ReadOptions::default())
            .schema()
            .unwrap_err();
        assert!(err.to_string().contains("WKB only"), "{err}");
    }
}
