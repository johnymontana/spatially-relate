//! `stop_times.txt`, streamed. The file is by far the largest table of a
//! feed (TriMet: 2.6 million rows, 176 MB), so it is never materialised:
//! rows are parsed one at a time and handed on a trip at a time.
//!
//! Feeds normally write a trip's rows together, but the specification
//! does not require it. [`scan_csv`] notices a trip whose rows come back
//! after another trip's and reports [`Scan::Ungrouped`]; the caller then
//! builds a [`SortedCalls`] — an external merge sort in a temporary
//! directory — and streams the trips from that instead.

use crate::feed::{csv_reader, parse_gtfs_time, Header, Notes};
use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap};
use std::io::{BufReader, BufWriter, Read, Write};
use std::path::{Path, PathBuf};

/// The stop index of a call whose `stop_id` is not in stops.txt.
pub const NO_STOP: u32 = u32::MAX;

/// One row of stop_times.txt for a trip that runs, before cleaning.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RawCall {
    /// Index into the feed's stops, or [`NO_STOP`].
    pub stop: u32,
    pub seq: u32,
    /// Seconds since midnight; `None` when the cell is blank.
    pub arr: Option<i32>,
    pub dep: Option<i32>,
    /// The row's line in the file: the tie-break between two rows of a
    /// trip that claim the same `stop_sequence`.
    pub line: u64,
}

/// What the reader needs to know about the rest of the feed.
pub struct Lookup<'a> {
    /// `trip_id` to its index in the feed's trips.
    pub trips: HashMap<&'a str, u32>,
    /// By trip index: whether the trip runs on the service day.
    pub wanted: Vec<bool>,
    /// `stop_id` to its index in the feed's stops.
    pub stops: HashMap<&'a str, u32>,
}

/// How a pass over the CSV ended.
#[derive(Debug, PartialEq, Eq)]
pub enum Scan {
    /// Every trip's rows were contiguous, or the consumer asked to stop.
    Complete,
    /// The rows of `trip_id` resumed at `line` after another trip's: the
    /// file is not grouped by trip and what was consumed so far is
    /// unusable.
    Ungrouped { trip_id: String, line: u64 },
}

/// Row counts of one pass.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct ScanStats {
    /// Data rows in the file.
    pub rows: u64,
    /// Rows that belong to a trip running on the service day.
    pub rows_on_day: u64,
}

/// The columns of stop_times.txt and the row decoder shared by the
/// streaming scan and the sort.
struct RowParser {
    trip: usize,
    stop: usize,
    seq: usize,
    arr: Option<usize>,
    dep: Option<usize>,
    /// The previous row's `trip_id` and what it resolved to, so a run of
    /// rows for one trip costs one hash lookup.
    last_trip: Vec<u8>,
    last: Resolved,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Resolved {
    /// A trip that runs on the service day.
    Wanted(u32),
    /// A trip that does not run, or one trips.txt does not list.
    Ignored,
}

enum Parsed {
    Ignored,
    Skipped,
    Call(u32, RawCall),
}

impl RowParser {
    fn new(header: &Header) -> Result<Self, String> {
        Ok(Self {
            trip: header.need("trip_id")?,
            stop: header.need("stop_id")?,
            seq: header.need("stop_sequence")?,
            arr: header.col("arrival_time"),
            dep: header.col("departure_time"),
            last_trip: Vec::new(),
            last: Resolved::Ignored,
        })
    }

    fn parse(
        &mut self,
        record: &csv::ByteRecord,
        line: u64,
        lookup: &Lookup,
        notes: &mut Notes,
    ) -> Parsed {
        let cell = |col: usize| record.get(col).map(<[u8]>::trim_ascii).unwrap_or(b"");
        let trip_id = cell(self.trip);
        if self.last_trip.is_empty() || trip_id != self.last_trip.as_slice() {
            self.last_trip.clear();
            self.last_trip.extend_from_slice(trip_id);
            self.last = match std::str::from_utf8(trip_id)
                .ok()
                .and_then(|id| lookup.trips.get(id))
            {
                Some(t) if lookup.wanted[*t as usize] => Resolved::Wanted(*t),
                Some(_) => Resolved::Ignored,
                None => {
                    let shown = String::from_utf8_lossy(trip_id).into_owned();
                    notes.skip(|| {
                        format!("stop_times.txt line {line}: trip '{shown}' is not in trips.txt")
                    });
                    Resolved::Ignored
                }
            };
        }
        let Resolved::Wanted(trip) = self.last else {
            return Parsed::Ignored;
        };
        let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).into_owned();
        let seq_cell = cell(self.seq);
        let Some(seq) = std::str::from_utf8(seq_cell)
            .ok()
            .and_then(|s| s.parse::<u32>().ok())
        else {
            notes.skip(|| {
                format!(
                    "stop_times.txt line {line}: bad stop_sequence '{}'",
                    text(seq_cell)
                )
            });
            return Parsed::Skipped;
        };
        let mut time = |col: Option<usize>, name: &str| -> Result<Option<i32>, ()> {
            let bytes = col.map(&cell).unwrap_or(b"");
            if bytes.is_empty() {
                return Ok(None);
            }
            match std::str::from_utf8(bytes).ok().map(parse_gtfs_time) {
                Some(Ok(s)) if s <= i64::from(i32::MAX) => Ok(Some(s as i32)),
                _ => {
                    notes.skip(|| {
                        format!("stop_times.txt line {line}: bad {name} '{}'", text(bytes))
                    });
                    Err(())
                }
            }
        };
        let Ok(arr) = time(self.arr, "arrival_time") else {
            return Parsed::Skipped;
        };
        let Ok(dep) = time(self.dep, "departure_time") else {
            return Parsed::Skipped;
        };
        let stop = std::str::from_utf8(cell(self.stop))
            .ok()
            .and_then(|id| lookup.stops.get(id))
            .copied()
            .unwrap_or(NO_STOP);
        Parsed::Call(
            trip,
            RawCall {
                stop,
                seq,
                arr,
                dep,
                line,
            },
        )
    }
}

/// Read one record, skipping nothing: a CSV-level failure here is an I/O
/// or framing error and ends the run.
fn next_record<R: Read>(
    reader: &mut csv::Reader<R>,
    record: &mut csv::ByteRecord,
) -> Result<bool, String> {
    reader
        .read_byte_record(record)
        .map_err(|e| format!("stop_times.txt: {e}"))
}

/// The line a record starts on (the header is line 1).
fn line_of(record: &csv::ByteRecord, row: u64) -> u64 {
    record.position().map(|p| p.line()).unwrap_or(row + 1)
}

/// Stream stop_times.txt, calling `on_trip` once per trip that runs on
/// the service day with that trip's rows in file order. `on_trip`
/// returns `false` to stop early. The scan ends with
/// [`Scan::Ungrouped`] the moment a trip's rows turn out not to be
/// contiguous.
pub fn scan_csv<R: Read>(
    reader: R,
    lookup: &Lookup,
    notes: &mut Notes,
    stats: &mut ScanStats,
    mut on_trip: impl FnMut(u32, &mut Vec<RawCall>) -> Result<bool, String>,
) -> Result<Scan, String> {
    let mut reader = csv_reader(reader);
    let header = Header::read(&mut reader, "stop_times.txt")?;
    let mut parser = RowParser::new(&header)?;
    let mut record = csv::ByteRecord::new();
    let mut seen = vec![false; lookup.wanted.len()];
    let mut current: Option<u32> = None;
    let mut calls: Vec<RawCall> = Vec::new();
    while next_record(&mut reader, &mut record)? {
        stats.rows += 1;
        let line = line_of(&record, stats.rows);
        let (trip, call) = match parser.parse(&record, line, lookup, notes) {
            Parsed::Call(trip, call) => (trip, call),
            Parsed::Skipped => {
                stats.rows_on_day += 1;
                continue;
            }
            Parsed::Ignored => continue,
        };
        stats.rows_on_day += 1;
        if current != Some(trip) {
            if let Some(done) = current.take() {
                if !on_trip(done, &mut calls)? {
                    return Ok(Scan::Complete);
                }
                calls.clear();
            }
            if seen[trip as usize] {
                let trip_id = String::from_utf8_lossy(&parser.last_trip).into_owned();
                return Ok(Scan::Ungrouped { trip_id, line });
            }
            seen[trip as usize] = true;
            current = Some(trip);
        }
        calls.push(call);
    }
    if let Some(done) = current {
        on_trip(done, &mut calls)?;
    }
    Ok(Scan::Complete)
}

/// A scratch directory removed when dropped.
struct ScratchDir(PathBuf);

impl ScratchDir {
    fn create() -> Result<Self, String> {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let base = std::env::temp_dir();
        for attempt in 0..16u32 {
            let dir = base.join(format!(
                "gtfs-to-graph-{}-{nanos:x}-{attempt}",
                std::process::id()
            ));
            match std::fs::create_dir(&dir) {
                Ok(()) => return Ok(Self(dir)),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(e) => {
                    return Err(format!(
                        "cannot create a scratch directory under {}: {e}",
                        base.display()
                    ))
                }
            }
        }
        Err(format!(
            "cannot create a scratch directory under {}",
            base.display()
        ))
    }
}

impl Drop for ScratchDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// One call as the sort stores it: 28 little-endian bytes.
const RECORD_BYTES: usize = 28;
/// The stored form of a blank time.
const BLANK: i32 = i32::MIN;

type SortKey = (u32, u32, u64);

fn encode(trip: u32, c: &RawCall) -> [u8; RECORD_BYTES] {
    let mut b = [0u8; RECORD_BYTES];
    b[0..4].copy_from_slice(&trip.to_le_bytes());
    b[4..8].copy_from_slice(&c.seq.to_le_bytes());
    b[8..16].copy_from_slice(&c.line.to_le_bytes());
    b[16..20].copy_from_slice(&c.stop.to_le_bytes());
    b[20..24].copy_from_slice(&c.arr.unwrap_or(BLANK).to_le_bytes());
    b[24..28].copy_from_slice(&c.dep.unwrap_or(BLANK).to_le_bytes());
    b
}

fn decode(b: &[u8; RECORD_BYTES]) -> (u32, RawCall) {
    let u32_at = |i: usize| u32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]]);
    let i32_at = |i: usize| i32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]]);
    let mut line = [0u8; 8];
    line.copy_from_slice(&b[8..16]);
    let time = |v: i32| (v != BLANK).then_some(v);
    (
        u32_at(0),
        RawCall {
            seq: u32_at(4),
            line: u64::from_le_bytes(line),
            stop: u32_at(16),
            arr: time(i32_at(20)),
            dep: time(i32_at(24)),
        },
    )
}

fn read_stored<R: Read>(reader: &mut R) -> Result<Option<(u32, RawCall)>, String> {
    let mut b = [0u8; RECORD_BYTES];
    match reader.read_exact(&mut b) {
        Ok(()) => Ok(Some(decode(&b))),
        Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => Ok(None),
        Err(e) => Err(format!("cannot read the sorted stop_times: {e}")),
    }
}

/// The service day's stop_times sorted by trip and stop sequence, on
/// disk: the fallback for a file that is not grouped by trip. Memory
/// stays bounded by the run size whatever the size of the feed.
pub struct SortedCalls {
    dir: ScratchDir,
    path: PathBuf,
    /// Calls stored.
    pub rows: u64,
}

impl SortedCalls {
    /// The rows a run holds in memory before it is sorted and written
    /// (about 20 MB).
    pub const RUN_ROWS: usize = 500_000;

    /// Read the whole CSV, keep the rows of trips that run, and sort
    /// them by (trip, stop_sequence, line) through runs of `run_rows`.
    pub fn build<R: Read>(
        reader: R,
        lookup: &Lookup,
        notes: &mut Notes,
        stats: &mut ScanStats,
        run_rows: usize,
    ) -> Result<Self, String> {
        let dir = ScratchDir::create()?;
        let io = |e: std::io::Error| format!("cannot write the stop_times sort: {e}");
        let mut reader = csv_reader(reader);
        let header = Header::read(&mut reader, "stop_times.txt")?;
        let mut parser = RowParser::new(&header)?;
        let mut record = csv::ByteRecord::new();
        let run_rows = run_rows.max(1);
        let mut run: Vec<(SortKey, [u8; RECORD_BYTES])> = Vec::new();
        let mut runs: Vec<PathBuf> = Vec::new();
        let mut rows: u64 = 0;
        let flush = |run: &mut Vec<(SortKey, [u8; RECORD_BYTES])>,
                     runs: &mut Vec<PathBuf>|
         -> Result<(), String> {
            if run.is_empty() {
                return Ok(());
            }
            run.sort_unstable_by_key(|(key, _)| *key);
            let path = dir.0.join(format!("run-{}.bin", runs.len()));
            let mut out = BufWriter::new(std::fs::File::create(&path).map_err(io)?);
            for (_, bytes) in run.iter() {
                out.write_all(bytes).map_err(io)?;
            }
            out.flush().map_err(io)?;
            runs.push(path);
            run.clear();
            Ok(())
        };
        while next_record(&mut reader, &mut record)? {
            stats.rows += 1;
            let line = line_of(&record, stats.rows);
            match parser.parse(&record, line, lookup, notes) {
                Parsed::Call(trip, call) => {
                    stats.rows_on_day += 1;
                    rows += 1;
                    run.push(((trip, call.seq, call.line), encode(trip, &call)));
                    if run.len() >= run_rows {
                        flush(&mut run, &mut runs)?;
                    }
                }
                Parsed::Skipped => stats.rows_on_day += 1,
                Parsed::Ignored => {}
            }
        }
        flush(&mut run, &mut runs)?;
        drop(run);
        let path = dir.0.join("sorted.bin");
        merge_runs(&runs, &path)?;
        for run in &runs {
            let _ = std::fs::remove_file(run);
        }
        Ok(Self { dir, path, rows })
    }

    /// Where the sorted calls live (inside the scratch directory).
    pub fn dir(&self) -> &Path {
        &self.dir.0
    }

    /// Call `on_trip` once per trip, rows in stop-sequence order;
    /// `false` stops early.
    pub fn for_each_trip(
        &self,
        mut on_trip: impl FnMut(u32, &mut Vec<RawCall>) -> Result<bool, String>,
    ) -> Result<(), String> {
        let file = std::fs::File::open(&self.path)
            .map_err(|e| format!("cannot read the sorted stop_times: {e}"))?;
        let mut reader = BufReader::with_capacity(1 << 16, file);
        let mut current: Option<u32> = None;
        let mut calls: Vec<RawCall> = Vec::new();
        while let Some((trip, call)) = read_stored(&mut reader)? {
            if current != Some(trip) {
                if let Some(done) = current.take() {
                    if !on_trip(done, &mut calls)? {
                        return Ok(());
                    }
                    calls.clear();
                }
                current = Some(trip);
            }
            calls.push(call);
        }
        if let Some(done) = current {
            on_trip(done, &mut calls)?;
        }
        Ok(())
    }
}

/// K-way merge of sorted runs into one sorted file.
fn merge_runs(runs: &[PathBuf], out: &Path) -> Result<(), String> {
    let io = |e: std::io::Error| format!("cannot write the stop_times sort: {e}");
    let mut readers = Vec::with_capacity(runs.len());
    for run in runs {
        readers.push(BufReader::with_capacity(
            1 << 16,
            std::fs::File::open(run).map_err(io)?,
        ));
    }
    let mut out = BufWriter::new(std::fs::File::create(out).map_err(io)?);
    let mut heap: BinaryHeap<Reverse<(SortKey, usize, [u8; RECORD_BYTES])>> = BinaryHeap::new();
    let mut pull = |i: usize,
                    heap: &mut BinaryHeap<Reverse<(SortKey, usize, [u8; RECORD_BYTES])>>|
     -> Result<(), String> {
        if let Some((trip, call)) = read_stored(&mut readers[i])? {
            heap.push(Reverse((
                (trip, call.seq, call.line),
                i,
                encode(trip, &call),
            )));
        }
        Ok(())
    };
    for i in 0..runs.len() {
        pull(i, &mut heap)?;
    }
    while let Some(Reverse((_, i, bytes))) = heap.pop() {
        out.write_all(&bytes).map_err(io)?;
        pull(i, &mut heap)?;
    }
    out.flush().map_err(io)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lookup<'a>(trips: &[&'a str], stops: &[&'a str]) -> Lookup<'a> {
        Lookup {
            trips: trips
                .iter()
                .enumerate()
                .map(|(i, t)| (*t, i as u32))
                .collect(),
            wanted: vec![true; trips.len()],
            stops: stops
                .iter()
                .enumerate()
                .map(|(i, s)| (*s, i as u32))
                .collect(),
        }
    }

    type Trips = Vec<(u32, Vec<(u32, u32, Option<i32>)>)>;

    fn collect_csv(csv: &str, lookup: &Lookup) -> (Scan, Trips, Notes, ScanStats) {
        let mut out = Vec::new();
        let mut notes = Notes::default();
        let mut stats = ScanStats::default();
        let scan = scan_csv(
            csv.as_bytes(),
            lookup,
            &mut notes,
            &mut stats,
            |t, calls| {
                out.push((t, calls.iter().map(|c| (c.stop, c.seq, c.dep)).collect()));
                Ok(true)
            },
        )
        .unwrap();
        (scan, out, notes, stats)
    }

    const GROUPED: &str = "trip_id,arrival_time,departure_time,stop_id,stop_sequence\n\
        A,08:00:00,08:00:00,S1,1\n\
        A,,,S2,2\n\
        A,08:10:00,08:10:00,S3,3\n\
        B,09:00:00,09:00:00,S3,1\n\
        B,09:05:00,09:05:00,S1,2\n";

    #[test]
    fn a_grouped_file_streams_trip_by_trip() {
        let lookup = lookup(&["A", "B"], &["S1", "S2", "S3"]);
        let (scan, trips, notes, stats) = collect_csv(GROUPED, &lookup);
        assert_eq!(scan, Scan::Complete);
        assert_eq!(trips.len(), 2);
        assert_eq!(
            trips[0],
            (
                0,
                vec![(0, 1, Some(28_800)), (1, 2, None), (2, 3, Some(29_400))]
            )
        );
        assert_eq!(trips[1].1.len(), 2);
        assert_eq!(notes.skipped, 0);
        assert_eq!((stats.rows, stats.rows_on_day), (5, 5));
    }

    #[test]
    fn a_byte_order_mark_and_padded_cells_are_fine() {
        let csv =
            "\u{feff}trip_id, stop_id ,stop_sequence,departure_time\n A , S2 , 4 , 25:00:00 \n";
        let lookup = lookup(&["A"], &["S1", "S2"]);
        let (scan, trips, notes, _) = collect_csv(csv, &lookup);
        assert_eq!(scan, Scan::Complete);
        // No arrival_time column at all: the cell reads as blank.
        assert_eq!(trips, vec![(0, vec![(1, 4, Some(90_000))])]);
        assert_eq!(notes.skipped, 0);
    }

    #[test]
    fn trips_off_the_service_day_and_bad_rows_are_left_out() {
        let csv = "trip_id,arrival_time,departure_time,stop_id,stop_sequence\n\
            A,08:00:00,08:00:00,S1,1\n\
            A,08:99:00,08:05:00,S2,2\n\
            A,08:10:00,08:10:00,S3,x\n\
            A,08:20:00,08:20:00,nowhere,4\n\
            B,09:00:00,09:00:00,S1,1\n\
            ghost,09:00:00,09:00:00,S1,1\n";
        let mut lookup = lookup(&["A", "B"], &["S1", "S2", "S3"]);
        lookup.wanted[1] = false;
        let (scan, trips, notes, stats) = collect_csv(csv, &lookup);
        assert_eq!(scan, Scan::Complete);
        // The bad time and the bad sequence are skipped; the unknown
        // stop stays (as NO_STOP) so the trip's ends are still judged.
        assert_eq!(
            trips,
            vec![(0, vec![(0, 1, Some(28_800)), (NO_STOP, 4, Some(30_000))])]
        );
        assert_eq!(notes.skipped, 3, "{:?}", notes.reasons);
        assert!(notes.reasons[0].contains("bad arrival_time '08:99:00'"));
        assert!(notes.reasons[1].contains("bad stop_sequence 'x'"));
        assert!(notes.reasons[2].contains("trip 'ghost' is not in trips.txt"));
        assert_eq!((stats.rows, stats.rows_on_day), (6, 4));
    }

    const UNGROUPED: &str = "trip_id,arrival_time,departure_time,stop_id,stop_sequence\n\
        A,08:00:00,08:00:00,S1,1\n\
        B,09:05:00,09:05:00,S1,2\n\
        A,08:10:00,08:10:00,S3,3\n\
        B,09:00:00,09:00:00,S3,1\n\
        A,,,S2,2\n";

    #[test]
    fn an_ungrouped_file_is_detected() {
        let lookup = lookup(&["A", "B"], &["S1", "S2", "S3"]);
        let (scan, _, _, _) = collect_csv(UNGROUPED, &lookup);
        assert_eq!(
            scan,
            Scan::Ungrouped {
                trip_id: "A".into(),
                line: 4
            }
        );
    }

    #[test]
    fn the_on_disk_sort_regroups_an_ungrouped_file() {
        let lookup = lookup(&["A", "B"], &["S1", "S2", "S3"]);
        // One row per run forces a five-way merge.
        for run_rows in [1, 2, SortedCalls::RUN_ROWS] {
            let mut notes = Notes::default();
            let mut stats = ScanStats::default();
            let sorted = SortedCalls::build(
                UNGROUPED.as_bytes(),
                &lookup,
                &mut notes,
                &mut stats,
                run_rows,
            )
            .unwrap();
            assert_eq!(sorted.rows, 5);
            let mut trips: Trips = Vec::new();
            sorted
                .for_each_trip(|t, calls| {
                    trips.push((t, calls.iter().map(|c| (c.stop, c.seq, c.dep)).collect()));
                    Ok(true)
                })
                .unwrap();
            // Exactly what the grouped file yields, in sequence order.
            let (_, grouped, _, _) = collect_csv(GROUPED, &lookup);
            assert_eq!(trips, grouped, "run_rows {run_rows}");
            // The scratch directory goes away with the sort.
            let dir = sorted.dir().to_path_buf();
            assert!(dir.is_dir());
            drop(sorted);
            assert!(!dir.exists());
        }
    }

    #[test]
    fn stored_calls_round_trip() {
        let call = RawCall {
            stop: NO_STOP,
            seq: 7,
            arr: None,
            dep: Some(0),
            line: 1 << 40,
        };
        assert_eq!(decode(&encode(9, &call)), (9, call));
    }

    #[test]
    fn a_consumer_can_stop_early() {
        let lookup = lookup(&["A", "B"], &["S1", "S2", "S3"]);
        let mut n = 0;
        let scan = scan_csv(
            GROUPED.as_bytes(),
            &lookup,
            &mut Notes::default(),
            &mut ScanStats::default(),
            |_, _| {
                n += 1;
                Ok(false)
            },
        )
        .unwrap();
        assert_eq!((scan, n), (Scan::Complete, 1));
    }
}
