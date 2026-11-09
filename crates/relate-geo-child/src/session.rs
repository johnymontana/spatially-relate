//! The session: `relate-wire`'s `McpChild` plus the plan's session
//! concerns — the byte budget (§3.3), windowed clean stops, adaptively
//! paged reads, the run record, and the summary.

use std::io::BufRead;

use relate_geo::budget::{call_cost, row_bytes, Budget, Pager};
use relate_wire::mcp::{McpChild, McpChildError, ServerFacts, READ_CYPHER};
use serde::de::DeserializeOwned;
use serde_json::{json, Value};

use crate::statements;
use crate::RunRecord;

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

/// The outcome of a budgeted write phase.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WriteStatus {
    /// Every row landed.
    Done,
    /// The budget ran out at a row boundary: `written` rows were written;
    /// the caller stops, records the run, and names the continuation.
    BudgetExhausted { written: usize },
}

/// A live session: the MCP client, the handshake facts, and the byte
/// budget measured from `maxStreamBytes` (§3.3).
pub struct Session<I: BufRead, O: std::io::Write> {
    child: McpChild<I, O>,
    facts: ServerFacts,
    budget: Budget,
}

impl Session<std::io::BufReader<std::io::Stdin>, std::io::Stdout> {
    /// The real bootstrap: read the envelope, handshake, and return the
    /// session with the decoded envelope (the package's flag struct).
    pub fn start_stdio<E: DeserializeOwned>(
        name: &str,
        version: &str,
    ) -> Result<(Self, E), SessionError> {
        let mut child = McpChild::stdio();
        let (facts, envelope) = child.start::<E>(name, version)?;
        let budget = Budget::new(facts.caps.max_stream_bytes);
        Ok((
            Self {
                child,
                facts,
                budget,
            },
            envelope,
        ))
    }
}

impl<I: BufRead, O: std::io::Write> Session<I, O> {
    /// Wrap an already-started client (the tests' fake-host seam).
    pub fn wrap(child: McpChild<I, O>, facts: ServerFacts) -> Self {
        let budget = Budget::new(facts.caps.max_stream_bytes);
        Self {
            child,
            facts,
            budget,
        }
    }

    /// The handshake facts (caps, capacity, commit policy).
    pub fn facts(&self) -> &ServerFacts {
        &self.facts
    }

    /// Bytes remaining in the write budget.
    pub fn budget_remaining(&self) -> u64 {
        self.budget.remaining()
    }

    /// Issue schema DDL (indexes, constraints) before the first write.
    pub fn ensure_schema(&mut self, ddl: &[String]) -> Result<(), SessionError> {
        for statement in ddl {
            self.child.update_schema(statement)?;
        }
        Ok(())
    }

    /// Write rows under the budget (§3.3): chunk like the wire kit does,
    /// but check the estimated cost of each chunk before it ships and stop
    /// cleanly at a row boundary when the budget runs out. Returns how
    /// many rows were written so the caller can name `nextOffset`.
    pub fn write_budgeted(
        &mut self,
        statement: &str,
        rows: impl Iterator<Item = Value>,
    ) -> Result<WriteStatus, SessionError> {
        const CHUNK: usize = relate_wire::MAX_ROWS_PER_STATEMENT;
        let mut buf: Vec<Value> = Vec::with_capacity(CHUNK);
        let mut buf_bytes: u64 = 2; // the array's brackets
        let mut shipped = 0usize;
        for row in rows {
            let rb = row_bytes(&row);
            let comma = u64::from(!buf.is_empty());
            if buf.len() == CHUNK || buf_bytes + comma + rb > relate_wire::MAX_STATEMENT_BYTES {
                match self.flush(statement, &mut buf, &mut buf_bytes)? {
                    Some(n) => shipped += n,
                    None => return Ok(WriteStatus::BudgetExhausted { written: shipped }),
                }
            }
            buf_bytes += u64::from(!buf.is_empty()) + rb;
            buf.push(row);
        }
        if !buf.is_empty() && self.flush(statement, &mut buf, &mut buf_bytes)?.is_none() {
            return Ok(WriteStatus::BudgetExhausted { written: shipped });
        }
        Ok(WriteStatus::Done)
    }

    /// Ship one buffered chunk if it fits the budget, returning the rows
    /// written; `None` when the budget is exhausted (the chunk is left
    /// unwritten and its rows do not count).
    fn flush(
        &mut self,
        statement: &str,
        buf: &mut Vec<Value>,
        buf_bytes: &mut u64,
    ) -> Result<Option<usize>, SessionError> {
        let cost = call_cost(statement, *buf_bytes, buf.len());
        if !self.budget.fits(cost) {
            return Ok(None);
        }
        let n = buf.len();
        self.child.write_rows(statement, buf.drain(..))?;
        self.budget.record(cost);
        *buf_bytes = 2;
        Ok(Some(n))
    }

    /// One `read_cypher` call.
    pub fn read(&mut self, statement: &str, parameters: Value) -> Result<Value, SessionError> {
        Ok(self.child.call(
            READ_CYPHER,
            json!({"statement": statement, "parameters": parameters}),
        )?)
    }

    /// Read exactly one page of a `$after`/`$limit` paged statement,
    /// returning the rows and the cursor for the next page (`None` when
    /// the page came back short). The page-at-a-time primitive lets a
    /// package interleave reads and writes through the one session
    /// without holding an iterator borrow across a write.
    pub fn read_page(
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
                Err(SessionError::Wire(McpChildError::MalformedResponse { ref detail }))
                    if detail.contains("statement cap") =>
                {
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

    /// Page a read statement keyed on `id(n)` (§5 `read_paged`): the
    /// statement must bind `$after`/`$limit` and return an `id` column.
    /// Pages shrink on a response-cap refusal and grow back cautiously.
    pub fn read_paged<'s, 'q>(
        &'s mut self,
        statement: &'q str,
        page_size: usize,
    ) -> Result<PagedRows<'s, 'q, I, O>, SessionError> {
        Ok(PagedRows {
            session: self,
            statement,
            after: -1,
            pager: Pager::new(page_size),
            pending: Vec::new().into_iter(),
            finished: false,
        })
    }

    /// Write the `GeoImportRun` node (§3.3). This rides the headroom the
    /// budget reserved, so it always fits.
    pub fn record_run(&mut self, record: &RunRecord) -> Result<(), SessionError> {
        self.child
            .write_rows(statements::record_run(), [record.row()].into_iter())?;
        Ok(())
    }

    /// The run's summary plus starter queries (the last call of a run).
    pub fn report_output(&mut self, text: &str, starters: &[String]) -> Result<(), SessionError> {
        Ok(self.child.report_output(text, starters)?)
    }
}

/// The paged-read iterator [`Session::read_paged`] returns: one
/// column-keyed row object per item.
pub struct PagedRows<'s, 'q, I: BufRead, O: std::io::Write> {
    session: &'s mut Session<I, O>,
    statement: &'q str,
    after: i64,
    pager: Pager,
    pending: std::vec::IntoIter<Value>,
    finished: bool,
}

impl<I: BufRead, O: std::io::Write> PagedRows<'_, '_, I, O> {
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
                        self.pager.grow(8_192);
                    }
                    self.pending = rows.into_iter();
                    return Ok(());
                }
                Err(SessionError::Wire(McpChildError::MalformedResponse { ref detail }))
                    if detail.contains("statement cap") =>
                {
                    self.pager.shrink()?;
                }
                Err(e) => return Err(e),
            }
        }
    }
}

impl<I: BufRead, O: std::io::Write> Iterator for PagedRows<'_, '_, I, O> {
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

/// A package's whole `main` (the wire kit's `serve`, with the session
/// layer): bootstrap, run the import, and report failures on stderr with
/// exit 1 — the one channel the host renders.
pub fn run<E, F>(name: &str, version: &str, import: F)
where
    E: DeserializeOwned,
    F: FnOnce(RealSession, E) -> Result<(), String>,
{
    let outcome = Session::start_stdio::<E>(name, version)
        .map_err(String::from)
        .and_then(|(session, envelope)| import(session, envelope));
    if let Err(text) = outcome {
        eprintln!("{text}");
        std::process::exit(1);
    }
}

/// The real stdio session type.
pub type RealSession = Session<std::io::BufReader<std::io::Stdin>, std::io::Stdout>;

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

    /// The handshake facts, with the one cap a test wants to shrink.
    fn facts_json(max_stream_bytes: u64) -> Value {
        json!({
            "serverInfo": {"name": "relate", "version": "0.16.1"},
            "protocolVersion": MCP_PROTOCOL_VERSION,
            "capabilities": {"tools": {"listChanged": false}},
            "freshStoreRequired": false,
            "commitPolicy": "per-batch",
            "caps": {
                "maxStatementBytes": MAX_STATEMENT_BYTES,
                "maxRowsPerStatement": MAX_ROWS_PER_STATEMENT,
                "maxStatements": MAX_STATEMENTS,
                "maxStreamBytes": max_stream_bytes,
                "maxRequestBytes": MAX_STATEMENT_BYTES + 1024,
            },
            "capacity": {
                "storeLimitBytes": 1 << 30,
                "storeUsedBytes": 1024,
                "storeRemainingBytes": (1 << 30) - 1024,
            },
        })
    }

    fn response_line(id: u64, result: Value) -> String {
        Response::success(json!(id), result).to_line() + "\n"
    }

    /// A session over a scripted host: the empty envelope, the handshake,
    /// then one response per subsequent request id. Returns the session
    /// and the spy holding everything it wrote.
    fn fake_session(
        max_stream_bytes: u64,
        responses: Vec<Value>,
    ) -> (Session<Cursor<Vec<u8>>, Spy>, Spy) {
        let mut input = String::from("{}\n");
        input.push_str(&response_line(1, facts_json(max_stream_bytes)));
        for (i, r) in responses.into_iter().enumerate() {
            input.push_str(&response_line(i as u64 + 2, r));
        }
        let spy = Spy::default();
        let mut child = McpChild::new(Cursor::new(input.into_bytes()), spy.clone());
        let (facts, _env) = child.start::<Value>("test", "0.1.0").unwrap();
        (Session::wrap(child, facts), spy)
    }

    /// The `tools/call` requests the session wrote.
    fn calls(spy: &Spy) -> Vec<Value> {
        String::from_utf8_lossy(&spy.0.borrow())
            .lines()
            .map(|l| serde_json::from_str::<Value>(l).unwrap())
            .filter(|l| l["method"] == "tools/call")
            .collect()
    }

    #[test]
    fn write_budgeted_chunks_and_completes() {
        let n = MAX_ROWS_PER_STATEMENT + 5;
        let (mut s, spy) = fake_session(
            u64::MAX,
            (0..3).map(|_| tool_result("{\"counts\":{}}")).collect(),
        );
        let rows = (0..n as i64).map(|i| json!({"key": i}));
        let status = s
            .write_budgeted("UNWIND $rows AS row CREATE (n:N {key: row.key})", rows)
            .unwrap();
        assert_eq!(status, WriteStatus::Done);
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
    fn write_budgeted_stops_cleanly_at_the_cap() {
        // A stream cap that admits roughly one small chunk.
        let cap = relate_geo::budget::HEADROOM_BYTES + 25_000;
        let (mut s, spy) = fake_session(cap, vec![tool_result("{\"counts\":{}}")]);
        // 1000 rows of ~50 bytes each ≈ 50 KB per chunk; only the first
        // fits.
        let rows = (0..3_000i64).map(|i| json!({"key": format!("k{i:05}")}));
        let status = s
            .write_budgeted("UNWIND $rows AS row CREATE (n:N {key: row.key})", rows)
            .unwrap();
        let WriteStatus::BudgetExhausted { written } = status else {
            panic!("expected BudgetExhausted, got {status:?}");
        };
        assert_eq!(written, 1_000, "exactly the first chunk landed");
        assert_eq!(calls(&spy).len(), 1, "one call shipped");
    }

    #[test]
    fn read_paged_pages_by_id() {
        let page1 = tool_result(
            &serde_json::to_string(&json!({
                "columns": ["id", "key"],
                "rows": [{"id": 3, "key": "a"}, {"id": 7, "key": "b"}],
            }))
            .unwrap(),
        );
        let page2 = tool_result(
            &serde_json::to_string(&json!({
                "columns": ["id", "key"],
                "rows": [{"id": 9, "key": "c"}],
            }))
            .unwrap(),
        );
        let (mut s, spy) = fake_session(u64::MAX, vec![page1, page2]);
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
    fn record_run_and_report() {
        let (mut s, spy) = fake_session(
            u64::MAX,
            vec![tool_result("{\"counts\":{}}"), tool_result("{}")],
        );
        s.record_run(&RunRecord {
            tool: "geo-import",
            source: "b.geojson".into(),
            window: "offset=0".into(),
            next_offset: Some(5000),
            written: 5000,
        })
        .unwrap();
        s.report_output(
            "imported 5000 features",
            &["MATCH (n) RETURN count(n)".into()],
        )
        .unwrap();
        let calls = calls(&spy);
        assert_eq!(calls.len(), 2);
        assert_eq!(calls[0]["params"]["name"], "write_cypher");
        assert_eq!(calls[1]["params"]["name"], "report_output");
    }
}
