//! Feed access and the small GTFS tables: everything except
//! `stop_times.txt`, which is streamed (see [`crate::stop_times`]).
//!
//! Reading is tolerant: a UTF-8 byte-order mark, padded cells, optional
//! files and optional columns are all fine; a row that cannot be used is
//! skipped and counted in [`Notes`], never fatal. Only a missing required
//! file or a missing required column fails, with the file named.

use geo::Coord;
use std::collections::{BTreeSet, HashMap};
use std::io::{Read, Seek};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// How many skip reasons are kept verbatim (the run record keeps 20).
const KEEP_REASONS: usize = 20;

/// Source records skipped, and things the user should know, collected
/// while reading without a session at hand.
#[derive(Debug, Default)]
pub struct Notes {
    pub skipped: u64,
    pub reasons: Vec<String>,
    pub warnings: Vec<String>,
}

impl Notes {
    /// Count one skipped source record; the first few reasons are kept.
    pub fn skip(&mut self, reason: impl FnOnce() -> String) {
        self.skipped += 1;
        if self.reasons.len() < KEEP_REASONS {
            self.reasons.push(reason());
        }
    }

    pub fn warn(&mut self, text: impl Into<String>) {
        self.warnings.push(text.into());
    }

    /// Fold another set of notes in.
    pub fn absorb(&mut self, other: Notes) {
        self.skipped += other.skipped;
        for r in other.reasons {
            if self.reasons.len() < KEEP_REASONS {
                self.reasons.push(r);
            }
        }
        self.warnings.extend(other.warnings);
    }
}

/// A feed: a directory of `.txt` tables or a zip of them, on disk or
/// ([`Source::from_bytes`]) held in memory. A zip that wraps the tables
/// in one folder is accepted too.
#[derive(Debug)]
pub struct Source {
    backing: Backing,
    /// For a zip: table name (`stops.txt`) to the entry that holds it.
    members: Option<HashMap<String, String>>,
}

#[derive(Debug)]
enum Backing {
    /// A directory of tables.
    Dir(PathBuf),
    /// A zip on disk.
    ZipPath(PathBuf),
    /// A zip held in memory (a browser upload).
    ZipBytes(Arc<[u8]>),
    /// Unzipped tables provided by a browser directory selection.
    Tables(HashMap<String, Vec<u8>>),
}

/// A zip's table name (`stops.txt`) to the entry that holds it. The
/// shallowest entry wins, so a table at the root beats a copy in a
/// subfolder.
fn members_of<R: Read + Seek>(zip: &zip::ZipArchive<R>) -> HashMap<String, String> {
    let mut members: HashMap<String, String> = HashMap::new();
    for entry in zip.file_names() {
        if entry.ends_with('/') {
            continue;
        }
        let base = entry.rsplit('/').next().unwrap_or(entry).to_string();
        let depth = |e: &str| e.matches('/').count();
        match members.get(&base) {
            Some(existing) if depth(existing) <= depth(entry) => {}
            _ => {
                members.insert(base, entry.to_string());
            }
        }
    }
    members
}

/// Run `f` over one entry of `zip`, named `name` in messages.
fn read_member<R: Read + Seek, T>(
    zip: &mut zip::ZipArchive<R>,
    entry: &str,
    name: &str,
    shown: &str,
    f: impl FnOnce(&mut dyn Read) -> Result<T, String>,
) -> Result<Option<T>, String> {
    let mut member = zip
        .by_name(entry)
        .map_err(|e| format!("cannot read {name} in {shown}: {e}"))?;
    f(&mut member).map(Some)
}

impl Source {
    pub fn open(path: &Path) -> Result<Self, String> {
        if path.is_dir() {
            return Ok(Self {
                backing: Backing::Dir(path.to_path_buf()),
                members: None,
            });
        }
        let file = std::fs::File::open(path)
            .map_err(|e| format!("cannot open {}: {e}", path.display()))?;
        let zip = zip::ZipArchive::new(file)
            .map_err(|e| format!("{} is not a GTFS zip: {e}", path.display()))?;
        Ok(Self {
            backing: Backing::ZipPath(path.to_path_buf()),
            members: Some(members_of(&zip)),
        })
    }

    /// A feed's zip held in memory: the tables are looked up exactly as
    /// for a zip on disk.
    pub fn from_bytes(bytes: Vec<u8>) -> Result<Self, String> {
        let bytes: Arc<[u8]> = bytes.into();
        let zip = zip::ZipArchive::new(std::io::Cursor::new(bytes.clone()))
            .map_err(|e| format!("the feed bytes are not a GTFS zip: {e}"))?;
        Ok(Self {
            backing: Backing::ZipBytes(bytes),
            members: Some(members_of(&zip)),
        })
    }

    /// The feed's path on disk; `None` for a feed held in memory.
    pub fn path(&self) -> Option<&Path> {
        match &self.backing {
            Backing::Dir(p) | Backing::ZipPath(p) => Some(p),
            Backing::ZipBytes(_) | Backing::Tables(_) => None,
        }
    }

    /// How the feed is named in messages.
    fn label(&self) -> String {
        match &self.backing {
            Backing::Dir(p) | Backing::ZipPath(p) => p.display().to_string(),
            Backing::ZipBytes(_) => "the feed bytes".to_string(),
            Backing::Tables(_) => "the uploaded feed".to_string(),
        }
    }

    /// Run `f` over a streaming reader of one table. `Ok(None)` when the
    /// feed has no such table.
    pub fn read<T>(
        &self,
        name: &str,
        f: impl FnOnce(&mut dyn Read) -> Result<T, String>,
    ) -> Result<Option<T>, String> {
        if let Backing::Tables(tables) = &self.backing {
            return tables
                .get(name)
                .map(|bytes| f(&mut bytes.as_slice()))
                .transpose();
        }
        if let Backing::Dir(dir) = &self.backing {
            let path = dir.join(name);
            return match std::fs::File::open(&path) {
                Ok(file) => f(&mut std::io::BufReader::with_capacity(1 << 16, file)).map(Some),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
                Err(e) => Err(format!("cannot read {}: {e}", path.display())),
            };
        }
        let Some(entry) = self.members.as_ref().and_then(|m| m.get(name)) else {
            return Ok(None);
        };
        let shown = self.label();
        match &self.backing {
            Backing::ZipPath(path) => {
                let file =
                    std::fs::File::open(path).map_err(|e| format!("cannot open {shown}: {e}"))?;
                let mut zip =
                    zip::ZipArchive::new(std::io::BufReader::with_capacity(1 << 16, file))
                        .map_err(|e| format!("{shown} is not a GTFS zip: {e}"))?;
                read_member(&mut zip, entry, name, &shown, f)
            }
            Backing::ZipBytes(bytes) => {
                let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes.clone()))
                    .map_err(|e| format!("{shown} is not a GTFS zip: {e}"))?;
                read_member(&mut zip, entry, name, &shown, f)
            }
            Backing::Dir(_) | Backing::Tables(_) => unreachable!("a directory returns above"),
        }
    }

    /// [`Self::read`] for a table the feed must have.
    pub fn read_required<T>(
        &self,
        name: &str,
        f: impl FnOnce(&mut dyn Read) -> Result<T, String>,
    ) -> Result<T, String> {
        self.read(name, f)?
            .ok_or_else(|| format!("the feed is missing the required {name}"))
    }
}

/// The column positions of a table's header row, by name.
pub struct Header {
    file: &'static str,
    cols: HashMap<String, usize>,
}

impl Header {
    /// Read the header of `reader`: names are trimmed and a leading UTF-8
    /// byte-order mark is dropped.
    pub fn read<R: Read>(reader: &mut csv::Reader<R>, file: &'static str) -> Result<Self, String> {
        let headers = reader
            .byte_headers()
            .map_err(|e| format!("{file}: cannot read the header row: {e}"))?;
        let mut cols = HashMap::new();
        for (i, raw) in headers.iter().enumerate() {
            let raw = if i == 0 {
                raw.strip_prefix(b"\xef\xbb\xbf").unwrap_or(raw)
            } else {
                raw
            };
            let name = String::from_utf8_lossy(raw).trim().to_string();
            cols.entry(name).or_insert(i);
        }
        Ok(Self { file, cols })
    }

    pub fn col(&self, name: &str) -> Option<usize> {
        self.cols.get(name).copied()
    }

    pub fn need(&self, name: &str) -> Result<usize, String> {
        self.col(name)
            .ok_or_else(|| format!("{} has no {name} column", self.file))
    }
}

/// The CSV dialect every table is read with.
pub fn csv_reader<R: Read>(reader: R) -> csv::Reader<R> {
    csv::ReaderBuilder::new()
        .flexible(true)
        .buffer_capacity(1 << 16)
        .from_reader(reader)
}

/// A small table read row by row as text.
struct Table<R: Read> {
    reader: csv::Reader<R>,
    header: Header,
    record: csv::StringRecord,
    file: &'static str,
}

impl<R: Read> Table<R> {
    fn new(reader: R, file: &'static str) -> Result<Self, String> {
        let mut reader = csv_reader(reader);
        let header = Header::read(&mut reader, file)?;
        Ok(Self {
            reader,
            header,
            record: csv::StringRecord::new(),
            file,
        })
    }

    /// Advance to the next readable row. A row that is not UTF-8 is
    /// skipped and counted; an I/O failure is fatal.
    fn advance(&mut self, notes: &mut Notes) -> Result<bool, String> {
        loop {
            match self.reader.read_record(&mut self.record) {
                Ok(more) => return Ok(more),
                Err(e) if matches!(e.kind(), csv::ErrorKind::Utf8 { .. }) => {
                    let file = self.file;
                    notes.skip(|| format!("{file}: a row is not UTF-8 ({e})"));
                }
                Err(e) => return Err(format!("{}: {e}", self.file)),
            }
        }
    }

    /// The trimmed cell of the current row; empty when the column or the
    /// cell is absent.
    fn get(&self, col: Option<usize>) -> &str {
        col.and_then(|c| self.record.get(c)).unwrap_or("").trim()
    }

    fn line(&self) -> u64 {
        self.record.position().map(|p| p.line()).unwrap_or(0)
    }
}

/// One row of stops.txt. `coord` is `None` when the row has no usable
/// coordinates (legal for stations, entrances and generic nodes).
#[derive(Debug, Clone)]
pub struct Stop {
    pub id: String,
    pub name: String,
    pub code: String,
    pub desc: String,
    pub coord: Option<Coord<f64>>,
    /// 0 stop or platform, 1 station, 2 entrance, 3 generic node,
    /// 4 boarding area. Blank reads as 0.
    pub location_type: i64,
    pub parent: String,
    pub platform_code: String,
    pub zone_id: String,
    pub wheelchair: Option<i64>,
}

#[derive(Debug, Clone)]
pub struct Route {
    pub id: String,
    pub short_name: String,
    pub long_name: String,
    pub route_type: String,
    pub agency_id: String,
}

#[derive(Debug, Clone)]
pub struct Trip {
    pub id: String,
    pub route_id: String,
    pub service_id: String,
    pub headsign: String,
    pub direction: Option<i64>,
}

#[derive(Debug, Clone)]
pub struct Calendar {
    pub service_id: String,
    /// Monday = 0 … Sunday = 6.
    pub days: [bool; 7],
    pub start: i32,
    pub end: i32,
}

#[derive(Debug, Clone)]
pub struct CalendarDate {
    pub service_id: String,
    pub date: i32,
    pub exception_type: i64,
}

/// One row of frequencies.txt: departures every `headway` seconds from
/// `start` up to, not including, `end`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Frequency {
    pub start: i32,
    pub end: i32,
    pub headway: i32,
}

/// One row of transfers.txt.
#[derive(Debug, Clone)]
pub struct Transfer {
    pub from: String,
    pub to: String,
    /// 0 recommended, 1 timed, 2 needs `min_time`, 3 not possible,
    /// 4 and 5 in-seat. Blank reads as 0.
    pub kind: i64,
    pub min_time: Option<i64>,
    /// The rule names particular routes or trips rather than every
    /// vehicle at the two stops.
    pub specific: bool,
}

/// The feed's small tables.
#[derive(Debug)]
pub struct Feed {
    pub source: Source,
    pub stops: Vec<Stop>,
    pub routes: Vec<Route>,
    /// `agency_id` to `agency_name`.
    pub agencies: HashMap<String, String>,
    pub trips: Vec<Trip>,
    pub calendars: Vec<Calendar>,
    pub calendar_dates: Vec<CalendarDate>,
    /// `trip_id` to its frequencies.txt rows.
    pub frequencies: HashMap<String, Vec<Frequency>>,
    pub transfers: Vec<Transfer>,
    /// Rows skipped while reading these tables.
    pub notes: Notes,
}

impl Feed {
    /// Open a feed zip or directory and read every table but
    /// `stop_times.txt`. stops, routes and trips are required (and
    /// `stop_times.txt` must exist); the rest are optional.
    pub fn open(path: &Path) -> Result<Feed, String> {
        Self::from_source(Source::open(path)?)
    }

    /// A feed zip held in memory (a browser upload), read exactly as the
    /// same zip on disk.
    pub fn from_bytes(bytes: Vec<u8>) -> Result<Feed, String> {
        Self::from_source(Source::from_bytes(bytes)?)
    }

    /// An unzipped feed supplied as named buffers. Reject ambiguous
    /// directories before reading or writing any records.
    pub fn from_tables(files: Vec<(String, Vec<u8>)>) -> Result<Self, String> {
        let mut tables = HashMap::new();
        for (path, bytes) in files {
            let name = path.rsplit('/').next().unwrap_or(&path);
            if name.ends_with(".txt") && tables.insert(name.to_string(), bytes).is_some() {
                return Err(format!("more than one {name} in the uploaded feed"));
            }
        }
        Self::from_source(Source {
            backing: Backing::Tables(tables),
            members: None,
        })
    }

    fn from_source(source: Source) -> Result<Feed, String> {
        let mut notes = Notes::default();
        let stops = source.read_required("stops.txt", |r| read_stops(r, &mut notes))?;
        let routes = source.read_required("routes.txt", |r| read_routes(r, &mut notes))?;
        let trips = source.read_required("trips.txt", |r| read_trips(r, &mut notes))?;
        // Fail now, not after the small tables are written.
        source.read_required("stop_times.txt", |_| Ok(()))?;
        let agencies = source
            .read("agency.txt", |r| read_agencies(r, &mut notes))?
            .unwrap_or_default();
        let calendars = source
            .read("calendar.txt", |r| read_calendar(r, &mut notes))?
            .unwrap_or_default();
        let calendar_dates = source
            .read("calendar_dates.txt", |r| read_calendar_dates(r, &mut notes))?
            .unwrap_or_default();
        let frequencies = source
            .read("frequencies.txt", |r| read_frequencies(r, &mut notes))?
            .unwrap_or_default();
        let transfers = source
            .read("transfers.txt", |r| read_transfers(r, &mut notes))?
            .unwrap_or_default();
        Ok(Feed {
            source,
            stops,
            routes,
            agencies,
            trips,
            calendars,
            calendar_dates,
            frequencies,
            transfers,
            notes,
        })
    }

    /// The agency a route's `agency_id` names: its name when agency.txt
    /// has one, else the id; the feed's only agency when the id is blank.
    pub fn agency_of(&self, route: &Route) -> Option<String> {
        if route.agency_id.is_empty() {
            return match self.agencies.len() {
                1 => self.agencies.values().next().cloned(),
                _ => None,
            };
        }
        Some(
            self.agencies
                .get(&route.agency_id)
                .cloned()
                .unwrap_or_else(|| route.agency_id.clone()),
        )
    }
}

fn read_stops(reader: &mut dyn Read, notes: &mut Notes) -> Result<Vec<Stop>, String> {
    let mut t = Table::new(reader, "stops.txt")?;
    let id = t.header.need("stop_id")?;
    let (name, code, desc) = (
        t.header.col("stop_name"),
        t.header.col("stop_code"),
        t.header.col("stop_desc"),
    );
    let (lat, lon) = (t.header.col("stop_lat"), t.header.col("stop_lon"));
    let (kind, parent) = (
        t.header.col("location_type"),
        t.header.col("parent_station"),
    );
    let (platform, zone, wheelchair) = (
        t.header.col("platform_code"),
        t.header.col("zone_id"),
        t.header.col("wheelchair_boarding"),
    );
    let mut seen: BTreeSet<String> = BTreeSet::new();
    let mut out = Vec::new();
    while t.advance(notes)? {
        let stop_id = t.get(Some(id));
        if stop_id.is_empty() {
            let line = t.line();
            notes.skip(|| format!("stops.txt line {line}: no stop_id"));
            continue;
        }
        if !seen.insert(stop_id.to_string()) {
            notes.skip(|| {
                format!("stops.txt: stop_id '{stop_id}' appears twice; the first is kept")
            });
            continue;
        }
        let coord = match (t.get(lon).parse::<f64>(), t.get(lat).parse::<f64>()) {
            (Ok(x), Ok(y)) if x.is_finite() && y.is_finite() => Some(Coord { x, y }),
            _ => None,
        };
        out.push(Stop {
            id: stop_id.to_string(),
            name: t.get(name).to_string(),
            code: t.get(code).to_string(),
            desc: t.get(desc).to_string(),
            coord,
            location_type: t.get(kind).parse().unwrap_or(0),
            parent: t.get(parent).to_string(),
            platform_code: t.get(platform).to_string(),
            zone_id: t.get(zone).to_string(),
            wheelchair: t.get(wheelchair).parse().ok(),
        });
    }
    Ok(out)
}

fn read_routes(reader: &mut dyn Read, notes: &mut Notes) -> Result<Vec<Route>, String> {
    let mut t = Table::new(reader, "routes.txt")?;
    let id = t.header.need("route_id")?;
    let (short, long, kind, agency) = (
        t.header.col("route_short_name"),
        t.header.col("route_long_name"),
        t.header.col("route_type"),
        t.header.col("agency_id"),
    );
    let mut seen: BTreeSet<String> = BTreeSet::new();
    let mut out = Vec::new();
    while t.advance(notes)? {
        let route_id = t.get(Some(id));
        if route_id.is_empty() || !seen.insert(route_id.to_string()) {
            let line = t.line();
            notes.skip(|| format!("routes.txt line {line}: a blank or repeated route_id"));
            continue;
        }
        out.push(Route {
            id: route_id.to_string(),
            short_name: t.get(short).to_string(),
            long_name: t.get(long).to_string(),
            route_type: t.get(kind).to_string(),
            agency_id: t.get(agency).to_string(),
        });
    }
    Ok(out)
}

fn read_agencies(
    reader: &mut dyn Read,
    notes: &mut Notes,
) -> Result<HashMap<String, String>, String> {
    let mut t = Table::new(reader, "agency.txt")?;
    let (id, name) = (t.header.col("agency_id"), t.header.col("agency_name"));
    let mut out = HashMap::new();
    while t.advance(notes)? {
        let agency_name = t.get(name);
        let key = t.get(id);
        if agency_name.is_empty() && key.is_empty() {
            continue;
        }
        let shown = if agency_name.is_empty() {
            key
        } else {
            agency_name
        };
        out.insert(key.to_string(), shown.to_string());
    }
    Ok(out)
}

fn read_trips(reader: &mut dyn Read, notes: &mut Notes) -> Result<Vec<Trip>, String> {
    let mut t = Table::new(reader, "trips.txt")?;
    let id = t.header.need("trip_id")?;
    let (route, service, headsign, direction) = (
        t.header.col("route_id"),
        t.header.col("service_id"),
        t.header.col("trip_headsign"),
        t.header.col("direction_id"),
    );
    let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut out = Vec::new();
    while t.advance(notes)? {
        let trip_id = t.get(Some(id));
        if trip_id.is_empty() || !seen.insert(trip_id.to_string()) {
            let line = t.line();
            notes.skip(|| format!("trips.txt line {line}: a blank or repeated trip_id"));
            continue;
        }
        out.push(Trip {
            id: trip_id.to_string(),
            route_id: t.get(route).to_string(),
            service_id: t.get(service).to_string(),
            headsign: t.get(headsign).to_string(),
            direction: t.get(direction).parse().ok(),
        });
    }
    Ok(out)
}

fn read_calendar(reader: &mut dyn Read, notes: &mut Notes) -> Result<Vec<Calendar>, String> {
    let mut t = Table::new(reader, "calendar.txt")?;
    let id = t.header.need("service_id")?;
    let days = [
        "monday",
        "tuesday",
        "wednesday",
        "thursday",
        "friday",
        "saturday",
        "sunday",
    ]
    .map(|d| t.header.col(d));
    let (start, end) = (t.header.need("start_date")?, t.header.need("end_date")?);
    let mut out = Vec::new();
    while t.advance(notes)? {
        let dates = (
            parse_yyyymmdd(t.get(Some(start))),
            parse_yyyymmdd(t.get(Some(end))),
        );
        let (Some(start), Some(end)) = dates else {
            let line = t.line();
            notes.skip(|| format!("calendar.txt line {line}: a date is not YYYYMMDD"));
            continue;
        };
        out.push(Calendar {
            service_id: t.get(Some(id)).to_string(),
            // "1" is on; anything else, or an absent column, is off.
            days: days.map(|d| t.get(d) == "1"),
            start,
            end,
        });
    }
    Ok(out)
}

fn read_calendar_dates(
    reader: &mut dyn Read,
    notes: &mut Notes,
) -> Result<Vec<CalendarDate>, String> {
    let mut t = Table::new(reader, "calendar_dates.txt")?;
    let id = t.header.need("service_id")?;
    let (date, kind) = (t.header.need("date")?, t.header.need("exception_type")?);
    let mut out = Vec::new();
    while t.advance(notes)? {
        let parsed = (
            parse_yyyymmdd(t.get(Some(date))),
            t.get(Some(kind)).parse::<i64>().ok(),
        );
        let (Some(date), Some(exception_type)) = parsed else {
            let line = t.line();
            notes.skip(|| format!("calendar_dates.txt line {line}: a bad date or exception_type"));
            continue;
        };
        out.push(CalendarDate {
            service_id: t.get(Some(id)).to_string(),
            date,
            exception_type,
        });
    }
    Ok(out)
}

fn read_frequencies(
    reader: &mut dyn Read,
    notes: &mut Notes,
) -> Result<HashMap<String, Vec<Frequency>>, String> {
    let mut t = Table::new(reader, "frequencies.txt")?;
    let id = t.header.need("trip_id")?;
    let (start, end, headway) = (
        t.header.need("start_time")?,
        t.header.need("end_time")?,
        t.header.need("headway_secs")?,
    );
    let mut out: HashMap<String, Vec<Frequency>> = HashMap::new();
    while t.advance(notes)? {
        let parsed = (
            parse_gtfs_time(t.get(Some(start))).ok(),
            parse_gtfs_time(t.get(Some(end))).ok(),
            t.get(Some(headway)).parse::<i64>().ok(),
        );
        match parsed {
            (Some(start), Some(end), Some(headway))
                if headway > 0 && headway <= i64::from(i32::MAX) =>
            {
                out.entry(t.get(Some(id)).to_string())
                    .or_default()
                    .push(Frequency {
                        start: start as i32,
                        end: end as i32,
                        headway: headway as i32,
                    });
            }
            _ => {
                let line = t.line();
                notes.skip(|| {
                    format!(
                        "frequencies.txt line {line}: a bad time or a headway that is not positive"
                    )
                });
            }
        }
    }
    Ok(out)
}

fn read_transfers(reader: &mut dyn Read, notes: &mut Notes) -> Result<Vec<Transfer>, String> {
    let mut t = Table::new(reader, "transfers.txt")?;
    let (from, to) = (t.header.col("from_stop_id"), t.header.col("to_stop_id"));
    let (kind, min_time) = (
        t.header.col("transfer_type"),
        t.header.col("min_transfer_time"),
    );
    let specifics =
        ["from_route_id", "to_route_id", "from_trip_id", "to_trip_id"].map(|c| t.header.col(c));
    let mut out = Vec::new();
    while t.advance(notes)? {
        out.push(Transfer {
            from: t.get(from).to_string(),
            to: t.get(to).to_string(),
            kind: t.get(kind).parse().unwrap_or(0),
            min_time: t.get(min_time).parse::<i64>().ok().filter(|s| *s >= 0),
            specific: specifics.iter().any(|c| !t.get(*c).is_empty()),
        });
    }
    Ok(out)
}

/// A GTFS date cell ("20260112") as the comparable `YYYYMMDD` integer.
pub fn parse_yyyymmdd(s: &str) -> Option<i32> {
    let s = s.trim();
    (s.len() == 8 && s.bytes().all(|b| b.is_ascii_digit()))
        .then(|| s.parse().ok())
        .flatten()
}

/// A GTFS time ("HH:MM:SS") to seconds since the service day's midnight.
/// Hours may exceed 23 for service after midnight; minutes and seconds
/// may not exceed 59.
pub fn parse_gtfs_time(s: &str) -> Result<i64, String> {
    let s = s.trim();
    let bad = || format!("bad GTFS time '{s}' (want HH:MM:SS)");
    let part = |p: Option<&str>| -> Option<i64> {
        let p = p?;
        (!p.is_empty() && p.len() <= 4 && p.bytes().all(|b| b.is_ascii_digit()))
            .then(|| p.parse().ok())
            .flatten()
    };
    let mut parts = s.split(':');
    let h = part(parts.next()).ok_or_else(bad)?;
    let m = part(parts.next()).ok_or_else(bad)?;
    let sec = part(parts.next()).ok_or_else(bad)?;
    if parts.next().is_some() || m > 59 || sec > 59 {
        return Err(bad());
    }
    Ok(h * 3600 + m * 60 + sec)
}

/// Seconds since midnight as `HH:MM:SS` (hours run past 23).
pub fn hms(seconds: i32) -> String {
    let s = seconds.max(0);
    format!("{:02}:{:02}:{:02}", s / 3600, (s / 60) % 60, s % 60)
}

/// A service day: the GTFS `YYYYMMDD` integer plus its weekday (Monday =
/// 0 … Sunday = 6) for the calendar flags.
pub type ServiceDate = (i32, usize);

/// A `--date YYYYMMDD` flag value to a [`ServiceDate`].
pub fn parse_service_date(s: &str) -> Result<ServiceDate, String> {
    let bad = || format!("--date: bad date '{s}' (want YYYYMMDD)");
    let d = parse_yyyymmdd(s).ok_or_else(bad)?;
    let (y, m, day) = (d / 10_000, (d / 100) % 100, d % 100);
    if !(1..=12).contains(&m) || !(1..=31).contains(&day) {
        return Err(bad());
    }
    Ok((d, weekday(y as i64, m as u32, day as u32)))
}

/// Days since 1970-01-01 (Howard Hinnant's days_from_civil).
fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let mp = (m as i64 + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// Monday = 0 … Sunday = 6 (1970-01-01 was a Thursday).
fn weekday(y: i64, m: u32, d: u32) -> usize {
    (days_from_civil(y, m, d) + 3).rem_euclid(7) as usize
}

/// The services running on a date: calendar rows whose span covers it
/// with the weekday flag on, minus `exception_type = 2` removals, plus
/// `exception_type = 1` additions.
pub fn active_services(feed: &Feed, date: ServiceDate) -> BTreeSet<String> {
    let (d, wd) = date;
    let mut active: BTreeSet<String> = feed
        .calendars
        .iter()
        .filter(|c| c.start <= d && d <= c.end && c.days[wd])
        .map(|c| c.service_id.clone())
        .collect();
    for cd in &feed.calendar_dates {
        if cd.date == d {
            match cd.exception_type {
                1 => {
                    active.insert(cd.service_id.clone());
                }
                2 => {
                    active.remove(&cd.service_id);
                }
                _ => {}
            }
        }
    }
    active
}

/// The first and last date any calendar row or exception names, for the
/// "nothing runs on that date" hint.
pub fn calendar_span(feed: &Feed) -> Option<(i32, i32)> {
    let dates = feed
        .calendars
        .iter()
        .flat_map(|c| [c.start, c.end])
        .chain(feed.calendar_dates.iter().map(|c| c.date));
    dates.fold(None, |span, d| match span {
        None => Some((d, d)),
        Some((lo, hi)) => Some((lo.min(d), hi.max(d))),
    })
}
