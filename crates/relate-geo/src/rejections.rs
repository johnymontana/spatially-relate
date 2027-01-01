//! Paged diagnostics shared by import and inspection. Entries contain only
//! fixed messages, a safe layer identifier and a one-based reader ordinal.
use crate::{longitude, Space};
use geo::algorithm::validation::{
    InvalidGeometry, InvalidGeometryCollection, InvalidMultiPolygon, InvalidPolygon,
};
use geo::{BoundingRect, CoordsIter, Geometry, Validation};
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

/// The rule an invalid geometry breaks. The words are fixed: nothing from
/// the source can reach a report through them.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Fault {
    Empty,
    NotFinite,
    TooFewPoints,
    RingCrossesItself,
    HoleOutside,
    RingsShareAnEdge,
    HolesOverlap,
    PartsOverlap,
    PartsShareAnEdge,
    GoesRound,
    MoreThanATurn,
}

impl Fault {
    pub fn rule(self) -> &'static str {
        match self {
            Self::Empty => "the geometry is empty",
            Self::NotFinite => "a coordinate is not a finite number",
            Self::TooFewPoints => "a line needs two distinct points and a ring three",
            Self::RingCrossesItself => "a ring crosses or touches itself",
            Self::HoleOutside => "a hole is not inside its exterior ring",
            Self::RingsShareAnEdge => "two rings of a polygon share an edge",
            Self::HolesOverlap => "two holes of a polygon overlap",
            Self::PartsOverlap => "two parts of a multipolygon overlap",
            Self::PartsShareAnEdge => "two parts of a multipolygon share an edge",
            Self::GoesRound => {
                "a ring goes once round the globe, which leaves its inside ambiguous. \
                 Close a polar region along ±180° and the pole, or add vertices to an edge \
                 longer than 180° of longitude"
            }
            Self::MoreThanATurn => "a ring covers more than 360° of longitude",
        }
    }

    fn hint(self) -> String {
        format!("Broken rule: {}. Review a copy before repair.", self.rule())
    }
}

impl From<InvalidPolygon> for Fault {
    fn from(e: InvalidPolygon) -> Self {
        match e {
            InvalidPolygon::TooFewPointsInRing(_) => Self::TooFewPoints,
            InvalidPolygon::SelfIntersection(_) => Self::RingCrossesItself,
            InvalidPolygon::NonFiniteCoord(..) => Self::NotFinite,
            InvalidPolygon::InteriorRingNotContainedInExteriorRing(_) => Self::HoleOutside,
            InvalidPolygon::IntersectingRingsOnALine(..) => Self::RingsShareAnEdge,
            InvalidPolygon::IntersectingRingsOnAnArea(..) => Self::HolesOverlap,
        }
    }
}

impl From<InvalidGeometry> for Fault {
    fn from(e: InvalidGeometry) -> Self {
        match e {
            InvalidGeometry::InvalidPolygon(e) => e.into(),
            InvalidGeometry::InvalidMultiPolygon(e) => match e {
                InvalidMultiPolygon::InvalidPolygon(_, e) => e.into(),
                InvalidMultiPolygon::ElementsOverlaps(..) => Self::PartsOverlap,
                InvalidMultiPolygon::ElementsTouchOnALine(..) => Self::PartsShareAnEdge,
            },
            InvalidGeometry::InvalidGeometryCollection(
                InvalidGeometryCollection::InvalidGeometry(_, e),
            ) => (*e).into(),
            // `fault` looks for coordinates that are not finite first, so
            // what is left is a collapsed line.
            _ => Self::TooFewPoints,
        }
    }
}

/// Check the topology of a geometry, and name the rule it breaks.
///
/// Coordinates are checked as they are written. In WGS 84 that accepts a
/// region with sides along ±180° or a pole and a region cut in two at the
/// antimeridian. Only polygons with an edge across the antimeridian are
/// first laid out as one continuous shape, as they are for storage.
/// Geometry normalization during encoding is separate from this check.
pub fn fault(g: &Geometry, space: Space) -> Option<Fault> {
    let Some(rect) = g.bounding_rect() else {
        return Some(Fault::Empty);
    };
    if g.coords_iter()
        .any(|c| !c.x.is_finite() || !c.y.is_finite())
    {
        return Some(Fault::NotFinite);
    }
    if let Geometry::GeometryCollection(gc) = g {
        return gc
            .iter()
            .filter(|part| part.bounding_rect().is_some())
            .find_map(|part| fault(part, space));
    }
    if space == Space::Geographic && rect.width() > 180. {
        let parts = match g {
            Geometry::Polygon(p) => std::slice::from_ref(p),
            Geometry::MultiPolygon(mp) => &mp.0,
            _ => &[],
        };
        if longitude::crosses(parts) {
            return longitude::check_crossing(parts).err();
        }
    }
    g.check_validation().err().map(Fault::from)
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
        self.push(row, reason, None);
    }

    /// Record a [`Reason::Topology`] rejection with the rule it broke.
    pub fn record_fault(&mut self, row: u64, fault: Fault) {
        self.push(row, Reason::Topology, Some(fault));
    }

    fn push(&mut self, row: u64, reason: Reason, fault: Option<Fault>) {
        if self.total >= self.page.offset && self.total - self.page.offset < self.page.limit {
            let (field, hint) = reason.advice();
            let hint = fault.map_or_else(|| hint.to_owned(), Fault::hint);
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

    #[test]
    fn a_fault_names_its_rule_under_the_same_code() {
        let mut log = Rejections::new(Page::new(0, 4).unwrap(), None);
        log.record_fault(3, Fault::HoleOutside);
        log.record_fault(5, Fault::GoesRound);
        let page = log.report(true);
        assert_eq!(page["counts"], json!({"invalid_geometry": 2}));
        assert_eq!(page["entries"][0]["code"], "invalid_geometry");
        let hint = page["entries"][0]["hint"].as_str().unwrap();
        assert!(hint.contains("a hole is not inside"), "{hint}");
    }
}
