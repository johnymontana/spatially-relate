//! Optional native progress and cooperative cancellation. Never put the
//! sentinel, stream path, source, request, or flag values in an event.
use crate::{Run, SessionError};
use serde_json::json;
use std::{
    fs::{File, OpenOptions},
    io::Write,
    path::PathBuf,
    time::Instant,
};

#[derive(Default)]
pub(crate) struct Control {
    cancel: Option<PathBuf>,
    stream: Option<File>,
    last: Option<Instant>,
    calls: u64,
    rows: u64,
    bytes: u64,
    max_rows: u64,
    max_bytes: u64,
}

impl Control {
    pub fn open(run: &Run) -> Result<Self, SessionError> {
        let cancel = std::env::var_os("RELATE_GEO_CANCEL_FILE").map(PathBuf::from);
        let stream = std::env::var_os("RELATE_GEO_PROGRESS_FILE")
            .map(|path| {
                OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(path)
                    .map_err(|e| {
                        SessionError::Msg(format!("cannot create RELATE_GEO_PROGRESS_FILE: {e}"))
                    })
            })
            .transpose()?;
        Ok(Self {
            cancel,
            stream,
            max_rows: run.args["max-features"].as_u64().unwrap_or_default(),
            max_bytes: run.args["max-decoded-bytes"].as_u64().unwrap_or_default(),
            ..Self::default()
        })
    }

    pub fn check(&self) -> Result<(), SessionError> {
        if self.cancel.as_ref().is_some_and(|path| path.exists()) {
            return Err(SessionError::Msg(format!(
                "operation cancelled after {} confirmed rows. Resume at the last completed window, or replay this window by key",self.rows
            )));
        }
        Ok(())
    }

    pub fn before_batch(&self, rows: u64, bytes: u64) -> Result<(), SessionError> {
        self.check()?;
        if self.max_rows != 0 && self.rows.saturating_add(rows) > self.max_rows {
            return Err(SessionError::Msg(format!(
                "--max-features exceeded before submitting batch ({} rows confirmed)",
                self.rows
            )));
        }
        if self.max_bytes != 0 && self.bytes.saturating_add(bytes) > self.max_bytes {
            return Err(SessionError::Msg(format!(
                "--max-decoded-bytes exceeded before submitting batch ({} row bytes confirmed)",
                self.bytes
            )));
        }
        Ok(())
    }

    pub fn written(&mut self, run: &Run, rows: u64, bytes: u64) {
        self.bytes += bytes;
        self.rows += rows;
        self.accepted(run, "write");
    }

    pub fn accepted(&mut self, run: &Run, phase: &str) {
        self.calls += 1;
        self.event(run, phase, false);
    }

    pub fn event(&mut self, run: &Run, phase: &str, force: bool) {
        self.progress(run, phase, force, None);
    }

    pub fn progress(&mut self, run: &Run, phase: &str, force: bool, work: Option<(usize, usize)>) {
        let Some(stream) = self.stream.as_mut() else {
            return;
        };
        if !force && self.last.is_some_and(|t| t.elapsed().as_millis() < 100) {
            return;
        }
        self.last = Some(Instant::now());
        let mut event = json!({"operationId":run.key, "tool":run.tool, "phase":phase,
            "unit":"hostCalls","completed":self.calls,"rowsSent":self.rows,"rowBytes":self.bytes});
        if let Some((done, total)) = work {
            event["unit"] = json!("items");
            event["completed"] = json!(done);
            event["total"] = json!(total);
        }
        if force && phase != "start" {
            event["phases"] = json!(run.phases);
            event["nextOffset"] = json!(run.next_offset);
        }
        // Losing a progress consumer cannot turn a committed batch into a failure.
        if writeln!(stream, "{event}").is_err() {
            self.stream = None;
        }
    }
}
