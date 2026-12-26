//! Paged diagnostics shared by import and inspection. Entries contain only
//! fixed messages, a safe layer identifier and a one-based reader ordinal.
use crate::{seam, Space};
use geo::{BoundingRect, Geometry, Validation};
use serde_json::{json, Value};
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub enum Reason {
    Decode,
    Transform,
    Key,
    Topology,
    Encode,
}

impl Reason {
    pub fn code(self) -> &'static str {
        match self {
            Self::Decode => "record_decode",
            Self::Transform => "crs_transform",
            Self::Key => "missing_key",
            Self::Topology => "invalid_geometry",
            Self::Encode => "geometry_encoding",
        }
    }

    fn advice(self) -> (&'static str, &'static str) {
        match self {
            Self::Decode => ("record", "Check syntax, field types and geometry encoding."),
            Self::Transform => ("coordinates", "Verify the source CRS and axis order before reprojection."),
            Self::Key => ("key", "Supply a stable non-null value for the selected key."),
            Self::Topology => ("geometry", "Check for empty shapes, self-intersections and invalid rings. Review a copy before repair."),
            Self::Encode => ("geometry", "Check finite coordinates, extent and vertex limits."),
        }
    }
}

/// Test a copy in the same narrow interval used for geographic storage.
/// Geometry normalization during encoding is separate from this check.
pub fn invalid(g: &Geometry, space: Space) -> bool {
    let Some(rect) = g.bounding_rect() else {
        return true;
    };
    if space == Space::Geographic {
        if let Some((shape, _)) = seam::narrower(g, rect) {
            return !shape.is_valid();
        }
    }
    !g.is_valid()
}

#[derive(Clone, Copy, Debug)]
pub struct Page {
    offset: u64,
    limit: u64,
}

impl Page {
    pub fn new(offset: i64, limit: i64) -> Result<Self, String> {
        if offset < 0 || !(1..=100).contains(&limit) {
            return Err(
                "--report-offset must be nonnegative and --report-limit must be 1–100".into(),
            );
        }
        Ok(Self {
            offset: offset as u64,
            limit: limit as u64,
        })
    }
}

pub fn default_limit() -> i64 {
    20
}

#[derive(Debug)]
pub struct Rejections {
    page: Page,
    layer: String,
    total: u64,
    counts: BTreeMap<Reason, u64>,
    entries: Vec<Value>,
}

impl Rejections {
    pub fn new(page: Page, layer: Option<&str>) -> Self {
        let layer = match layer {
            None => "default",
            Some(s)
                if !s.is_empty()
                    && s.len() <= 64
                    && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') =>
            {
                s
            }
            _ => "selected",
        };
        Self {
            page,
            layer: layer.into(),
            total: 0,
            counts: BTreeMap::new(),
            entries: Vec::new(),
        }
    }

    pub fn record(&mut self, row: u64, reason: Reason) {
        if self.total >= self.page.offset && self.total - self.page.offset < self.page.limit {
            let (field, hint) = reason.advice();
            self.entries
                .push(json!({"row":row, "layer":self.layer, "code":reason.code(),
                "field":field, "severity":"error", "hint":hint}));
        }
        *self.counts.entry(reason).or_default() += 1;
        self.total += 1;
    }

    /// Exclude the uncommitted suffix when a capacity stop leaves the
    /// final batch for the next input window.
    pub fn rollback(&mut self, reason: Reason, n: u64) {
        *self.counts.get_mut(&reason).expect("recorded reason") -= n;
        self.total -= n;
        self.entries.truncate(
            self.total
                .saturating_sub(self.page.offset)
                .min(self.page.limit) as usize,
        );
    }

    pub fn total(&self) -> u64 {
        self.total
    }

    pub fn report(&self, complete: bool) -> Value {
        let counts: BTreeMap<_, _> = self
            .counts
            .iter()
            .filter(|(_, n)| **n > 0)
            .map(|(reason, n)| (reason.code(), n))
            .collect();
        let end = self.page.offset + self.entries.len() as u64;
        json!({"version":1, "complete":complete, "total":self.total, "counts":counts,
            "entries":self.entries, "offset":self.page.offset, "limit":self.page.limit,
            "truncated":self.total > self.entries.len() as u64,
            "nextOffset":(end < self.total).then_some(end)})
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bounded_page_and_rollback_do_not_leak_paths() {
        assert!(Page::new(-1, 1).is_err());
        assert!(Page::new(0, 101).is_err());
        let mut log = Rejections::new(Page::new(99_990, 4).unwrap(), Some("survey?token=private"));
        for row in 1..=100_000 {
            log.record(row, Reason::Decode);
        }
        let page = log.report(true);
        assert_eq!(page["entries"].as_array().unwrap().len(), 4);
        assert_eq!(page["entries"][0]["row"], 99_991);
        assert_eq!(page["nextOffset"], 99_994);
        assert!(!page.to_string().contains("private"));
        log.rollback(Reason::Decode, 8);
        let page = log.report(false);
        assert_eq!(page["entries"].as_array().unwrap().len(), 2);
        assert!(page["nextOffset"].is_null());
        assert_eq!(page["counts"]["record_decode"], 99_992);
    }
}
