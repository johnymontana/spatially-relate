//! Wire-size helpers the session layer shares: the serialized size of a
//! row (for chunking under the per-call caps) and the adaptive pager for
//! `read_cypher` pages.
//!
//! This module used to hold a byte budget against the 128 MiB whole-run
//! stream cap. relate v1.2.0 scopes that cap to `whole-import` framing
//! only (ADR-0598); every package here is `per-batch`, so the budget is
//! gone and the session watches the store's remaining capacity instead.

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
}
