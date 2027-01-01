//! The parcel contract as the importer reads it (`parcels/schema/parcel.md`):
//! the schema version, the columns and the properties they become, the
//! area kinds, and the owner key. No I/O.
//!
//! The area kinds are the contract's own `areas.json`, embedded at build
//! time. The other columns are the table below; a test reads
//! `columns.json` and fails when the two disagree.

use relate_geo_io::ColumnType;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::sync::OnceLock;

/// The major version of `parcels:schema` this importer reads. Any minor
/// version of it is readable: a minor version only adds.
pub const MAJOR: u64 = 0;

/// The major version of a release's JSON files (`parcels/schema/release.md`)
/// that this importer reads.
const RELEASE_MAJOR: u64 = 0;

/// The form of a release id. `release.schema.json` and `columns.json` have
/// the same pattern.
pub const RELEASE_ID: &str = r"^[0-9]{4}\.(0[1-9]|1[0-2])(\.([1-8]|9[1-9]?))?$";

/// A property of the parcel that a release gives and no column holds.
pub const RELEASE_PROPERTY: &str = "releaseId";

pub fn is_release_id(text: &str) -> bool {
    matches(RELEASE_ID, text)
}

/// A column's type in the contract.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Type {
    Str,
    Int,
    Float,
    Bool,
    Date,
    Binary,
    Bbox,
}

impl Type {
    /// What the reader calls a column of this type; `None` when it has no
    /// property form.
    pub fn read_as(self) -> Option<ColumnType> {
        match self {
            // A date is read as ISO text.
            Self::Str | Self::Date => Some(ColumnType::String),
            Self::Int => Some(ColumnType::Int),
            Self::Float => Some(ColumnType::Float),
            Self::Bool => Some(ColumnType::Bool),
            Self::Bbox => Some(ColumnType::Nested),
            Self::Binary => None,
        }
    }
}

/// One column of the normalised file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Column {
    pub name: &'static str,
    pub ty: Type,
    /// Every row has a value, and every file has the column.
    pub required: bool,
    /// The name `--field` selects it by.
    pub group: &'static str,
    /// The property of the parcel node, when it becomes one.
    pub property: Option<&'static str>,
}

const fn column(
    name: &'static str,
    ty: Type,
    required: bool,
    group: &'static str,
    property: &'static str,
) -> Column {
    Column {
        name,
        ty,
        required,
        group,
        property: if property.is_empty() {
            None
        } else {
            Some(property)
        },
    }
}

/// Every column but the area codes, in file order.
#[rustfmt::skip]
const COLUMNS: &[Column] = &[
    column("id", Type::Str, true, "identity", ""),
    column("key", Type::Str, true, "identity", "key"),
    column("parcel_id", Type::Str, true, "identity", "parcelId"),
    column("country", Type::Str, true, "identity", "country"),
    column("region", Type::Str, true, "identity", "region"),
    column("jurisdiction", Type::Str, true, "identity", "jurisdiction"),
    column("source_id", Type::Str, true, "identity", "source"),
    column("roll_year", Type::Int, false, "identity", "rollYear"),
    column("retrieved", Type::Date, true, "identity", "retrieved"),
    column("geometry", Type::Binary, true, "geometry", ""),
    column("bbox", Type::Bbox, true, "geometry", ""),
    column("address", Type::Str, false, "address", "address"),
    column("number", Type::Str, false, "address", "number"),
    column("street", Type::Str, false, "address", "street"),
    column("unit", Type::Str, false, "address", "unit"),
    column("locality", Type::Str, false, "address", "locality"),
    column("postcode", Type::Str, false, "address", "postcode"),
    column("use_code", Type::Str, false, "use", "useCode"),
    column("use_desc", Type::Str, false, "use", "useDesc"),
    column("use_class", Type::Str, false, "use", "useClass"),
    column("land_value", Type::Float, false, "value", "landValue"),
    column("improvement_value", Type::Float, false, "value", "improvementValue"),
    column("total_value", Type::Float, false, "value", "totalValue"),
    column("value_kind", Type::Str, false, "value", "valueKind"),
    column("value_year", Type::Int, false, "value", "valueYear"),
    column("market_value", Type::Float, false, "value", "marketValue"),
    column("currency", Type::Str, false, "value", "currency"),
    column("tax_amount", Type::Float, false, "tax", "taxAmount"),
    column("tax_year", Type::Int, false, "tax", "taxYear"),
    column("year_built", Type::Int, false, "improvements", "yearBuilt"),
    column("building_area_m2", Type::Float, false, "improvements", "buildingAreaM2"),
    column("building_count", Type::Int, false, "improvements", "buildingCount"),
    column("units", Type::Int, false, "improvements", "units"),
    column("bedrooms", Type::Int, false, "improvements", "bedrooms"),
    column("lot_area_m2", Type::Float, false, "lot", "lotAreaM2"),
    column("last_sale_date", Type::Date, false, "sale", "lastSaleDate"),
    column("last_sale_year", Type::Int, false, "sale", "lastSaleYear"),
    column("last_sale_month", Type::Int, false, "sale", "lastSaleMonth"),
    column("last_sale_price", Type::Float, false, "sale", "lastSalePrice"),
    column("owner_kind", Type::Str, false, "owner", "ownerKind"),
    column("owner_name", Type::Str, false, "owner", ""),
    column("owner_name_2", Type::Str, false, "owner", ""),
    column("owner_mailing", Type::Str, false, "owner", ""),
    column("stack_id", Type::Str, false, "stack", "stackId"),
    column("stack_size", Type::Int, true, "stack", "stackSize"),
    column("stack_lead", Type::Bool, true, "stack", "stackLead"),
    column("raw", Type::Str, false, "raw", ""),
];

/// The columns that become a property only on request, with the flag.
pub const ON_REQUEST: &[(&str, &str)] = &[("retrieved", "--provenance"), ("raw", "--raw-props")];

/// One area kind of `areas.json`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct AreaKind {
    pub country: String,
    pub kind: String,
    pub column: String,
    pub property: String,
    pub pattern: String,
    pub example: String,
}

/// The area kinds, in the contract's order.
pub fn area_kinds() -> &'static [AreaKind] {
    #[derive(Deserialize)]
    struct File {
        areas: Vec<AreaKind>,
    }
    static KINDS: OnceLock<Vec<AreaKind>> = OnceLock::new();
    KINDS.get_or_init(|| {
        serde_json::from_str::<File>(include_str!("../../../parcels/schema/areas.json"))
            .expect("parcels/schema/areas.json is well formed")
            .areas
    })
}

/// Every column of the contract.
pub fn columns() -> &'static [Column] {
    static ALL: OnceLock<Vec<Column>> = OnceLock::new();
    ALL.get_or_init(|| {
        // The codes come before `raw`, the last column.
        let (raw, rest) = COLUMNS.split_last().expect("the table is not empty");
        rest.iter()
            .copied()
            .chain(area_kinds().iter().map(|a| Column {
                name: &a.column,
                ty: Type::Str,
                required: false,
                group: "area",
                property: Some(&a.property),
            }))
            .chain([*raw])
            .collect()
    })
}

/// The groups `--field` takes.
pub fn field_groups() -> Vec<&'static str> {
    let mut groups = Vec::new();
    for c in columns() {
        if !matches!(c.group, "identity" | "geometry" | "raw") && !groups.contains(&c.group) {
            groups.push(c.group);
        }
    }
    groups
}

/// A selected area: a kind and one of its codes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Area {
    pub kind: &'static AreaKind,
    pub code: String,
}

/// Read an `--area <country>/<kind>/<code>` value.
pub fn parse_area(selector: &str) -> Result<Area, String> {
    let parts: Vec<&str> = selector.split('/').collect();
    let [country, name, code] = parts[..] else {
        return Err(format!(
            "--area takes <country>/<kind>/<code>, such as us/county/55025, got '{selector}'"
        ));
    };
    let Some(kind) = area_kinds()
        .iter()
        .find(|a| a.country == country && a.kind == name)
    else {
        let of = |c: &str| {
            area_kinds()
                .iter()
                .filter(|a| a.country == c)
                .map(|a| format!("{c}/{}", a.kind))
                .collect::<Vec<_>>()
        };
        let mut known = of(country);
        if known.is_empty() {
            known = ["us", "ca", "gb"].into_iter().flat_map(of).collect();
        }
        let hint = if name == "zip" {
            ". A ZIP code is not an area; the nearest thing is us/zcta"
        } else {
            ""
        };
        return Err(format!(
            "--area '{selector}': no area kind {country}/{name} (choose {}){hint}",
            known.join(", ")
        ));
    };
    if !matches(&kind.pattern, code) {
        return Err(format!(
            "--area '{selector}': '{code}' is not a {country}/{name} code, which looks like \
             {country}/{name}/{}",
            kind.example
        ));
    }
    Ok(Area {
        kind,
        code: code.to_string(),
    })
}

/// The two numbers of a `<major>.<minor>` version.
fn version_numbers(text: &str) -> Option<(u64, u64)> {
    let number = |s: &str| -> Option<u64> {
        (!s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()))
            .then(|| s.parse().ok())
            .flatten()
    };
    let (major, minor) = text.split_once('.')?;
    Some((number(major)?, number(minor)?))
}

/// Check the `version` of a release's `latest.json` or `manifest.json`.
pub fn check_layout(version: Option<&str>) -> Result<(), String> {
    match version.map(|v| (v, version_numbers(v))) {
        Some((_, Some((RELEASE_MAJOR, _)))) => Ok(()),
        Some((text, _)) => Err(format!(
            "its release layout is version {text}, and this parcel-to-graph reads version \
             {RELEASE_MAJOR}.x only: it needs a newer parcel-to-graph"
        )),
        None => Err(
            "it has no version, so this parcel-to-graph cannot tell how to read it. Check the \
             address, or use a newer parcel-to-graph"
                .into(),
        ),
    }
}

/// Check a file's `parcels:schema` value.
pub fn check_version(version: Option<&str>) -> Result<String, String> {
    let Some(text) = version else {
        return Err(
            "it has no 'parcels:schema' metadata, so it is not a normalised parcel file \
             (geo-import reads other GeoParquet files)"
                .into(),
        );
    };
    match version_numbers(text) {
        Some((MAJOR, _)) => Ok(text.to_string()),
        Some((major, _)) => Err(format!(
            "its parcel schema is version {text}, and this parcel-to-graph reads version \
             {MAJOR}.x only: major version {major} needs another release of the extension"
        )),
        None => Err(format!(
            "its 'parcels:schema' metadata is '{text}', not a <major>.<minor> version"
        )),
    }
}

/// The form of an owner's name that its key hashes: upper case, no full
/// stops or apostrophes, and one space for each run of other ASCII
/// characters that are not letters or digits.
pub fn normalise_owner_name(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    for c in name.to_uppercase().chars() {
        match c {
            '.' | '\'' => {}
            c if c.is_ascii() && !c.is_ascii_alphanumeric() => {
                if !out.ends_with(' ') {
                    out.push(' ');
                }
            }
            c => out.push(c),
        }
    }
    out.trim_matches(' ').to_string()
}

/// The key of an owner within one jurisdiction; `None` when nothing is
/// left of the name.
pub fn owner_key(jurisdiction: &str, name: &str) -> Option<String> {
    let name = normalise_owner_name(name);
    if name.is_empty() {
        return None;
    }
    let digest = Sha256::digest(name.as_bytes());
    let hash: String = digest.iter().take(8).map(|b| format!("{b:02x}")).collect();
    Some(format!("owner/{jurisdiction}/{hash}"))
}

// ---- the code patterns --------------------------------------------------

/// One step of a pattern.
enum Node {
    /// A character class as inclusive ranges.
    Class(Vec<(char, char)>),
    /// Alternatives, each a sequence.
    Group(Vec<Vec<Node>>),
    /// A step taken between `min` and `max` times.
    Repeat(Box<Node>, usize, usize),
}

/// Whether the whole of `text` matches an `areas.json` pattern. The
/// patterns use a small part of the regular expression language (classes,
/// `\d`, groups of alternatives, `?`, `{n}` and `{m,n}`), which is all
/// this reads: a pattern with anything else matches nothing, and the
/// tests hold every pattern to its own example.
fn matches(pattern: &str, text: &str) -> bool {
    let Some(body) = pattern.strip_prefix('^').and_then(|p| p.strip_suffix('$')) else {
        return false;
    };
    let pattern: Vec<char> = body.chars().collect();
    let mut at = 0;
    let Some(choices) = parse_choices(&pattern, &mut at) else {
        return false;
    };
    let text: Vec<char> = text.chars().collect();
    at == pattern.len()
        && choices
            .iter()
            .flat_map(|seq| ends(seq, &text, 0))
            .any(|end| end == text.len())
}

fn parse_choices(p: &[char], at: &mut usize) -> Option<Vec<Vec<Node>>> {
    let mut choices = vec![Vec::new()];
    while *at < p.len() && p[*at] != ')' {
        if p[*at] == '|' {
            *at += 1;
            choices.push(Vec::new());
            continue;
        }
        let node = parse_step(p, at)?;
        choices.last_mut()?.push(node);
    }
    Some(choices)
}

fn parse_step(p: &[char], at: &mut usize) -> Option<Node> {
    let c = *p.get(*at)?;
    *at += 1;
    let node = match c {
        '\\' => {
            let escaped = *p.get(*at)?;
            *at += 1;
            match escaped {
                'd' => Node::Class(vec![('0', '9')]),
                c if !c.is_alphanumeric() => Node::Class(vec![(c, c)]),
                _ => return None,
            }
        }
        '[' => {
            let mut ranges = Vec::new();
            loop {
                let from = *p.get(*at)?;
                *at += 1;
                if from == ']' {
                    break;
                }
                if p.get(*at) == Some(&'-') && p.get(*at + 1).is_some_and(|c| *c != ']') {
                    ranges.push((from, p[*at + 1]));
                    *at += 2;
                } else {
                    ranges.push((from, from));
                }
            }
            Node::Class(ranges)
        }
        '(' => {
            let choices = parse_choices(p, at)?;
            if p.get(*at) != Some(&')') {
                return None;
            }
            *at += 1;
            Node::Group(choices)
        }
        c if c.is_alphanumeric() => Node::Class(vec![(c, c)]),
        _ => return None,
    };
    let (min, max) = match p.get(*at) {
        Some('?') => {
            *at += 1;
            (0, 1)
        }
        Some('{') => {
            let close = p[*at..].iter().position(|c| *c == '}')? + *at;
            let bounds: String = p[*at + 1..close].iter().collect();
            *at = close + 1;
            let (min, max) = bounds.split_once(',').unwrap_or((&bounds, &bounds));
            (min.parse().ok()?, max.parse().ok()?)
        }
        _ => return Some(node),
    };
    Some(Node::Repeat(Box::new(node), min, max))
}

/// Every position a sequence can end at, from `start`.
fn ends(seq: &[Node], text: &[char], start: usize) -> Vec<usize> {
    seq.iter().fold(vec![start], |starts, node| {
        starts.iter().flat_map(|s| step(node, text, *s)).collect()
    })
}

fn step(node: &Node, text: &[char], start: usize) -> Vec<usize> {
    match node {
        Node::Class(ranges) => text
            .get(start)
            .filter(|c| ranges.iter().any(|(a, b)| a <= c && *c <= b))
            .map(|_| start + 1)
            .into_iter()
            .collect(),
        Node::Group(choices) => choices.iter().flat_map(|c| ends(c, text, start)).collect(),
        Node::Repeat(inner, min, max) => {
            let mut reached = vec![start];
            let mut out = if *min == 0 { vec![start] } else { Vec::new() };
            for n in 1..=*max {
                reached = reached.iter().flat_map(|s| step(inner, text, *s)).collect();
                if n >= *min {
                    out.extend(&reached);
                }
            }
            out
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    fn contract(name: &str) -> Value {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../parcels/schema/");
        serde_json::from_str(&std::fs::read_to_string(format!("{path}{name}")).unwrap()).unwrap()
    }

    /// The contract test: `columns.json` is the source of truth, and the
    /// importer's table names the same columns, in the same order, with
    /// the same type, group, property and option.
    #[test]
    fn the_columns_are_those_of_the_contract() {
        let json = contract("columns.json");
        let theirs = json["columns"].as_array().unwrap();
        let ours = columns();
        assert_eq!(
            ours.iter().map(|c| c.name).collect::<Vec<_>>(),
            theirs
                .iter()
                .map(|c| c["name"].as_str().unwrap())
                .collect::<Vec<_>>()
        );
        for (ours, theirs) in ours.iter().zip(theirs) {
            let name = ours.name;
            let ty = match theirs["type"].as_str().unwrap() {
                "string" => Type::Str,
                "int32" | "int64" => Type::Int,
                "float64" => Type::Float,
                "bool" => Type::Bool,
                "date" => Type::Date,
                "binary" => Type::Binary,
                "bbox" => Type::Bbox,
                other => panic!("{name}: a type this importer does not know: {other}"),
            };
            assert_eq!(ours.ty, ty, "{name}");
            assert_eq!(ours.required, theirs["required"], "{name}");
            assert_eq!(ours.group, theirs["group"], "{name}");
            assert_eq!(ours.property, theirs["property"].as_str(), "{name}");
            let option = ON_REQUEST.iter().find(|(c, _)| *c == name).map(|o| o.1);
            assert_eq!(option, theirs["option"].as_str(), "{name}");
        }
        let version = json["version"].as_str().unwrap();
        assert!(check_version(Some(version)).is_ok(), "{version}");
    }

    #[test]
    fn every_area_kind_accepts_its_own_example() {
        assert_eq!(area_kinds().len(), 22);
        for a in area_kinds() {
            let selector = format!("{}/{}/{}", a.country, a.kind, a.example);
            let area = parse_area(&selector).unwrap();
            assert_eq!((area.kind, area.code.as_str()), (a, a.example.as_str()));
            for wrong in [format!("{selector}0000"), format!("{selector} "), {
                let mut s = selector.clone();
                s.pop();
                s + "!"
            }] {
                assert!(parse_area(&wrong).is_err(), "{wrong}");
            }
        }
    }

    #[test]
    fn patterns_match_whole_codes() {
        for (selector, good) in [
            ("gb/postcode_district/M1", true),
            ("gb/postcode_district/EC1A", true),
            ("gb/postcode_district/ZZ99", true),
            ("gb/postcode_district/ec1a", false),
            ("gb/lad/E06000001", true),
            ("gb/lad/E05000001", false),
            ("gb/country/E92000001", true),
            ("gb/country/E92000002", false),
            ("ca/ct/3200001.00", true),
            ("ca/ct/3200001x00", false),
            ("ca/fsa/D1A", false),
            ("us/county/5502", false),
        ] {
            assert_eq!(parse_area(selector).is_ok(), good, "{selector}");
        }
        // What this matcher does not read matches nothing.
        assert!(!matches("^a*$", "a") && !matches("a", "a") && !matches("^(a$", "a"));
    }

    #[test]
    fn a_wrong_area_says_what_is_right() {
        let e = parse_area("us/zip/53703").unwrap_err();
        assert!(e.contains("us/zcta") && !e.contains("ca/"), "{e}");
        let e = parse_area("ca/county/55025").unwrap_err();
        assert!(e.contains("ca/csd"), "{e}");
        let e = parse_area("fr/commune/75056").unwrap_err();
        assert!(e.contains("us/county") && e.contains("gb/lad"), "{e}");
        assert!(parse_area("55025").is_err() && parse_area("us/county/1/2").is_err());
    }

    #[test]
    fn release_ids_and_their_property_are_the_contract_s() {
        let schema = |file: &str| -> serde_json::Value {
            let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../parcels/schema/");
            serde_json::from_str(&std::fs::read_to_string(format!("{dir}{file}")).unwrap()).unwrap()
        };
        let columns = schema("columns.json");
        let given = columns["manifest_properties"].as_array().unwrap();
        assert_eq!(
            given.len(),
            1,
            "another manifest property needs an importer"
        );
        assert_eq!(given[0]["property"], RELEASE_PROPERTY);
        assert_eq!(given[0]["from"], "release");
        assert_eq!(given[0]["option"], "--provenance");
        assert_eq!(given[0]["pattern"], RELEASE_ID);
        assert!(is_release_id(given[0]["example"].as_str().unwrap()));
        let release = schema("release.schema.json").to_string();
        assert!(release.contains(&serde_json::json!(RELEASE_ID).to_string()));
        for good in ["2027.01", "2027.12", "2027.01.1", "2027.01.9", "2027.01.91"] {
            assert!(is_release_id(good), "{good}");
        }
        for bad in [
            "latest",
            "2027.1",
            "2027.00",
            "2027.13",
            "2027.01.0",
            "2027.01.10",
            "2027.01.",
        ] {
            assert!(!is_release_id(bad), "{bad}");
        }
    }

    #[test]
    fn versions() {
        assert!(check_layout(Some("0.1")).is_ok() && check_layout(Some("0.9")).is_ok());
        for bad in [Some("1.0"), Some("x"), None] {
            let e = check_layout(bad).unwrap_err();
            assert!(e.contains("newer parcel-to-graph"), "{e}");
        }
        assert!(check_version(Some("0.1")).is_ok());
        assert!(check_version(Some("0.27")).is_ok());
        let e = check_version(Some("1.0")).unwrap_err();
        assert!(e.contains("version 1.0") && e.contains("0.x"), "{e}");
        assert!(check_version(None).unwrap_err().contains("parcels:schema"));
        for odd in ["", "0", "0.", "x.1", "0.1.2", "+0.1"] {
            assert!(check_version(Some(odd)).is_err(), "{odd}");
        }
    }

    /// The table of parcel.md, "Owner key".
    #[test]
    fn owner_keys_are_the_contract_s() {
        for (name, normal, key) in [
            (
                "Alder Row Holdings LLC",
                "ALDER ROW HOLDINGS LLC",
                "ef97b6c2d676dc1c",
            ),
            (
                "ALDER ROW HOLDINGS, L.L.C.",
                "ALDER ROW HOLDINGS LLC",
                "ef97b6c2d676dc1c",
            ),
            (
                "  O'Example & Sons  Ltd.",
                "OEXAMPLE SONS LTD",
                "08ffd0a5787b40ae",
            ),
            (
                "Ferme de l'Érable Inc",
                "FERME DE LÉRABLE INC",
                "70e4f5d8e25c7f41",
            ),
            (
                "Strasse/Straße Sample",
                "STRASSE STRASSE SAMPLE",
                "664cd966e66cd827",
            ),
        ] {
            assert_eq!(normalise_owner_name(name), normal);
            assert_eq!(
                owner_key("99001", name).unwrap(),
                format!("owner/99001/{key}")
            );
        }
        assert_eq!(owner_key("99001", " .,' "), None);
    }
}
