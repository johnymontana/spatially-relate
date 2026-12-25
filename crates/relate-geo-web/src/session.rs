//! The bridge's [`Session`]: the packages' statements executed through
//! the JS-supplied `@relate/relate-wasm` handle's
//! `execute(query, paramsJson)`, counted from the returned wire
//! envelope's `stats` exactly as `McpSession` counts the MCP host's.
//!
//! There are no wire caps on this surface (the MCP per-call byte caps
//! and the store-capacity guard answer to a stream the bridge does not
//! have), but writes still ship in bounded chunks and every count in a
//! summary is the engine's own.

use js_sys::{Function, Reflect};
use relate_geo_child::run::{Counts, Run, Status, Summary};
use relate_geo_child::{statements, Session, SessionError, WriteReport, WriteStatus};
use serde_json::{json, Value};
use wasm_bindgen::{JsCast, JsValue};

/// Rows per `execute` call: a bound so one upload never becomes one
/// giant statement; there is no host cap to measure against here.
const CHUNK: usize = 1000;

/// How the embedded engine is named as the run record's host (the wire
/// envelope carries no server version).
const HOST: &str = "relate-wasm";

/// A session over a JS database handle with relate-wasm's
/// `execute(query, paramsJson)` method.
pub struct WebSession {
    db: JsValue,
    execute: Function,
    run: Run,
    /// Kept for the run record's row (`Summary::row` takes both).
    args: Value,
    started_at_ms: u64,
    /// What `finish` (or `fail`) produced: the bridge's return value.
    summary: Option<(Summary, Vec<String>)>,
}

impl WebSession {
    /// Wrap a JS handle: `db.execute(query, paramsJson)` must return the
    /// wire envelope as a JSON string. `tool` and `args` name the run in
    /// its `GeoImportRun` record.
    pub fn new(db: JsValue, tool: &str, args: Value) -> Result<Self, String> {
        let execute = Reflect::get(&db, &JsValue::from_str("execute"))
            .ok()
            .and_then(|f| f.dyn_into::<Function>().ok())
            .ok_or_else(|| {
                "the db handle has no execute(query, paramsJson) method (expected an \
                 @relate/relate-wasm RelateDb)"
                    .to_string()
            })?;
        let started_at_ms = js_sys::Date::now() as u64;
        let nonce = (js_sys::Math::random() * (u64::MAX as f64)) as u64;
        let run = Run::new_at(
            tool,
            env!("CARGO_PKG_VERSION"),
            HOST,
            args.clone(),
            started_at_ms,
            nonce,
        );
        Ok(Self {
            db,
            execute,
            run,
            args,
            started_at_ms,
            summary: None,
        })
    }

    /// What `finish` produced: the summary and its starter queries.
    pub fn summary(&self) -> Option<&(Summary, Vec<String>)> {
        self.summary.as_ref()
    }

    /// Record a failed run (best effort), as the stdio runner's error
    /// path does; the caller still returns the error to JS.
    pub fn fail(&mut self, error: &str) {
        if self.summary.is_some() {
            return;
        }
        let mut summary = self.run.summary(Status::Failed, None, error);
        if summary.recorded {
            let row = summary.row(&self.args, self.started_at_ms);
            if self
                .execute_one(statements::record_run(), Some(json!({"rows": [row]})))
                .is_err()
            {
                summary.recorded = false;
            }
        }
        self.summary = Some((summary, Vec::new()));
    }

    /// Run one statement; its wire envelope, or the envelope's `error`
    /// member as the failure.
    fn execute_one(
        &self,
        statement: &str,
        parameters: Option<Value>,
    ) -> Result<Value, SessionError> {
        let params = match &parameters {
            Some(p) => JsValue::from_str(&p.to_string()),
            None => JsValue::NULL,
        };
        let out = self
            .execute
            .call2(&self.db, &JsValue::from_str(statement), &params)
            .map_err(|e| SessionError::Msg(format!("execute() threw: {}", js_text(&e))))?;
        let text = out
            .as_string()
            .ok_or_else(|| SessionError::Msg("execute() returned no envelope string".into()))?;
        decode(&text)
    }

    /// Ship one chunk of a write.
    fn flush(
        &self,
        statement: &str,
        buf: &mut Vec<Value>,
        report: &mut WriteReport,
    ) -> Result<(), SessionError> {
        let n = buf.len() as u64;
        let ctl = crate::remote::Traffic::for_db(&self.db);
        ctl.tell("batch",json!({"rows":n, "bytes":serde_json::to_vec(&buf).map_err(|e|SessionError::Msg(e.to_string()))?.len()})).map_err(SessionError::Msg)?;
        let rows = std::mem::take(buf);
        let envelope = self.execute_one(statement, Some(json!({"rows": rows})))?;
        report.rows_sent += n;
        report.counts.absorb(envelope.get("stats"));
        ctl.tell("commit", json!({"rows":n, "stats":envelope.get("stats")}))
            .map_err(SessionError::Msg)?;
        Ok(())
    }
}

impl Session for WebSession {
    fn run(&mut self) -> &mut Run {
        &mut self.run
    }

    fn run_ref(&self) -> &Run {
        &self.run
    }

    fn ensure_schema(&mut self, ddl: &[String]) -> Result<(), SessionError> {
        for statement in ddl {
            self.execute_one(statement, None)?;
        }
        Ok(())
    }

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
        let outcome = (|| {
            let mut buf: Vec<Value> = Vec::with_capacity(CHUNK);
            for row in rows {
                buf.push(row);
                if buf.len() == CHUNK {
                    self.flush(statement, &mut buf, &mut report)?;
                }
            }
            if !buf.is_empty() {
                self.flush(statement, &mut buf, &mut report)?;
            }
            Ok(())
        })();
        self.run.record(phase, report.rows_sent, &report.counts);
        outcome.map(|()| report)
    }

    fn exec(
        &mut self,
        phase: &str,
        statement: &str,
        parameters: Value,
    ) -> Result<Counts, SessionError> {
        let envelope = self.execute_one(statement, Some(parameters))?;
        let mut counts = Counts::default();
        counts.absorb(envelope.get("stats"));
        self.run.record(phase, 0, &counts);
        Ok(counts)
    }

    fn read(&mut self, statement: &str, parameters: Value) -> Result<Value, SessionError> {
        crate::remote::Traffic::for_db(&self.db)
            .tell("query", Value::Null)
            .map_err(SessionError::Msg)?;
        self.execute_one(statement, Some(parameters))
    }

    fn read_page(
        &mut self,
        statement: &str,
        after: i64,
        limit: usize,
    ) -> Result<(Vec<Value>, Option<i64>), SessionError> {
        let limit = limit.max(1);
        let result = self.read(statement, json!({"after": after, "limit": limit}))?;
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
        Ok((rows, next))
    }

    fn continue_from(&mut self, _cursor_flag: &str, next: i64) {
        // No CLI command to print on this surface: the next window is
        // the summary's `nextOffset` and nothing else.
        self.run.next_offset = Some(next);
    }

    fn finish(&mut self, message: &str, starters: &[String]) -> Result<(), SessionError> {
        let status = if self.run.dry_run {
            Status::DryRun
        } else if self.run.next_offset.is_some() {
            Status::Window
        } else {
            Status::Complete
        };
        let mut summary = self.run.summary(status, None, message);
        if summary.recorded {
            let row = summary.row(&self.args, self.started_at_ms);
            if let Err(e) = self.execute_one(statements::record_run(), Some(json!({"rows": [row]})))
            {
                // Say so rather than fail a run whose data did land.
                summary.recorded = false;
                summary
                    .warnings
                    .push(format!("the run record could not be stored: {e}"));
            }
        }
        self.summary = Some((summary, starters.to_vec()));
        Ok(())
    }
}

/// A wire envelope: parsed, with an `error` member as the failure.
fn decode(text: &str) -> Result<Value, SessionError> {
    let envelope: Value = serde_json::from_str(text)
        .map_err(|e| SessionError::Msg(format!("the wire envelope is not JSON: {e}")))?;
    if let Some(error) = envelope.get("error").and_then(Value::as_str) {
        return Err(SessionError::Msg(error.to_string()));
    }
    Ok(envelope)
}

/// A JS thrown value as text.
fn js_text(v: &JsValue) -> String {
    v.as_string().unwrap_or_else(|| format!("{v:?}"))
}

#[cfg(test)]
mod tests {
    use super::decode;
    use serde_json::json;

    #[test]
    fn an_envelope_with_an_error_member_is_the_failure() {
        let env = decode(r#"{"columns":[],"rows":[],"stats":{},"error":"boom"}"#).unwrap_err();
        assert!(env.to_string().contains("boom"));
        let ok =
            decode(&json!({"columns": [], "rows": [{"n": 1}], "error": null}).to_string()).unwrap();
        assert_eq!(ok["rows"][0]["n"], 1);
        assert!(decode("not json").is_err());
    }
}
