//! The session stream budget (plan §5 `budget` and §3.3): the child
//! measures its own child-to-host bytes against the handshake's
//! `maxStreamBytes` and stops at a feature boundary *before* the host's
//! refusal arrives. The wire kit counts exactly; this module tracks a
//! conservative estimate with headroom so the stop is clean and the run
//! record can be written afterwards.

/// Headroom kept free at the cap: room for the run-record node, the
/// `report_output` call, and estimation error.
pub const HEADROOM_BYTES: u64 = 4 * 1024 * 1024;

/// A byte accountant against the session stream cap.
#[derive(Debug, Clone)]
pub struct Budget {
    cap: u64,
    used: u64,
}

impl Budget {
    /// A budget against the handshake's `maxStreamBytes`, minus headroom.
    pub fn new(max_stream_bytes: u64) -> Self {
        Self {
            cap: max_stream_bytes.saturating_sub(HEADROOM_BYTES),
            used: 0,
        }
    }

    /// Bytes still available for write calls.
    pub fn remaining(&self) -> u64 {
        self.cap.saturating_sub(self.used)
    }

    pub fn used(&self) -> u64 {
        self.used
    }

    /// Record a call's estimated cost.
    pub fn record(&mut self, bytes: u64) {
        self.used += bytes;
    }

    /// Whether a call of `bytes` still fits.
    pub fn fits(&self, bytes: u64) -> bool {
        self.used.saturating_add(bytes) <= self.cap
    }
}

/// Estimate the wire cost of one `write_cypher` call: the request line is
/// the JSON-RPC envelope (~200 bytes) plus the statement plus the
/// serialized rows array (brackets and commas).
pub fn call_cost(statement: &str, rows_bytes: u64, n_rows: usize) -> u64 {
    256 + statement.len() as u64 + rows_bytes + n_rows as u64 + 2
}

/// The serialized size of one row.
pub fn row_bytes(row: &serde_json::Value) -> u64 {
    serde_json::to_string(row)
        .expect("a parameter row serializes")
        .len() as u64
}

/// A paging read's window arithmetic: the `WHERE id(n) > $after ORDER BY
/// id(n) LIMIT $n` pages of §5's `read_paged`, with adaptive halving when a
/// response would cross the 8 MiB line cap.
#[derive(Debug, Clone, Copy)]
pub struct Pager {
    page_size: usize,
    min_page: usize,
}

impl Pager {
    pub fn new(page_size: usize) -> Self {
        Self {
            page_size: page_size.max(1),
            min_page: 1,
        }
    }

    pub fn page_size(&self) -> usize {
        self.page_size
    }

    /// Halve the page after an oversized response; `Err` when even one
    /// row cannot fit (the run should refuse, not loop).
    pub fn shrink(&mut self) -> Result<(), crate::error::Error> {
        if self.page_size <= self.min_page {
            return Err(crate::error::Error::msg(
                "a single row exceeds the 8 MiB response cap; narrow the query's RETURN list",
            ));
        }
        self.page_size = (self.page_size / 2).max(self.min_page);
        Ok(())
    }

    /// Grow cautiously after a successful page (additive, capped).
    pub fn grow(&mut self, max: usize) {
        self.page_size = (self.page_size + self.page_size / 4 + 1).min(max);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_budget_counts_and_refuses() {
        let mut b = Budget::new(1024 + HEADROOM_BYTES);
        assert!(b.fits(1024));
        b.record(512);
        assert!(b.fits(512));
        assert!(!b.fits(513));
    }

    #[test]
    fn the_pager_halves_and_refuses_at_one() {
        let mut p = Pager::new(8);
        assert_eq!(p.page_size(), 8);
        p.shrink().unwrap();
        assert_eq!(p.page_size(), 4);
        p.shrink().unwrap();
        p.shrink().unwrap();
        assert_eq!(p.page_size(), 1);
        assert!(p.shrink().is_err());
    }

    #[test]
    fn call_cost_counts_the_array() {
        let row = json!({"key": "abc"});
        let cost = call_cost(
            "UNWIND $rows AS row CREATE (n:N {key: row.key})",
            row_bytes(&row),
            1,
        );
        assert!(cost > 256 + row_bytes(&row));
    }
}
