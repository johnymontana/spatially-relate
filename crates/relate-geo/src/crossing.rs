//! Read-only assessment of a located encounter. Each assertion refers to
//! one participant, with its validity already mapped onto route metres.
use crate::{Error, Result};
use serde::{Deserialize, Serialize};
use std::cmp::Ordering;
use std::collections::BTreeSet;

#[derive(Debug, Deserialize, Serialize, Clone, Copy, PartialEq, Eq, Ord, PartialOrd)]
#[serde(rename_all = "camelCase")]
pub enum Structure {
    Bridge,
    Tunnel,
    Ford,
    Culvert,
    None,
}

/// Identities are scoped to one authoritative topology dataset and revision.
#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Vertex {
    pub authority: String,
    pub key: String,
}

/// A source-relative layer or level. It carries no physical unit.
#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Level {
    pub system: String,
    pub value: i32,
}

/// Comparable surface elevations (e.g. a deck and surveyed water level).
#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Elevation {
    pub datum: String,
    pub metres: f64,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Assertion {
    pub id: String,
    pub subject: String,
    pub method: String,
    pub source: String,
    pub start_m: f64,
    pub end_m: f64,
    pub vertex: Option<Vertex>,
    pub level: Option<Level>,
    pub structure: Option<Structure>,
    pub elevation: Option<Elevation>,
    /// E.g. a matched waterway or retaining wall. Context by itself
    /// cannot prove a structure.
    pub context: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Crossing {
    pub pair: [String; 2],
    pub occurrence: usize,
    pub at_m: f64,
    pub length_m: f64,
    pub tolerance_m: f64,
    pub assertions: Vec<Assertion>,
    #[serde(default)]
    pub reverse: bool,
}

#[derive(Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Topology {
    Connected,
    Separate,
    Unknown,
    Conflict,
}

#[derive(Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Vertical {
    FirstAbove,
    SecondAbove,
    Same,
    Unknown,
    Conflict,
}

#[derive(Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Finding {
    Unknown,
    Conflict,
    Known(Structure),
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Assessment {
    /// Lexically ordered so above/below and structure owners do not
    /// change with source argument order or direction of travel.
    pub pair: [String; 2],
    pub occurrence: usize,
    pub at_m: f64,
    pub length_m: f64,
    pub window_m: [f64; 2],
    pub topology: Topology,
    pub vertical: Vertical,
    pub structures: [Finding; 2],
    pub warnings: BTreeSet<String>,
    pub applied: Vec<String>,
    pub assertions: Vec<Assertion>,
}

impl Crossing {
    pub fn assess(mut self) -> Result<Assessment> {
        self.pair.sort();
        if self.pair[0] == self.pair[1] || self.pair.iter().any(|s| s.trim().is_empty()) {
            return Err(Error::msg("expected two different participant IDs"));
        }
        let len = self.length_m;
        if !len.is_finite()
            || len <= 0.
            || !(0.0..=len).contains(&self.at_m)
            || !self.tolerance_m.is_finite()
            || self.tolerance_m < 0.
        {
            return Err(Error::msg(
                "invalid encounter position, length or tolerance",
            ));
        }
        self.assertions.sort_by(|a, b| a.id.cmp(&b.id));
        let mut known = BTreeSet::new();
        let mut by_subject = [vec![], vec![]];
        let mut applied = vec![];
        let mut lo = 0_f64;
        let mut hi = len;
        for a in &self.assertions {
            if !known.insert(&a.id)
                || [&a.id, &a.method, &a.source]
                    .iter()
                    .any(|s| s.trim().is_empty())
                || !self.pair.contains(&a.subject)
                || !(0.0..=len).contains(&a.start_m)
                || !(a.start_m..=len).contains(&a.end_m)
                || a.vertex
                    .as_ref()
                    .is_some_and(|v| v.authority.trim().is_empty() || v.key.trim().is_empty())
                || a.level.as_ref().is_some_and(|v| v.system.trim().is_empty())
                || a.elevation
                    .as_ref()
                    .is_some_and(|v| v.datum.trim().is_empty() || !v.metres.is_finite())
            {
                return Err(Error::msg(format!(
                    "invalid or duplicate assertion '{}'",
                    a.id
                )));
            }
            // Half-open intervals, including the route endpoint. A zero
            // length interval applies only to its exact station.
            if a.start_m > self.at_m {
                hi = hi.min(a.start_m);
            } else if a.end_m < self.at_m
                || (a.end_m == self.at_m && a.start_m < a.end_m && self.at_m < len)
            {
                lo = lo.max(a.end_m);
            } else {
                lo = lo.max(a.start_m);
                hi = hi.min(a.end_m);
                applied.push(a.id.clone());
                by_subject[usize::from(self.pair[1] == a.subject)].push(a);
            }
        }
        let mut warnings = BTreeSet::new();
        let mut connection = BTreeSet::new();
        let mut order = BTreeSet::new();
        for a in &by_subject[0] {
            for b in &by_subject[1] {
                if let (Some(x), Some(y)) = (&a.vertex, &b.vertex) {
                    if x.authority == y.authority {
                        connection.insert(x.key == y.key);
                    } else {
                        warnings.insert("different topology authorities".into());
                    }
                }
                if let (Some(x), Some(y)) = (&a.level, &b.level) {
                    if x.system == y.system {
                        order.insert(x.value.cmp(&y.value));
                    } else {
                        warnings.insert("incompatible level systems".into());
                    }
                }
                if let (Some(x), Some(y)) = (&a.elevation, &b.elevation) {
                    if x.datum == y.datum && !x.datum.eq_ignore_ascii_case("unknown") {
                        order.insert(if (x.metres - y.metres).abs() <= self.tolerance_m {
                            Ordering::Equal
                        } else {
                            x.metres.total_cmp(&y.metres)
                        });
                    } else {
                        warnings.insert("unknown or incompatible vertical datum".into());
                    }
                }
            }
        }
        let topology = match connection.len() {
            0 => Topology::Unknown,
            1 if connection.contains(&true) => Topology::Connected,
            1 => Topology::Separate,
            _ => {
                warnings.insert("conflicting authoritative vertices".into());
                Topology::Conflict
            }
        };
        let vertical = match order.len() {
            0 => Vertical::Unknown,
            1 if order.contains(&Ordering::Equal) => Vertical::Same,
            1 if order.contains(&Ordering::Greater) => Vertical::FirstAbove,
            1 => Vertical::SecondAbove,
            _ => {
                warnings.insert("conflicting vertical ordering".into());
                Vertical::Conflict
            }
        };
        if topology == Topology::Connected
            && matches!(vertical, Vertical::FirstAbove | Vertical::SecondAbove)
        {
            warnings.insert("shared vertex at different levels".into());
        }
        let structures = by_subject.map(|v| {
            let facts: BTreeSet<_> = v.iter().filter_map(|a| a.structure).collect();
            match facts.len() {
                0 => Finding::Unknown,
                1 => Finding::Known(*facts.first().unwrap()),
                _ => {
                    warnings.insert(format!("conflicting structures on {}", v[0].subject));
                    Finding::Conflict
                }
            }
        });
        if self.reverse {
            self.at_m = len - self.at_m;
            (lo, hi) = (len - hi, len - lo);
            for a in &mut self.assertions {
                (a.start_m, a.end_m) = (len - a.end_m, len - a.start_m);
            }
        }
        Ok(Assessment {
            pair: self.pair,
            occurrence: self.occurrence,
            at_m: self.at_m,
            length_m: len,
            window_m: [lo, hi],
            topology,
            vertical,
            structures,
            warnings,
            applied,
            assertions: self.assertions,
        })
    }
}
