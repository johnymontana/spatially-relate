//! Where the parcels come from: an ordered list of parts, each one
//! normalised file, checked against the contract before a row is read.
//!
//! [`open`] takes a file or a directory. [`crate::release`] lists the parts
//! of a published release from its manifest instead, in the same order,
//! and hands the same [`Part`]s on.

use crate::contract::{self, ON_REQUEST};
use crate::release::{is_release_dir, Release};
use crate::select::Selection;
use geo::Rect;
use relate_geo_io::geoparquet::{DataPlan, GeoparquetSource};
use relate_geo_io::remote::object::ObjectSource;
use relate_geo_io::{is_remote, Column, Crs, FeatureSource, ReadOptions, ReadStats};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::io;
use std::path::{Path, PathBuf};

/// What a part's reader answers beyond its features.
pub trait ParcelFile: FeatureSource {
    fn key_value(&mut self, key: &str) -> io::Result<Option<String>>;
    fn file_columns(&mut self) -> io::Result<Vec<Column>>;
    fn has_covering(&mut self) -> io::Result<bool>;
    /// The read the current clip and projection amount to.
    fn data_plan(&mut self) -> io::Result<DataPlan>;
    fn num_rows(&mut self) -> io::Result<u64>;
    /// Leave out the row groups that miss one of `boxes`.
    fn prune(&mut self, boxes: &[Rect<f64>]) -> io::Result<()>;
    /// The bytes that read would receive from a server.
    fn transfer_bytes(&mut self) -> io::Result<u64> {
        Ok(0)
    }
    /// Ask a server for all of that read, and keep none of it.
    fn request_all(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl ParcelFile for GeoparquetSource {
    fn key_value(&mut self, key: &str) -> io::Result<Option<String>> {
        GeoparquetSource::key_value(self, key)
    }
    fn file_columns(&mut self) -> io::Result<Vec<Column>> {
        GeoparquetSource::file_columns(self)
    }
    fn has_covering(&mut self) -> io::Result<bool> {
        GeoparquetSource::has_covering(self)
    }
    fn data_plan(&mut self) -> io::Result<DataPlan> {
        GeoparquetSource::data_plan(self)
    }
    fn num_rows(&mut self) -> io::Result<u64> {
        GeoparquetSource::num_rows(self)
    }
    fn prune(&mut self, boxes: &[Rect<f64>]) -> io::Result<()> {
        let groups = self.row_groups_meeting(boxes)?;
        self.set_row_groups(Some(groups));
        Ok(())
    }
}

impl ParcelFile for ObjectSource {
    fn key_value(&mut self, key: &str) -> io::Result<Option<String>> {
        self.footer().key_value(key)
    }
    fn file_columns(&mut self) -> io::Result<Vec<Column>> {
        self.footer().file_columns()
    }
    fn has_covering(&mut self) -> io::Result<bool> {
        self.footer().has_covering()
    }
    fn data_plan(&mut self) -> io::Result<DataPlan> {
        self.footer().data_plan()
    }
    fn num_rows(&mut self) -> io::Result<u64> {
        self.footer().num_rows()
    }
    fn prune(&mut self, boxes: &[Rect<f64>]) -> io::Result<()> {
        let groups = self.footer().row_groups_meeting(boxes)?;
        self.set_row_groups(Some(groups));
        Ok(())
    }
    fn transfer_bytes(&mut self) -> io::Result<u64> {
        ObjectSource::transfer_bytes(self)
    }
    fn request_all(&mut self) -> io::Result<()> {
        ObjectSource::request_all(self)
    }
}

/// The licence class whose terms bind data derived from it.
pub const SHARE_ALIKE: &str = "share-alike";

/// One entry of a file's `parcels:sources`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Credit {
    pub id: String,
    pub license_class: String,
    pub license_url: String,
    pub attribution: Option<String>,
    pub retrieved: String,
    pub roll_year: Option<i64>,
}

/// The bytes an import receives of a file beyond those that opening it
/// here cost. They differ for a plan, which fetches the exact footer and
/// so less than the import does in its first request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rest {
    /// The chunks of the columns it reads, and this much more.
    Columns(u64),
    /// This much in all: the import fetches the file whole.
    Whole(u64),
}

/// One normalised file, its footer read and checked.
pub struct Part {
    /// How the part is named in messages: its path below the one given.
    pub name: String,
    /// The size of the file.
    pub bytes: u64,
    /// The columns of the contract that it has.
    pub columns: BTreeSet<String>,
    pub credits: Vec<Credit>,
    pub version: String,
    pub profile: String,
    /// Boxes that a row group must meet to be read, from the index of a
    /// release. The rows are still chosen by their own values.
    pub boxes: Vec<Rect<f64>>,
    pub rest: Rest,
    pub file: Box<dyn ParcelFile>,
}

/// The parts of a source, in release order.
pub struct Source {
    pub label: String,
    pub parts: Vec<Part>,
    /// What the run should warn about, learned from the footers.
    pub warnings: Vec<String>,
    /// How many files `--no-share-alike` left out.
    pub share_alike_left_out: usize,
    /// The release the parts are of, when they were found through one.
    pub release: Option<Release>,
}

pub(crate) fn named(name: &str, e: impl std::fmt::Display) -> String {
    let text = e.to_string();
    if text.contains(name) {
        text
    } else {
        format!("{name}: {text}")
    }
}

/// `part-<n>.parquet`'s number.
fn part_number(name: &str) -> Option<u64> {
    let n = name.strip_prefix("part-")?.strip_suffix(".parquet")?;
    (!n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
        .then(|| n.parse().ok())
        .flatten()
}

/// The part files below `dir` in release order (partitions by path in
/// byte order, parts by number), and the names of other Parquet files.
fn listed(dir: &Path) -> Result<(Vec<PathBuf>, Vec<String>), String> {
    fn walk(
        dir: &Path,
        below: &str,
        parts: &mut Vec<((String, u64), PathBuf)>,
        others: &mut Vec<String>,
    ) -> io::Result<()> {
        for entry in std::fs::read_dir(dir)? {
            let path = entry?.path();
            let name = path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            if name.starts_with(['.', '_']) {
                continue;
            }
            if path.is_dir() {
                walk(&path, &format!("{below}{name}/"), parts, others)?;
            } else if let Some(n) = part_number(&name) {
                parts.push(((below.to_string(), n), path));
            } else if name.ends_with(".parquet") {
                others.push(format!("{below}{name}"));
            }
        }
        Ok(())
    }
    let (mut parts, mut others) = (Vec::new(), Vec::new());
    walk(dir, "", &mut parts, &mut others).map_err(|e| named(&dir.display().to_string(), e))?;
    parts.sort();
    others.sort();
    Ok((parts.into_iter().map(|(_, p)| p).collect(), others))
}

/// Open `path`, a normalised file or a directory of them in the
/// contract's layout, and check every footer. Nothing is written before
/// the last one has passed. `no_share_alike` leaves out each file with a
/// share-alike source.
pub fn open(path: &Path, no_share_alike: bool) -> Result<Source, String> {
    let label = path.display().to_string();
    if is_remote(path) {
        return Err(format!(
            "{label}: the positional PATH_OR_URL names local files only. --release reads a \
             published release by its address"
        ));
    }
    let mut warnings = Vec::new();
    let files = if path.is_dir() {
        if is_release_dir(path) {
            warnings.push(format!(
                "{label} is part of a release. Read as a directory, its files are not held to \
                 its manifest and --provenance stores no release id: use --release for that"
            ));
        }
        let (parts, others) = listed(path)?;
        if parts.is_empty() {
            return Err(format!(
                "{label} holds no part-<n>.parquet file: pass a normalised parcel file, or a \
                 directory laid out as country=/region=/jurisdiction=/part-<n>.parquet"
            ));
        }
        if !others.is_empty() {
            warnings.push(format!(
                "{} Parquet file(s) not named part-<n>.parquet were not read: {}",
                others.len(),
                some(&others)
            ));
        }
        parts
    } else {
        vec![path.to_path_buf()]
    };
    let mut parts = Vec::with_capacity(files.len());
    let mut unknown = BTreeSet::new();
    for file in &files {
        let name = match file.strip_prefix(path) {
            Ok(below) if !below.as_os_str().is_empty() => below.display().to_string(),
            _ => label.clone(),
        };
        let bytes = std::fs::metadata(file).map_err(|e| named(&name, e))?.len();
        let mut reader = GeoparquetSource::new(file, &ReadOptions::default());
        reader.require_geometry();
        parts.push(check(
            name,
            bytes,
            Box::new(reader),
            &mut unknown,
            &mut warnings,
        )?);
    }
    note_unknown(&unknown, &parts, &mut warnings);
    let all = parts.len();
    if no_share_alike {
        parts.retain(|p| p.credits.iter().all(|c| c.license_class != SHARE_ALIKE));
    }
    Ok(Source {
        label,
        share_alike_left_out: all - parts.len(),
        parts,
        warnings,
        release: None,
    })
}

/// Warn about columns that the contract does not have.
pub(crate) fn note_unknown(unknown: &BTreeSet<String>, parts: &[Part], warnings: &mut Vec<String>) {
    if unknown.is_empty() {
        return;
    }
    let unknown: Vec<String> = unknown.iter().cloned().collect();
    warnings.push(format!(
        "columns that schema version {} does not have were ignored: {}",
        parts.last().map(|p| p.version.as_str()).unwrap_or_default(),
        some(&unknown)
    ));
}

/// The first few of a list, and how many more there are.
fn some(names: &[String]) -> String {
    const SHOWN: usize = 5;
    let mut text = names[..names.len().min(SHOWN)].join(", ");
    if names.len() > SHOWN {
        text.push_str(&format!(" and {} more", names.len() - SHOWN));
    }
    text
}

/// Hold one file to the contract.
pub(crate) fn check(
    name: String,
    bytes: u64,
    mut file: Box<dyn ParcelFile>,
    unknown: &mut BTreeSet<String>,
    warnings: &mut Vec<String>,
) -> Result<Part, String> {
    let version = file
        .key_value("parcels:schema")
        .map_err(|e| named(&name, e))?;
    let version = contract::check_version(version.as_deref()).map_err(|e| named(&name, e))?;
    let found = file.file_columns().map_err(|e| named(&name, e))?;
    let mut columns = BTreeSet::new();
    for c in contract::columns() {
        match found.iter().find(|f| f.name == c.name) {
            Some(f) if f.ty == c.ty.read_as() => {
                columns.insert(c.name.to_string());
            }
            Some(f) => {
                let says = |t: Option<relate_geo_io::ColumnType>| t.map_or("binary", |t| t.name());
                return Err(format!(
                    "{name}: the column '{}' is {}, and the parcel schema says {}",
                    c.name,
                    says(f.ty),
                    says(c.ty.read_as())
                ));
            }
            None if c.required => {
                return Err(format!(
                    "{name}: it lacks the column '{}', which the parcel schema requires",
                    c.name
                ))
            }
            None => {}
        }
    }
    unknown.extend(
        found
            .iter()
            .filter(|f| !contract::columns().iter().any(|c| c.name == f.name))
            .map(|f| f.name.clone()),
    );
    if !file.has_covering().map_err(|e| named(&name, e))? {
        return Err(format!(
            "{name}: its 'bbox' column lacks the float fields xmin, ymin, xmax and ymax"
        ));
    }
    let crs = file.schema().map_err(|e| named(&name, e))?.crs;
    if crs != Some(Crs::Wgs84) {
        return Err(format!(
            "{name}: its geometry is not declared as WGS 84 longitude and latitude"
        ));
    }
    let credits = file
        .key_value("parcels:sources")
        .map_err(|e| named(&name, e))?;
    let credits = match credits.as_deref().map(serde_json::from_str) {
        Some(Ok(credits)) => credits,
        _ => {
            warnings.push(format!(
                "{name}: its 'parcels:sources' metadata cannot be read, so the run does not \
                 say where its parcels come from or whom to credit"
            ));
            Vec::new()
        }
    };
    let profile = file
        .key_value("parcels:profile")
        .map_err(|e| named(&name, e))?
        .unwrap_or_default();
    Ok(Part {
        name,
        bytes,
        columns,
        credits,
        version,
        profile,
        boxes: Vec::new(),
        rest: Rest::Columns(0),
        file,
    })
}

/// What reading the source will cost, from the footers.
#[derive(Debug, Default)]
pub struct Cost {
    pub files: Vec<Value>,
    pub upload: u64,
    /// Bytes the read would receive from a server.
    pub transfer: u64,
    pub projected: u64,
    pub uncompressed: u64,
    pub row_upper_bound: u64,
    pub row_groups: u64,
    pub row_groups_read: u64,
}

impl Source {
    /// Ask every part for these columns only, and prune on the clip.
    pub fn narrow(&mut self, columns: &[&str], selection: &Selection) -> Result<(), String> {
        for part in &mut self.parts {
            let present = columns
                .iter()
                .filter(|c| part.columns.contains(**c))
                .map(|c| c.to_string())
                .collect();
            part.file.set_columns(Some(present));
            part.file.set_clip(selection.clip);
            if !part.boxes.is_empty() {
                let pruned = part.file.prune(&part.boxes);
                pruned.map_err(|e| named(&part.name, e))?;
            }
        }
        Ok(())
    }

    pub fn has_column(&self, name: &str) -> bool {
        self.parts.iter().any(|p| p.columns.contains(name))
    }

    /// Weigh the read, and refuse one over a budget (0 is no budget).
    pub fn cost(&mut self, max_transfer: u64, max_decoded: u64) -> Result<Cost, String> {
        let mut cost = Cost::default();
        let within = |flag: &str, used: u64, limit: u64| {
            if limit != 0 && used > limit {
                return Err(format!("{flag} {limit} exceeded by planned use {used}"));
            }
            Ok(())
        };
        let remote = self.release.as_ref().is_some_and(|r| r.files.remote());
        for part in &mut self.parts {
            let plan = part.file.data_plan().map_err(|e| named(&part.name, e))?;
            let transfer = match part.rest {
                Rest::Whole(bytes) => bytes,
                Rest::Columns(more) => part
                    .file
                    .transfer_bytes()
                    .map_err(|e| named(&part.name, e))?
                    .saturating_add(more),
            };
            cost.transfer = cost.transfer.saturating_add(transfer);
            cost.upload = cost.upload.saturating_add(part.bytes);
            cost.projected = cost.projected.saturating_add(plan.bytes());
            cost.uncompressed = cost.uncompressed.saturating_add(plan.uncompressed_bytes);
            cost.row_upper_bound = cost.row_upper_bound.saturating_add(plan.rows);
            cost.row_groups += plan.row_groups;
            cost.row_groups_read += plan.row_groups_read;
            // A release has counted what it read already.
            let read = match &self.release {
                Some(r) => r.files.received().saturating_add(cost.transfer),
                None => cost.upload,
            };
            within("--max-transfer-bytes", read, max_transfer)?;
            within("--max-decoded-bytes", cost.uncompressed, max_decoded)?;
            cost.files.push(json!({
                "source": part.name,
                "uploadBytes": if remote { 0 } else { part.bytes },
                "transferBytes": transfer,
                "rowUpperBound": plan.rows,
                "rowGroups": plan.row_groups,
                "rowGroupsRead": plan.row_groups_read,
                "projectedBytes": plan.bytes(),
                "uncompressedBytes": plan.uncompressed_bytes,
            }));
        }
        if let Some(release) = &self.release {
            cost.upload = release.files.uploaded();
        }
        Ok(cost)
    }

    /// Ask for the columns of every part, so that a supply notes them all
    /// in one round.
    pub fn request_all(&mut self) -> Result<(), String> {
        let mut waiting = None;
        for part in &mut self.parts {
            match part.file.request_all() {
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => waiting = Some(e),
                other => other.map_err(|e| named(&part.name, e))?,
            }
        }
        waiting.map_or(Ok(()), |e| Err(e.to_string()))
    }

    /// What the last pass over the parts read.
    pub fn stats(&self) -> ReadStats {
        let mut all = match &self.release {
            Some(release) => release.files.stats(),
            None => ReadStats::default(),
        };
        for part in &self.parts {
            all.merge(&part.file.stats());
        }
        all
    }
}

/// The flag that asks for a column which is only a property on request.
pub fn on_request(column: &str) -> Option<&'static str> {
    ON_REQUEST
        .iter()
        .find(|(name, _)| *name == column)
        .map(|(_, flag)| *flag)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parts_are_in_release_order_and_other_files_are_named() {
        let dir = tempfile::tempdir().unwrap();
        for name in [
            "country=us/region=zz/jurisdiction=2/part-10.parquet",
            "country=us/region=zz/jurisdiction=2/part-2.parquet",
            "country=us/region=zz/jurisdiction=10/part-0.parquet",
            "country=ca/region=zz/jurisdiction=9/part-0.parquet",
            "areas.parquet",
            "manifest.json",
            "_staging/part-0.parquet",
        ] {
            let path = dir.path().join(name);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, "").unwrap();
        }
        let (parts, others) = listed(dir.path()).unwrap();
        let names: Vec<String> = parts
            .iter()
            .map(|p| p.strip_prefix(dir.path()).unwrap().display().to_string())
            .collect();
        assert_eq!(
            names,
            [
                "country=ca/region=zz/jurisdiction=9/part-0.parquet",
                "country=us/region=zz/jurisdiction=10/part-0.parquet",
                "country=us/region=zz/jurisdiction=2/part-2.parquet",
                "country=us/region=zz/jurisdiction=2/part-10.parquet",
            ]
        );
        assert_eq!(others, ["areas.parquet"]);
        assert!(part_number("part-.parquet").is_none() && part_number("part-x.parquet").is_none());
    }

    #[test]
    fn a_url_is_refused_plainly() {
        let e = open(Path::new("https://example.org/parcels/"), false)
            .err()
            .unwrap();
        assert!(e.contains("local files only"), "{e}");
    }

    // ---- files of our own, made from a fixture ---------------------------

    use arrow_array::{Array, ArrayRef, BinaryArray, Int64Array, RecordBatch, StringArray};
    use arrow_schema::{Field, Schema};
    use parquet::arrow::arrow_reader::ParquetRecordBatchReaderBuilder;
    use parquet::arrow::ArrowWriter;
    use parquet::file::metadata::KeyValue;
    use parquet::file::properties::WriterProperties;
    use std::sync::Arc;

    type Columns = Vec<(Arc<Field>, ArrayRef)>;

    const FIXTURE: &str = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../fixtures/parcels/normalised/country=us/region=zz/jurisdiction=99003/part-0.parquet"
    );

    /// The fixture with its columns and metadata edited.
    fn edited(
        dir: &Path,
        edit: impl FnOnce(&mut Columns, &mut Vec<KeyValue>),
    ) -> Result<Source, String> {
        let reader =
            ParquetRecordBatchReaderBuilder::try_new(std::fs::File::open(FIXTURE).unwrap())
                .unwrap();
        let mut metadata = reader
            .metadata()
            .file_metadata()
            .key_value_metadata()
            .unwrap()
            .clone();
        metadata.retain(|kv| kv.key != "ARROW:schema");
        let batch = reader.build().unwrap().next().unwrap().unwrap();
        let mut columns: Columns = batch
            .schema()
            .fields()
            .iter()
            .cloned()
            .zip(batch.columns().iter().cloned())
            .collect();
        edit(&mut columns, &mut metadata);
        let schema = Arc::new(Schema::new(
            columns.iter().map(|c| c.0.clone()).collect::<Vec<_>>(),
        ));
        let arrays = columns.into_iter().map(|c| c.1).collect();
        let batch = RecordBatch::try_new(schema.clone(), arrays).unwrap();
        let path = dir.join("part-0.parquet");
        let properties = WriterProperties::builder()
            .set_key_value_metadata(Some(metadata))
            .build();
        let out = std::fs::File::create(&path).unwrap();
        let mut writer = ArrowWriter::try_new(out, schema, Some(properties)).unwrap();
        writer.write(&batch).unwrap();
        writer.close().unwrap();
        open(&path, false)
    }

    fn replace(columns: &mut Columns, name: &str, array: ArrayRef) {
        let at = columns.iter().position(|c| c.0.name() == name).unwrap();
        let field = Field::new(name, array.data_type().clone(), true)
            .with_metadata(columns[at].0.metadata().clone());
        columns[at] = (Arc::new(field), array);
    }

    fn set(metadata: &mut [KeyValue], key: &str, value: &str) {
        metadata.iter_mut().find(|kv| kv.key == key).unwrap().value = Some(value.into());
    }

    #[test]
    fn a_file_is_held_to_the_contract() {
        let dir = tempfile::tempdir().unwrap();
        let source = edited(dir.path(), |_, _| {}).unwrap();
        assert!(source.warnings.is_empty(), "{:?}", source.warnings);
        assert_eq!(source.parts[0].credits[0].id, "us-zz-sample");
        assert_eq!(source.parts[0].version, "0.1");

        // A later minor version adds a column, which is ignored by name.
        let source = edited(dir.path(), |columns, metadata| {
            set(metadata, "parcels:schema", "0.2");
            let n = columns[0].1.len();
            let extra: ArrayRef = Arc::new(Int64Array::from(vec![1; n]));
            columns.push((
                Arc::new(Field::new("flood_zone", extra.data_type().clone(), true)),
                extra,
            ));
        })
        .unwrap();
        assert!(
            source.warnings[0].contains("flood_zone"),
            "{:?}",
            source.warnings
        );

        type Edit = fn(&mut Columns, &mut Vec<KeyValue>);
        let refused: [(Edit, &str); 5] = [
            (|_, m| set(m, "parcels:schema", "1.0"), "major version 1"),
            (
                |_, m| m.retain(|kv| kv.key != "parcels:schema"),
                "no 'parcels:schema'",
            ),
            (
                |c, _| c.retain(|c| c.0.name() != "stack_lead"),
                "lacks the column 'stack_lead'",
            ),
            (
                |c, _| {
                    let n = c[0].1.len();
                    replace(c, "total_value", Arc::new(StringArray::from(vec!["1"; n])));
                },
                "'total_value' is string, and the parcel schema says float",
            ),
            (
                |c, _| c.retain(|c| c.0.name() != "bbox"),
                "lacks the column 'bbox'",
            ),
        ];
        for (edit, says) in refused {
            let e = edited(dir.path(), edit).err().unwrap();
            assert!(e.contains(says) && e.contains("part-0.parquet"), "{e}");
        }
        // A missing nullable column is null, not an error.
        let source = edited(dir.path(), |c, _| c.retain(|c| c.0.name() != "tax_year")).unwrap();
        assert!(!source.has_column("tax_year") && source.has_column("tax_amount"));
    }

    #[test]
    fn a_row_with_a_broken_or_missing_geometry_is_skipped_and_named() {
        let dir = tempfile::tempdir().unwrap();
        let mut source = edited(dir.path(), |columns, _| {
            let at = columns
                .iter()
                .position(|c| c.0.name() == "geometry")
                .unwrap();
            let old = columns[at].1.clone();
            let old = old.as_any().downcast_ref::<BinaryArray>().unwrap();
            let broken: Vec<Option<&[u8]>> = (0..old.len())
                .map(|i| match i {
                    4 => None,
                    6 => Some(b"junk".as_slice()),
                    _ => Some(old.value(i)),
                })
                .collect();
            replace(columns, "geometry", Arc::new(BinaryArray::from(broken)));
        })
        .unwrap();
        let selection = Selection::default();
        source.narrow(&["key"], &selection).unwrap();
        let mut window =
            crate::select::Windowed::new(&mut source.parts, &selection, 0, None, false);
        assert_eq!(window.by_ref().count(), 10);
        let skips = window.take_skips();
        assert_eq!(skips.reasons.len(), 2);
        assert!(skips.reasons.iter().all(|r| r.contains("us/99003/")));
        assert!(skips.reasons[0].contains("no geometry"), "{skips:?}");
        drop(window);
        let mut window = crate::select::Windowed::new(&mut source.parts, &selection, 0, None, true);
        assert_eq!(window.by_ref().count(), 4);
        assert!(window.fatal.unwrap().contains("no geometry (--strict)"));
    }
}
