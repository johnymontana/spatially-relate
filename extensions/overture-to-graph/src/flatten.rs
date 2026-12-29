//! Overture's nested columns as flat, storable properties (no I/O).
//!
//! The reader hands nested columns over intact (`names` is an object,
//! `addresses` a list of objects, …). A graph property is a scalar or a
//! list of scalars, so each theme names the handful of nested fields worth
//! a property of their own and lifts them out here. `--raw-props` keeps
//! everything else too, whole, under `raw_<column>`.

use relate_geo::model::{sorted_json, storable};
use serde_json::{Map, Value};
use std::collections::BTreeSet;

/// Columns no theme stores: the partition keys and the feature version.
const BOOKKEEPING: &[&str] = &["theme", "type", "version"];

/// `snake_case` as `camelCase`.
pub fn camel(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    let mut upper = false;
    for c in name.chars() {
        if c == '_' {
            upper = !out.is_empty();
        } else if upper {
            out.extend(c.to_uppercase());
            upper = false;
        } else {
            out.push(c);
        }
    }
    out
}

fn scalar(v: &Value) -> bool {
    matches!(v, Value::String(_) | Value::Number(_) | Value::Bool(_))
}

/// A non-empty string.
fn text(v: Option<&Value>) -> Option<&str> {
    v.and_then(Value::as_str).filter(|s| !s.trim().is_empty())
}

/// The first element of a list.
fn first(v: Option<&Value>) -> Option<&Value> {
    v.and_then(Value::as_array).and_then(|a| a.first())
}

/// The non-empty strings of a list.
fn strings(v: Option<&Value>) -> Vec<Value> {
    v.and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter(|s| text(Some(s)).is_some())
                .cloned()
                .collect()
        })
        .unwrap_or_default()
}

fn put_text(out: &mut Map<String, Value>, name: &str, v: Option<&Value>) {
    if let Some(s) = text(v) {
        out.insert(name.into(), Value::String(s.to_string()));
    }
}

fn put_scalar(out: &mut Map<String, Value>, name: &str, v: Option<&Value>) {
    match v {
        Some(Value::String(_)) => put_text(out, name, v),
        Some(v) if scalar(v) => {
            out.insert(name.into(), v.clone());
        }
        _ => {}
    }
}

fn put_list(out: &mut Map<String, Value>, name: &str, items: Vec<Value>) {
    if !items.is_empty() {
        out.insert(name.into(), Value::Array(items));
    }
}

/// `names.primary`.
pub fn primary_name(props: &Map<String, Value>) -> Option<&str> {
    text(props.get("names").and_then(|n| n.get("primary")))
}

/// The dataset of the first `sources` entry (`OpenStreetMap`, `meta`, …).
fn first_source(props: &Map<String, Value>) -> Option<&Value> {
    first(props.get("sources")).and_then(|s| s.get("dataset"))
}

/// Every plain scalar column under its camelCase name, bookkeeping
/// columns aside. Names already in `out` are left alone.
fn put_scalars(out: &mut Map<String, Value>, props: &Map<String, Value>, skip: &[&str]) {
    for (name, v) in props {
        if BOOKKEEPING.contains(&name.as_str()) || skip.contains(&name.as_str()) || !scalar(v) {
            continue;
        }
        let key = camel(name);
        if !out.contains_key(&key) {
            put_scalar(out, &key, Some(v));
        }
    }
}

/// The columns [`place`] reads (the reader's projection).
pub const PLACE_COLUMNS: &[&str] = &[
    "names",
    "categories",
    "taxonomy",
    "basic_category",
    "addresses",
    "brand",
    "websites",
    "phones",
    "emails",
    "confidence",
    "sources",
    "operating_status",
];

/// A place's properties: `name`, `category`, `categoriesAlternate`,
/// `categoryHierarchy`, `basic_category`, the first address as `address`,
/// `locality`, `region`, `postcode`, `country`, then `brand`, `website`,
/// `phone`, `email`, `confidence`, `source`, `operatingStatus`. Each is
/// written only when the source has it.
///
/// Releases up to mid-2026 carry `categories {primary, alternate}`; later
/// ones `taxonomy {primary, hierarchy, alternates}`. Either fills
/// `category` and `categoriesAlternate`.
pub fn place(props: &Map<String, Value>) -> Map<String, Value> {
    let mut out = Map::new();
    put_text(
        &mut out,
        "name",
        props.get("names").and_then(|n| n.get("primary")),
    );
    let (categories, taxonomy) = (props.get("categories"), props.get("taxonomy"));
    let of = |v: Option<&'_ Value>, field: &str| v.and_then(|c| c.get(field)).cloned();
    let category = of(categories, "primary")
        .filter(|v| text(Some(v)).is_some())
        .or_else(|| of(taxonomy, "primary"));
    put_text(&mut out, "category", category.as_ref());
    let mut alternates = strings(of(categories, "alternate").as_ref());
    if alternates.is_empty() {
        alternates = strings(of(taxonomy, "alternates").as_ref());
    }
    put_list(&mut out, "categoriesAlternate", alternates);
    put_list(
        &mut out,
        "categoryHierarchy",
        strings(of(taxonomy, "hierarchy").as_ref()),
    );
    put_text(&mut out, "basic_category", props.get("basic_category"));
    if let Some(a) = first(props.get("addresses")) {
        put_text(&mut out, "address", a.get("freeform"));
        for field in ["locality", "region", "postcode", "country"] {
            put_text(&mut out, field, a.get(field));
        }
    }
    put_text(
        &mut out,
        "brand",
        props
            .get("brand")
            .and_then(|b| b.get("names"))
            .and_then(|n| n.get("primary")),
    );
    put_text(&mut out, "website", first(props.get("websites")));
    put_text(&mut out, "phone", first(props.get("phones")));
    put_text(&mut out, "email", first(props.get("emails")));
    put_scalar(&mut out, "confidence", props.get("confidence"));
    put_text(&mut out, "source", first_source(props));
    put_text(&mut out, "operatingStatus", props.get("operating_status"));
    out
}

/// The columns [`address`] reads (the reader's projection).
pub const ADDRESS_COLUMNS: &[&str] = &[
    "country",
    "postcode",
    "street",
    "number",
    "unit",
    "address_levels",
    "postal_city",
    "sources",
];

/// An address point's properties: `number`, `street`, `unit`, `postcode`,
/// `postalCity`, `country`, the administrative `levels` from the largest
/// to the smallest as the source orders them, `region` (the first level,
/// when there are at least two), `locality` (the last level), a one-line
/// `address` of number, street and unit, and `source`. Each is written
/// only when the source has it.
///
/// What a level means differs by country: in the United States the two
/// levels are the state and the city. `levels` keeps them all.
pub fn address(props: &Map<String, Value>) -> Map<String, Value> {
    let mut out = Map::new();
    for (name, column) in [
        ("number", "number"),
        ("street", "street"),
        ("unit", "unit"),
        ("postcode", "postcode"),
        ("postalCity", "postal_city"),
        ("country", "country"),
    ] {
        put_text(&mut out, name, props.get(column));
    }
    let levels: Vec<Value> = props
        .get("address_levels")
        .and_then(Value::as_array)
        .map(|levels| {
            levels
                .iter()
                .filter_map(|level| text(level.get("value")))
                .map(|s| Value::String(s.to_string()))
                .collect()
        })
        .unwrap_or_default();
    if levels.len() > 1 {
        put_text(&mut out, "region", levels.first());
    }
    put_text(&mut out, "locality", levels.last());
    put_list(&mut out, "levels", levels);
    let line = ["number", "street", "unit"]
        .iter()
        .filter_map(|name| out.get(*name).and_then(Value::as_str))
        .collect::<Vec<_>>()
        .join(" ");
    if !line.is_empty() {
        out.insert("address".into(), Value::String(line));
    }
    put_text(&mut out, "source", first_source(props));
    out
}

/// A building's properties: `name`, `source`, and every scalar column
/// under its camelCase name (`height`, `numFloors`, `class`, `subtype`,
/// `roofShape`, `isUnderground`, …).
pub fn building(props: &Map<String, Value>) -> Map<String, Value> {
    let mut out = Map::new();
    put_text(
        &mut out,
        "name",
        props.get("names").and_then(|n| n.get("primary")),
    );
    put_text(&mut out, "source", first_source(props));
    put_scalars(&mut out, props, &[]);
    out
}

/// The columns [`division`] reads, and `hierarchies` for the ancestors.
pub const DIVISION_COLUMNS: &[&str] = &[
    "names",
    "subtype",
    "class",
    "country",
    "region",
    "admin_level",
    "parent_division_id",
    "population",
    "wikidata",
    "hierarchies",
    "sources",
];

/// A division's properties from its `type=division` row: `name`,
/// `subtype`, `class`, `country`, `region`, `adminLevel`,
/// `parentDivisionId`, `population`, `wikidata`, `source`. `stub` is
/// cleared: a division read from the data is not a stub (any more).
pub fn division(props: &Map<String, Value>) -> Map<String, Value> {
    let mut out = Map::new();
    put_text(
        &mut out,
        "name",
        props.get("names").and_then(|n| n.get("primary")),
    );
    for field in ["subtype", "class", "country", "region", "wikidata"] {
        put_text(&mut out, field, props.get(field));
    }
    put_scalar(&mut out, "adminLevel", props.get("admin_level"));
    put_text(
        &mut out,
        "parentDivisionId",
        props.get("parent_division_id"),
    );
    put_scalar(&mut out, "population", props.get("population"));
    put_text(&mut out, "source", first_source(props));
    out.insert("stub".into(), Value::Null);
    out
}

/// The columns [`division_area`] reads.
pub const AREA_COLUMNS: &[&str] = &[
    "names",
    "subtype",
    "class",
    "country",
    "region",
    "admin_level",
    "is_land",
    "is_territorial",
    "division_id",
];

/// What a `type=division_area` row gives its division: `name`,
/// `subtype`, `country`, `region`, `adminLevel`, and the area's own
/// `areaId`, `areaClass` (`land` or `maritime`), `isLand`,
/// `isTerritorial`. The area's `class` is not the division's `class`
/// (`city`, `town`, …), so it is stored under its own name.
pub fn division_area(area_id: &str, props: &Map<String, Value>) -> Map<String, Value> {
    let mut out = Map::new();
    put_text(
        &mut out,
        "name",
        props.get("names").and_then(|n| n.get("primary")),
    );
    for field in ["subtype", "country", "region"] {
        put_text(&mut out, field, props.get(field));
    }
    put_scalar(&mut out, "adminLevel", props.get("admin_level"));
    out.insert("areaId".into(), Value::String(area_id.to_string()));
    put_text(&mut out, "areaClass", props.get("class"));
    put_scalar(&mut out, "isLand", props.get("is_land"));
    put_scalar(&mut out, "isTerritorial", props.get("is_territorial"));
    out.insert("stub".into(), Value::Null);
    out
}

/// `--raw-props`: add what the flattening left behind to `out`. A nested
/// column (or a list) is kept whole as `raw_<column>` — a JSON string, or
/// a list when it is a list of plain values — and a scalar column nothing
/// has claimed is kept under its camelCase name. `json_props` collects
/// the names stored as JSON strings.
pub fn add_raw(
    out: &mut Map<String, Value>,
    props: Map<String, Value>,
    json_props: &mut BTreeSet<String>,
) {
    for (name, v) in props {
        if v.is_null() {
            continue;
        }
        if scalar(&v) {
            let key = camel(&name);
            if !out.contains_key(&key) && !out.contains_key(&name) {
                out.insert(key, v);
            }
            continue;
        }
        let key = format!("raw_{name}");
        if storable(&v) {
            out.insert(key, v);
        } else {
            json_props.insert(key.clone());
            out.insert(key, Value::String(sorted_json(v)));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn obj(v: Value) -> Map<String, Value> {
        v.as_object().unwrap().clone()
    }

    #[test]
    fn snake_case_becomes_camel_case() {
        assert_eq!(camel("num_floors"), "numFloors");
        assert_eq!(camel("roof_shape"), "roofShape");
        assert_eq!(camel("is_underground"), "isUnderground");
        assert_eq!(camel("height"), "height");
        assert_eq!(camel("num_floors_underground"), "numFloorsUnderground");
    }

    /// F-11: a place keeps its name, category, address, brand and
    /// contact details (the 2026-11 `taxonomy` shape).
    #[test]
    fn a_place_is_flattened_from_the_taxonomy_shape() {
        let p = place(&obj(json!({
            "names": {"primary": "Vista Spring Cafe", "common": {"es": "Café Vista"}},
            "taxonomy": {"primary": "italian_restaurant",
                         "hierarchy": ["food_and_drink", "restaurant", "italian_restaurant"],
                         "alternates": ["pizza_restaurant"]},
            "basic_category": "restaurant",
            "addresses": [{"freeform": "2440 SW Vista Ave", "locality": "Portland",
                           "postcode": "97201", "region": "US-OR", "country": "US"},
                          {"freeform": "elsewhere"}],
            "brand": {"names": {"primary": "Vista"}},
            "websites": ["http://vistaspringpdx.com/", "http://other.example/"],
            "phones": ["+15032222811"],
            "emails": ["hello@example.com"],
            "confidence": 0.99,
            "sources": [{"dataset": "meta", "record_id": "1"}, {"dataset": "Overture"}],
            "operating_status": "open",
        })));
        assert_eq!(
            Value::Object(p),
            json!({
                "name": "Vista Spring Cafe",
                "category": "italian_restaurant",
                "categoriesAlternate": ["pizza_restaurant"],
                "categoryHierarchy": ["food_and_drink", "restaurant", "italian_restaurant"],
                "basic_category": "restaurant",
                "address": "2440 SW Vista Ave",
                "locality": "Portland",
                "region": "US-OR",
                "postcode": "97201",
                "country": "US",
                "brand": "Vista",
                "website": "http://vistaspringpdx.com/",
                "phone": "+15032222811",
                "email": "hello@example.com",
                "confidence": 0.99,
                "source": "meta",
                "operatingStatus": "open",
            })
        );
    }

    #[test]
    fn a_place_is_flattened_from_the_categories_shape() {
        let p = place(&obj(json!({
            "names": {"primary": "Bank"},
            "categories": {"primary": "bank", "alternate": ["atm", "financial_service"]},
        })));
        assert_eq!(p["category"], "bank");
        assert_eq!(
            p["categoriesAlternate"],
            json!(["atm", "financial_service"])
        );
        assert!(!p.contains_key("categoryHierarchy"));
    }

    /// Absent, null and empty values write nothing (never an empty
    /// string or an empty list).
    #[test]
    fn missing_values_write_no_property() {
        let p = place(&obj(json!({
            "names": {"primary": null},
            "taxonomy": {"primary": "cafe", "alternates": null},
            "addresses": [],
            "brand": {"names": {"primary": null}},
            "websites": [],
            "phones": null,
            "confidence": null,
            "sources": [{"dataset": ""}],
        })));
        assert_eq!(Value::Object(p), json!({"category": "cafe"}));
        assert!(place(&Map::new()).is_empty());
    }

    #[test]
    fn a_building_keeps_its_scalars_in_camel_case() {
        let b = building(&obj(json!({
            "names": {"primary": "Big Pink"},
            "sources": [{"dataset": "OpenStreetMap"}],
            "height": 166.4,
            "num_floors": 42,
            "class": "office",
            "subtype": "commercial",
            "roof_shape": "flat",
            "is_underground": false,
            "has_parts": true,
            "version": 3,
            "theme": "buildings",
            "type": "building",
        })));
        assert_eq!(
            Value::Object(b),
            json!({
                "name": "Big Pink",
                "source": "OpenStreetMap",
                "height": 166.4,
                "numFloors": 42,
                "class": "office",
                "subtype": "commercial",
                "roofShape": "flat",
                "isUnderground": false,
                "hasParts": true,
            })
        );
    }

    #[test]
    fn a_division_and_its_area_share_a_node() {
        let d = division(&obj(json!({
            "names": {"primary": "Portland"},
            "subtype": "locality",
            "class": "city",
            "country": "US",
            "region": "US-OR",
            "admin_level": null,
            "parent_division_id": "county-1",
            "population": 652503,
            "wikidata": "Q6106",
            "hierarchies": [[{"division_id": "us", "subtype": "country", "name": "United States"}]],
            "sources": [{"dataset": "OpenStreetMap"}],
        })));
        assert_eq!(
            Value::Object(d),
            json!({
                "name": "Portland", "subtype": "locality", "class": "city", "country": "US",
                "region": "US-OR", "parentDivisionId": "county-1", "population": 652503,
                "wikidata": "Q6106", "source": "OpenStreetMap", "stub": null,
            })
        );
        let a = division_area(
            "area-9",
            &obj(json!({
                "names": {"primary": "Portland"},
                "subtype": "locality",
                "class": "land",
                "country": "US",
                "region": "US-OR",
                "admin_level": 3,
                "is_land": true,
                "is_territorial": true,
                "division_id": "city-1",
            })),
        );
        assert_eq!(
            Value::Object(a),
            json!({
                "name": "Portland", "subtype": "locality", "country": "US", "region": "US-OR",
                "adminLevel": 3, "areaId": "area-9", "areaClass": "land", "isLand": true,
                "isTerritorial": true, "stub": null,
            })
        );
    }

    #[test]
    fn raw_props_keep_everything_else_whole() {
        let props = obj(json!({
            "names": {"primary": "Cafe", "common": {"es": "Café"}},
            "brand": {"names": {"primary": "Vista"}},
            "websites": ["http://a.example/", "http://b.example/"],
            "socials": [],
            "confidence": 0.5,
            "version": 12,
            "operating_status": "open",
            "emails": null,
        }));
        let mut out = place(&props);
        let mut json_props = BTreeSet::new();
        add_raw(&mut out, props, &mut json_props);
        // The flattened values are untouched.
        assert_eq!(out["name"], "Cafe");
        assert_eq!(out["brand"], "Vista");
        assert_eq!(out["operatingStatus"], "open");
        assert!(!out.contains_key("operating_status"));
        // Nested columns ride whole, as JSON strings.
        assert_eq!(
            out["raw_names"],
            r#"{"common":{"es":"Café"},"primary":"Cafe"}"#
        );
        let names: Value = serde_json::from_str(out["raw_names"].as_str().unwrap()).unwrap();
        assert_eq!(names["common"]["es"], "Café");
        assert!(out["raw_brand"].is_string());
        // A list of plain values stays a list.
        assert_eq!(
            out["raw_websites"],
            json!(["http://a.example/", "http://b.example/"])
        );
        assert_eq!(out["raw_socials"], json!([]));
        // A scalar nothing claimed keeps its (camelCase) name.
        assert_eq!(out["version"], 12);
        assert!(!out.contains_key("raw_emails"));
        assert_eq!(
            json_props.into_iter().collect::<Vec<_>>(),
            ["raw_brand", "raw_names"]
        );
    }
}
