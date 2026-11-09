//! `relate-geo-child` — the session layer over `relate-wire` (plan §5):
//! budget-tracked, windowed writes; adaptive paged reads; schema DDL; the
//! `GeoImportRun` record; identifier quoting. A package's `main` is
//! [`run`] plus its envelope type and import closure.

pub mod ident;
pub mod session;
pub mod statements;

pub use ident::ident;
pub use session::{run, Session, SessionError, WriteStatus};

use serde::Deserialize;
use serde_json::Value;

/// The fields every spatially-relate envelope shares: the windowing flags
/// of §3.3. Package envelopes flatten this struct into their own.
#[derive(Debug, Clone, Deserialize)]
pub struct WindowFlags {
    #[serde(default)]
    pub bbox: Option<String>,
    #[serde(default)]
    pub limit: Option<i64>,
    #[serde(default)]
    pub offset: Option<i64>,
}

/// A run's outcome summary, consumed by [`Session::record_run`].
pub struct RunRecord {
    pub tool: &'static str,
    pub source: String,
    pub window: String,
    pub next_offset: Option<i64>,
    pub written: u64,
}

impl RunRecord {
    /// The `GeoImportRun` row (plan §3.3).
    pub fn row(&self) -> Value {
        serde_json::json!({
            "tool": self.tool,
            "source": self.source,
            "window": self.window,
            "nextOffset": self.next_offset,
            "written": self.written,
        })
    }
}
