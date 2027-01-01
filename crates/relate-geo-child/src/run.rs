//! Run accounting: the one record of what a run did. Every number in it
//! comes from the host's own write counters, and the prose summary, the
//! JSON summary and the stored `GeoImportRun` node are all rendered from
//! this one struct, so they cannot disagree.

use crate::privacy;
use serde::Serialize;
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;

/// The current time as milliseconds since the epoch. On wasm32 the wall
/// clock comes from `Date.now()` (std's clocks are unsupported there).
#[cfg(not(target_arch = "wasm32"))]
pub fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// The wasm32 wall clock: `Date.now()`.
#[cfg(target_arch = "wasm32")]
pub fn now_ms() -> u64 {
    js_sys::Date::now() as u64
}

/// The host's mutation counters for one or more writing calls, in the
/// wire's vocabulary (`nodes_created`, …).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Counts {
    pub nodes_created: u64,
    pub nodes_deleted: u64,
    pub relationships_created: u64,
    pub relationships_deleted: u64,
    pub properties_set: u64,
    pub labels_added: u64,
}

impl Counts {
    /// Fold one `write_cypher` result's `counts` object in.
    pub fn absorb(&mut self, counts: Option<&Value>) {
        let Some(c) = counts.and_then(Value::as_object) else {
            return;
        };
        let get = |k: &str| c.get(k).and_then(Value::as_u64).unwrap_or(0);
        self.nodes_created += get("nodes_created");
        self.nodes_deleted += get("nodes_deleted");
        self.relationships_created += get("relationships_created");
        self.relationships_deleted += get("relationships_deleted");
        self.properties_set += get("properties_set");
        self.labels_added += get("labels_added");
    }

    /// Add another tally.
    pub fn add(&mut self, other: &Counts) {
        self.nodes_created += other.nodes_created;
        self.nodes_deleted += other.nodes_deleted;
        self.relationships_created += other.relationships_created;
        self.relationships_deleted += other.relationships_deleted;
        self.properties_set += other.properties_set;
        self.labels_added += other.labels_added;
    }
}

/// One named write phase of a run (`features`, `segments`, `transfers`…).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Phase {
    pub name: String,
    /// Rows the host accepted (rows in calls that returned success).
    pub rows_sent: u64,
    #[serde(flatten)]
    pub counts: Counts,
}

/// How a run ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Status {
    /// Everything the invocation asked for was written.
    Complete,
    /// A requested window finished and more of the source remains
    /// (`nextOffset` names where).
    Window,
    /// The store ran out of room; the run stopped at a chunk boundary.
    Capacity,
    /// `--dry-run`: nothing was written by design.
    DryRun,
    /// The run failed; what the phases report had already committed.
    Failed,
}

impl Status {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Complete => "complete",
            Self::Window => "window",
            Self::Capacity => "capacity",
            Self::DryRun => "dry-run",
            Self::Failed => "failed",
        }
    }
}

/// The most warnings a run keeps verbatim; the rest are counted.
pub const MAX_WARNINGS: usize = 20;

/// The accumulating record of one run.
#[derive(Debug)]
pub struct Run {
    pub(crate) tool: String,
    pub(crate) tool_version: String,
    pub(crate) host_version: String,
    pub(crate) key: String,
    pub(crate) args: Value,
    pub(crate) started_at_ms: u64,
    pub(crate) phases: Vec<Phase>,
    pub(crate) warnings: Vec<String>,
    pub(crate) warnings_dropped: u64,
    pub(crate) skipped: u64,
    pub source: String,
    pub window: String,
    pub next_offset: Option<i64>,
    pub dry_run: bool,
    /// The package only reads (inspect, describe): the run ends
    /// `complete` and stores no `GeoImportRun` node.
    pub read_only: bool,
    pub(crate) details: Map<String, Value>,
    /// The names of the details that are public as they are.
    pub(crate) public: BTreeSet<String>,
    /// Public text that ends the message.
    pub(crate) credit: String,
}

/// The run's public summary: what `--json` prints and what the
/// `GeoImportRun` node stores.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Summary {
    pub tool: String,
    pub tool_version: String,
    pub host_version: String,
    pub run: String,
    pub status: Status,
    /// Whether a `GeoImportRun` node was stored for this run (not for a
    /// dry run or a read-only package).
    pub recorded: bool,
    pub source: String,
    pub window: String,
    pub rows_sent: u64,
    #[serde(flatten)]
    pub counts: Counts,
    pub phases: Vec<Phase>,
    pub skipped: u64,
    pub warnings: Vec<String>,
    pub next_offset: Option<i64>,
    pub continuation: Option<String>,
    pub elapsed_ms: u64,
    pub details: Map<String, Value>,
    pub message: String,
}

impl Run {
    /// A run stamped with the wall clock and this process's id.
    pub(crate) fn new(tool: &str, tool_version: &str, host_version: &str, args: Value) -> Self {
        Self::new_at(
            tool,
            tool_version,
            host_version,
            args,
            now_ms(),
            u64::from(std::process::id()),
        )
    }

    /// A run with the clock and the key's entropy handed in: the wasm
    /// bridge stamps runs with `Date.now()` and a random nonce (std's
    /// clock and `process::id` are unsupported on wasm32).
    pub fn new_at(
        tool: &str,
        tool_version: &str,
        host_version: &str,
        args: Value,
        started_at_ms: u64,
        nonce: u64,
    ) -> Self {
        let mut h = Sha256::new();
        h.update(tool.as_bytes());
        h.update(args.to_string().as_bytes());
        h.update(started_at_ms.to_le_bytes());
        h.update(nonce.to_le_bytes());
        let digest = h.finalize();
        let key: String = digest.iter().take(6).map(|b| format!("{b:02x}")).collect();
        Self {
            tool: tool.to_string(),
            tool_version: tool_version.to_string(),
            host_version: host_version.to_string(),
            key,
            args,
            started_at_ms,
            phases: Vec::new(),
            warnings: Vec::new(),
            warnings_dropped: 0,
            skipped: 0,
            source: String::new(),
            window: String::new(),
            next_offset: None,
            dry_run: false,
            read_only: false,
            details: Map::new(),
            public: BTreeSet::new(),
            credit: String::new(),
        }
    }

    /// The run's id (also the `GeoImportRun.key`).
    pub fn key(&self) -> &str {
        &self.key
    }

    /// Record rows and counters against a named phase.
    pub fn record(&mut self, phase: &str, rows: u64, counts: &Counts) {
        match self.phases.iter_mut().find(|p| p.name == phase) {
            Some(p) => {
                p.rows_sent += rows;
                p.counts.add(counts);
            }
            None => self.phases.push(Phase {
                name: phase.to_string(),
                rows_sent: rows,
                counts: *counts,
            }),
        }
    }

    /// A phase's tally so far (zeroes when nothing was written to it).
    pub fn phase(&self, name: &str) -> Phase {
        self.phases
            .iter()
            .find(|p| p.name == name)
            .cloned()
            .unwrap_or_else(|| Phase {
                name: name.to_string(),
                ..Phase::default()
            })
    }

    /// Note something the user should know; the first [`MAX_WARNINGS`]
    /// are kept verbatim.
    pub fn warn(&mut self, text: impl Into<String>) {
        if self.warnings.len() < MAX_WARNINGS {
            self.warnings.push(text.into());
        } else {
            self.warnings_dropped += 1;
        }
    }

    /// Count one skipped source record, with the reason as a warning.
    pub fn skip(&mut self, reason: impl Into<String>) {
        self.skipped += 1;
        self.warn(reason);
    }

    /// Add the tail of an already sampled rejection stream. Call after
    /// recording the retained warnings with `skip`.
    pub fn skip_unlisted(&mut self, n: u64) {
        self.skipped += n;
        self.warnings_dropped += n;
    }

    /// Records skipped so far.
    pub fn skipped(&self) -> u64 {
        self.skipped
    }

    /// Replace an argument that named a moving thing (the latest release)
    /// by what it was resolved to, so that the command which continues the
    /// run and its record name the same source.
    pub fn resolve_arg(&mut self, name: &str, value: impl Into<Value>) {
        if let Some(args) = self.args.as_object_mut() {
            args.insert(name.to_string(), value.into());
        }
    }

    /// Attach a package-specific fact to the summary's `details`.
    pub fn detail(&mut self, name: &str, value: impl Into<Value>) {
        self.details.insert(name.to_string(), value.into());
    }

    /// A detail that is public and must stay as it is, such as the credit a
    /// licence requires. In any other an address with a query, which may
    /// hold a secret, is masked.
    pub fn public_detail(&mut self, name: &str, value: impl Into<Value>) {
        self.detail(name, value);
        self.public.insert(name.to_string());
    }

    /// End the run's message with this text, word for word. It must be
    /// public, as [`Self::public_detail`] says.
    pub fn credit(&mut self, text: impl Into<String>) {
        self.credit = text.into();
    }

    /// Update a structured summary while computing a bounded aggregate.
    pub fn details_mut(&mut self) -> &mut Map<String, Value> {
        &mut self.details
    }

    /// Total rows the host accepted across phases.
    pub fn rows_sent(&self) -> u64 {
        self.phases.iter().map(|p| p.rows_sent).sum()
    }

    /// The summed counters across phases.
    pub fn counts(&self) -> Counts {
        let mut c = Counts::default();
        for p in &self.phases {
            c.add(&p.counts);
        }
        c
    }

    pub fn summary(&self, status: Status, continuation: Option<String>, message: &str) -> Summary {
        let mut warnings = self.warnings.clone();
        if self.warnings_dropped > 0 {
            warnings.push(format!("… and {} more warnings", self.warnings_dropped));
        }
        for item in &mut warnings {
            *item = privacy::message(item, &self.source);
        }
        let mut details = self.details.clone();
        for (key, value) in &mut details {
            if key != "result" && !self.public.contains(key) {
                privacy::scrub_addresses(value);
            }
        }
        let continuation = continuation.filter(|s| privacy::diagnostic(s) == *s);
        Summary {
            tool: self.tool.clone(),
            tool_version: self.tool_version.clone(),
            host_version: self.host_version.clone(),
            run: self.key.clone(),
            status,
            // A run that was to write nothing leaves nothing, however it
            // ends: a dry run that failed is not recorded either.
            recorded: !(self.read_only || self.dry_run || status == Status::DryRun),
            source: privacy::source(&self.source),
            window: self.window.clone(),
            rows_sent: self.rows_sent(),
            counts: self.counts(),
            phases: self.phases.clone(),
            skipped: self.skipped,
            warnings,
            next_offset: self.next_offset,
            continuation,
            elapsed_ms: now_ms().saturating_sub(self.started_at_ms),
            details,
            message: privacy::message(message, &self.source) + &self.credit,
        }
    }
}

impl Summary {
    /// The `GeoImportRun` row. `written` keeps its original meaning (rows
    /// the run wrote) so older queries still read.
    pub fn row(&self, args: &Value, started_at_ms: u64) -> Value {
        let mut continuation = self.continuation.clone();
        let args = privacy::history(args, &mut continuation);
        json!({
            "key": self.run,
            "tool": self.tool,
            "toolVersion": self.tool_version,
            "hostVersion": self.host_version,
            "status": self.status.as_str(),
            "source": self.source,
            "window": self.window,
            "args": args.to_string(),
            "written": self.rows_sent,
            "nodesCreated": self.counts.nodes_created,
            "relationshipsCreated": self.counts.relationships_created,
            "propertiesSet": self.counts.properties_set,
            "phases": serde_json::to_string(&self.phases).unwrap_or_default(),
            "skipped": self.skipped,
            "warnings": self.warnings,
            "nextOffset": self.next_offset,
            "continuation": continuation,
            "startedAtMs": started_at_ms,
            "elapsedMs": self.elapsed_ms,
            "message": self.message,
        })
    }

    /// The prose rendering: the package's headline, then whatever the
    /// status, the skips and the warnings add. The host prints a report
    /// on one line, so the parts are joined with `; `.
    pub fn prose(&self) -> String {
        let mut text = self.message.clone();
        match self.status {
            Status::Capacity => text.push_str(
                " — stopped: the store is out of capacity (raise its size limit, then re-run; \
                 MERGE makes the re-run safe)",
            ),
            Status::Failed => text.push_str(" — FAILED"),
            _ => {}
        }
        if let Some(c) = &self.continuation {
            text.push_str(&format!("; continue with: {c}"));
        }
        if self.skipped > 0 {
            text.push_str(&format!("; skipped {} source records", self.skipped));
        }
        for w in &self.warnings {
            text.push_str(&format!("; warning: {w}"));
        }
        if self.recorded {
            text.push_str(&format!("; run: {}", self.run));
        }
        text
    }
}

/// Rebuild the invocation that continues a windowed run: every flag whose
/// value differs from the manifest default, the positional, and `offset`
/// (or whichever flag carries the cursor) replaced by `next`. Values are
/// shell-quoted. The child never sees the store path, so the command
/// ends with a `-d <store>` placeholder.
pub fn continuation(manifest: &Value, args: &Value, cursor_flag: &str, next: i64) -> String {
    let name = manifest
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or("<package>");
    let mut cmd = format!("relate run {name}");
    if let Some(pos) = manifest
        .get("positional")
        .and_then(|p| p.get("name"))
        .and_then(Value::as_str)
    {
        if let Some(v) = args.get(pos).and_then(Value::as_str) {
            if !v.is_empty() {
                cmd.push(' ');
                cmd.push_str(&shell_quote(v));
            }
        }
    }
    let empty = Vec::new();
    let flags = manifest
        .get("flags")
        .and_then(Value::as_array)
        .unwrap_or(&empty);
    for flag in flags {
        let Some(fname) = flag.get("name").and_then(Value::as_str) else {
            continue;
        };
        if fname == cursor_flag {
            continue;
        }
        let default = flag.get("default").cloned().unwrap_or(Value::Null);
        let value = args.get(fname).cloned().unwrap_or_else(|| default.clone());
        if value == default {
            continue;
        }
        match value {
            Value::Bool(true) => cmd.push_str(&format!(" --{fname}")),
            Value::Bool(false) | Value::Null => {}
            Value::Array(items) => {
                for item in items {
                    cmd.push_str(&format!(" --{fname} {}", shell_quote(&scalar(&item))));
                }
            }
            other => cmd.push_str(&format!(" --{fname} {}", shell_quote(&scalar(&other)))),
        }
    }
    cmd.push_str(&format!(" --{cursor_flag} {next} -d <store>"));
    cmd
}

fn scalar(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

/// Quote a value for a POSIX shell when it needs it.
pub fn shell_quote(s: &str) -> String {
    let safe = !s.is_empty()
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || "-_./,:=@%+".contains(c));
    if safe {
        s.to_string()
    } else {
        format!("'{}'", s.replace('\'', "'\\''"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn manifest() -> Value {
        json!({
            "name": "geo-import",
            "positional": {"name": "FILE"},
            "flags": [
                {"kind": "string", "name": "label", "default": "Feature"},
                {"kind": "string", "name": "key", "default": ""},
                {"kind": "integer", "name": "srid", "default": 0},
                {"kind": "string", "name": "bbox", "default": ""},
                {"kind": "integer", "name": "limit", "default": 0},
                {"kind": "integer", "name": "offset", "default": 0},
                {"kind": "boolean", "name": "json", "default": false},
                {"kind": "repeatable", "name": "props", "default": []}
            ]
        })
    }

    #[test]
    fn the_continuation_keeps_every_non_default_flag() {
        let args = json!({
            "FILE": "my data/b.geojson", "label": "Building", "key": "id", "srid": 2913,
            "bbox": "-123,45,-122,46", "limit": 500, "offset": 0, "json": true,
            "props": ["name", "floors"]
        });
        let c = continuation(&manifest(), &args, "offset", 500);
        assert_eq!(
            c,
            "relate run geo-import 'my data/b.geojson' --label Building --key id --srid 2913 \
             --bbox -123,45,-122,46 --limit 500 --json --props name --props floors \
             --offset 500 -d <store>"
        );
    }

    #[test]
    fn defaults_are_left_out() {
        let args = json!({"FILE": "b.geojson", "label": "Feature", "offset": 10});
        assert_eq!(
            continuation(&manifest(), &args, "offset", 20),
            "relate run geo-import b.geojson --offset 20 -d <store>"
        );
    }

    /// A dry run (`--dry-run`, `geo-route --no-write`) stores no record,
    /// and neither does one that failed: it was to leave the store as it
    /// found it. A run that was to write records its failure.
    #[test]
    fn a_dry_run_is_never_recorded_not_even_when_it_fails() {
        let mut run = Run::new_at("geo-route", "0.3.0", "1.2.0", serde_json::json!({}), 0, 1);
        assert!(run.summary(Status::Complete, None, "").recorded);
        assert!(run.summary(Status::Failed, None, "").recorded);
        run.dry_run = true;
        assert!(!run.summary(Status::DryRun, None, "").recorded);
        assert!(!run.summary(Status::Failed, None, "no network").recorded);
        run.dry_run = false;
        run.read_only = true;
        assert!(!run.summary(Status::Failed, None, "").recorded);
    }

    #[test]
    fn counts_fold_and_phases_merge() {
        let mut run = Run::new("t", "0.1.0", "1.2.0", json!({}));
        let mut c = Counts::default();
        c.absorb(Some(
            &json!({"nodes_created": 3, "properties_set": 9, "unknown": 1}),
        ));
        run.record("features", 3, &c);
        run.record("features", 2, &c);
        run.record("edges", 1, &Counts::default());
        assert_eq!(run.rows_sent(), 6);
        assert_eq!(run.phase("features").counts.nodes_created, 6);
        assert_eq!(run.counts().properties_set, 18);
        let s = run.summary(Status::Complete, None, "did it");
        let v = serde_json::to_value(&s).unwrap();
        assert_eq!(v["status"], "complete");
        assert_eq!(v["phases"][0]["nodesCreated"], 6);
        assert_eq!(v["rowsSent"], 6);
        assert!(s.prose().ends_with(&format!("; run: {}", run.key())));
    }

    #[test]
    fn warnings_are_capped_and_counted() {
        let mut run = Run::new("t", "0.1.0", "1.2.0", json!({}));
        for i in 0..(MAX_WARNINGS + 5) {
            run.skip(format!("bad feature {i}"));
        }
        let s = run.summary(Status::Complete, None, "x");
        assert_eq!(s.skipped, (MAX_WARNINGS + 5) as u64);
        assert_eq!(s.warnings.len(), MAX_WARNINGS + 1);
        assert!(s.warnings.last().unwrap().contains("5 more"));
    }

    #[test]
    fn shell_quoting() {
        assert_eq!(shell_quote("plain-1.2"), "plain-1.2");
        assert_eq!(shell_quote("a b"), "'a b'");
        assert_eq!(shell_quote("it's"), "'it'\\''s'");
        assert_eq!(shell_quote(""), "''");
    }
}
