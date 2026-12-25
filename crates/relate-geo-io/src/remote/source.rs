//! The remote GeoParquet [`FeatureSource`]: one object or many, planned
//! from their footers and streamed in order.
//!
//! With a clip, [`RemoteSource::features`] first **plans** every object,
//! eight at a time: fetch the footer, prune row groups on the covering
//! statistics, fetch the covering columns of the survivors and test every
//! row's bbox. What is left is, per object, the row groups that hold at
//! least one row in the clip and the rows to take from each. Only then
//! does it **stream**: the projected column chunks of those row groups
//! are fetched ahead (merged range requests) and decoded with the row
//! selection, one bounded batch of row groups at a time.

use arrow_array::BooleanArray;
use geo::Rect;
use parquet::arrow::arrow_reader::{
    ArrowReaderMetadata, ArrowReaderOptions, ParquetRecordBatchReaderBuilder, RowSelection,
    RowSelector,
};
use parquet::arrow::ProjectionMask;
use relate_geo::crs::Crs;
use relate_geo::model::Feature;
use std::collections::VecDeque;
use std::io;
use std::ops::Range;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use super::{parallel, RangeReader, Traffic, DEFAULT_TAIL, MAX_TAIL, WORKERS};
use crate::geoparquet::{
    clip_mask, covering_leaves, layout_of, projection_mask, row_group_box, schema_of, Counters,
    Layout, Rows,
};
use crate::{
    fatal, is_record_error, rects_intersect, FeatureIter, FeatureSource, ReadOptions, ReadStats,
    Schema,
};

/// Compressed bytes of column chunks fetched ahead for one decode batch.
const UNIT_BYTES: u64 = 64 * 1024 * 1024;
/// A single row group larger than this is not fetched ahead whole; the
/// decoder's reads fetch it window by window instead.
const PREFETCH_LIMIT: u64 = 512 * 1024 * 1024;

/// One object to read.
#[derive(Debug, Clone)]
pub(crate) struct Entry {
    /// The HTTP(S) URL.
    pub(crate) url: String,
    /// The name used in messages (the key below the prefix).
    pub(crate) name: String,
}

/// An object whose footer has been read.
#[derive(Clone)]
struct Opened {
    reader: RangeReader,
    meta: ArrowReaderMetadata,
}

/// What a read touched, shared with the planning threads.
#[derive(Default)]
struct Tally {
    files: AtomicU64,
    files_read: AtomicU64,
    row_groups: AtomicU64,
    row_groups_read: AtomicU64,
    row_groups_matched: AtomicU64,
}

impl Tally {
    fn reset(&self) {
        for counter in [
            &self.files,
            &self.files_read,
            &self.row_groups,
            &self.row_groups_read,
            &self.row_groups_matched,
        ] {
            counter.store(0, Ordering::Relaxed);
        }
    }
}

/// A row group to decode, and which of its rows.
struct Group {
    index: usize,
    /// `None`: every row.
    selection: Option<RowSelection>,
}

/// One object, planned: the row groups worth fetching.
struct FilePlan {
    name: String,
    reader: RangeReader,
    meta: ArrowReaderMetadata,
    layout: Layout,
    groups: VecDeque<Group>,
    /// The rows were already counted as scanned by the bbox test.
    filtered: bool,
}

/// Everything a plan or a stream needs besides the object itself.
#[derive(Clone)]
struct Context {
    opts: ReadOptions,
    traffic: Arc<Traffic>,
    counters: Arc<Counters>,
    tally: Arc<Tally>,
    /// The smallest footer seen so far (`u64::MAX`: none yet), from which
    /// the tail to ask the next object for is guessed.
    smallest_footer: Arc<AtomicU64>,
    /// Whether errors name the object (a source of several).
    many: bool,
}

impl Context {
    fn open(&self, entry: &Entry) -> io::Result<Opened> {
        // The tail to ask for. A guess that is too small costs a second
        // request for exactly the missing bytes; one that is too large
        // costs bytes nobody needs, on every object. Footers are most of
        // what a clipped read of a large dataset downloads, so guess low:
        // a little more than the smallest footer seen. Part files with
        // like-sized footers then take one request each, and a dataset
        // whose footers vary takes two per object and no wasted bytes.
        let tail = match self.smallest_footer.load(Ordering::Relaxed) {
            u64::MAX => DEFAULT_TAIL,
            smallest => (smallest + smallest / 8 + 4096).min(MAX_TAIL),
        };
        let reader = RangeReader::open_counted(entry.url.clone(), tail, self.traffic.clone())?;
        if reader.footer_len() > 0 {
            self.smallest_footer
                .fetch_min(reader.footer_len(), Ordering::Relaxed);
        }
        let meta = ArrowReaderMetadata::load(&reader, ArrowReaderOptions::new())
            .map_err(|e| fatal(format!("{}: not a Parquet file: {e}", entry.name)))?;
        // The footer is parsed; its bytes are not needed again.
        reader.release();
        Ok(Opened { reader, meta })
    }

    fn named(&self, name: &str, e: io::Error) -> io::Error {
        if self.many && !e.to_string().contains(name) {
            io::Error::new(e.kind(), format!("{name}: {e}"))
        } else {
            e
        }
    }

    /// Plan one object: `None` when no row of it can be in the clip.
    fn plan(&self, entry: &Entry, opened: Option<Opened>) -> io::Result<Option<FilePlan>> {
        let Opened { reader, meta } = match opened {
            Some(o) => o,
            None => self.open(entry)?,
        };
        let layout = layout_of(&meta)?;
        let parquet = meta.metadata().clone();
        let total = parquet.num_row_groups();
        self.tally.files.fetch_add(1, Ordering::Relaxed);
        self.tally
            .row_groups
            .fetch_add(total as u64, Ordering::Relaxed);

        let covering = layout
            .covering
            .clone()
            .and_then(|c| covering_leaves(&parquet, &c).map(|leaves| (c, leaves)));
        let (groups, filtered) = match (self.opts.clip, covering) {
            (None, _) => (all_groups(total), false),
            (Some(_), None) => {
                // Nothing to prune or filter on: the clip cannot limit
                // what is downloaded, so this is a full read.
                if !self.opts.allow_full_remote {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidInput,
                        format!(
                            "{}: the file has no covering bbox column, so --bbox cannot limit \
                             what is downloaded ({} MB); a remote read of all of it must be \
                             allowed explicitly",
                            entry.name,
                            reader.size().div_ceil(1_000_000)
                        ),
                    ));
                }
                (all_groups(total), false)
            }
            (Some(clip), Some((covering, leaves))) => {
                let keep: Vec<usize> = parquet
                    .row_groups()
                    .iter()
                    .enumerate()
                    .filter(|(_, rg)| {
                        row_group_box(rg, leaves).is_none_or(|b| rects_intersect(&b, &clip))
                    })
                    .map(|(i, _)| i)
                    .collect();
                self.tally
                    .row_groups_read
                    .fetch_add(keep.len() as u64, Ordering::Relaxed);
                if keep.is_empty() {
                    return Ok(None);
                }
                // The covering columns of the surviving groups, in a few
                // merged requests; then every row's bbox against the clip.
                let ranges: Vec<Range<u64>> = keep
                    .iter()
                    .flat_map(|rg| leaves.map(|leaf| chunk_range(&parquet, *rg, leaf)))
                    .collect();
                reader.prefetch(&ranges)?;
                let descr = parquet.file_metadata().schema_descr_ptr();
                let mut groups = VecDeque::new();
                for rg in keep {
                    let batches = ParquetRecordBatchReaderBuilder::new_with_metadata(
                        reader.clone(),
                        meta.clone(),
                    )
                    .with_projection(ProjectionMask::leaves(&descr, leaves))
                    .with_row_groups(vec![rg])
                    .build()
                    .map_err(|e| fatal(format!("{}: {e}", entry.name)))?;
                    let mut masks: Vec<BooleanArray> = Vec::new();
                    for batch in batches {
                        let batch = batch.map_err(|e| fatal(format!("{}: {e}", entry.name)))?;
                        let mask = clip_mask(&batch, &covering, &clip);
                        self.counters
                            .scanned
                            .fetch_add(batch.num_rows() as u64, Ordering::Relaxed);
                        self.counters
                            .clipped
                            .fetch_add(mask.false_count() as u64, Ordering::Relaxed);
                        masks.push(mask);
                    }
                    let selection = RowSelection::from_filters(&masks);
                    if selection.selects_any() {
                        groups.push_back(Group {
                            index: rg,
                            selection: Some(selection),
                        });
                    }
                }
                reader.release();
                (groups, true)
            }
        };
        if !filtered {
            // Nothing was pruned: every row group is read.
            self.tally
                .row_groups_read
                .fetch_add(groups.len() as u64, Ordering::Relaxed);
        }
        self.tally
            .row_groups_matched
            .fetch_add(groups.len() as u64, Ordering::Relaxed);
        if groups.is_empty() {
            return Ok(None);
        }
        Ok(Some(FilePlan {
            name: entry.name.clone(),
            reader,
            meta,
            layout,
            groups,
            filtered,
        }))
    }
}

fn all_groups(total: usize) -> VecDeque<Group> {
    (0..total)
        .map(|index| Group {
            index,
            selection: None,
        })
        .collect()
}

/// The byte range of one column chunk (dictionary page included).
fn chunk_range(
    parquet: &parquet::file::metadata::ParquetMetaData,
    row_group: usize,
    leaf: usize,
) -> Range<u64> {
    let (start, len) = parquet.row_group(row_group).column(leaf).byte_range();
    start..start + len
}

/// A remote GeoParquet source: one object, or several read as one stream.
pub(crate) struct RemoteSource {
    label: String,
    entries: Vec<Entry>,
    context: Context,
    /// The first object's footer, read once for the schema.
    first: Option<Opened>,
    /// An indexed source may have dropped objects for a previous clip.
    reselect: bool,
}

impl RemoteSource {
    pub(crate) fn new(
        label: String,
        entries: Vec<Entry>,
        opts: &ReadOptions,
        traffic: Arc<Traffic>,
    ) -> Self {
        let many = entries.len() > 1;
        Self {
            label,
            entries,
            context: Context {
                opts: opts.clone(),
                traffic,
                counters: Arc::new(Counters::default()),
                tally: Arc::new(Tally::default()),
                smallest_footer: Arc::new(AtomicU64::new(u64::MAX)),
                many,
            },
            first: None,
            reselect: false,
        }
    }

    fn refresh(&mut self) -> io::Result<()> {
        if self.reselect {
            self.entries =
                super::entries(&self.label, self.context.opts.clip, &self.context.traffic)?;
            self.first = None;
            self.context.many = self.entries.len() > 1;
            self.reselect = false;
        }
        Ok(())
    }

    fn first(&mut self) -> io::Result<Opened> {
        if let Some(o) = &self.first {
            return Ok(o.clone());
        }
        let entry = &self.entries[0];
        let opened = self
            .context
            .open(entry)
            .map_err(|e| self.context.named(&entry.name, e))?;
        self.first = Some(opened.clone());
        Ok(opened)
    }
}

impl FeatureSource for RemoteSource {
    /// The schema of the first object. For a source of several objects
    /// the feature count and the extent are unknown (they would take
    /// every footer).
    fn schema(&mut self) -> io::Result<Schema> {
        self.refresh()?;
        if self.entries.is_empty() {
            // Every asset of this Overture type was provably disjoint.
            return Ok(Schema {
                format: "GeoParquet",
                crs: Some(Crs::Wgs84),
                feature_count: Some(0),
                ..Schema::default()
            });
        }
        let first = self.first()?;
        let layout = layout_of(&first.meta)?;
        let mut schema = schema_of(&first.meta, &layout, &self.context.opts, &self.label)?;
        if self.context.many {
            schema.feature_count = None;
            schema.extent = None;
        }
        Ok(schema)
    }

    fn set_clip(&mut self, clip: Option<Rect<f64>>) {
        if self.context.opts.clip != clip
            && !self.context.traffic.indexes.lock().unwrap().is_empty()
        {
            self.reselect = true;
        }
        self.context.opts.clip = clip;
    }

    fn set_columns(&mut self, columns: Option<Vec<String>>) {
        self.context.opts.columns = columns;
    }

    fn features(&mut self) -> io::Result<FeatureIter<'_>> {
        if self.context.opts.clip.is_none() && !self.context.opts.allow_full_remote {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!(
                    "{}: a remote read needs --bbox (or the caller must allow a full read)",
                    self.label
                ),
            ));
        }
        self.refresh()?;
        self.context.counters = Arc::new(Counters::default());
        self.context.tally.reset();
        if self.entries.is_empty() {
            return Ok(Box::new(std::iter::empty()));
        }
        let first = self.first()?;
        let context = self.context.clone();
        let crs = layout_of(&first.meta)?.crs;

        let mut plans = VecDeque::new();
        let mut unplanned = VecDeque::new();
        let work: Vec<(Entry, Option<Opened>)> = self
            .entries
            .iter()
            .cloned()
            .zip(std::iter::once(Some(first)).chain(std::iter::repeat(None)))
            .collect();
        if context.opts.clip.is_some() {
            // Every footer, a few at a time; then the files in order.
            let planned = parallel(work, WORKERS, |_, (entry, opened)| {
                context
                    .plan(&entry, opened)
                    .map_err(|e| context.named(&entry.name, e))
            })?;
            plans.extend(planned.into_iter().flatten());
        } else {
            // A full read: each footer when its turn comes.
            unplanned.extend(work);
        }
        Ok(Box::new(RemoteRows {
            context,
            crs,
            plans,
            unplanned,
            current: None,
            rows: None,
            done: false,
        }))
    }

    fn stats(&self) -> ReadStats {
        let c = &self.context;
        let load = |a: &AtomicU64| a.load(Ordering::Relaxed);
        ReadStats {
            indexes: c.traffic.indexes.lock().unwrap().clone(),
            index_bytes: load(&c.traffic.index_bytes),
            files: load(&c.tally.files),
            rows_scanned: load(&c.counters.scanned),
            rows_without_geometry: load(&c.counters.without_geometry),
            rows_clipped: load(&c.counters.clipped),
            row_groups_total: Some(load(&c.tally.row_groups)),
            row_groups_read: Some(load(&c.tally.row_groups_read)),
            row_groups_matched: Some(load(&c.tally.row_groups_matched)),
            files_read: Some(load(&c.tally.files_read)),
            requests: load(&c.traffic.requests),
            bytes_fetched: load(&c.traffic.bytes),
            reused_bytes: load(&c.traffic.reused),
            footer_requests: load(&c.traffic.footer_requests),
            footer_bytes: load(&c.traffic.footer_bytes),
        }
    }
}

/// The stream: plans in order, each decoded a bounded batch of row
/// groups at a time.
struct RemoteRows {
    context: Context,
    /// The first object's CRS; every other object must match it.
    crs: Result<Option<Crs>, String>,
    plans: VecDeque<FilePlan>,
    /// A full read plans each object when its turn comes.
    unplanned: VecDeque<(Entry, Option<Opened>)>,
    current: Option<FilePlan>,
    rows: Option<Rows>,
    done: bool,
}

impl RemoteRows {
    /// Move to the next batch of row groups; `false` at the end.
    fn advance(&mut self) -> io::Result<bool> {
        loop {
            if let Some(plan) = &mut self.current {
                if !plan.groups.is_empty() {
                    let name = plan.name.clone();
                    let rows =
                        next_unit(plan, &self.context).map_err(|e| self.context.named(&name, e))?;
                    self.rows = Some(rows);
                    return Ok(true);
                }
                plan.reader.release();
                self.current = None;
            }
            let plan = match self.plans.pop_front() {
                Some(plan) => plan,
                None => {
                    let Some((entry, opened)) = self.unplanned.pop_front() else {
                        return Ok(false);
                    };
                    match self
                        .context
                        .plan(&entry, opened)
                        .map_err(|e| self.context.named(&entry.name, e))?
                    {
                        Some(plan) => plan,
                        None => continue,
                    }
                }
            };
            if self.context.opts.assume_crs.is_none() && plan.layout.crs != self.crs {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!(
                        "{} is in a different coordinate system from the objects before it; \
                         import them separately",
                        plan.name
                    ),
                ));
            }
            self.context
                .tally
                .files_read
                .fetch_add(1, Ordering::Relaxed);
            self.current = Some(plan);
        }
    }
}

/// Fetch and open the next batch of a plan's row groups.
fn next_unit(plan: &mut FilePlan, context: &Context) -> io::Result<Rows> {
    let parquet = plan.meta.metadata().clone();
    let descr = parquet.file_metadata().schema_descr_ptr();
    let mask = projection_mask(&plan.meta, &plan.layout, &context.opts);
    let leaves: Vec<usize> = (0..descr.num_columns())
        .filter(|leaf| mask.leaf_included(*leaf))
        .collect();
    let group_ranges = |rg: usize| -> Vec<Range<u64>> {
        leaves
            .iter()
            .map(|leaf| chunk_range(&parquet, rg, *leaf))
            .collect()
    };
    let size = |ranges: &[Range<u64>]| ranges.iter().map(|r| r.end - r.start).sum::<u64>();

    // As many row groups as fit the budget; always at least one.
    let mut unit: Vec<Group> = Vec::new();
    let mut ranges: Vec<Range<u64>> = Vec::new();
    let mut bytes = 0u64;
    while let Some(next) = plan.groups.front() {
        let more = group_ranges(next.index);
        let add = size(&more);
        if !unit.is_empty() && bytes + add > UNIT_BYTES {
            break;
        }
        bytes += add;
        ranges.extend(more);
        unit.extend(plan.groups.pop_front());
    }
    // The previous batch's bytes go; this batch's arrive.
    plan.reader.release();
    if bytes <= PREFETCH_LIMIT {
        plan.reader.prefetch(&ranges)?;
    }

    let mut builder =
        ParquetRecordBatchReaderBuilder::new_with_metadata(plan.reader.clone(), plan.meta.clone())
            .with_projection(mask)
            .with_row_groups(unit.iter().map(|g| g.index).collect());
    if unit.iter().any(|g| g.selection.is_some()) {
        let whole = |g: &Group| {
            let rows = parquet.row_group(g.index).num_rows().max(0) as usize;
            RowSelection::from(vec![RowSelector::select(rows)])
        };
        let selection: RowSelection = unit
            .iter()
            .map(|g| g.selection.clone().unwrap_or_else(|| whole(g)))
            .collect();
        builder = builder.with_row_selection(selection);
    }
    let reader = builder.build().map_err(|e| fatal(e.to_string()))?;
    Rows::new(
        reader,
        &plan.layout,
        &context.opts,
        context.counters.clone(),
        plan.filtered,
    )
}

impl Iterator for RemoteRows {
    type Item = io::Result<Feature>;

    fn next(&mut self) -> Option<Self::Item> {
        loop {
            if self.done {
                return None;
            }
            if let Some(rows) = &mut self.rows {
                match rows.next() {
                    Some(Ok(feature)) => return Some(Ok(feature)),
                    Some(Err(e)) => {
                        if !is_record_error(&e) {
                            self.done = true;
                        }
                        let name = self.current.as_ref().map(|p| p.name.as_str()).unwrap_or("");
                        return Some(Err(self.context.named(name, e)));
                    }
                    None => self.rows = None,
                }
            }
            match self.advance() {
                Ok(true) => {}
                Ok(false) => {
                    self.done = true;
                    return None;
                }
                Err(e) => {
                    self.done = true;
                    // A failure of the source, whatever its kind.
                    return Some(Err(if is_record_error(&e) {
                        io::Error::other(e.to_string())
                    } else {
                        e
                    }));
                }
            }
        }
    }
}
