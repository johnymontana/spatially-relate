//! A planned source keeps the same file handle (or range reader and footer)
//! across passes. The theme runners still own projection, filtering and rows.
use super::{err, Plan};
use crate::theme::{check_wgs84, Input};
use geo::Rect;
use relate_geo_io::{
    concatenate, geoparquet::GeoparquetSource, is_remote, remote::RangeReader, resolve_paths,
    FeatureSource, Format, ReadOptions, Schema,
};
use serde_json::json;
use std::{
    fs::File,
    io,
    ops::Range,
    path::{Path, PathBuf},
    sync::Arc,
};

enum Part {
    Local(Arc<File>),
    Remote(RangeReader),
    Document(PathBuf, u64),
}

impl Part {
    fn local(file: &Arc<File>, name: &str, opts: &ReadOptions) -> GeoparquetSource {
        let file = Arc::clone(file);
        GeoparquetSource::from_opener(name, move || file.try_clone(), opts)
    }

    fn remote(
        reader: &RangeReader,
        name: &str,
        opts: &ReadOptions,
    ) -> GeoparquetSource<RangeReader> {
        let reader = reader.clone();
        GeoparquetSource::from_opener(name, move || Ok(reader.clone()), opts)
    }

    fn source(&self, name: &str, opts: &ReadOptions) -> io::Result<Box<dyn FeatureSource>> {
        match self {
            Self::Local(file) => Ok(Box::new(Self::local(file, name, opts))),
            Self::Remote(reader) => Ok(Box::new(Self::remote(reader, name, opts))),
            Self::Document(path, bytes) => {
                if path.metadata()?.len() != *bytes {
                    return Err(io::Error::other("GeoJSON changed during planning"));
                }
                relate_geo_io::open(path, opts)
            }
        }
    }
}

pub(super) struct Dataset {
    label: String,
    parts: Vec<(String, Part)>,
    pub schema: Schema,
    clip: Option<Rect<f64>>,
    fetches: Vec<(RangeReader, Vec<Range<u64>>)>,
}

impl Dataset {
    pub fn inspect(plan: &mut Plan, path: &Path, clip: Option<Rect<f64>>) -> Result<Self, String> {
        let label = path.to_string_lossy();
        let mut parts = Vec::new();
        if is_remote(path) {
            let clip = clip.ok_or("remote preflight requires --bbox or --polygon")?;
            for (name, reader) in plan.budget.open(&label, clip).map_err(err)? {
                parts.push((name, Part::Remote(reader)));
            }
        } else {
            for file in resolve_paths(path).map_err(err)? {
                let handle = File::open(&file).map_err(err)?;
                let bytes = handle.metadata().map_err(err)?.len();
                plan.local(bytes)?;
                let name = file.display().to_string();
                let part = match Format::from_path(&file) {
                    Some(Format::GeoParquet) => Part::Local(Arc::new(handle)),
                    Some(Format::GeoJson) => {
                        plan.whole(bytes)?;
                        Part::Document(file, bytes)
                    }
                    _ => {
                        return Err(format!(
                            "expected GeoParquet or GeoJSON for planning, got {name}"
                        ))
                    }
                };
                parts.push((name, part));
            }
        }
        let mut data = Self {
            label: label.split('?').next().unwrap_or_default().to_string(),
            parts,
            clip,
            schema: Schema::default(),
            fetches: Vec::new(),
        };
        data.schema = data.open(clip, None)?.1;
        Ok(data)
    }

    pub fn project(&mut self, plan: &mut Plan, columns: Option<Vec<String>>) -> Result<(), String> {
        let opts = ReadOptions {
            clip: self.clip,
            columns,
            ..Default::default()
        };
        for (name, part) in &self.parts {
            let (projection, transfer) = match part {
                Part::Document(_, size) => {
                    plan.add_file(
                        json!({"source":name, "uploadBytes":size, "rowUpperBound":null}),
                    )?;
                    continue;
                }
                Part::Local(file) => (Part::local(file, name, &opts).data_plan().map_err(err)?, 0),
                Part::Remote(reader) => {
                    let mut source = Part::remote(reader, name, &opts);
                    if !source.has_covering().map_err(err)? {
                        return Err(format!("{name}: remote file has no covering bbox column"));
                    }
                    let projection = source.data_plan().map_err(err)?;
                    let transfer = reader.transfer_bytes(&projection.ranges);
                    (projection, transfer)
                }
            };
            plan.charge(&projection, transfer)?;
            let bbox = self
                .clip
                .map(|r| [r.min().x, r.min().y, r.max().x, r.max().y]);
            plan.add_file(json!({
                "source":name, "columns":opts.columns, "bbox":bbox, "rowUpperBound":projection.rows,
                "rowGroups":projection.row_groups, "rowGroupsRead":projection.row_groups_read,
                "projectedBytes":projection.bytes(), "transferBytes":transfer,
                "uncompressedBytes":projection.uncompressed_bytes
            }))?;
            if let Part::Remote(reader) = part {
                self.fetches.push((reader.clone(), projection.ranges));
            }
        }
        Ok(())
    }

    pub fn fetch(&self) -> Result<(), String> {
        for (reader, ranges) in &self.fetches {
            reader.prefetch(ranges).map_err(err)?;
        }
        Ok(())
    }
}

impl Input for Dataset {
    fn label(&self) -> String {
        self.label.clone()
    }

    fn open(
        &mut self,
        clip: Option<Rect<f64>>,
        columns: Option<Vec<String>>,
    ) -> Result<(Box<dyn FeatureSource>, Schema), String> {
        if clip != self.clip {
            return Err("the requested bounds changed after planning".into());
        }
        let opts = ReadOptions {
            clip,
            columns,
            ..Default::default()
        };
        let sources: Vec<_> = self
            .parts
            .iter()
            .map(|(name, part)| Ok((name.clone(), part.source(name, &opts)?)))
            .collect::<io::Result<_>>()
            .map_err(err)?;
        let mut source = if sources.is_empty() {
            relate_geo_io::remote::budget::empty_source(&self.label, &opts)
        } else {
            concatenate(sources).map_err(err)?
        };
        let schema = source.schema().map_err(err)?;
        check_wgs84(&schema, &self.label)?;
        Ok((source, schema))
    }
}
