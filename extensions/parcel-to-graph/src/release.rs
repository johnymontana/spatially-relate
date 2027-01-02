//! A published release (`parcels/schema/release.md`): its address, its
//! manifest, the objects that a selection needs, and the checks that each
//! of them is the file the manifest describes.
//!
//! Nothing here lists a directory. Every file is found through
//! `latest.json`, `manifest.json` and `areas.parquet`.

use crate::areas::{Index, Place};
use crate::contract::{self, is_release_id};
use crate::select::Selection;
use crate::source::{self, Credit, ParcelFile, Part, Rest, Source, SHARE_ALIKE};
use geo::Rect;
use relate_geo_io::geoparquet::GeoparquetSource;
use relate_geo_io::remote::{
    budget::Budget, object::ObjectSource, supply::Supply, RangeReader, Reach,
};
use relate_geo_io::table::Table;
use relate_geo_io::{rects_intersect, ReadOptions, ReadStats};
use serde::Deserialize;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::{BTreeSet, HashMap};
use std::fs::File;
use std::io::{self, Read};
use std::path::Path;
use std::sync::Arc;

/// The largest `latest.json` and `manifest.json` that are read.
const MAX_LATEST: u64 = 64 * 1024;
const MAX_MANIFEST: u64 = 64 * 1024 * 1024;
/// A file no larger than this is read whole with its footer, in one
/// request, and so is held to its digest.
const WHOLE: u64 = 256 * 1024;
/// The length of the footer and the magic bytes, which end a Parquet file.
const FOOTER_END: u64 = 8;
/// Rows of a full row group, in data objects and in the index.
const GROUP_ROWS: u64 = 20_480;
/// Added around a box of the manifest before anything is left out for it.
/// Reading a number from JSON may move it by its last digit.
const SLACK: f64 = 1e-9;

// ---- the address --------------------------------------------------------

/// Where this project publishes its releases (ADR 0087). `latest` and a bare
/// release id are read from here.
pub const PROJECT: &str = "https://parcels.spatially-relate.org";

/// What `--release` names: a base, and perhaps one release of it.
#[derive(Debug, Clone, PartialEq)]
pub struct Address {
    base: String,
    pinned: Option<String>,
}

fn separator(c: char) -> bool {
    c == '/' || (cfg!(windows) && c == '\\')
}

impl Address {
    /// Read a `--release` value.
    pub fn parse(value: &str) -> Result<Self, String> {
        let value = value.trim();
        let Some((scheme, rest)) = value.split_once("://") else {
            return Self::local(value);
        };
        // The value may hold a credential, so these do not repeat it.
        if rest.contains(['?', '#']) {
            return Err(
                "--release takes an address without a query or a fragment: a release is public, \
                 and its files are found below the address"
                    .into(),
            );
        }
        let (authority, path) = rest.split_once('/').unwrap_or((rest, ""));
        if authority.contains('@') {
            return Err("--release takes an address without a user name or password".into());
        }
        if authority.is_empty() || value.contains(|c: char| c == '\\' || c.is_whitespace()) {
            return Err(format!("--release '{value}' is not an address"));
        }
        let scheme = scheme.to_ascii_lowercase();
        match scheme.as_str() {
            "https" => {}
            "http" if loopback(authority) => {}
            "http" => {
                return Err(format!(
                    "--release '{value}': http is for this machine only (localhost, 127.0.0.1 or \
                     [::1]). Anywhere else the digests are worth what the connection is worth: \
                     use https"
                ))
            }
            other => {
                return Err(format!(
                    "--release takes an https address or a local directory, not {other}://"
                ))
            }
        }
        let path = path.trim_end_matches('/');
        let host = format!("{scheme}://{authority}");
        let (before, last) = path.rsplit_once('/').unwrap_or(("", path));
        let (below, pinned) = if is_release_id(last) {
            (before, Some(last.to_string()))
        } else {
            (path, None)
        };
        let base = if below.is_empty() {
            host
        } else {
            format!("{host}/{below}")
        };
        Ok(Self { base, pinned })
    }

    fn local(value: &str) -> Result<Self, String> {
        let trimmed = value.trim_end_matches(separator);
        // A local directory with such a name is written with a path: ./latest.
        if trimmed == "latest" || is_release_id(trimmed) {
            return Ok(Self {
                base: PROJECT.to_string(),
                pinned: is_release_id(trimmed).then(|| trimmed.to_string()),
            });
        }
        if trimmed.is_empty() {
            return Ok(Self {
                base: value.to_string(),
                pinned: None,
            });
        }
        Ok(match trimmed.rsplit_once(separator) {
            Some((base, id)) if is_release_id(id) => Self {
                base: if base.is_empty() { "/" } else { base }.to_string(),
                pinned: Some(id.to_string()),
            },
            _ => Self {
                base: trimmed.to_string(),
                pinned: None,
            },
        })
    }

    pub fn pinned(&self) -> Option<&str> {
        self.pinned.as_deref()
    }

    pub fn remote(&self) -> bool {
        self.base.contains("://")
    }

    /// Where a path below the base is.
    fn at(&self, path: &str) -> String {
        if self.base.ends_with(separator) {
            format!("{}{path}", self.base)
        } else {
            format!("{}/{path}", self.base)
        }
    }

    /// As much as is known of the address of the release.
    pub fn text(&self) -> String {
        match &self.pinned {
            Some(id) => self.at(id),
            None => self.base.clone(),
        }
    }
}

fn loopback(authority: &str) -> bool {
    let host = match authority.strip_prefix('[') {
        Some(rest) => match rest.split_once(']') {
            Some((inside, after)) if after.is_empty() || after.starts_with(':') => inside,
            _ => return false,
        },
        None => authority.split(':').next().unwrap_or_default(),
    };
    host.eq_ignore_ascii_case("localhost") || host == "127.0.0.1" || host == "::1"
}

// ---- the files ----------------------------------------------------------

/// Where the files of a release come from, and what reading them has cost.
pub enum Files {
    /// The sizes of the files opened so far, and their limit (0: none).
    Local {
        opened: u64,
        limit: u64,
    },
    Remote(Box<Budget>),
}

/// What a release is opened for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Purpose {
    Import,
    /// No column of a parcel is fetched.
    Plan,
    /// A listing opens the index, and no object unless a selector asks for
    /// its parcels to be counted.
    List,
}

/// An opened Parquet file of a release.
struct Opened {
    bytes: u64,
    /// What reading it costs beyond what opening it did.
    rest: Rest,
    /// The digest, when the whole file was read.
    sha256: Option<String>,
    reader: Reader,
}

enum Reader {
    Local(String),
    Remote(RangeReader),
}

fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

impl Files {
    fn new(address: &Address, limit: u64, supply: Option<&Arc<Supply>>) -> Self {
        if !address.remote() {
            return Self::Local { opened: 0, limit };
        }
        // The user named one host, and a release does not choose another.
        let reach = if address.base.starts_with("https://") {
            Reach::Host
        } else {
            Reach::Machine
        };
        let limit = (limit != 0).then_some(limit);
        Self::Remote(Box::new(match supply {
            Some(supply) => Budget::supplied(limit, reach, supply.clone()),
            None => Budget::reaching(limit, reach),
        }))
    }

    /// Count a local file that is opened, and refuse one over the budget.
    fn charge(opened: &mut u64, limit: u64, bytes: u64) -> io::Result<()> {
        *opened = opened.saturating_add(bytes);
        if limit != 0 && *opened > limit {
            return Err(io::Error::other(format!(
                "--max-transfer-bytes {limit} exceeded by planned use {opened}"
            )));
        }
        Ok(())
    }

    /// A whole file, or `None` when there is none.
    fn whole(&mut self, at: &str, max: u64) -> Result<Option<Vec<u8>>, String> {
        let read = || -> io::Result<Option<Vec<u8>>> {
            let (opened, limit) = match self {
                Self::Remote(budget) => return budget.whole(at, max),
                Self::Local { opened, limit } => (opened, *limit),
            };
            let file = match File::open(at) {
                Ok(file) => file,
                Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
                Err(e) => return Err(e),
            };
            let bytes = file.metadata()?.len();
            if bytes > max {
                return Err(io::Error::other(format!(
                    "larger than the {max} bytes that such a file may have"
                )));
            }
            Self::charge(opened, limit, bytes)?;
            let mut text = Vec::new();
            file.take(max).read_to_end(&mut text)?;
            Ok(Some(text))
        }();
        read.map_err(|e| source::named(at, e))
    }

    /// Open Parquet files, each with its stated size and a guess at how
    /// long its footer is. With `plan` exactly the footer is fetched, which
    /// takes a second request.
    fn open(&mut self, wanted: Vec<(String, u64, u64)>, plan: bool) -> Result<Vec<Opened>, String> {
        match self {
            Self::Remote(budget) => {
                // The end of each file that an import fetches first.
                let tails: Vec<u64> = wanted
                    .iter()
                    .map(|(_, bytes, footer)| if *bytes <= WHOLE { *bytes } else { *footer })
                    .collect();
                let asks = |plan: bool| {
                    let tails = tails
                        .iter()
                        .map(|tail| if plan { FOOTER_END } else { *tail });
                    wanted.iter().map(|w| w.0.clone()).zip(tails).collect()
                };
                let readers = match budget.objects(asks(plan)) {
                    // A server without ranges can only send small files whole.
                    Err(e) if plan && e.kind() == io::ErrorKind::Unsupported => {
                        budget.objects(asks(false))
                    }
                    readers => readers,
                }
                .map_err(|e| e.to_string())?;
                Ok(readers
                    .into_iter()
                    .zip(tails)
                    .map(|(reader, tail)| Opened {
                        bytes: reader.size(),
                        rest: match tail.saturating_sub(reader.footer_len()) {
                            _ if !plan || reader.whole().is_some() => Rest::Columns(0),
                            more if tail >= reader.size() => Rest::Whole(more),
                            more => Rest::Columns(more),
                        },
                        sha256: reader.whole().map(|b| digest(&b)),
                        reader: Reader::Remote(reader),
                    })
                    .collect())
            }
            Self::Local { opened, limit } => wanted
                .into_iter()
                .map(|(at, _, _)| {
                    let mut open = || -> io::Result<Opened> {
                        let mut file = File::open(&at)?;
                        let bytes = file.metadata()?.len();
                        Self::charge(opened, *limit, bytes)?;
                        let mut sha256 = None;
                        if bytes <= WHOLE {
                            let mut all = Vec::new();
                            file.read_to_end(&mut all)?;
                            sha256 = Some(digest(&all));
                        }
                        Ok(Opened {
                            bytes,
                            rest: Rest::Columns(0),
                            sha256,
                            reader: Reader::Local(at.clone()),
                        })
                    };
                    open().map_err(|e| source::named(&at, e))
                })
                .collect(),
        }
    }

    /// What `--max-transfer-bytes` counts, so far.
    pub fn received(&self) -> u64 {
        match self {
            Self::Local { opened, .. } => *opened,
            Self::Remote(budget) => budget.network_bytes(),
        }
    }

    pub fn remote(&self) -> bool {
        matches!(self, Self::Remote(_))
    }

    /// The sizes of the local files opened so far.
    pub fn uploaded(&self) -> u64 {
        match self {
            Self::Local { opened, .. } => *opened,
            Self::Remote(_) => 0,
        }
    }

    /// The bytes received before the first column was read. A local
    /// release receives none.
    pub fn metadata_bytes(&self) -> u64 {
        match self {
            Self::Local { .. } => 0,
            Self::Remote(budget) => budget.metadata_bytes(),
        }
    }

    pub fn stats(&self) -> ReadStats {
        match self {
            Self::Local { .. } => ReadStats::default(),
            Self::Remote(budget) => budget.stats(),
        }
    }
}

// ---- the JSON files -----------------------------------------------------

struct Latest {
    current: Option<Current>,
    withdrawn: Vec<String>,
}

#[derive(Deserialize)]
struct Current {
    release: String,
    manifest: String,
    manifest_bytes: u64,
    manifest_sha256: String,
}

#[derive(Debug, Deserialize)]
struct Manifest {
    release: String,
    profile: String,
    parcel_schema: String,
    files: Indexes,
    objects: Vec<Object>,
}

#[derive(Debug, Deserialize)]
struct Indexes {
    areas: AreasFile,
}

#[derive(Debug, Deserialize)]
struct AreasFile {
    path: String,
    bytes: u64,
    sha256: String,
    rows: u64,
}

/// One data object of the manifest.
#[derive(Debug, Clone, Deserialize)]
struct Object {
    path: String,
    bytes: u64,
    sha256: String,
    rows: u64,
    bbox: [f64; 4],
    license_class: String,
    source_ids: Vec<String>,
}

impl Object {
    fn bounds(&self) -> Option<Rect<f64>> {
        let [x0, y0, x1, y1] = self.bbox;
        let sound = self.bbox.iter().all(|v| v.is_finite()) && x0 <= x1 && y0 <= y1;
        sound.then(|| Rect::new((x0 - SLACK, y0 - SLACK), (x1 + SLACK, y1 + SLACK)))
    }
}

/// Parse a JSON file whose layout version is one this importer knows. The
/// version comes first: another major version may have another form.
fn parse<T: for<'de> Deserialize<'de>>(at: &str, text: &[u8]) -> Result<T, String> {
    let whole: Value = serde_json::from_slice(text).map_err(|e| format!("{at}: not JSON: {e}"))?;
    contract::check_layout(whole.get("version").and_then(Value::as_str))
        .map_err(|e| format!("{at}: {e}"))?;
    serde_json::from_value(whole).map_err(|e| format!("{at}: not as a release states it: {e}"))
}

/// Whether a path is one that a data object may have.
fn is_object_path(path: &str) -> bool {
    let set = |s: &str, ok: fn(u8) -> bool| !s.is_empty() && s.bytes().all(ok);
    let country = |s: &str| matches!(s, "us" | "ca" | "gb");
    let source_id = |s: &str| {
        let mut words = s.split('-');
        words.next().is_some_and(country)
            && s.contains('-')
            && words.all(|w| set(w, |b| b.is_ascii_lowercase() || b.is_ascii_digit()))
    };
    let below = match path.strip_prefix("share-alike/") {
        Some(rest) => match rest.split_once('/') {
            Some((id, below)) if source_id(id) => below,
            _ => return false,
        },
        None => path,
    };
    let parts: Vec<&str> = below.split('/').collect();
    let [c, r, j, name] = parts[..] else {
        return false;
    };
    let number = name
        .strip_prefix("part-")
        .and_then(|n| n.strip_suffix(".parquet"));
    c.strip_prefix("country=").is_some_and(country)
        && r.strip_prefix("region=")
            .is_some_and(|r| (2..=3).contains(&r.len()) && set(r, |b: u8| b.is_ascii_lowercase()))
        && j.strip_prefix("jurisdiction=")
            .is_some_and(|j| set(j, |b| b.is_ascii_uppercase() || b.is_ascii_digit()))
        && number
            .is_some_and(|n| set(n, |b| b.is_ascii_digit()) && (n == "0" || !n.starts_with('0')))
}

/// The licence class of an object from its `parcels:sources`, or why its
/// sources may not be in one public file.
pub fn object_class(sources: &[Credit]) -> Result<&'static str, String> {
    const ORDER: [&str; 4] = ["open", "attribution", "presumed", SHARE_ALIKE];
    let mut most = None;
    for s in sources {
        let Some(at) = ORDER.iter().position(|c| *c == s.license_class) else {
            return Err(format!(
                "the source {} has the licence class '{}', which is never released",
                s.id, s.license_class
            ));
        };
        most = most.max(Some(at));
    }
    let class = ORDER[most.ok_or("it names no source")?];
    let terms: BTreeSet<_> = sources
        .iter()
        .map(|s| (&s.license_class, &s.license_url))
        .collect();
    if class == SHARE_ALIKE && terms.len() > 1 {
        return Err("it has a share-alike source beside one with other terms".into());
    }
    Ok(class)
}

impl Manifest {
    /// Hold the manifest to what a reader relies on.
    fn check(&self, id: &str) -> Result<(), String> {
        if self.release != id {
            return Err(format!("it is of release {}, not {id}", self.release));
        }
        if self.profile != "public" {
            return Err(format!(
                "its profile is '{}', and a release is public",
                self.profile
            ));
        }
        contract::check_version(Some(&self.parcel_schema))?;
        if self.files.areas.path != "areas.parquet" {
            return Err("its area index is not areas.parquet".into());
        }
        let mut seen = BTreeSet::new();
        for o in &self.objects {
            if !is_object_path(&o.path) {
                return Err(format!("'{}' is not the path of a data object", o.path));
            }
            if !seen.insert(&o.path) {
                return Err(format!("it lists {} twice", o.path));
            }
            // Check *before* pruning. A misplaced object could otherwise
            // be silently skipped, or included in a prebuilt store.
            let folder = o.path.strip_prefix("share-alike/");
            if folder.is_some() != (o.license_class == SHARE_ALIKE) {
                return Err(format!("{}: path and licence class disagree", o.path));
            }
            if let Some((id, _)) = folder.and_then(|p| p.split_once('/')) {
                if !o.source_ids.iter().any(|s| s == id) {
                    return Err(format!(
                        "{}: the named source is absent from its list of sources",
                        o.path
                    ));
                }
            }
            if o.bounds().is_none() {
                return Err(format!("the box of {} is not one", o.path));
            }
        }
        Ok(())
    }
}

// ---- opening ------------------------------------------------------------

/// What the run knows of the release it reads.
pub struct Release {
    pub id: String,
    /// `<base>/<id>`, which pins it.
    pub address: String,
    pub manifest_sha256: String,
    /// The parcels of the whole release.
    pub rows: u64,
    pub files: Files,
    /// The open area index, for `--area` and `--list-areas`.
    pub index: Option<Index>,
    /// The index's count for the selected areas, when areas were selected.
    pub indexed: Option<u64>,
}

/// Why a base has no pointer. At the project's own address the user has made
/// no mistake: nothing is published there.
fn no_pointer(address: &Address) -> String {
    let at = address.at("latest.json");
    if address.base == PROJECT {
        return format!(
            "{at} is missing: this project has no public parcel release now. Name another \
             address, or a local directory with a path, such as ./2027.01"
        );
    }
    format!(
        "{at} is missing: --release takes the address that holds it, or that and a \
         release id, such as {}",
        address.at("2027.01")
    )
}

/// Read the same pointer for resolution and for a missing pin's diagnostic.
/// Only an explicit null, with history and no manifest fields, means empty.
fn latest(files: &mut Files, address: &Address) -> Result<Latest, String> {
    let at = address.at("latest.json");
    let text = files
        .whole(&at, MAX_LATEST)?
        .ok_or_else(|| no_pointer(address))?;
    let mut pointer: Value = parse(&at, &text)?;
    let withdrawn: Vec<String> = serde_json::from_value(pointer["withdrawn"].take())
        .map_err(|e| format!("{at}: invalid withdrawn list: {e}"))?;
    if withdrawn.iter().any(|id| !is_release_id(id))
        || withdrawn.windows(2).any(|pair| pair[0] >= pair[1])
    {
        return Err(format!(
            "{at}: expected distinct withdrawn release ids in order"
        ));
    }
    let current = if pointer.get("release") == Some(&Value::Null) {
        if withdrawn.is_empty()
            || ["manifest", "manifest_bytes", "manifest_sha256"]
                .iter()
                .any(|field| pointer.get(field).is_some())
        {
            return Err(format!(
                "{at}: a null release requires withdrawn ids and no manifest fields"
            ));
        }
        None
    } else {
        let now: Current = serde_json::from_value(pointer)
            .map_err(|e| format!("{at}: not as a release states it: {e}"))?;
        if !is_release_id(&now.release) || withdrawn.contains(&now.release) {
            return Err(format!(
                "{at}: expected a valid release id absent from withdrawn"
            ));
        }
        if now.manifest != format!("{}/manifest.json", now.release) {
            return Err(format!(
                "{at}: it names the manifest '{}' for release '{}'",
                now.manifest, now.release
            ));
        }
        if now.manifest_bytes == 0
            || now.manifest_sha256.len() != 64
            || !now
                .manifest_sha256
                .bytes()
                .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
        {
            return Err(format!("{at}: invalid manifest size or digest"));
        }
        Some(now)
    };
    Ok(Latest { current, withdrawn })
}

/// Why there is no manifest of a pinned release.
fn missing(files: &mut Files, address: &Address, id: &str) -> String {
    let none = format!("there is no release {id} at {}", address.base);
    let Ok(pointer) = latest(files, address) else {
        return none;
    };
    let what = if pointer.withdrawn.iter().any(|w| w == id) {
        format!("release {id} was withdrawn from {}", address.base)
    } else {
        none
    };
    match pointer.current {
        Some(now) if now.release == id => format!(
            "{} names release {id}, and its manifest.json is missing. Try again later",
            address.at("latest.json")
        ),
        Some(now) => format!("{what}. The current release is {}", now.release),
        None => format!("{what}. There is no current release"),
    }
}

/// Resolve the release and read its manifest. Gives the id, the manifest
/// and its digest.
fn manifest(files: &mut Files, address: &Address) -> Result<(String, Manifest, String), String> {
    let (id, stated) = match &address.pinned {
        Some(id) => (id.clone(), None),
        None => {
            let now = latest(files, address)?
                .current
                .ok_or_else(|| format!("there is no current release at {}", address.base))?;
            (now.release, Some((now.manifest_bytes, now.manifest_sha256)))
        }
    };
    let at = address.at(&format!("{id}/manifest.json"));
    let Some(text) = files.whole(&at, MAX_MANIFEST)? else {
        return Err(missing(files, address, &id));
    };
    let sha256 = digest(&text);
    if let Some((bytes, stated)) = stated {
        if text.len() as u64 != bytes || sha256 != stated {
            return Err(format!(
                "{at}: its size or digest is not what latest.json says. A release that has just \
                 been replaced can look so for a minute"
            ));
        }
    }
    let manifest: Manifest = parse(&at, &text)?;
    manifest.check(&id).map_err(|e| format!("{at}: {e}"))?;
    Ok((id, manifest, sha256))
}

/// The end of each message about a file that differs from its entry.
const NOT_IT: &str = "The file is not the one the manifest describes";

/// Hold an opened file to the size and, when it was read whole, the
/// digest that the manifest states.
fn hold(name: &str, opened: &Opened, bytes: u64, sha256: &str) -> Result<(), String> {
    if opened.bytes != bytes {
        return Err(format!(
            "{name}: it has {} bytes, and the manifest says {bytes}. {NOT_IT}",
            opened.bytes
        ));
    }
    if opened.sha256.as_ref().is_some_and(|d| d != sha256) {
        return Err(format!(
            "{name}: its SHA-256 digest differs from the manifest's. {NOT_IT}"
        ));
    }
    Ok(())
}

/// Hold an object's footer to its entry of the manifest.
fn hold_footer(part: &mut Part, object: &Object, schema: &str) -> Result<(), String> {
    let name = &object.path;
    let differs = |what: &str, found: &str, stated: &str| {
        Err(format!(
            "{name}: its {what} is {found}, and the manifest says {stated}. {NOT_IT}"
        ))
    };
    let rows = part.file.num_rows().map_err(|e| source::named(name, e))?;
    if rows != object.rows {
        return differs(
            "number of rows",
            &rows.to_string(),
            &object.rows.to_string(),
        );
    }
    if part.profile != "public" {
        return differs("profile", &format!("'{}'", part.profile), "'public'");
    }
    if part.version != schema {
        return differs("parcel schema", &part.version, schema);
    }
    let mut ids: Vec<&str> = part.credits.iter().map(|c| c.id.as_str()).collect();
    let mut stated: Vec<&str> = object.source_ids.iter().map(String::as_str).collect();
    ids.sort_unstable();
    stated.sort_unstable();
    if ids != stated {
        return differs("list of sources", &ids.join(", "), &stated.join(", "));
    }
    let class = object_class(&part.credits).map_err(|e| format!("{name}: {e}. {NOT_IT}"))?;
    if class != object.license_class {
        return differs("licence class", class, &object.license_class);
    }
    Ok(())
}

fn open_index(
    files: &mut Files,
    address: &Address,
    id: &str,
    manifest: &Manifest,
) -> Result<Index, String> {
    let stated = &manifest.files.areas;
    let name = &stated.path;
    let footer = 32 * 1024 + stated.rows.div_ceil(GROUP_ROWS) * 2 * 1024;
    let wanted = (
        address.at(&format!("{id}/{name}")),
        stated.bytes,
        footer.min(stated.bytes),
    );
    let opened = files.open(vec![wanted], false)?.remove(0);
    hold(name, &opened, stated.bytes, &stated.sha256)?;
    let table = match opened.reader {
        Reader::Local(at) => File::open(at).and_then(|file| Table::local(name, file)),
        Reader::Remote(reader) => Table::remote(name, reader),
    }
    .map_err(|e| source::named(name, e))?;
    if table.num_rows() != stated.rows {
        return Err(format!(
            "{name}: it has {} rows, and the manifest says {}. {NOT_IT}",
            table.num_rows(),
            stated.rows
        ));
    }
    if table.key_value("parcels:release") != Some(id) {
        return Err(format!("{name}: it is not of release {id}. {NOT_IT}"));
    }
    let objects: HashMap<String, usize> = manifest
        .objects
        .iter()
        .enumerate()
        .map(|(i, o)| (o.path.clone(), i))
        .collect();
    Ok(Index { table, objects })
}

fn union(a: Rect<f64>, b: Rect<f64>) -> Rect<f64> {
    Rect::new(
        (a.min().x.min(b.min().x), a.min().y.min(b.min().y)),
        (a.max().x.max(b.max().x), a.max().y.max(b.max().y)),
    )
}

/// Read a release as far as its footers, and check all of it.
/// `no_share_alike` leaves out the objects of that licence class, which
/// are then not opened either. A `supply` answers in place of the network.
pub fn open(
    address: &Address,
    selection: &Selection,
    no_share_alike: bool,
    purpose: Purpose,
    max_transfer: u64,
    supply: Option<&Arc<Supply>>,
) -> Result<Source, String> {
    let mut files = Files::new(address, max_transfer, supply);
    let list = purpose == Purpose::List;
    let (id, manifest, manifest_sha256) = manifest(&mut files, address)?;
    let index = (list || !selection.areas.is_empty())
        .then(|| open_index(&mut files, address, &id, &manifest))
        .transpose()?;

    let mut warnings = Vec::new();
    let boxes = selection.boxes();
    let meets = |r: &Rect<f64>| boxes.iter().all(|b| rects_intersect(r, b));
    // The rows of the index that can hold a selected parcel.
    let mut places: Option<Vec<Place>> = None;
    if let (Some(index), false) = (&index, selection.areas.is_empty()) {
        let mut found = index.places(&selection.areas)?;
        for (i, area) in selection.areas.iter().enumerate() {
            let first = selection.areas.iter().position(|a| a == area) == Some(i);
            if first && !found.iter().any(|p| p.area == i) {
                warnings.push(format!(
                    "release {id} has no parcel in {}/{}/{}",
                    area.kind.country, area.kind.kind, area.code
                ));
            }
        }
        found.retain(|p| meets(&p.bounds));
        places = Some(found);
    }

    let mut share_alike_left_out = 0;
    let mut wanted: Vec<(&Object, Option<Rect<f64>>)> = Vec::new();
    if !(list && selection.is_empty()) {
        for (i, object) in manifest.objects.iter().enumerate() {
            let area = match &places {
                None => None,
                Some(places) => {
                    let here = places.iter().filter(|p| p.object == i).map(|p| p.bounds);
                    match here.reduce(union) {
                        Some(around) => Some(around),
                        None => continue,
                    }
                }
            };
            if !object.bounds().is_some_and(|b| meets(&b)) {
                continue;
            }
            if no_share_alike && object.license_class == SHARE_ALIKE {
                share_alike_left_out += 1;
                continue;
            }
            wanted.push((object, area));
        }
    }
    let asks = wanted
        .iter()
        .map(|(o, _)| {
            // Some 75 columns, each with statistics, for each row group.
            let footer = 32 * 1024 + o.rows.div_ceil(GROUP_ROWS).saturating_mul(10 * 1024);
            let at = address.at(&format!("{id}/{}", o.path));
            (at, o.bytes, footer.min(o.bytes))
        })
        .collect();
    let opened = files.open(asks, purpose == Purpose::Plan)?;

    let mut parts = Vec::with_capacity(opened.len());
    let mut unknown = BTreeSet::new();
    for ((object, area), opened) in wanted.into_iter().zip(opened) {
        let name = object.path.clone();
        hold(&name, &opened, object.bytes, &object.sha256)?;
        let options = ReadOptions::default();
        let file: Box<dyn ParcelFile> = match opened.reader {
            Reader::Local(at) => {
                let opener = move || File::open(&at);
                let mut reader = GeoparquetSource::from_opener(&name, opener, &options);
                reader.require_geometry();
                Box::new(reader)
            }
            Reader::Remote(reader) => {
                let mut reader = ObjectSource::new(&name, reader, &options);
                reader.footer().require_geometry();
                Box::new(reader)
            }
        };
        let mut part = source::check(name, object.bytes, file, &mut unknown, &mut warnings)?;
        hold_footer(&mut part, object, &manifest.parcel_schema)?;
        part.rest = opened.rest;
        part.boxes = boxes.iter().copied().chain(area).collect();
        parts.push(part);
    }
    source::note_unknown(&unknown, &parts, &mut warnings);
    if let (Some(places), true) = (&mut places, no_share_alike) {
        places.retain(|p| manifest.objects[p.object].license_class != SHARE_ALIKE);
    }
    let address = address.at(&id);
    Ok(Source {
        label: format!("release {id} ({address})"),
        parts,
        warnings,
        share_alike_left_out,
        release: Some(Release {
            address,
            manifest_sha256,
            rows: manifest.objects.iter().map(|o| o.rows).sum(),
            files,
            index,
            indexed: places.map(|p| p.iter().map(|p| p.parcels).sum()),
            id,
        }),
    })
}

/// Whether a local path is the base or the directory of a release, which
/// `--release` reads with its checks.
pub fn is_release_dir(path: &Path) -> bool {
    path.join("latest.json").is_file() || path.join("manifest.json").is_file()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::contract::parse_area;

    fn open(
        address: &Address,
        selection: &Selection,
        no_share_alike: bool,
        purpose: Purpose,
        max_transfer: u64,
    ) -> Result<Source, String> {
        super::open(
            address,
            selection,
            no_share_alike,
            purpose,
            max_transfer,
            None,
        )
    }

    const BASE: &str = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../fixtures/parcels/release"
    );

    fn address(value: &str) -> (String, Option<String>) {
        let a = Address::parse(value).unwrap();
        (a.base, a.pinned)
    }

    #[test]
    fn an_address_is_a_base_and_perhaps_a_release() {
        for (value, base, pinned) in [
            (
                "https://d.example/parcels",
                "https://d.example/parcels",
                None,
            ),
            (
                "https://d.example/parcels///",
                "https://d.example/parcels",
                None,
            ),
            ("https://d.example", "https://d.example", None),
            (
                "https://d.example/parcels/2027.01/",
                "https://d.example/parcels",
                Some("2027.01"),
            ),
            (
                "https://d.example/2027.01.91",
                "https://d.example",
                Some("2027.01.91"),
            ),
            // The host is not a release, nor is a name that only looks so.
            ("https://2027.01", "https://2027.01", None),
            (
                "https://d.example/2027.13",
                "https://d.example/2027.13",
                None,
            ),
            (
                "https://d.example/2027.01.90",
                "https://d.example/2027.01.90",
                None,
            ),
            ("http://localhost:80/x", "http://localhost:80/x", None),
            (
                "HTTP://127.0.0.1/2027.01",
                "http://127.0.0.1",
                Some("2027.01"),
            ),
            ("http://[::1]:9/x", "http://[::1]:9/x", None),
            ("./mirror/", "./mirror", None),
            ("./2027.01", ".", Some("2027.01")),
            ("/2027.01", "/", Some("2027.01")),
            ("a/b/2027.02.1/", "a/b", Some("2027.02.1")),
            // The project's own base, unless the name has a path.
            ("latest", PROJECT, None),
            (" latest/ ", PROJECT, None),
            ("2027.01", PROJECT, Some("2027.01")),
            ("2027.02.1/", PROJECT, Some("2027.02.1")),
            ("./latest", "./latest", None),
            ("latest/2027.01", "latest", Some("2027.01")),
        ] {
            assert_eq!(
                address(value),
                (base.to_string(), pinned.map(str::to_string)),
                "{value}"
            );
        }
        assert_eq!(Address::parse("./2027.01").unwrap().text(), "./2027.01");
        assert_eq!(Address::parse("/2027.01").unwrap().text(), "/2027.01");
        assert_eq!(
            Address::parse("2027.01").unwrap().text(),
            format!("{PROJECT}/2027.01")
        );
    }

    #[test]
    fn a_base_without_a_pointer_says_whose_it_is() {
        // The project's address passes the rules for any other.
        assert_eq!(address(PROJECT), (PROJECT.to_string(), None));
        let says = |value| no_pointer(&Address::parse(value).unwrap());
        assert!(says("latest").contains("no public parcel release now"));
        assert!(says(PROJECT).contains("no public parcel release now"));
        assert!(says("./mirror").contains("--release takes the address that holds it"));
    }

    #[test]
    fn a_weak_or_secret_address_is_refused() {
        for (value, says) in [
            ("http://d.example/parcels", "use https"),
            ("http://localhost.example/x", "use https"),
            ("http://127.0.0.1.example/x", "use https"),
            ("http://[::1].example/x", "use https"),
            ("http://[::1]x/", "use https"),
            ("http://localhost@d.example/x", "user name"),
            ("https://CANARY@d.example/x", "user name"),
            ("https://d.example/x?sig=CANARY", "without a query"),
            ("https://d.example/x#CANARY", "without a query"),
            ("http://localhost\\.d.example/x", "not an address"),
            ("https:///x", "not an address"),
            ("s3://bucket/x", "not s3://"),
        ] {
            let e = Address::parse(value).unwrap_err();
            assert!(e.contains(says) && !e.contains("CANARY"), "{value}: {e}");
        }
    }

    #[test]
    fn object_paths_are_those_of_the_schema() {
        for good in [
            "country=us/region=wi/jurisdiction=55025/part-0.parquet",
            "country=gb/region=eng/jurisdiction=E09999001/part-12.parquet",
            "share-alike/us-zz-a1/country=us/region=zz/jurisdiction=9/part-0.parquet",
        ] {
            assert!(is_object_path(good), "{good}");
        }
        for bad in [
            "",
            "/country=us/region=wi/jurisdiction=55025/part-0.parquet",
            "../country=us/region=wi/jurisdiction=55025/part-0.parquet",
            "country=us/region=wi/jurisdiction=../part-0.parquet",
            "country=fr/region=wi/jurisdiction=1/part-0.parquet",
            "country=us/region=w/jurisdiction=1/part-0.parquet",
            "country=us/region=wi/jurisdiction=1/part-00.parquet",
            "country=us/region=wi/jurisdiction=1/part-.parquet",
            "country=us/region=wi/jurisdiction=1/part-0.parquet?x",
            "country=us/region=wi/jurisdiction=1/x/part-0.parquet",
            "share-alike/us/country=us/region=wi/jurisdiction=1/part-0.parquet",
            "share-alike/us-/country=us/region=wi/jurisdiction=1/part-0.parquet",
            "share-alike/country=us/region=wi/jurisdiction=1/part-0.parquet",
            "https://d.example/country=us/region=wi/jurisdiction=1/part-0.parquet",
        ] {
            assert!(!is_object_path(bad), "{bad}");
        }
    }

    fn credit(id: &str, class: &str, url: &str) -> Credit {
        Credit {
            id: id.into(),
            license_class: class.into(),
            license_url: url.into(),
            attribution: None,
            retrieved: "2027-01-15".into(),
            roll_year: None,
        }
    }

    /// The cases of `object_class()` in `parcels/schema/release.py`.
    #[test]
    fn the_class_of_an_object_is_its_strictest_source_s() {
        let class = |all: &[(&str, &str)]| {
            let all: Vec<Credit> = all.iter().map(|(c, u)| credit("us-a", c, u)).collect();
            object_class(&all)
        };
        assert_eq!(class(&[("open", "a")]), Ok("open"));
        assert_eq!(
            class(&[("attribution", "a"), ("open", "b")]),
            Ok("attribution")
        );
        assert_eq!(
            class(&[("open", "a"), ("presumed", "b"), ("attribution", "c")]),
            Ok("presumed")
        );
        assert_eq!(
            class(&[("share-alike", "a"), ("share-alike", "a")]),
            Ok("share-alike")
        );
        for refused in [
            &[][..],
            &[("restricted", "a")],
            &[("open", "a"), ("restricted", "a")],
            &[("open", "a"), ("share-alike", "a")],
            &[("share-alike", "a"), ("share-alike", "b")],
            &[("novel", "a")],
        ] {
            assert!(class(refused).is_err(), "{refused:?}");
        }
    }

    fn selection(areas: &[&str], bbox: Option<[f64; 4]>) -> Selection {
        let areas = areas.iter().map(|a| parse_area(a).unwrap()).collect();
        let bbox = bbox.map(|b| Rect::new((b[0], b[1]), (b[2], b[3])));
        Selection::new(areas, bbox, vec![]).unwrap()
    }

    fn names(source: &Source) -> Vec<&str> {
        source.parts.iter().map(|p| p.name.as_str()).collect()
    }

    #[test]
    fn each_selector_opens_the_objects_it_needs() {
        let expected: Value = serde_json::from_str(
            &std::fs::read_to_string(format!("{BASE}/../expected.json")).unwrap(),
        )
        .unwrap();
        let expected = &expected["release"];
        let address = Address::parse(BASE).unwrap();
        for (area, want) in expected["area"].as_object().unwrap() {
            let s = open(
                &address,
                &selection(&[area], None),
                false,
                Purpose::Import,
                0,
            )
            .unwrap();
            assert_eq!(serde_json::json!(names(&s)), want["objects"]);
            let release = s.release.unwrap();
            assert_eq!(release.indexed, want["parcels"].as_u64());
            assert!(release.address.ends_with("/2027.01"));
        }
        let want = &expected["bbox"];
        let bbox: [f64; 4] = serde_json::from_value(want["bbox"].clone()).unwrap();
        let s = open(
            &address,
            &selection(&[], Some(bbox)),
            false,
            Purpose::Import,
            0,
        )
        .unwrap();
        assert_eq!(serde_json::json!(names(&s)), want["objects"]);
        // With both, an index row outside the box leaves its object out.
        let both = selection(&["us/county/99001"], Some([-87.5, 43.2, -87.494, 43.204]));
        let s = open(&address, &both, false, Purpose::Import, 0).unwrap();
        assert_eq!(s.parts.len(), 1);
        assert_eq!(s.release.unwrap().indexed, Some(31));
        // An area that is not there is named, and nothing is opened.
        let s = open(
            &address,
            &selection(&["us/county/12345"], None),
            false,
            Purpose::Import,
            0,
        )
        .unwrap();
        assert!(s.parts.is_empty());
        assert!(
            s.warnings[0].contains("us/county/12345"),
            "{:?}",
            s.warnings
        );
        // Share-alike objects are left out, and so are their parcels.
        let s = open(
            &address,
            &selection(&["us/county/99001"], None),
            true,
            Purpose::Plan,
            0,
        )
        .unwrap();
        assert_eq!((s.parts.len(), s.share_alike_left_out), (1, 1));
        assert!(!s.parts[0].name.starts_with("share-alike/"));
        assert_eq!(s.release.unwrap().indexed, Some(31));
        // A bare listing opens the index and no object.
        let s = open(&address, &Selection::default(), false, Purpose::List, 0).unwrap();
        assert!(s.parts.is_empty() && s.release.unwrap().index.is_some());
    }

    /// A copy of the fixture release that a test may edit.
    fn copy() -> tempfile::TempDir {
        fn all(from: &Path, to: &Path) {
            std::fs::create_dir_all(to).unwrap();
            for e in std::fs::read_dir(from).unwrap() {
                let e = e.unwrap();
                let target = to.join(e.file_name());
                if e.path().is_dir() {
                    all(&e.path(), &target);
                } else {
                    std::fs::copy(e.path(), target).unwrap();
                }
            }
        }
        let dir = tempfile::tempdir().unwrap();
        all(Path::new(BASE), dir.path());
        dir
    }

    /// Edit `latest.json` or the manifest of a copy and open it.
    fn refusal(pinned: bool, file: &str, edit: impl FnOnce(&mut Value)) -> String {
        let dir = copy();
        let path = dir.path().join(file);
        let mut json: Value =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        edit(&mut json);
        std::fs::write(&path, json.to_string()).unwrap();
        let base = dir.path().display().to_string();
        let value = if pinned {
            format!("{base}/2027.01")
        } else {
            base
        };
        open(
            &Address::parse(&value).unwrap(),
            &selection(&["us/county/99001"], None),
            false,
            Purpose::Import,
            0,
        )
        .err()
        .unwrap_or_default()
    }

    #[test]
    fn a_manifest_or_latest_that_does_not_hold_is_refused() {
        type Edit = fn(&mut Value);
        let manifest: [(Edit, &str); 17] = [
            (|m| m["version"] = "1.0".into(), "version 1.0"),
            (
                |m| drop(m.as_object_mut().unwrap().remove("version")),
                "no version",
            ),
            (
                |m| m["release"] = "2027.02".into(),
                "release 2027.02, not 2027.01",
            ),
            (|m| m["profile"] = "full".into(), "profile is 'full'"),
            (|m| m["parcel_schema"] = "1.0".into(), "major version 1"),
            (
                |m| m["objects"][0]["path"] = "../x.parquet".into(),
                "not the path",
            ),
            (
                |m| m["objects"][0]["path"] = m["objects"][1]["path"].clone(),
                "twice",
            ),
            (
                |m| m["objects"][2]["bytes"] = 1.into(),
                "the manifest says 1.",
            ),
            (|m| m["objects"][2]["sha256"] = "00".into(), "SHA-256"),
            (
                |m| m["objects"][2]["rows"] = 7.into(),
                "number of rows is 31",
            ),
            (
                |m| m["objects"][2]["license_class"] = "presumed".into(),
                "licence class is open",
            ),
            (
                |m| m["objects"][4]["source_ids"] = serde_json::json!(["us-zz-commons"]),
                "list of sources",
            ),
            (
                |m| m["objects"][0]["license_class"] = "share-alike".into(),
                "path and licence class disagree",
            ),
            (
                |m| m["objects"][5]["license_class"] = "open".into(),
                "path and licence class disagree",
            ),
            (
                |m| m["objects"][5]["source_ids"] = serde_json::json!(["us-zz-other"]),
                "named source is absent",
            ),
            (|m| m["files"]["areas"]["rows"] = 7.into(), "58 rows"),
            (
                |m| drop(m["objects"].as_array_mut().unwrap().remove(4)),
                "does not list",
            ),
        ];
        for (edit, says) in manifest {
            let e = refusal(true, "2027.01/manifest.json", edit);
            assert!(e.contains(says), "{says}: {e}");
        }
        // A later minor version may add members.
        let e = refusal(true, "2027.01/manifest.json", |m| {
            m["version"] = "0.2".into();
            m["novel"] = 1.into();
            m["objects"][0]["novel"] = 1.into();
        });
        assert_eq!(e, "");
        // Through latest.json any change of the manifest shows.
        let e = refusal(false, "2027.01/manifest.json", |m| {
            m["created"] = "x".into()
        });
        assert!(e.contains("size or digest"), "{e}");
        let latest: [(Edit, &str); 3] = [
            (|l| l["version"] = "3.1".into(), "newer parcel-to-graph"),
            (
                |l| l["manifest"] = "2026.12/manifest.json".into(),
                "it names the manifest",
            ),
            (|l| l["manifest_bytes"] = 1.into(), "size or digest"),
        ];
        for (edit, says) in latest {
            let e = refusal(false, "latest.json", edit);
            assert!(e.contains(says), "{says}: {e}");
        }
    }

    #[test]
    fn a_missing_release_says_whether_it_was_withdrawn() {
        let dir = copy();
        let base = dir.path().display().to_string();
        let open = |value: &str| {
            open(
                &Address::parse(value).unwrap(),
                &selection(&["us/county/99001"], None),
                false,
                Purpose::Import,
                0,
            )
            .err()
            .unwrap()
        };
        assert_eq!(
            open(&format!("{base}/2026.12")),
            format!("release 2026.12 was withdrawn from {base}. The current release is 2027.01")
        );
        assert_eq!(
            open(&format!("{base}/2026.07")),
            format!("there is no release 2026.07 at {base}. The current release is 2027.01")
        );
        std::fs::remove_file(dir.path().join("latest.json")).unwrap();
        assert_eq!(
            open(&format!("{base}/2026.12")),
            format!("there is no release 2026.12 at {base}")
        );
        assert!(open(&base).contains("latest.json is missing"));
    }

    #[test]
    fn an_empty_base_never_tries_a_withdrawn_manifest() {
        let server = crate::test_server::Server::start();
        let base = server.url("/p");
        let pointer = serde_json::json!({
            "version": "0.1", "release": null, "withdrawn": ["2026.12", "2027.01"]
        });
        server.put("/p/latest.json", pointer.to_string().into_bytes());
        let read = |value: &str, purpose| {
            server.reset();
            open(
                &Address::parse(value).unwrap(),
                &selection(&["us/county/99001"], None),
                false,
                purpose,
                0,
            )
            .err()
            .unwrap()
        };
        for purpose in [Purpose::Plan, Purpose::Import, Purpose::List] {
            assert_eq!(
                read(&base, purpose),
                format!("there is no current release at {base}")
            );
            assert_eq!(server.log(), ["GET /p/latest.json"]);
        }
        for id in ["2026.12", "2027.01"] {
            assert_eq!(
                read(&format!("{base}/{id}"), Purpose::Import),
                format!("release {id} was withdrawn from {base}. There is no current release")
            );
            assert_eq!(
                server.log(),
                [
                    format!("GET /p/{id}/manifest.json"),
                    "GET /p/latest.json".into()
                ]
            );
        }
        assert_eq!(
            read(&format!("{base}/2026.07"), Purpose::Plan),
            format!("there is no release 2026.07 at {base}. There is no current release")
        );
    }

    #[test]
    fn malformed_pointers_are_never_taken_for_a_withdrawal() {
        use serde_json::json;
        let valid = json!({"version": "0.1", "release": null, "withdrawn": ["2026.12"]});
        let mut invalid = vec![
            json!({"version":"0.1", "withdrawn":["2026.12"]}),
            json!({"version":"0.1", "release":null}),
            json!({"version":"0.1", "release":null, "withdrawn":[]}),
            json!({"version":"0.1", "release":null, "withdrawn":[null]}),
            json!({"version":"0.1", "release":null, "withdrawn":["2026.12", "2026.13"]}),
            json!({"version":"0.1", "release":null, "withdrawn":["2026.12", "2026.12"]}),
            json!({"version":"0.1", "release":null, "withdrawn":["2026.12", "2026.11"]}),
        ];
        for field in ["manifest", "manifest_bytes", "manifest_sha256"] {
            let mut pointer = valid.clone();
            pointer[field] = Value::Null;
            invalid.push(pointer);
        }
        for pointer in invalid {
            let dir = tempfile::tempdir().unwrap();
            let base = dir.path().display().to_string();
            std::fs::write(dir.path().join("latest.json"), pointer.to_string()).unwrap();
            let address = Address::parse(&base).unwrap();
            let mut files = Files::new(&address, 0, None);
            assert!(latest(&mut files, &address).is_err(), "{pointer}");
            assert_eq!(
                missing(&mut files, &address, "2026.12"),
                format!("there is no release 2026.12 at {base}"),
                "{pointer}"
            );
        }
        let error = refusal(false, "latest.json", |l| {
            l["withdrawn"] = json!(["2027.01"])
        });
        assert!(error.contains("absent from withdrawn"), "{error}");
    }

    #[test]
    fn the_current_release_can_predate_a_withdrawn_one() {
        // Only a newly allocated id must come after every retired id.
        let error = refusal(false, "latest.json", |l| {
            l["withdrawn"] = serde_json::json!(["2026.12", "2027.01.1"])
        });
        assert_eq!(error, "");
    }

    #[test]
    fn a_local_release_counts_the_files_it_opens() {
        let address = Address::parse(BASE).unwrap();
        let area = selection(&["us/county/99003"], None);
        let s = open(&address, &area, false, Purpose::Import, 0).unwrap();
        let size = |f: &str| std::fs::metadata(format!("{BASE}/{f}")).unwrap().len();
        let all = size("latest.json")
            + size("2027.01/manifest.json")
            + size("2027.01/areas.parquet")
            + size("2027.01/country=us/region=zz/jurisdiction=99003/part-0.parquet");
        assert_eq!(s.release.unwrap().files.received(), all);
        assert!(open(&address, &area, false, Purpose::Import, all).is_ok());
        let e = open(&address, &area, false, Purpose::Import, all - 1)
            .err()
            .unwrap();
        assert!(e.contains("--max-transfer-bytes"), "{e}");
    }

    /// Python's `http.server` is one, and small files still come from it.
    #[test]
    fn a_plan_works_on_a_server_without_ranges() {
        let server = crate::test_server::Server::start();
        const PATH: &str = "2027.01/country=us/region=zz/jurisdiction=99003/part-0.parquet";
        let mut all = 0;
        for file in ["2027.01/manifest.json", "2027.01/areas.parquet", PATH] {
            let body = std::fs::read(format!("{BASE}/{file}")).unwrap();
            all += body.len() as u64;
            server.put(&format!("/p/{file}"), body);
        }
        server.ignore_ranges(true);
        let address = Address::parse(&server.url("/p/2027.01")).unwrap();
        let area = selection(&["us/county/99003"], None);
        let mut source = open(&address, &area, false, Purpose::Plan, 0).unwrap();
        source.narrow(&["key"], &area).unwrap();
        assert_eq!(source.cost(0, 0).unwrap().transfer, 0);
        assert_eq!(source.release.unwrap().files.received(), all);
    }

    /// An object too large to be read whole: its footer and then its
    /// columns come by ranges, and the plan states their size.
    #[test]
    fn a_large_object_is_read_by_ranges_as_planned() {
        use crate::select::Windowed;
        use parquet::arrow::arrow_reader::ParquetRecordBatchReaderBuilder;
        use parquet::arrow::ArrowWriter;
        use parquet::file::properties::WriterProperties;

        const PATH: &str = "country=us/region=zz/jurisdiction=99001/part-0.parquet";
        let small = File::open(format!("{BASE}/2027.01/{PATH}")).unwrap();
        let reader = ParquetRecordBatchReaderBuilder::try_new(small).unwrap();
        let mut metadata = reader
            .metadata()
            .file_metadata()
            .key_value_metadata()
            .unwrap()
            .clone();
        metadata.retain(|kv| kv.key != "ARROW:schema");
        let batch = reader.build().unwrap().next().unwrap().unwrap();
        // Not compressed, so that the columns outweigh the footer.
        let properties = WriterProperties::builder()
            .set_key_value_metadata(Some(metadata))
            .set_max_row_group_row_count(Some(batch.num_rows() * 50))
            .set_dictionary_enabled(false)
            .build();
        let mut writer =
            ArrowWriter::try_new(Vec::new(), batch.schema(), Some(properties)).unwrap();
        for _ in 0..200 {
            writer.write(&batch).unwrap();
        }
        let large = writer.into_inner().unwrap();
        assert!(large.len() as u64 > 2 * WHOLE, "{}", large.len());

        let server = crate::test_server::Server::start();
        let mut manifest: Value = serde_json::from_str(
            &std::fs::read_to_string(format!("{BASE}/2027.01/manifest.json")).unwrap(),
        )
        .unwrap();
        let rows = batch.num_rows() as u64 * 200;
        manifest["objects"][2]["bytes"] = large.len().into();
        manifest["objects"][2]["rows"] = rows.into();
        let put = |m: &Value| server.put("/p/2027.01/manifest.json", m.to_string().into_bytes());
        put(&manifest);
        server.put(&format!("/p/2027.01/{PATH}"), large.clone());

        let address = Address::parse(&server.url("/p/2027.01")).unwrap();
        // A box that only this object meets.
        let area = selection(&[], Some([-87.4999, 43.2001, -87.4998, 43.2002]));
        let mut source = open(&address, &area, false, Purpose::Import, 0).unwrap();
        assert_eq!(names(&source), [PATH]);
        let metadata = server.body_bytes();
        assert!(metadata < WHOLE, "the footer alone: {metadata}");
        source.narrow(&["key"], &area).unwrap();
        let cost = source.cost(0, 0).unwrap();
        assert!(cost.transfer > 0 && cost.transfer < large.len() as u64);
        assert_eq!(server.body_bytes(), metadata, "a plan reads no column");
        let limit = metadata + cost.transfer;
        assert!(source.cost(limit, 0).is_ok());
        let e = source.cost(limit - 1, 0).err().unwrap();
        assert!(e.contains("--max-transfer-bytes"), "{e}");

        let mut window = Windowed::new(&mut source.parts, &area, 0, None, false);
        let found = window.by_ref().count();
        assert!(window.fatal.is_none(), "{:?}", window.fatal);
        drop(window);
        assert!(found > 0 && found.is_multiple_of(200), "{found}");
        assert_eq!(server.body_bytes(), limit, "what was planned");
        let release = source.release.as_ref().unwrap();
        assert_eq!(release.files.received(), limit);
        assert_eq!(release.files.metadata_bytes(), metadata);

        // A plan fetches the footer and nothing before it. What it gets and
        // what it states make up what the import received.
        server.reset();
        let mut planned = open(&address, &area, false, Purpose::Plan, 0).unwrap();
        planned.narrow(&["key"], &area).unwrap();
        let cost = planned.cost(0, 0).unwrap();
        let got = server.body_bytes();
        assert!(got < metadata, "{got} {metadata}");
        assert_eq!(got + cost.transfer, limit);
        assert!(planned.cost(limit, 0).is_ok());
        assert!(planned.cost(limit - 1, 0).is_err());

        // By ranges only the length tells that the file is another one.
        manifest["objects"][2]["bytes"] = (large.len() + 1).into();
        put(&manifest);
        let e = open(&address, &area, false, Purpose::Import, 0)
            .err()
            .unwrap();
        assert!(e.contains("the manifest says"), "{e}");
    }
}
