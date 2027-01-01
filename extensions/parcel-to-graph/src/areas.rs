//! The area index of a release, `areas.parquet`: which data objects hold
//! which area, how many parcels, and the area's name.

use crate::contract::{area_kinds, Area};
use geo::Rect;
use relate_geo_io::table::{Row, Table};
use std::collections::{BTreeMap, HashMap};

/// Areas listed of each kind.
pub const LISTED: usize = 500;

/// Its columns with their types, in the order of [`Found`].
fn columns() -> [(&'static str, relate_geo_io::table::Type); 10] {
    use relate_geo_io::table::Type::{Float64, Int64, Utf8};
    [
        ("country", Utf8),
        ("kind", Utf8),
        ("code", Utf8),
        ("path", Utf8),
        ("name", Utf8),
        ("parcels", Int64),
        ("bbox.xmin", Float64),
        ("bbox.ymin", Float64),
        ("bbox.xmax", Float64),
        ("bbox.ymax", Float64),
    ]
}

/// One row: an area and one data object that holds some of its parcels.
struct Found<'a> {
    country: &'a str,
    kind: &'a str,
    code: &'a str,
    name: Option<&'a str>,
    /// The object, by its place in the manifest.
    object: usize,
    parcels: u64,
    bounds: Rect<f64>,
}

/// An index row that a selected area has.
#[derive(Debug, Clone, PartialEq)]
pub struct Place {
    /// Which of the selected areas.
    pub area: usize,
    /// The object, by its place in the manifest.
    pub object: usize,
    pub parcels: u64,
    pub bounds: Rect<f64>,
}

/// One area of a listing.
#[derive(Debug, Clone, PartialEq)]
pub struct Listed {
    pub code: String,
    pub name: Option<String>,
    pub parcels: u64,
}

/// The areas of one kind: how many there are, and the first of them.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Kind {
    pub total: u64,
    pub listed: Vec<Listed>,
}

impl Kind {
    pub fn add(&mut self, code: &str, name: Option<&str>, parcels: u64) {
        self.total += 1;
        if self.listed.len() < LISTED {
            self.listed.push(Listed {
                code: code.to_string(),
                name: name.map(str::to_string),
                parcels,
            });
        }
    }
}

/// Whether an area's name holds the text that `--area-name` gives.
pub struct Matching(String);

impl Matching {
    pub fn new(text: &str) -> Self {
        Self(text.to_lowercase())
    }

    pub fn holds(&self, name: Option<&str>) -> bool {
        name.is_some_and(|n| n.to_lowercase().contains(&self.0))
    }
}

/// The open index, and the manifest's paths with their places.
pub struct Index {
    pub table: Table,
    pub objects: HashMap<String, usize>,
}

impl Index {
    /// Visit the rows of these row groups, each checked: an index that
    /// does not fit its manifest is not this release's.
    fn visit(
        &self,
        groups: &[usize],
        mut each: impl FnMut(&Found) -> Result<(), String>,
    ) -> Result<(), String> {
        let mut last: Option<[String; 4]> = None;
        let mut row = |r: &Row| {
            let text = |i: usize| {
                r.text(i)
                    .ok_or_else(|| format!("a row has no {}", columns()[i].0))
            };
            let at = [text(0)?, text(1)?, text(2)?, text(3)?];
            // Areas are counted by their neighbours, so order matters.
            if last
                .as_ref()
                .is_some_and(|l| l.iter().map(String::as_str).ge(at))
            {
                return Err("its rows are not sorted by country, kind, code and path".into());
            }
            let object = *self
                .objects
                .get(at[3])
                .ok_or_else(|| format!("it names '{}', which the manifest does not list", at[3]))?;
            let parcels = r.int(5).and_then(|n| u64::try_from(n).ok());
            let corner = |i: usize| r.float(i).filter(|v| v.is_finite());
            let (Some(parcels), Some(x0), Some(y0), Some(x1), Some(y1)) =
                (parcels, corner(6), corner(7), corner(8), corner(9))
            else {
                return Err(format!(
                    "the row of {}/{}/{} lacks a count or a box",
                    at[0], at[1], at[2]
                ));
            };
            last = Some(at.map(str::to_string));
            each(&Found {
                country: at[0],
                kind: at[1],
                code: at[2],
                name: r.text(4),
                object,
                parcels,
                bounds: Rect::new((x0, y0), (x1, y1)),
            })
        };
        self.table
            .read(groups, &columns(), &mut row)
            .map_err(|e| e.to_string())
    }

    /// Whether a row group can hold a value in a column.
    fn can_hold(&self, group: usize, column: &str, value: &str) -> bool {
        self.table
            .bounds(group, column)
            .is_none_or(|(low, high)| low <= value.as_bytes() && value.as_bytes() <= high)
    }

    fn groups(&self, keep: impl Fn(usize) -> bool) -> Vec<usize> {
        (0..self.table.row_groups()).filter(|g| keep(*g)).collect()
    }

    /// The rows of the selected areas.
    pub fn places(&self, areas: &[Area]) -> Result<Vec<Place>, String> {
        let groups = self.groups(|g| {
            areas.iter().any(|a| {
                self.can_hold(g, "country", &a.kind.country)
                    && self.can_hold(g, "kind", &a.kind.kind)
                    && self.can_hold(g, "code", &a.code)
            })
        });
        let mut places = Vec::new();
        self.visit(&groups, |r| {
            let area = areas.iter().position(|a| {
                a.code == r.code && a.kind.kind == r.kind && a.kind.country == r.country
            });
            if let Some(area) = area {
                places.push(Place {
                    area,
                    object: r.object,
                    parcels: r.parcels,
                    bounds: r.bounds,
                });
            }
            Ok(())
        })?;
        Ok(places)
    }

    /// Every area of the release, or those whose name matches, by kind in
    /// the order of `areas.json`.
    pub fn list(&self, matching: Option<&Matching>) -> Result<Vec<Kind>, String> {
        let mut kinds = vec![Kind::default(); area_kinds().len()];
        let groups = self.groups(|g| matching.is_none() || !self.table.all_null(g, "name"));
        // The area whose rows are being read.
        let mut open: Option<(usize, Listed)> = None;
        let mut close = |area: Option<(usize, Listed)>| {
            if let Some((kind, a)) = area {
                if matching.is_none_or(|m| m.holds(a.name.as_deref())) {
                    kinds[kind].add(&a.code, a.name.as_deref(), a.parcels);
                }
            }
        };
        self.visit(&groups, |r| {
            // A later minor version can have more kinds.
            let Some(kind) = kind_of(r) else {
                return Ok(());
            };
            match &mut open {
                Some((k, area)) if *k == kind && area.code == r.code => area.parcels += r.parcels,
                _ => {
                    let next = Listed {
                        code: r.code.to_string(),
                        name: r.name.map(str::to_string),
                        parcels: r.parcels,
                    };
                    close(open.replace((kind, next)));
                }
            }
            Ok(())
        })?;
        close(open);
        Ok(kinds)
    }

    /// The names of the areas that `codes` holds, by kind. Kinds without
    /// names cost no read.
    pub fn names(
        &self,
        codes: &[BTreeMap<String, u64>],
    ) -> Result<Vec<HashMap<String, String>>, String> {
        let mut names = vec![HashMap::new(); codes.len()];
        let wanted = |g: usize| {
            area_kinds().iter().zip(codes).any(|(kind, codes)| {
                let (Some((first, _)), Some((last, _))) =
                    (codes.first_key_value(), codes.last_key_value())
                else {
                    return false;
                };
                self.can_hold(g, "country", &kind.country)
                    && self.can_hold(g, "kind", &kind.kind)
                    && self.table.bounds(g, "code").is_none_or(|(low, high)| {
                        low <= last.as_bytes() && first.as_bytes() <= high
                    })
            })
        };
        let groups = self.groups(|g| !self.table.all_null(g, "name") && wanted(g));
        self.visit(&groups, |r| {
            if let (Some(kind), Some(name)) = (kind_of(r), r.name) {
                if codes[kind].contains_key(r.code) {
                    names[kind].insert(r.code.to_string(), name.to_string());
                }
            }
            Ok(())
        })?;
        Ok(names)
    }
}

fn kind_of(r: &Found) -> Option<usize> {
    area_kinds()
        .iter()
        .position(|k| k.kind == r.kind && k.country == r.country)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::contract::parse_area;
    use std::fs::File;

    const RELEASE: &str = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../fixtures/parcels/release/2027.01/"
    );

    fn index() -> Index {
        let manifest: serde_json::Value = serde_json::from_str(
            &std::fs::read_to_string(format!("{RELEASE}manifest.json")).unwrap(),
        )
        .unwrap();
        let objects = manifest["objects"].as_array().unwrap();
        let paths = objects
            .iter()
            .enumerate()
            .map(|(i, o)| (o["path"].as_str().unwrap().to_string(), i))
            .collect();
        let file = File::open(format!("{RELEASE}areas.parquet")).unwrap();
        Index {
            table: Table::local("areas.parquet", file).unwrap(),
            objects: paths,
        }
    }

    #[test]
    fn an_area_gives_its_objects_and_counts() {
        let index = index();
        let areas = [
            parse_area("us/county/99001").unwrap(),
            parse_area("gb/lad/E09999001").unwrap(),
            parse_area("us/county/12345").unwrap(),
        ];
        let places = index.places(&areas).unwrap();
        let of = |area: usize| -> Vec<(usize, u64)> {
            places
                .iter()
                .filter(|p| p.area == area)
                .map(|p| (p.object, p.parcels))
                .collect()
        };
        assert_eq!(of(0), [(2, 31), (4, 1)]);
        assert_eq!(of(1), [(1, 6)]);
        assert!(of(2).is_empty());
    }

    #[test]
    fn a_listing_adds_up_each_area_and_matches_names_in_any_case() {
        let index = index();
        let kinds = index.list(None).unwrap();
        let at = |country: &str, kind: &str| {
            area_kinds()
                .iter()
                .position(|k| k.country == country && k.kind == kind)
                .unwrap()
        };
        let state = &kinds[at("us", "state")];
        assert_eq!(state.total, 1);
        assert_eq!(state.listed[0].parcels, 49);
        assert_eq!(state.listed[0].name.as_deref(), Some("Example State"));
        let counties = &kinds[at("us", "county")];
        assert_eq!(counties.listed[0].parcels, 32);

        let found = index.list(Some(&Matching::new("SAMPLE c"))).unwrap();
        assert_eq!(found.iter().map(|k| k.total).sum::<u64>(), 1);
        assert_eq!(found[at("us", "county")].listed[0].code, "99003");
        // An area without a name never matches, even the empty text.
        let all: u64 = kinds.iter().map(|k| k.total).sum();
        let named = index.list(Some(&Matching::new(""))).unwrap();
        assert!(named.iter().map(|k| k.total).sum::<u64>() < all);

        let mut codes = vec![BTreeMap::new(); area_kinds().len()];
        codes[at("us", "county")].insert("99003".to_string(), 1);
        let names = index.names(&codes).unwrap();
        assert_eq!(names[at("us", "county")]["99003"], "Sample County");
        assert!(names[at("us", "state")].is_empty());
        assert!(Matching::new("ÉRABLE").holds(Some("Rang de l'érable")));
    }

    #[test]
    fn a_path_outside_the_manifest_is_an_error() {
        let mut index = index();
        index.objects.retain(|_, i| *i != 4);
        let e = index
            .places(&[parse_area("us/county/99001").unwrap()])
            .unwrap_err();
        assert!(
            e.contains("areas.parquet") && e.contains("does not list"),
            "{e}"
        );
    }
}
