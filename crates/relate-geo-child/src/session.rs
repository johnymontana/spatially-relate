//! The session: `relate-wire`'s `McpChild` plus the session concerns every
//! package shares — chunked writes counted from the host's own results,
//! the store-capacity guard, adaptively paged reads, and the run record.
//!
//! Since relate v1.2.0 a `per-batch` session has no whole-run stream cap
//! (ADR-0598): its bounds are the per-call caps and the store's live-graph
//! limit. So the session keeps no byte budget; it watches the
//! `storeRemainingBytes` every write result reports and stops cleanly at a
//! chunk boundary when the store is nearly full.

use std::io::BufRead;

use relate_geo::budget::{row_bytes, Pager};
use relate_wire::mcp::{
    CommitFacts, McpChild, McpChildError, ServerFacts, READ_CYPHER, WRITE_CYPHER,
};
use serde::de::DeserializeOwned;
use serde_json::{json, Value};

use crate::run::{continuation, Counts, Run, Status};
use crate::statements;

/// A session failure: the wire kit's typed refusals plus the crate's own.
#[derive(Debug, thiserror::Error)]
pub enum SessionError {
    #[error("{0}")]
    Wire(#[from] McpChildError),
    #[error("{0}")]
    Geo(#[from] relate_geo::Error),
    #[error("{0}")]
    Msg(String),
}

impl From<SessionError> for String {
    fn from(e: SessionError) -> Self {
        e.to_string()
    }
}

/// How a write phase ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use = "a write that stopped early must change what the run reports"]
pub enum WriteStatus {
    /// Every row landed.
    Done,
    /// The store ran out of room at a chunk boundary; the rows that had
    /// not shipped were dropped.
    CapacityExhausted,
}

/// What one write phase did, counted by the host.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use = "check `status` (or `complete()`): a stopped write wrote fewer rows than it was given"]
pub struct WriteReport {
    /// Rows in the calls the host accepted.
    pub rows_sent: u64,
    /// The host's counters summed over those calls.
    pub counts: Counts,
    pub status: WriteStatus,
}

impl WriteReport {
    /// Whether every row landed.
    pub fn complete(&self) -> bool {
        self.status == WriteStatus::Done
    }
}

/// The largest page a paged read grows to. The host re-scans per page,
/// so large labels read fastest in big pages; a page that would not fit
/// the 8 MiB response line is halved by the pager.
const MAX_PAGE: usize = 32_768;

/// The share of a capped store kept free so the run record and the
/// summary still fit after a clean stop.
const HEADROOM_DIVISOR: u64 = 16;
/// The headroom's ceiling.
const HEADROOM_MAX: u64 = 64 * 1024 * 1024;

/// What a package drives, however statements reach the engine: schema
/// DDL, chunked writes counted from the host's own counters, paged
/// reads, the run record and its conclusion. [`McpSession`] is the
/// implementation over relate-wire stdio (the T3 extension host); the
/// wasm bridge (`relate-geo-web`) has its own over the embedded
/// engine's `execute`. Either way the contract holds: every number in a
/// summary is the host's, and a run ends through [`Session::finish`].
pub trait Session {
    /// The run record so far: set `source`, `window`, `dry_run`, add
    /// details and warnings through it.
    fn run(&mut self) -> &mut Run;

    /// The run record, read-only.
    fn run_ref(&self) -> &Run;

    /// A bounded piece of CPU work is complete. Only the native host uses
    /// file-based cancellation. Browser tasks yield to their own callbacks.
    fn checkpoint(
        &mut self,
        _phase: &str,
        _done: usize,
        _total: usize,
    ) -> Result<(), SessionError> {
        Ok(())
    }

    /// Issue schema DDL (indexes, constraints) before the first write.
    fn ensure_schema(&mut self, ddl: &[String]) -> Result<(), SessionError>;

    /// Write rows through `statement` (which binds `$rows`), in chunks,
    /// and tally the host's counters under `phase`. The report says how
    /// many rows landed and how the host counted them.
    fn write(
        &mut self,
        phase: &str,
        statement: &str,
        rows: impl Iterator<Item = Value>,
    ) -> Result<WriteReport, SessionError>;

    /// One read statement, returning its envelope.
    fn read(&mut self, statement: &str, parameters: Value) -> Result<Value, SessionError>;

    /// Read exactly one page of a `$after`/`$limit` paged statement,
    /// returning the rows and the cursor for the next page (`None` when
    /// the page came back short). The page-at-a-time primitive lets a
    /// package interleave reads and writes through the one session
    /// without holding an iterator borrow across a write.
    fn read_page(
        &mut self,
        statement: &str,
        after: i64,
        limit: usize,
    ) -> Result<(Vec<Value>, Option<i64>), SessionError>;

    /// Run one writing statement with its own parameters (a delete, a
    /// single-row update) and tally the host's counters under `phase`.
    /// Row batches go through [`Session::write`]; this is for the
    /// statements that have no `$rows` to chunk.
    fn exec(
        &mut self,
        phase: &str,
        statement: &str,
        parameters: Value,
    ) -> Result<Counts, SessionError>;

    /// Whether the store ran out of room and the session has stopped
    /// writing. A surface with no capacity guard never stops.
    fn stopped(&self) -> bool {
        false
    }

    /// One read, returning its rows.
    fn read_rows(
        &mut self,
        statement: &str,
        parameters: Value,
    ) -> Result<Vec<Value>, SessionError> {
        let result = self.read(statement, parameters)?;
        Ok(result
            .get("rows")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default())
    }

    /// Page a read statement keyed on `id(n)`: the statement must bind
    /// `$after`/`$limit` and return an `id` column. Pages shrink on a
    /// response-cap refusal and grow back cautiously.
    fn read_paged<'s, 'q>(
        &'s mut self,
        statement: &'q str,
        page_size: usize,
    ) -> Result<PagedRows<'s, 'q, Self>, SessionError>
    where
        Self: Sized,
    {
        Ok(PagedRows {
            session: self,
            statement,
            after: -1,
            pager: Pager::new(page_size),
            pending: Vec::new().into_iter(),
            finished: false,
        })
    }

    /// Name where the next window starts: the run's `nextOffset`.
    fn continue_from(&mut self, cursor_flag: &str, next: i64);

    /// End the run: store the `GeoImportRun` node (unless the run is
    /// read-only or a dry run) and report the summary.
    fn finish(&mut self, message: &str, starters: &[String]) -> Result<(), SessionError>;
}

/// A live session over relate-wire stdio: the MCP client, the handshake
/// facts, the run record, and the store's remaining capacity as the host
/// last reported it.
pub struct McpSession<I: BufRead, O: std::io::Write> {
    child: McpChild<I, O>,
    facts: ServerFacts,
    run: Run,
    manifest: Value,
    remaining: u64,
    capacity_stop: bool,
    continuation: Option<String>,
    json: bool,
    finished: bool,
    control: crate::control::Control,
}

impl McpSession<std::io::BufReader<std::io::Stdin>, std::io::Stdout> {
    /// The real bootstrap: read the envelope, handshake, and return the
    /// session with the decoded envelope (the package's flag struct).
    /// `manifest` is the package's own `extension.json` text, used to
    /// print complete continuation commands.
    pub fn start_stdio<E: DeserializeOwned>(
        name: &str,
        version: &str,
        manifest: &str,
    ) -> Result<(Self, E), SessionError> {
        let (child, facts, args) = McpChild::start::<Value>(
            std::io::BufReader::new(std::io::stdin()),
            std::io::stdout(),
            name,
            version,
        )?;
        let envelope: E = serde_json::from_value(args.clone())
            .map_err(|e| SessionError::Msg(format!("the request envelope does not decode: {e}")))?;
        let manifest: Value = serde_json::from_str(manifest)
            .map_err(|e| SessionError::Msg(format!("the embedded manifest is not JSON: {e}")))?;
        let mut session = Self::wrap(child, facts, name, version, manifest, args)?;
        session.control = crate::control::Control::open(&session.run)?;
        session.control.event(&session.run, "start", true);
        if let Err(error) = session.control.check() {
            session.control.event(&session.run, "cancelled", true);
            return Err(error);
        }
        Ok((session, envelope))
    }
}

impl<I: BufRead, O: std::io::Write> McpSession<I, O> {
    /// Wrap an already-started client (the tests' fake-host seam).
    pub fn wrap(
        child: McpChild<I, O>,
        facts: ServerFacts,
        name: &str,
        version: &str,
        manifest: Value,
        args: Value,
    ) -> Result<Self, SessionError> {
        if facts.commit_policy != CommitFacts::PerBatch {
            return Err(SessionError::Msg(
                "spatially-relate packages run under per-batch framing only; the manifest's \
                 `commit` must be \"per-batch\""
                    .into(),
            ));
        }
        let json = args.get("json").and_then(Value::as_bool).unwrap_or(false);
        let run = Run::new(name, version, &facts.server_info.version, args);
        Ok(Self {
            remaining: facts.capacity.store_remaining_bytes,
            child,
            facts,
            run,
            manifest,
            capacity_stop: false,
            continuation: None,
            json,
            finished: false,
            control: crate::control::Control::default(),
        })
    }

    /// The handshake facts (caps, capacity, commit policy).
    pub fn facts(&self) -> &ServerFacts {
        &self.facts
    }

    /// Whether the store ran out of room; once true, every further write
    /// is refused without touching the wire.
    pub fn stopped(&self) -> bool {
        self.capacity_stop
    }

    fn headroom(&self) -> u64 {
        let limit = self.facts.capacity.store_limit_bytes;
        if limit == u64::MAX {
            0
        } else {
            (limit / HEADROOM_DIVISOR).min(HEADROOM_MAX)
        }
    }

    fn write_inner(
        &mut self,
        statement: &str,
        rows: impl Iterator<Item = Value>,
        report: &mut WriteReport,
    ) -> Result<(), SessionError> {
        const CHUNK: usize = relate_wire::MAX_ROWS_PER_STATEMENT;
        const FRAMING: u64 = 2; // the array's brackets
        if self.capacity_stop {
            report.status = WriteStatus::CapacityExhausted;
            return Ok(());
        }
        // The statement and the JSON-RPC envelope share the request line
        // with the rows, so the rows get the cap minus that overhead.
        let row_cap =
            relate_wire::MAX_STATEMENT_BYTES.saturating_sub(statement.len() as u64 + 1024);
        let mut buf: Vec<Value> = Vec::with_capacity(CHUNK);
        let mut buf_bytes: u64 = FRAMING;
        for row in rows {
            let rb = row_bytes(&row);
            if FRAMING + rb > row_cap {
                return Err(SessionError::Wire(McpChildError::RowTooLarge {
                    limit: relate_wire::MAX_STATEMENT_BYTES,
                }));
            }
            let comma = u64::from(!buf.is_empty());
            if buf.len() == CHUNK || buf_bytes + comma + rb > row_cap {
                if !self.flush(statement, &mut buf, buf_bytes, report)? {
                    return Ok(());
                }
                buf_bytes = FRAMING;
            }
            buf_bytes += u64::from(!buf.is_empty()) + rb;
            buf.push(row);
        }
        if !buf.is_empty() {
            self.flush(statement, &mut buf, buf_bytes, report)?;
        }
        Ok(())
    }

    /// Ship one chunk. `Ok(false)` means the store is out of room: the
    /// chunk did not land and the session refuses further writes.
    fn flush(
        &mut self,
        statement: &str,
        buf: &mut Vec<Value>,
        bytes: u64,
        report: &mut WriteReport,
    ) -> Result<bool, SessionError> {
        self.control.before_batch(buf.len() as u64, bytes)?;
        if self.remaining < self.headroom() {
            return Ok(self.stop(report));
        }
        let n = buf.len() as u64;
        let rows = std::mem::take(buf);
        match self.child.call(
            WRITE_CYPHER,
            json!({"statement": statement, "parameters": {"rows": rows}}),
        ) {
            Ok(result) => {
                self.control.written(&self.run, n, bytes);
                report.rows_sent += n;
                report.counts.absorb(result.get("counts"));
                if let Some(r) = result.get("storeRemainingBytes").and_then(Value::as_u64) {
                    self.remaining = r;
                }
                Ok(true)
            }
            Err(e) if is_capacity_refusal(&e) => Ok(self.stop(report)),
            Err(e) => Err(e.into()),
        }
    }

    fn stop(&mut self, report: &mut WriteReport) -> bool {
        self.capacity_stop = true;
        report.status = WriteStatus::CapacityExhausted;
        false
    }

    /// Run one writing statement with its own parameters (a delete, a
    /// single-row update) and tally its counters under `phase`.
    pub fn exec(
        &mut self,
        phase: &str,
        statement: &str,
        parameters: Value,
    ) -> Result<Counts, SessionError> {
        let mut counts = Counts::default();
        if self.capacity_stop {
            return Ok(counts);
        }
        self.control.check()?;
        let result = self.child.call(
            WRITE_CYPHER,
            json!({"statement": statement, "parameters": parameters}),
        )?;
        counts.absorb(result.get("counts"));
        if let Some(r) = result.get("storeRemainingBytes").and_then(Value::as_u64) {
            self.remaining = r;
        }
        self.control.accepted(&self.run, phase);
        self.run.record(phase, 0, &counts);
        Ok(counts)
    }

    fn status(&self) -> Status {
        if self.capacity_stop {
            Status::Capacity
        } else if self.run.dry_run {
            Status::DryRun
        } else if self.run.next_offset.is_some() {
            Status::Window
        } else {
            Status::Complete
        }
    }

    /// Record a failed run (best effort) so the store explains itself.
    /// The caller still exits non-zero with the error on stderr.
    pub fn fail(&mut self, error: &str) {
        if !self.finished {
            let cancelled = self.control.check().is_err();
            self.control.event(
                &self.run,
                if cancelled { "cancelled" } else { "failed" },
                true,
            );
            let _ = self.record(Status::Failed, error);
            self.finished = true;
        }
    }

    /// Whether [`Self::finish`] (or [`Self::fail`]) already ran.
    pub fn finished(&self) -> bool {
        self.finished
    }

    fn record(
        &mut self,
        status: Status,
        message: &str,
    ) -> Result<crate::run::Summary, SessionError> {
        let mut summary = self.run.summary(status, self.continuation.clone(), message);
        if !summary.recorded {
            return Ok(summary);
        }
        let row = summary.row(&self.run.args, self.run.started_at_ms);
        let stored = self.child.call(
            WRITE_CYPHER,
            json!({"statement": statements::record_run(), "parameters": {"rows": [row]}}),
        );
        if let Err(e) = stored {
            // A full store cannot take the record either; say so rather
            // than fail a run whose data did land.
            summary.recorded = false;
            summary
                .warnings
                .push(format!("the run record could not be stored: {e}"));
        }
        Ok(summary)
    }

    fn conclude(
        &mut self,
        status: Status,
        message: &str,
        starters: &[String],
    ) -> Result<(), SessionError> {
        let summary = self.record(status, message)?;
        self.finished = true;
        if self.json {
            // One JSON object and nothing else: the starter lines ride
            // inside it instead of being printed after it.
            let mut value =
                serde_json::to_value(&summary).map_err(|e| SessionError::Msg(e.to_string()))?;
            if let Some(obj) = value.as_object_mut() {
                obj.insert("starters".into(), json!(starters));
            }
            return Ok(self.child.report_output(&value.to_string(), &[])?);
        }
        Ok(self.child.report_output(&summary.prose(), starters)?)
    }
}

impl<I: BufRead, O: std::io::Write> Session for McpSession<I, O> {
    fn run(&mut self) -> &mut Run {
        &mut self.run
    }

    fn run_ref(&self) -> &Run {
        &self.run
    }

    fn checkpoint(&mut self, phase: &str, done: usize, total: usize) -> Result<(), SessionError> {
        self.control.check()?;
        self.control
            .progress(&self.run, phase, false, Some((done, total)));
        Ok(())
    }

    fn ensure_schema(&mut self, ddl: &[String]) -> Result<(), SessionError> {
        for statement in ddl {
            self.control.check()?;
            self.child.update_schema(statement)?;
            self.control.accepted(&self.run, "schema");
        }
        Ok(())
    }

    /// One `write_cypher` call per chunk under the per-call caps; stops
    /// cleanly at a chunk boundary when the store is out of room.
    fn write(
        &mut self,
        phase: &str,
        statement: &str,
        rows: impl Iterator<Item = Value>,
    ) -> Result<WriteReport, SessionError> {
        let mut report = WriteReport {
            rows_sent: 0,
            counts: Counts::default(),
            status: WriteStatus::Done,
        };
        let outcome = self.write_inner(statement, rows, &mut report);
        self.run.record(phase, report.rows_sent, &report.counts);
        outcome.map(|()| report)
    }

    fn exec(
        &mut self,
        phase: &str,
        statement: &str,
        parameters: Value,
    ) -> Result<Counts, SessionError> {
        McpSession::exec(self, phase, statement, parameters)
    }

    fn stopped(&self) -> bool {
        McpSession::stopped(self)
    }

    /// One `read_cypher` call.
    fn read(&mut self, statement: &str, parameters: Value) -> Result<Value, SessionError> {
        self.control.check()?;
        let result = self.child.call(
            READ_CYPHER,
            json!({"statement": statement, "parameters": parameters}),
        )?;
        self.control.accepted(&self.run, "read");
        Ok(result)
    }

    fn read_page(
        &mut self,
        statement: &str,
        after: i64,
        limit: usize,
    ) -> Result<(Vec<Value>, Option<i64>), SessionError> {
        let mut limit = limit.max(1);
        loop {
            match self.read(statement, json!({"after": after, "limit": limit})) {
                Ok(result) => {
                    let rows = result
                        .get("rows")
                        .and_then(Value::as_array)
                        .cloned()
                        .unwrap_or_default();
                    let next = if rows.len() < limit {
                        None
                    } else {
                        rows.last()
                            .and_then(|r| r.get("id"))
                            .and_then(Value::as_i64)
                    };
                    return Ok((rows, next));
                }
                Err(e) if is_response_cap(&e) => {
                    if limit == 1 {
                        return Err(SessionError::Msg(
                            "a single row exceeds the 8 MiB response cap; narrow the RETURN list"
                                .into(),
                        ));
                    }
                    limit = (limit / 2).max(1);
                }
                Err(e) => return Err(e),
            }
        }
    }

    /// Name where the next window starts, and (on the CLI surface) build
    /// the full command that continues from there (every non-default
    /// flag kept).
    fn continue_from(&mut self, cursor_flag: &str, next: i64) {
        self.run.next_offset = Some(next);
        self.continuation = Some(continuation(
            &self.manifest,
            &self.run.args,
            cursor_flag,
            next,
        ));
    }

    /// Store the `GeoImportRun` node and report the summary on the wire.
    /// `message` is the package's one-line headline; the status, the
    /// continuation command, skips and warnings are appended from the run
    /// record, and `--json` replaces the prose with the same record as
    /// one JSON object. A dry run and a read-only run store nothing.
    fn finish(&mut self, message: &str, starters: &[String]) -> Result<(), SessionError> {
        self.control.check()?;
        let status = self.status();
        self.conclude(status, message, starters)?;
        self.control.event(&self.run, status.as_str(), true);
        Ok(())
    }
}

/// Whether the host refused a write because the store is full.
fn is_capacity_refusal(e: &McpChildError) -> bool {
    match e {
        McpChildError::Rpc { message, .. } => message.contains("capacity exceeded"),
        McpChildError::Tool { text } => text.contains("capacity exceeded"),
        _ => false,
    }
}

/// Whether a read was refused because its result would not fit one
/// response line.
fn is_response_cap(e: &SessionError) -> bool {
    match e {
        SessionError::Wire(McpChildError::Rpc { message, .. }) => {
            message.contains("response cap") || message.contains("statement cap")
        }
        SessionError::Wire(McpChildError::MalformedResponse { detail }) => detail.contains("cap"),
        SessionError::Wire(McpChildError::Read { detail }) => detail.contains("cap"),
        _ => false,
    }
}

/// The paged-read iterator [`Session::read_paged`] returns: one
/// column-keyed row object per item.
pub struct PagedRows<'s, 'q, S: Session + ?Sized> {
    session: &'s mut S,
    statement: &'q str,
    after: i64,
    pager: Pager,
    pending: std::vec::IntoIter<Value>,
    finished: bool,
}

impl<S: Session + ?Sized> PagedRows<'_, '_, S> {
    /// Pull the next page from the host, shrinking on a cap refusal.
    fn pull(&mut self) -> Result<(), SessionError> {
        loop {
            let limit = self.pager.page_size();
            match self
                .session
                .read(self.statement, json!({"after": self.after, "limit": limit}))
            {
                Ok(result) => {
                    let rows = result
                        .get("rows")
                        .and_then(Value::as_array)
                        .cloned()
                        .unwrap_or_default();
                    if rows.len() < limit {
                        self.finished = true;
                    }
                    if let Some(last) = rows.last() {
                        if let Some(id) = last.get("id").and_then(Value::as_i64) {
                            self.after = id;
                        }
                    }
                    if rows.len() == limit {
                        self.pager.grow(MAX_PAGE);
                    }
                    self.pending = rows.into_iter();
                    return Ok(());
                }
                Err(e) if is_response_cap(&e) => {
                    self.pager.shrink()?;
                }
                Err(e) => return Err(e),
            }
        }
    }
}

impl<S: Session + ?Sized> Iterator for PagedRows<'_, '_, S> {
    type Item = Result<Value, SessionError>;
    fn next(&mut self) -> Option<Self::Item> {
        loop {
            if let Some(row) = self.pending.next() {
                return Some(Ok(row));
            }
            if self.finished {
                return None;
            }
            match self.pull() {
                Ok(()) => {
                    if self.pending.len() == 0 && self.finished {
                        return None;
                    }
                }
                Err(e) => {
                    self.finished = true;
                    return Some(Err(e));
                }
            }
        }
    }
}

/// A package's whole `main`: bootstrap, run the import, and report
/// failures on stderr with exit 1 — the one channel the host renders. A
/// failed run still leaves a `GeoImportRun` node with status `failed`
/// when the session is alive to take it.
pub fn run<E, F>(name: &str, version: &str, manifest: &str, import: F)
where
    E: DeserializeOwned,
    F: FnOnce(&mut RealSession, E) -> Result<(), String>,
{
    // Relate 1.7 accepts exactly the manifest and executable in its archive.
    // Make the notices available even when the binary travels by itself.
    #[cfg(not(target_arch = "wasm32"))]
    if std::env::args_os().skip(1).eq(["--license"]) {
        print!(
            "{}{}",
            include_str!("../../../LICENSE"),
            include_str!("../../../browser/NOTICE")
        );
        return;
    }
    let (mut session, envelope) = match McpSession::start_stdio::<E>(name, version, manifest) {
        Ok(started) => started,
        Err(e) => {
            eprintln!("{e}");
            std::process::exit(1);
        }
    };
    match import(&mut session, envelope) {
        Ok(()) => {
            if !session.finished() {
                if let Err(e) = session.finish("done", &[]) {
                    eprintln!("{e}");
                    std::process::exit(1);
                }
            }
        }
        Err(text) => {
            session.fail(&text);
            eprintln!("{}", crate::privacy::message(&text, &session.run.source));
            std::process::exit(1);
        }
    }
}

/// The real stdio session type.
pub type RealSession = McpSession<std::io::BufReader<std::io::Stdin>, std::io::Stdout>;

#[cfg(test)]
mod tests {
    use super::*;
    use relate_wire::mcp::{tool_result, Response, MCP_PROTOCOL_VERSION};
    use relate_wire::{MAX_ROWS_PER_STATEMENT, MAX_STATEMENTS, MAX_STATEMENT_BYTES};
    use std::cell::RefCell;
    use std::io::Cursor;
    use std::rc::Rc;

    /// A writer the test can inspect after the session owns it.
    #[derive(Clone, Default)]
    struct Spy(Rc<RefCell<Vec<u8>>>);

    impl std::io::Write for Spy {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.0.borrow_mut().extend_from_slice(buf);
            Ok(buf.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    /// The handshake facts for a store with `limit` bytes of capacity,
    /// `remaining` of them free, under `policy`.
    fn facts_json(policy: &str, limit: u64, remaining: u64) -> Value {
        json!({
            "serverInfo": {"name": "relate", "version": "1.7.0"},
            "protocolVersion": MCP_PROTOCOL_VERSION,
            "capabilities": {"tools": {"listChanged": false}},
            "freshStoreRequired": false,
            "commitPolicy": policy,
            "caps": {
                "maxStatementBytes": MAX_STATEMENT_BYTES,
                "maxRowsPerStatement": MAX_ROWS_PER_STATEMENT,
                "maxStatements": MAX_STATEMENTS,
                // Deliberately tiny: a per-batch session must not answer
                // to the whole-run stream cap at all (ADR-0598).
                "maxStreamBytes": 4096,
                "maxRequestBytes": MAX_STATEMENT_BYTES + 1024,
            },
            "capacity": {
                "storeLimitBytes": limit,
                "storeUsedBytes": limit - remaining,
                "storeRemainingBytes": remaining,
            },
        })
    }

    fn response_line(id: u64, result: Value) -> String {
        Response::success(json!(id), result).to_line() + "\n"
    }

    fn tool_success(text: &str) -> Value {
        tool_result(text, false)
    }

    fn written(remaining: u64, nodes: u64) -> Value {
        tool_success(
            &json!({"counts": {"nodes_created": nodes}, "storeRemainingBytes": remaining})
                .to_string(),
        )
    }

    type FakeSession = McpSession<Cursor<Vec<u8>>, Spy>;

    /// A session over a scripted host: the envelope, the handshake, then
    /// one response per subsequent request id.
    fn fake_session(
        facts: Value,
        args: Value,
        responses: Vec<Value>,
    ) -> Result<(FakeSession, Spy), SessionError> {
        let mut input = args.to_string() + "\n";
        input.push_str(&response_line(1, facts));
        for (i, r) in responses.into_iter().enumerate() {
            input.push_str(&response_line(i as u64 + 2, r));
        }
        let spy = Spy::default();
        let (child, facts, env) = McpChild::start::<Value>(
            Cursor::new(input.into_bytes()),
            spy.clone(),
            "test",
            "0.1.0",
        )
        .unwrap();
        let manifest = json!({"name": "test", "flags": [
            {"kind": "integer", "name": "offset", "default": 0},
            {"kind": "string", "name": "label", "default": "Feature"}
        ]});
        Ok((
            McpSession::wrap(child, facts, "test", "0.1.0", manifest, env)?,
            spy,
        ))
    }

    fn unlimited() -> Value {
        facts_json("per-batch", u64::MAX, u64::MAX)
    }

    /// The `tools/call` requests the session wrote.
    fn calls(spy: &Spy) -> Vec<Value> {
        String::from_utf8_lossy(&spy.0.borrow())
            .lines()
            .map(|l| serde_json::from_str::<Value>(l).unwrap())
            .filter(|l| l["method"] == "tools/call")
            .collect()
    }

    const STMT: &str = "UNWIND $rows AS row CREATE (n:N {key: row.key})";

    #[test]
    fn write_chunks_and_counts_from_the_host() {
        let n = MAX_ROWS_PER_STATEMENT + 5;
        let (mut s, spy) = fake_session(
            unlimited(),
            json!({}),
            vec![written(u64::MAX, 1000), written(u64::MAX, 3)],
        )
        .unwrap();
        let rows = (0..n as i64).map(|i| json!({"key": i}));
        let report = s.write("nodes", STMT, rows).unwrap();
        assert!(report.complete());
        assert_eq!(report.rows_sent, n as u64);
        // The created count is the host's (1000 + 3), not the row count.
        assert_eq!(report.counts.nodes_created, 1003);
        assert_eq!(s.run_ref().phase("nodes").rows_sent, n as u64);
        let calls = calls(&spy);
        assert_eq!(calls.len(), 2);
        assert_eq!(
            calls[0]["params"]["arguments"]["parameters"]["rows"]
                .as_array()
                .unwrap()
                .len(),
            MAX_ROWS_PER_STATEMENT
        );
    }

    #[test]
    fn a_per_batch_session_ignores_the_stream_cap() {
        // maxStreamBytes is 4096 in the fixture; three chunks of ~50 KB
        // each must all ship.
        let (mut s, spy) = fake_session(
            unlimited(),
            json!({}),
            (0..3).map(|_| written(u64::MAX, 1000)).collect(),
        )
        .unwrap();
        let rows = (0..3_000i64).map(|i| json!({"key": format!("k{i:05}")}));
        let report = s.write("nodes", STMT, rows).unwrap();
        assert!(report.complete());
        assert_eq!(report.rows_sent, 3_000);
        assert_eq!(calls(&spy).len(), 3);
    }

    #[test]
    fn whole_import_framing_is_refused() {
        let err = fake_session(
            facts_json("whole-import", u64::MAX, u64::MAX),
            json!({}),
            vec![],
        )
        .err()
        .expect("whole-import must refuse");
        assert!(err.to_string().contains("per-batch"), "{err}");
    }

    #[test]
    fn write_stops_cleanly_when_the_store_runs_low() {
        // A 16 MiB store: headroom is 1 MiB. The first chunk lands and
        // reports only 512 KiB left, so the second never ships.
        let limit = 16 * 1024 * 1024;
        let (mut s, spy) = fake_session(
            facts_json("per-batch", limit, limit / 2),
            json!({}),
            vec![
                written(512 * 1024, 1000),
                tool_success("{}"),
                tool_success("{}"),
            ],
        )
        .unwrap();
        let rows = (0..2_500i64).map(|i| json!({"key": i}));
        let report = s.write("nodes", STMT, rows).unwrap();
        assert_eq!(report.status, WriteStatus::CapacityExhausted);
        assert_eq!(report.rows_sent, 1_000, "exactly the first chunk landed");
        assert!(s.stopped());
        // A later phase is refused without touching the wire.
        let again = s
            .write("more", STMT, (0..10i64).map(|i| json!({"key": i})))
            .unwrap();
        assert_eq!(again.rows_sent, 0);
        assert_eq!(again.status, WriteStatus::CapacityExhausted);
        assert_eq!(calls(&spy).len(), 1, "one write call shipped");
        // The summary says so, with the true count.
        s.finish("wrote some", &[]).unwrap();
        let calls = calls(&spy);
        assert_eq!(calls[1]["params"]["name"], "write_cypher"); // the run record
        let row = &calls[1]["params"]["arguments"]["parameters"]["rows"][0];
        assert_eq!(row["status"], "capacity");
        assert_eq!(row["written"], 1000);
        let text = calls[2]["params"]["arguments"]["text"].as_str().unwrap();
        assert!(text.contains("out of capacity"), "{text}");
    }

    #[test]
    fn a_capacity_refusal_from_the_host_is_a_clean_stop() {
        let mut input = String::from("{}\n");
        input.push_str(&response_line(1, unlimited()));
        input.push_str(
            &(Response::error(
                json!(2),
                -32602,
                "engine error: capacity exceeded: used=1519172 limit=2000000",
            )
            .to_line()
                + "\n"),
        );
        let spy = Spy::default();
        let (child, facts, env) = McpChild::start::<Value>(
            Cursor::new(input.into_bytes()),
            spy.clone(),
            "test",
            "0.1.0",
        )
        .unwrap();
        let mut s = McpSession::wrap(child, facts, "test", "0.1.0", json!({}), env).unwrap();
        let report = s
            .write("nodes", STMT, (0..10i64).map(|i| json!({"key": i})))
            .unwrap();
        assert_eq!(report.status, WriteStatus::CapacityExhausted);
        assert_eq!(report.rows_sent, 0);
    }

    #[test]
    fn an_oversized_row_is_a_typed_refusal() {
        let (mut s, _spy) = fake_session(unlimited(), json!({}), vec![]).unwrap();
        let big = "x".repeat(MAX_STATEMENT_BYTES as usize);
        let err = s
            .write("nodes", STMT, std::iter::once(json!({"key": big})))
            .unwrap_err();
        assert!(matches!(
            err,
            SessionError::Wire(McpChildError::RowTooLarge { .. })
        ));
    }

    #[test]
    fn read_paged_pages_by_id() {
        let page1 = tool_success(
            &serde_json::to_string(&json!({
                "columns": ["id", "key"],
                "rows": [{"id": 3, "key": "a"}, {"id": 7, "key": "b"}],
            }))
            .unwrap(),
        );
        let page2 = tool_success(
            &serde_json::to_string(&json!({
                "columns": ["id", "key"],
                "rows": [{"id": 9, "key": "c"}],
            }))
            .unwrap(),
        );
        let (mut s, spy) = fake_session(unlimited(), json!({}), vec![page1, page2]).unwrap();
        let stmt = "MATCH (n:N) WHERE id(n) > $after RETURN id(n) AS id, n.key AS key ORDER BY id(n) LIMIT $limit";
        let rows: Vec<Value> = s
            .read_paged(stmt, 2)
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[2]["key"], "c");
        let calls = calls(&spy);
        assert_eq!(
            calls[0]["params"]["arguments"]["parameters"],
            json!({"after": -1, "limit": 2})
        );
        // The second page resumes at the last id and grows cautiously.
        assert_eq!(
            calls[1]["params"]["arguments"]["parameters"]["after"],
            json!(7)
        );
        assert_eq!(
            calls[1]["params"]["arguments"]["parameters"]["limit"],
            json!(3)
        );
    }

    #[test]
    fn finish_stores_the_record_and_reports_from_it() {
        let (mut s, spy) = fake_session(
            unlimited(),
            json!({"label": "Building", "offset": 0, "json": true}),
            vec![written(u64::MAX, 2), tool_success("{}"), tool_success("{}")],
        )
        .unwrap();
        let report = s
            .write("features", STMT, (0..2i64).map(|i| json!({"key": i})))
            .unwrap();
        assert!(report.complete());
        s.run().source = "b.geojson".into();
        s.continue_from("offset", 2);
        s.finish("imported 2 features", &["MATCH (n) RETURN count(n)".into()])
            .unwrap();
        let calls = calls(&spy);
        assert_eq!(calls.len(), 3);
        let row = &calls[1]["params"]["arguments"]["parameters"]["rows"][0];
        assert_eq!(row["tool"], "test");
        assert_eq!(row["status"], "window");
        assert_eq!(row["nextOffset"], 2);
        assert_eq!(row["nodesCreated"], 2);
        assert_eq!(row["hostVersion"], "1.7.0");
        assert_eq!(
            row["continuation"],
            "relate run test --label Building --offset 2 -d <store>"
        );
        // --json: the report text is the same record as one JSON object.
        assert_eq!(calls[2]["params"]["name"], "report_output");
        let text = calls[2]["params"]["arguments"]["text"].as_str().unwrap();
        let summary: Value = serde_json::from_str(text).unwrap();
        assert_eq!(summary["status"], "window");
        assert_eq!(summary["rowsSent"], 2);
        assert_eq!(summary["run"], row["key"]);
        assert_eq!(summary["phases"][0]["name"], "features");
        // The starters are inside the object, not printed after it.
        assert_eq!(summary["starters"][0], "MATCH (n) RETURN count(n)");
        assert_eq!(calls[2]["params"]["arguments"]["starters"], json!([]));
    }

    #[test]
    fn a_dry_run_stores_nothing() {
        let (mut s, spy) = fake_session(unlimited(), json!({}), vec![tool_success("{}")]).unwrap();
        s.run().dry_run = true;
        s.finish("dry run: 5 pairs", &[]).unwrap();
        let calls = calls(&spy);
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0]["params"]["name"], "report_output");
    }
}
