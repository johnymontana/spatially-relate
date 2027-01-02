//! `parcel-to-graph`: normalised parcel files into the `Parcel` shape of
//! `docs/conventions.md`.
//!
//! - [`contract`]: the parcel schema, the area kinds, the owner key.
//! - [`source`]: the ordered parts of a source, each checked against the
//!   contract before anything is written.
//! - [`release`]: the parts of a published release, found through its
//!   manifest and its area index, [`areas`].
//! - [`select`]: the areas, the box, the polygon and the window.
//! - [`shape`]: what one parcel becomes.
//! - this module: the envelope, the run, `--list-areas` and `--plan`.
//!
//! A run reads up to [`CHUNK`] parcels, writes them, then writes their
//! owners, assessments and sales, and only then moves its cursor. A run
//! the store stops part way continues from the start of the chunk that
//! did not land, and `MERGE` makes the overlap harmless.

#![deny(unused_must_use)]

pub mod areas;
pub mod contract;
pub mod release;
pub mod select;
pub mod shape;
pub mod source;
#[cfg(test)]
#[path = "../../../crates/relate-geo-io/src/remote/test_server.rs"]
mod test_server;

use areas::{Kind, Matching, LISTED};
use relate_geo_child::statements::{self, parcels};
use relate_geo_child::upload::Upload;
use relate_geo_child::Session;
use relate_geo_io::remote::supply::Supply;
use relate_geo_io::Window;
use release::Address;
use select::{Selection, Windowed};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use shape::{Shape, DEFAULT_LABEL};
use source::{Credit, Source};
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::PathBuf;
use std::sync::Arc;

/// Parcels per round of writes, which is also the host's rows per call.
const CHUNK: usize = 1000;
/// … and their row bytes, under the host's 8 MiB per call with the
/// largest row still to come.
const CHUNK_BYTES: u64 = 6 * 1024 * 1024;
/// Memory to open a store, per parcel: 2.9 GB per million parcels,
/// measured on one US state.
const OPEN_BYTES_PER_PARCEL: u64 = 2_900;
/// Selectors named in its one-line report.
const NAMED_SELECTORS: usize = 40;

/// The request envelope: the manifest's flags verbatim (kebab-case).
#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub struct Envelope {
    /// One normalised GeoParquet file, or a directory of them in the
    /// contract's layout.
    #[serde(
        rename = "PATH_OR_URL",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub path_or_url: Option<String>,
    /// The address of a published release, or of the base of several: an
    /// https address or a local directory.
    #[serde(default)]
    pub release: String,
    /// `<country>/<kind>/<code>`; a parcel in any of them passes.
    #[serde(default)]
    pub area: Vec<String>,
    /// `minLon,minLat,maxLon,maxLat`.
    #[serde(default)]
    pub bbox: String,
    /// WKT or GeoJSON text, or a file that holds either.
    #[serde(default)]
    pub polygon: String,
    /// Leave out the files whose sources are share-alike.
    #[serde(default)]
    pub no_share_alike: bool,
    /// List the area codes of the selected parcels, and write nothing.
    #[serde(default)]
    pub list_areas: bool,
    /// With `--list-areas` and `--release`: list the areas whose name
    /// contains this.
    #[serde(default)]
    pub area_name: String,
    /// Parcels per run (0 = all).
    #[serde(default)]
    pub max_rows: i64,
    /// The first parcel of this run, counted after the selection.
    #[serde(default)]
    pub offset: i64,
    #[serde(default = "default_label")]
    pub label: String,
    /// The property groups or columns to keep (empty = all).
    #[serde(default)]
    pub field: Vec<String>,
    /// Also write `(:Owner)` nodes, where the file holds names.
    #[serde(default)]
    pub owners: bool,
    /// Also write `(:Assessment)` nodes.
    #[serde(default)]
    pub history: bool,
    /// Also write `(:Sale)` nodes.
    #[serde(default)]
    pub sales: bool,
    /// Keep the unmapped source columns as `raw`.
    #[serde(default)]
    pub raw_props: bool,
    /// Keep the day the source was retrieved.
    #[serde(default)]
    pub provenance: bool,
    /// Simplification tolerance in metres (0 = none).
    #[serde(default)]
    pub simplify_m: i64,
    /// Skip a parcel with more vertices than this (0 = no cap).
    #[serde(default = "default_max_vertices")]
    pub max_vertices: i64,
    /// `--plan` and the execution ceilings.
    #[serde(flatten)]
    pub upload: Upload,
    /// Fail on the first record that cannot be read or stored.
    #[serde(default)]
    pub strict: bool,
    /// Print the run summary as one JSON object (handled by the session).
    #[serde(default)]
    pub json: bool,
}

fn default_label() -> String {
    DEFAULT_LABEL.into()
}

fn default_max_vertices() -> i64 {
    50_000
}

/// Where the parcels come from.
#[derive(Debug, PartialEq)]
pub enum Input {
    Path(PathBuf),
    Release(Address),
}

impl Input {
    fn text(&self) -> String {
        match self {
            Self::Path(path) => path.display().to_string(),
            Self::Release(address) => address.text(),
        }
    }
}

/// The validated invocation.
#[derive(Debug)]
pub struct Opts {
    pub input: Input,
    pub selection: Selection,
    /// `--no-share-alike`.
    pub no_share_alike: bool,
    /// What `--area-name` looks for.
    pub area_name: Option<String>,
    pub offset: u64,
    pub limit: Option<u64>,
    pub label: String,
    pub shape: Shape,
    pub max_transfer: u64,
    pub max_decoded: u64,
    pub max_features: u64,
    pub strict: bool,
}

impl Envelope {
    /// Validate the flags. A flag a mode does not read is an error, not a
    /// no-op.
    pub fn opts(&self) -> Result<Opts, String> {
        let path = self.path_or_url.as_deref().unwrap_or_default().trim();
        let release = self.release.trim();
        let input = match (path.is_empty(), release.is_empty()) {
            (false, false) => {
                return Err(
                    "--release and the positional PATH_OR_URL each name a source: give one".into(),
                )
            }
            (true, true) => {
                return Err(
                    "the PATH_OR_URL positional is required, or --release: a normalised parcel \
                     file, a directory laid out as \
                     country=/region=/jurisdiction=/part-<n>.parquet, or the address of a release"
                        .into(),
                )
            }
            (false, true) => Input::Path(PathBuf::from(path)),
            (true, false) => Input::Release(Address::parse(release)?),
        };
        let given = |s: &str| !s.trim().is_empty();
        let area_name = given(&self.area_name).then(|| self.area_name.trim().to_string());
        if area_name.is_some() && !self.list_areas {
            return Err(
                "--area-name searches the list of areas and selects none: it goes with \
                 --list-areas"
                    .into(),
            );
        }
        if area_name.is_some() && release.is_empty() {
            return Err(
                "--area-name needs --release: a parcel file holds the codes of its areas and no \
                 names"
                    .into(),
            );
        }
        if self.list_areas {
            let unread = [
                ("no-share-alike", self.no_share_alike),
                ("plan", self.upload.plan),
                ("max-rows", self.max_rows != 0),
                ("offset", self.offset != 0),
                ("label", self.label != DEFAULT_LABEL),
                ("field", !self.field.is_empty()),
                ("owners", self.owners),
                ("history", self.history),
                ("sales", self.sales),
                ("raw-props", self.raw_props),
                ("provenance", self.provenance),
                ("simplify-m", self.simplify_m != 0),
                ("max-vertices", self.max_vertices != default_max_vertices()),
                ("max-features", self.upload.max_features != 0),
            ];
            if let Some((flag, _)) = unread.iter().find(|(_, given)| *given) {
                return Err(format!(
                    "--list-areas writes nothing, so --{flag} does not apply to it"
                ));
            }
        }
        for (flag, value) in [
            ("max-rows", self.max_rows),
            ("offset", self.offset),
            ("simplify-m", self.simplify_m),
            ("max-vertices", self.max_vertices),
            ("max-transfer-bytes", self.upload.max_transfer_bytes),
            ("max-decoded-bytes", self.upload.max_decoded_bytes),
            ("max-features", self.upload.max_features),
        ] {
            if value < 0 {
                return Err(format!("--{flag} must not be negative"));
            }
        }
        let label = self.label.trim();
        relate_geo_child::ident(label).map_err(|e| format!("--label: {e}"))?;
        if parcels::RECORD_LABELS.contains(&label) || label == "GeoImportRun" {
            return Err(format!(
                "--label {label}: that label holds other records, so parcels need another"
            ));
        }
        let areas = self
            .area
            .iter()
            .map(|a| contract::parse_area(a.trim()))
            .collect::<Result<Vec<_>, _>>()?;
        let bbox = given(&self.bbox)
            .then(|| Window::parse_bbox(self.bbox.trim()))
            .transpose()?;
        let polygons = if given(&self.polygon) {
            select::polygons(&self.polygon)?
        } else {
            Vec::new()
        };
        let selection = Selection::new(areas, bbox, polygons)?;
        if let Input::Release(address) = &input {
            if selection.is_empty() && !self.list_areas {
                return Err(
                    "--release needs --area, --bbox or --polygon: a release is too large to \
                     import whole. --list-areas shows its areas"
                        .into(),
                );
            }
            if self.offset > 0 && address.pinned().is_none() {
                return Err(format!(
                    "--offset counts the parcels of one release, so --release must name it, such \
                     as {}/2027.01",
                    address.text().trim_end_matches('/')
                ));
            }
            if self.upload.plan && self.upload.max_features != 0 {
                return Err(
                    "--max-features counts the rows an import sends, which the plan of a release \
                     cannot know: it reads no parcel. Give it to the import, and --max-rows to \
                     either"
                        .into(),
                );
            }
        }
        Ok(Opts {
            input,
            selection,
            no_share_alike: self.no_share_alike,
            area_name,
            offset: self.offset as u64,
            limit: (self.max_rows > 0).then_some(self.max_rows as u64),
            label: label.to_string(),
            shape: Shape {
                columns: shape::choose(&self.field, self.provenance, self.raw_props)?,
                owners: self.owners,
                history: self.history,
                sales: self.sales,
                simplify_m: self.simplify_m as f64,
                max_vertices: self.max_vertices as usize,
                release: self.provenance.then_some(Value::Null),
            },
            max_transfer: self.upload.max_transfer_bytes as u64,
            max_decoded: self.upload.max_decoded_bytes as u64,
            max_features: self.upload.max_features as u64,
            strict: self.strict,
        })
    }

    /// The selection and the window, as the run record's `window`.
    pub fn window_label(&self) -> String {
        let mut label = format!("offset={}", self.offset);
        if self.max_rows > 0 {
            label.push_str(&format!(" max-rows={}", self.max_rows));
        }
        for area in &self.area {
            label.push_str(&format!(" area={}", area.trim()));
        }
        if !self.bbox.trim().is_empty() {
            label.push_str(&format!(" bbox={}", self.bbox.trim()));
        }
        if !self.polygon.trim().is_empty() {
            // The text may be long, and the run's `args` hold it.
            label.push_str(" polygon");
        }
        if self.no_share_alike {
            label.push_str(" no-share-alike");
        }
        label
    }
}

fn purpose(envelope: &Envelope) -> release::Purpose {
    match (envelope.list_areas, envelope.upload.plan) {
        (true, _) => release::Purpose::List,
        (_, true) => release::Purpose::Plan,
        _ => release::Purpose::Import,
    }
}

fn open(
    opts: &Opts,
    purpose: release::Purpose,
    supply: Option<&Arc<Supply>>,
) -> Result<Source, String> {
    match &opts.input {
        Input::Path(path) => source::open(path, opts.no_share_alike),
        Input::Release(address) => release::open(
            address,
            &opts.selection,
            opts.no_share_alike,
            purpose,
            opts.max_transfer,
            supply,
        ),
    }
}

/// What an import or a listing of a release reads, known once the release
/// has been opened and checked.
pub struct Reads {
    pub release: String,
    pub cost: source::Cost,
    source: Source,
}

impl Reads {
    /// Open the release through `supply`, as far as its footers.
    pub fn of(envelope: &Envelope, supply: &Arc<Supply>) -> Result<Self, String> {
        let opts = envelope.opts()?;
        match &opts.input {
            Input::Release(address) if address.remote() => {}
            _ => return Err("expected --release with the address of a published release".into()),
        }
        let mut source = open(&opts, purpose(envelope), Some(supply))?;
        if envelope.list_areas {
            source.narrow(&area_columns(), &opts.selection)?;
        } else {
            source.narrow(&import_columns(&opts), &opts.selection)?;
        }
        Ok(Self {
            release: source
                .release
                .as_ref()
                .map(|r| r.id.clone())
                .unwrap_or_default(),
            cost: source.cost(opts.max_transfer, opts.max_decoded)?,
            source,
        })
    }

    /// Ask the supply for all of it.
    pub fn request(&mut self) -> Result<(), String> {
        self.source.request_all()
    }
}

/// The columns an import or its plan reads.
fn import_columns(opts: &Opts) -> Vec<&'static str> {
    let mut columns = opts.shape.read();
    columns.extend(opts.selection.columns());
    columns
}

/// The columns that hold a parcel's area codes.
fn area_columns() -> Vec<&'static str> {
    let kinds = contract::area_kinds();
    kinds.iter().map(|k| k.column.as_str()).collect()
}

/// One import, listing or plan over the session.
pub fn import(session: &mut impl Session, envelope: Envelope) -> Result<(), String> {
    run(session, envelope, None)
}

/// The same of a release whose bytes `supply` has. Reads that it lacks end
/// the run, so [`Reads`] finds them out before anything is written.
pub fn import_supplied(
    session: &mut impl Session,
    envelope: Envelope,
    supply: &Arc<Supply>,
) -> Result<(), String> {
    run(session, envelope, Some(supply))
}

fn run(
    session: &mut impl Session,
    envelope: Envelope,
    supply: Option<&Arc<Supply>>,
) -> Result<(), String> {
    // Before validation, so a refused request stores nothing either.
    session.run().read_only = envelope.list_areas || envelope.upload.plan;
    let mut opts = envelope.opts()?;
    session.run().window = envelope.window_label();
    session.run().source = opts.input.text();
    let mut source = open(&opts, purpose(&envelope), supply)?;
    if let Some(release) = &source.release {
        let run = session.run();
        // From here on the run is about this release, whatever is current
        // when the next window runs.
        run.resolve_arg("release", release.address.clone());
        run.source = release.address.clone();
        run.detail("release", release.id.clone());
        run.detail("manifestSha256", release.manifest_sha256.clone());
        if let Some(id) = &mut opts.shape.release {
            *id = json!(release.id);
        }
    }
    for warning in std::mem::take(&mut source.warnings) {
        session.run().warn(warning);
    }
    let versions: BTreeSet<&str> = source.parts.iter().map(|p| p.version.as_str()).collect();
    let profiles: BTreeSet<&str> = source.parts.iter().map(|p| p.profile.as_str()).collect();
    session.run().detail("schemaVersions", json!(versions));
    session.run().detail("profiles", json!(profiles));
    session.run().detail("files", source.parts.len());
    if opts.no_share_alike {
        session
            .run()
            .detail("shareAlikeFilesLeftOut", source.share_alike_left_out);
    }
    if envelope.list_areas {
        list_areas(session, &opts, source)
    } else if envelope.upload.plan && source.release.is_some() {
        plan_release(session, &opts, source)
    } else if envelope.upload.plan {
        plan(session, &opts, source)
    } else {
        load(session, &opts, source)
    }
}

// ---- the import ---------------------------------------------------------

/// Warn about what the run asks for and no file has.
fn note_absent(session: &mut impl Session, opts: &Opts, source: &Source, fields: bool) {
    let has = |name: &str| source.has_column(name);
    let mut absent: Vec<String> = Vec::new();
    if opts.shape.owners && !has("owner_name") && !has("owner_name_2") {
        absent.push("--owners: no file has an owner name column".into());
    }
    for c in &opts.shape.columns {
        if c.name == "raw" && !has("raw") {
            absent.push(
                "--raw-props: no file has the column 'raw', which only the full profile holds"
                    .into(),
            );
        } else if fields && !has(c.name) {
            absent.push(format!("no file has the column '{}'", c.name));
        }
    }
    for warning in absent {
        session.run().warn(warning);
    }
}

/// The run's totals, for the headline.
#[derive(Default)]
struct Tally {
    parcels: u64,
    created: u64,
    owners: u64,
    assessments: u64,
    sales: u64,
}

/// Whether the run sends a row per parcel to take former owner links
/// away. A store with no owner yet has no such link.
fn replaces_owners(session: &mut impl Session, opts: &Opts) -> Result<bool, String> {
    if !opts.shape.owners {
        return Ok(false);
    }
    let statement = parcels::any_owner(&opts.label).map_err(|e| e.to_string())?;
    let found = session
        .read_rows(&statement, json!({}))
        .map_err(String::from)?;
    Ok(!found.is_empty())
}

fn load(session: &mut impl Session, opts: &Opts, mut source: Source) -> Result<(), String> {
    let shape = &opts.shape;
    let geo = |e: relate_geo::Error| e.to_string();
    session.run().detail("label", opts.label.clone());
    let all = contract::columns()
        .iter()
        .filter(|c| c.property.is_some() && source::on_request(c.name).is_none())
        .count();
    let selected = shape
        .columns
        .iter()
        .filter(|c| source::on_request(c.name).is_none())
        .count();
    if !source.parts.is_empty() {
        note_absent(session, opts, &source, selected < all);
    }

    // A label is in one space throughout, and these files are in WGS 84.
    let stored = session
        .read_rows(
            &statements::label_frame(&opts.label).map_err(geo)?,
            json!({}),
        )
        .map_err(String::from)?;
    if let Some(frame) = stored
        .first()
        .and_then(|r| r.get("frame"))
        .and_then(Value::as_str)
    {
        return Err(format!(
            ":{} already holds features in the local frame '{frame}', and parcels are in WGS 84: \
             a label is in one space throughout (use another --label)",
            opts.label
        ));
    }

    source.narrow(&import_columns(opts), &opts.selection)?;
    let cost = source.cost(opts.max_transfer, opts.max_decoded)?;
    session.run().detail("uploadBytes", cost.upload);

    let mut ddl = vec![
        statements::range_index(&opts.label).map_err(geo)?,
        statements::point_index(&opts.label).map_err(geo)?,
    ];
    for (wanted, label) in [
        (shape.owners, "Owner"),
        (shape.history, "Assessment"),
        (shape.sales, "Sale"),
    ] {
        if wanted {
            ddl.push(statements::range_index(label).map_err(geo)?);
        }
    }
    session.ensure_schema(&ddl).map_err(String::from)?;
    let owned = replaces_owners(session, opts)?;

    let merge_parcel = statements::merge_feature(&opts.label, false).map_err(geo)?;
    let unlink = parcels::unlink_former_owners(&opts.label).map_err(geo)?;
    let merge_owner = parcels::merge_owner(&opts.label).map_err(geo)?;
    let merge_assessment = parcels::merge_assessment(&opts.label).map_err(geo)?;
    let merge_sale = parcels::merge_sale(&opts.label).map_err(geo)?;

    let mut tally = Tally::default();
    // The sources the written parcels name, by the file that held them.
    let mut used: BTreeSet<(usize, String)> = BTreeSet::new();
    let next = {
        let mut window = Windowed::new(
            &mut source.parts,
            &opts.selection,
            opts.offset,
            opts.limit,
            opts.strict,
        );
        loop {
            let start = window.cursor();
            let (mut rows, mut bytes, mut ended) = (Vec::with_capacity(CHUNK), 0, false);
            let (mut former, mut owners) = (Vec::new(), Vec::new());
            let (mut assessments, mut sales) = (Vec::new(), Vec::new());
            let mut named = BTreeSet::new();
            while rows.len() < CHUNK && bytes < CHUNK_BYTES {
                let Some((part, f)) = window.next() else {
                    ended = true;
                    break;
                };
                let row = match shape.parcel(&f) {
                    Ok(row) => row,
                    Err(reason) => {
                        window.reject(reason);
                        continue;
                    }
                };
                bytes += relate_geo::budget::row_bytes(&row);
                let theirs = shape.owners(&f);
                if owned {
                    let keys: Vec<&Value> = theirs.iter().map(|o| &o["key"]).collect();
                    former.push(json!({"key": row["key"], "owners": keys}));
                }
                owners.extend(theirs);
                assessments.extend(shape.assessment(&f));
                sales.extend(shape.sale(&f));
                if let Some(id) = f.props.get("source_id").and_then(Value::as_str) {
                    if !named.contains(&(part, id.to_string())) {
                        named.insert((part, id.to_string()));
                    }
                }
                rows.push(row);
            }
            if let Some(e) = window.fatal.take() {
                return Err(e);
            }
            let mut landed = true;
            for (phase, statement, rows) in [
                ("parcels", &merge_parcel, rows),
                ("former-owner-links", &unlink, former),
                ("owners", &merge_owner, owners),
                ("assessments", &merge_assessment, assessments),
                ("sales", &merge_sale, sales),
            ] {
                if rows.is_empty() {
                    continue;
                }
                let report = session
                    .write(phase, statement, rows.into_iter())
                    .map_err(String::from)?;
                match phase {
                    "parcels" => {
                        tally.parcels += report.rows_sent;
                        tally.created += report.counts.nodes_created;
                        if report.rows_sent > 0 {
                            used.append(&mut named);
                        }
                    }
                    "owners" => tally.owners += report.rows_sent,
                    "assessments" => tally.assessments += report.rows_sent,
                    "sales" => tally.sales += report.rows_sent,
                    _ => {}
                }
                if !report.complete() {
                    landed = false;
                    break;
                }
            }
            if !landed {
                // The next run reads this chunk again, and names its skips.
                break Some(start);
            }
            let skips = window.take_skips();
            for reason in skips.reasons {
                session.run().skip(reason);
            }
            session.run().skip_unlisted(skips.unlisted);
            if ended {
                break window.more.then_some(window.counted);
            }
        }
    };
    if let Some(next) = next {
        session.continue_from("offset", next as i64);
    }

    session.run().detail("reader", source.stats().to_json());
    let (credits, uncredited) = credits(&source, &used);
    if !uncredited.is_empty() {
        session.run().warn(format!(
            "no licence or attribution is recorded for these sources: {}",
            uncredited.join(", ")
        ));
    }
    if let Some(mixed) = share_alike_beside_others(&source, &used) {
        session.run().warn(mixed);
    }
    let message = headline(opts, &source.label, &tally);
    let run = session.run();
    run.credit(credit_line(&credits));
    run.public_detail("sources", json!(credits));
    session
        .finish(&message, &shape.starters(&opts.label)?)
        .map_err(String::from)
}

/// Every source of each file that a written parcel came from, and the ids
/// that parcels name and their file does not describe. A parcel names its
/// geometry source only, and a table that gave it an owner or a value is
/// owed credit too.
fn credits(source: &Source, used: &BTreeSet<(usize, String)>) -> (Vec<Credit>, Vec<String>) {
    let (mut found, mut missing) = (BTreeSet::new(), BTreeSet::new());
    for (part, id) in used {
        let listed = &source.parts[*part].credits;
        found.extend(listed.iter().cloned());
        if !listed.iter().any(|c| c.id == *id) {
            missing.insert(id.clone());
        }
    }
    (found.into_iter().collect(), missing.into_iter().collect())
}

/// What to say when some of the written parcels are share-alike and some
/// are not: derived data that mixes them has two sets of terms to meet.
fn share_alike_beside_others(source: &Source, used: &BTreeSet<(usize, String)>) -> Option<String> {
    let bound = |c: &&Credit| c.license_class == source::SHARE_ALIKE;
    let parts: BTreeSet<usize> = used.iter().map(|(part, _)| *part).collect();
    let (theirs, others): (Vec<_>, Vec<_>) = parts
        .iter()
        .map(|p| &source.parts[*p].credits)
        .partition(|c| c.iter().any(|c| bound(&c)));
    if theirs.is_empty() || others.is_empty() {
        return None;
    }
    let ids: BTreeSet<&str> = theirs
        .iter()
        .flat_map(|c| c.iter().filter(bound))
        .map(|c| c.id.as_str())
        .collect();
    Some(format!(
        "some of the parcels are share-alike, which binds data derived from them to the same \
         terms. Their sources: {}",
        ids.into_iter().collect::<Vec<_>>().join(", ")
    ))
}

/// The run's one line: what was written and from where. The credits follow.
fn headline(opts: &Opts, from: &str, tally: &Tally) -> String {
    let mut text = format!(
        "merged {} parcels into :{} ({} created)",
        tally.parcels, opts.label, tally.created
    );
    for (wanted, n, what) in [
        (opts.shape.owners, tally.owners, "owner links"),
        (opts.shape.history, tally.assessments, "assessments"),
        (opts.shape.sales, tally.sales, "sales"),
    ] {
        if wanted {
            text.push_str(&format!(", {n} {what}"));
        }
    }
    text.push_str(&format!(" from {from}"));
    text
}

/// Whom to credit, as the end of the run's line. All of them: the line is
/// what the store keeps of the credits. One source retrieved on two days is
/// one credit.
fn credit_line(credits: &[Credit]) -> String {
    let named: BTreeSet<String> = credits
        .iter()
        .map(|c| match &c.attribution {
            Some(a) => format!("{} ({}, credit: {a})", c.id, c.license_class),
            None => format!("{} ({})", c.id, c.license_class),
        })
        .collect();
    if named.is_empty() {
        return String::new();
    }
    let named: Vec<String> = named.into_iter().collect();
    format!(". Sources: {}", named.join(", "))
}

// ---- the read-only modes ------------------------------------------------

/// List the areas of the source: from the index of a release when nothing
/// is selected, and else by counting the selected parcels.
fn list_areas(session: &mut impl Session, opts: &Opts, mut source: Source) -> Result<(), String> {
    let matching = opts.area_name.as_deref().map(Matching::new);
    let index = source.release.as_ref().and_then(|r| r.index.as_ref());
    let (kinds, parcels) = match (index, opts.selection.is_empty()) {
        (Some(index), true) => {
            let all = source.release.as_ref().map(|r| r.rows);
            // The release has this many, and a name only some of them.
            (index.list(matching.as_ref())?, all.unwrap_or_default())
        }
        _ => {
            let (codes, parcels) = count_areas(session, opts, &mut source)?;
            let index = source.release.as_ref().and_then(|r| r.index.as_ref());
            let names = index.map(|index| index.names(&codes)).transpose()?;
            let kinds = codes.iter().enumerate().map(|(i, codes)| {
                let name = |code: &String| names.as_ref().and_then(|n| n[i].get(code));
                let mut kind = Kind::default();
                for (code, n) in codes {
                    let name = name(code).map(String::as_str);
                    if matching.as_ref().is_none_or(|m| m.holds(name)) {
                        kind.add(code, name, *n);
                    }
                }
                kind
            });
            (kinds.collect(), parcels)
        }
    };
    session.run().detail("reader", source.stats().to_json());

    let named_by_release = source.release.is_some();
    let (mut areas, mut named, mut total) = (Vec::new(), Vec::new(), 0);
    for (kind, found) in contract::area_kinds()
        .iter()
        .zip(&kinds)
        .filter(|(_, k)| k.total > 0)
    {
        total += found.total;
        let prefix = format!("{}/{}", kind.country, kind.kind);
        for a in found.listed.iter().take(NAMED_SELECTORS - named.len()) {
            let name = a.name.as_ref().map(|n| format!(" {n}")).unwrap_or_default();
            named.push(format!("{prefix}/{}{name} ({})", a.code, a.parcels));
        }
        let listed = found.listed.iter().map(|a| {
            let mut one = json!({"code": a.code, "parcels": a.parcels});
            if named_by_release {
                one["name"] = json!(a.name);
            }
            one
        });
        areas.push(json!({
            "area": prefix,
            "property": kind.property,
            "codes": found.total,
            "listed": listed.collect::<Vec<_>>(),
        }));
    }
    session.run().detail("parcels", parcels);
    session.run().detail("areas", areas);
    let mut message = match &opts.area_name {
        Some(text) => format!(
            "{total} {} with '{text}' in the name in {}",
            if total == 1 { "area" } else { "areas" },
            source.label
        ),
        None => format!("{parcels} parcels in {total} areas of {}", source.label),
    };
    if !named.is_empty() {
        message.push_str(&format!(": {}", named.join(", ")));
    }
    let more = total - named.len() as u64;
    if more > 0 {
        message.push_str(&format!(
            ", and {more} more (--json lists up to {LISTED} codes of each kind; --area narrows \
             the list)"
        ));
    }
    session.finish(&message, &[]).map_err(String::from)
}

/// Count the area codes of the selected parcels, by kind, and the parcels.
fn count_areas(
    session: &mut impl Session,
    opts: &Opts,
    source: &mut Source,
) -> Result<(Vec<BTreeMap<String, u64>>, u64), String> {
    let kinds = contract::area_kinds();
    source.narrow(&area_columns(), &opts.selection)?;
    source.cost(opts.max_transfer, opts.max_decoded)?;
    let mut codes: Vec<BTreeMap<String, u64>> = vec![BTreeMap::new(); kinds.len()];
    let mut parcels = 0_u64;
    let mut window = Windowed::new(&mut source.parts, &opts.selection, 0, None, opts.strict);
    for (_, f) in window.by_ref() {
        parcels += 1;
        for (kind, codes) in kinds.iter().zip(&mut codes) {
            if let Some(code) = f.props.get(&kind.column).and_then(Value::as_str) {
                match codes.get_mut(code) {
                    Some(n) => *n += 1,
                    None => {
                        codes.insert(code.to_string(), 1);
                    }
                }
            }
        }
    }
    finish_scan(session, &mut window)?;
    Ok((codes, parcels))
}

/// Report a read-only pass's skips, and fail if it failed.
fn finish_scan(session: &mut impl Session, window: &mut Windowed) -> Result<(), String> {
    if let Some(e) = window.fatal.take() {
        return Err(e);
    }
    let skips = window.take_skips();
    for reason in skips.reasons {
        session.run().skip(reason);
    }
    session.run().skip_unlisted(skips.unlisted);
    Ok(())
}

/// Estimate what the import would write, and what opening the store
/// would then take.
fn plan(session: &mut impl Session, opts: &Opts, mut source: Source) -> Result<(), String> {
    let shape = &opts.shape;
    // What the import itself reads, so that the same parcels are left out.
    source.narrow(&import_columns(opts), &opts.selection)?;
    let cost = source.cost(opts.max_transfer, opts.max_decoded)?;

    let (mut parcels, mut links, mut assessments, mut sales) = (0_u64, 0_u64, 0_u64, 0_u64);
    let mut owners: HashSet<String> = HashSet::new();
    let mut window = Windowed::new(
        &mut source.parts,
        &opts.selection,
        opts.offset,
        opts.limit,
        opts.strict,
    );
    while let Some((_, f)) = window.next() {
        if let Err(reason) = shape.parcel(&f) {
            window.reject(reason);
            continue;
        }
        parcels += 1;
        for owner in shape.owners(&f) {
            links += 1;
            if let Some(key) = owner["key"].as_str() {
                if !owners.contains(key) {
                    owners.insert(key.to_string());
                }
            }
        }
        assessments += u64::from(shape.assessment(&f).is_some());
        sales += u64::from(shape.sale(&f).is_some());
    }
    finish_scan(session, &mut window)?;
    let more = window.more;
    drop(window);

    let relationships = links + assessments + sales;
    // The import sends these rows too, and a row budget counts them.
    let former = if replaces_owners(session, opts)? {
        parcels
    } else {
        0
    };
    let rows = parcels + former + relationships;
    if opts.max_features != 0 && rows > opts.max_features {
        return Err(format!(
            "--max-features {} exceeded by planned use {rows}",
            opts.max_features
        ));
    }
    let nodes = parcels + owners.len() as u64 + assessments + sales;
    let memory = parcels * OPEN_BYTES_PER_PARCEL;
    let mut files = cost.files;
    let all_files = files.len();
    files.truncate(4096);
    let mut plan = Map::new();
    for (name, value) in [
        ("estimate", json!(true)),
        ("parcels", json!(parcels)),
        ("nodes", json!(nodes)),
        ("relationships", json!(relationships)),
        ("writeRows", json!(rows)),
        ("openMemoryBytes", json!(memory)),
        ("owners", json!(owners.len())),
        ("assessments", json!(assessments)),
        ("sales", json!(sales)),
        ("moreParcelsFollow", json!(more)),
        ("networkBytes", json!(0)),
        ("uploadBytes", json!(cost.upload)),
        ("projectedBytes", json!(cost.projected)),
        ("uncompressedBytes", json!(cost.uncompressed)),
        ("rowUpperBound", json!(cost.row_upper_bound)),
        ("rowGroups", json!(cost.row_groups)),
        ("rowGroupsRead", json!(cost.row_groups_read)),
        ("fileCount", json!(all_files)),
        ("files", json!(files)),
        (
            "unknown",
            json!(["storedParcels", "importMemory", "recordMemory"]),
        ),
    ] {
        plan.insert(name.into(), value);
    }
    session.run().detail("plan", plan);
    let message = format!(
        "estimate: {parcels} parcels from {} would be {nodes} nodes and {relationships} \
         relationships, and a store of them takes about {} of memory to open (2.9 GB per \
         million parcels, measured on one US state; owners, assessments and sales add to it). \
         Nothing was written",
        source.label,
        human_bytes(memory)
    );
    session.finish(&message, &[]).map_err(String::from)
}

/// What the import of a release would read, from its manifest, its index
/// and the footers of its files. No parcel is read, so the plan gives the
/// most there can be and not what there is.
fn plan_release(session: &mut impl Session, opts: &Opts, mut source: Source) -> Result<(), String> {
    source.narrow(&import_columns(opts), &opts.selection)?;
    let cost = source.cost(opts.max_transfer, opts.max_decoded)?;
    let release = source.release.as_ref().ok_or("no release is open")?;
    let rows = [release.indexed, opts.limit]
        .into_iter()
        .flatten()
        .fold(cost.row_upper_bound, u64::min);
    let memory = rows.saturating_mul(OPEN_BYTES_PER_PARCEL);
    let stats = release.files.stats();
    let mut files = cost.files;
    let all_files = files.len();
    files.truncate(4096);
    let plan = json!({
        "estimate": true,
        "release": release.id,
        "manifestSha256": release.manifest_sha256,
        "metadataBytes": release.files.metadata_bytes(),
        "transferBytes": cost.transfer,
        "networkBytes": stats.bytes_fetched,
        "reusedBytes": stats.reused_bytes,
        "uploadBytes": cost.upload,
        "projectedBytes": cost.projected,
        "uncompressedBytes": cost.uncompressed,
        "rowUpperBound": rows,
        "openMemoryBytes": memory,
        "rowGroups": cost.row_groups,
        "rowGroupsRead": cost.row_groups_read,
        "fileCount": all_files,
        "files": files,
        "unknown": [
            "parcels", "nodes", "relationships", "writeRows", "storedParcels", "importMemory",
            "recordMemory"
        ],
    });
    session.run().detail("plan", plan);
    let size = if release.files.remote() {
        format!("receive {} more", human_bytes(cost.transfer))
    } else {
        format!("read {}", human_bytes(cost.projected))
    };
    let message = format!(
        "estimate: at most {rows} parcels from {}. The import would {size}, from {all_files} \
         files, and a store of that many parcels takes about {} of memory to open (2.9 GB per \
         million parcels, measured on one US state; owners, assessments and sales add to it). \
         Nothing was written",
        source.label,
        human_bytes(memory)
    );
    session.finish(&message, &[]).map_err(String::from)
}

fn human_bytes(bytes: u64) -> String {
    match bytes {
        b if b >= 1_000_000_000 => format!("{:.1} GB", b as f64 / 1e9),
        b if b >= 1_000_000 => format!("{:.0} MB", b as f64 / 1e6),
        b => format!("{:.0} kB", b as f64 / 1e3),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MANIFEST: &str = include_str!("../package/extension.json");

    #[test]
    fn the_manifest_and_the_envelope_name_the_same_flags() {
        relate_geo_child::testing::assert_manifest_matches_envelope::<Envelope>(MANIFEST);
        let manifest: Value = serde_json::from_str(MANIFEST).unwrap();
        assert_eq!(manifest["version"], env!("CARGO_PKG_VERSION"));
        assert_eq!(manifest["commit"], "per-batch");
        for flag in manifest["flags"].as_array().unwrap() {
            if flag["kind"] == "boolean" {
                assert_eq!(flag["default"], false, "{flag}");
            }
        }
    }

    fn envelope(extra: Value) -> Envelope {
        let mut args = relate_geo_child::testing::default_envelope(MANIFEST);
        args["PATH_OR_URL"] = json!("parcels/");
        for (k, v) in extra.as_object().unwrap() {
            args[k] = v.clone();
        }
        serde_json::from_value(args).unwrap()
    }

    #[test]
    fn flags_lower_into_opts() {
        let e = envelope(json!({
            "area": ["us/county/99001", "us/zcta/99990"], "bbox": "-87.5,43.2,-87.4,43.3",
            "max-rows": 5, "offset": 10, "field": ["use"], "owners": true,
        }));
        let o = e.opts().unwrap();
        assert_eq!(o.selection.areas.len(), 2);
        assert_eq!((o.offset, o.limit), (10, Some(5)));
        assert!(o.shape.owners && !o.shape.history && !o.shape.sales);
        assert_eq!(
            e.window_label(),
            "offset=10 max-rows=5 area=us/county/99001 area=us/zcta/99990 \
             bbox=-87.5,43.2,-87.4,43.3"
        );
        let o = envelope(json!({})).opts().unwrap();
        assert!(o.selection.is_empty() && o.limit.is_none());
        assert_eq!((o.label.as_str(), o.shape.max_vertices), ("Parcel", 50_000));
    }

    #[test]
    fn a_wrong_flag_is_refused_before_a_file_is_opened() {
        for (flags, says) in [
            (json!({"PATH_OR_URL": ""}), "positional is required"),
            (
                json!({"release": "./r", "area": ["us/state/99"]}),
                "give one",
            ),
            (
                json!({"area-name": "x", "list-areas": true}),
                "needs --release",
            ),
            (json!({"area-name": "x"}), "goes with --list-areas"),
            (json!({"area": ["us/zip/53703"]}), "us/zcta"),
            (json!({"bbox": "1,2,3"}), "--bbox expects"),
            (json!({"offset": -1}), "--offset must not be negative"),
            (json!({"max-features": -1}), "--max-features must not"),
            (json!({"label": "Owner"}), "--label Owner"),
            (json!({"label": ""}), "--label"),
            (json!({"field": ["owner_name"]}), "--owners"),
            (json!({"polygon": "POINT(0 0)"}), "--polygon"),
            (
                json!({"list-areas": true, "owners": true}),
                "--owners does not apply",
            ),
            (
                json!({"list-areas": true, "plan": true}),
                "--plan does not apply",
            ),
        ] {
            let e = envelope(flags.clone()).opts().unwrap_err();
            assert!(e.contains(says), "{flags}: {e}");
        }
    }

    #[test]
    fn a_release_needs_a_selector_and_a_pinned_id_for_a_window() {
        let of = |mut flags: Value| {
            flags["PATH_OR_URL"] = Value::Null;
            envelope(flags).opts()
        };
        let base = "https://d.example/parcels";
        let area = json!(["us/state/99"]);
        for (flags, says) in [
            (
                json!({"release": base}),
                "needs --area, --bbox or --polygon",
            ),
            (
                json!({"release": base, "plan": true}),
                "needs --area, --bbox or --polygon",
            ),
            (
                json!({"release": base, "area": area, "offset": 5}),
                "https://d.example/parcels/2027.01",
            ),
            (
                json!({"release": base, "area": area, "plan": true, "max-features": 5}),
                "--max-features",
            ),
            (
                json!({"release": "latest", "area": area, "offset": 5}),
                "https://parcels.spatially-relate.org/2027.01",
            ),
        ] {
            let e = of(flags.clone()).unwrap_err();
            assert!(e.contains(says), "{flags}: {e}");
        }
        let pinned = format!("{base}/2027.01");
        let o = of(json!({"release": pinned, "area": area, "offset": 5, "max-features": 5}));
        assert_eq!(o.unwrap().input.text(), pinned);
        let o = of(json!({"release": base, "list-areas": true, "area-name": " x "})).unwrap();
        assert_eq!(o.area_name.as_deref(), Some("x"));
        let released = |p: bool| of(json!({"release": base, "area": area, "provenance": p}));
        assert_eq!(released(true).unwrap().shape.release, Some(Value::Null));
        assert_eq!(released(false).unwrap().shape.release, None);
    }

    #[test]
    fn a_source_is_credited_once_and_word_for_word() {
        assert_eq!(credit_line(&[]), "");
        let credit = Credit {
            id: "us-a".into(),
            license_class: "attribution".into(),
            license_url: "https://d.example/terms".into(),
            attribution: Some("Town, https://d.example/item?id=1".into()),
            retrieved: "2027-01-15".into(),
            roll_year: None,
        };
        let mut later = credit.clone();
        later.retrieved = "2027-02-15".into();
        assert_eq!(
            credit_line(&[credit, later]),
            ". Sources: us-a (attribution, credit: Town, https://d.example/item?id=1)"
        );
    }

    #[test]
    fn bytes_read_as_a_person_says_them() {
        assert_eq!(human_bytes(2_900 * 31), "90 kB");
        assert_eq!(human_bytes(2_900 * 218_857), "635 MB");
        assert_eq!(human_bytes(2_900 * 3_514_602), "10.2 GB");
    }
}
