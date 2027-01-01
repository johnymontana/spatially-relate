//! What one parcel becomes: its node row, and the owner, assessment and
//! sale rows that the options add (no session).

use crate::contract::{self, owner_key, Column};
use crate::source::on_request;
use geo::Geometry;
use relate_geo::wkt_io::vertex_count;
use relate_geo::{Feature, StoredGeometry};
use relate_geo_child::ident;
use serde_json::{json, Map, Value};
use std::collections::BTreeSet;

/// A row this large would not fit one write call with its statement.
const MAX_ROW_BYTES: u64 = 7 * 1024 * 1024;

/// The label a run writes unless `--label` says otherwise.
pub const DEFAULT_LABEL: &str = "Parcel";

/// The properties and records a run writes.
#[derive(Debug, Clone)]
pub struct Shape {
    /// The columns that become properties, in the contract's order.
    pub columns: Vec<&'static Column>,
    pub owners: bool,
    pub history: bool,
    pub sales: bool,
    pub simplify_m: f64,
    pub max_vertices: usize,
    /// With `--provenance`, the id of the release that is read. Null when
    /// the input is not a release, which removes a stored id.
    pub release: Option<Value>,
}

/// Columns every parcel needs, whatever the run selects.
const ALWAYS: &[&str] = &["key", "country", "jurisdiction", "source_id"];
const OWNER_COLUMNS: &[&str] = &["owner_name", "owner_name_2", "owner_kind", "owner_mailing"];
/// What an assessment holds besides its year.
const ASSESSED: &[&str] = &[
    "land_value",
    "improvement_value",
    "total_value",
    "value_kind",
    "value_year",
    "market_value",
    "currency",
    "tax_amount",
    "tax_year",
];
/// The money columns of an assessment, which exists when one has a value.
const AMOUNTS: &[&str] = &[
    "land_value",
    "improvement_value",
    "total_value",
    "market_value",
    "tax_amount",
];
const SALE_PRICE: &str = "last_sale_price";
const SALE_COLUMNS: &[(&str, &str)] = &[
    ("last_sale_date", "date"),
    ("last_sale_year", "year"),
    ("last_sale_month", "month"),
    (SALE_PRICE, "price"),
    ("currency", "currency"),
];

/// Choose the property columns: the identity always, and the named
/// groups or columns (every group when none is named). Money brings its
/// currency.
pub fn choose(
    fields: &[String],
    provenance: bool,
    raw: bool,
) -> Result<Vec<&'static Column>, String> {
    let groups = contract::field_groups();
    let mut wanted = BTreeSet::new();
    for field in fields {
        let field = field.trim();
        if groups.contains(&field) {
            wanted.extend(
                contract::columns()
                    .iter()
                    .filter(|c| c.group == field)
                    .map(|c| c.name),
            );
            continue;
        }
        let Some(c) = contract::columns().iter().find(|c| c.name == field) else {
            return Err(format!(
                "--field '{field}' is neither a property group ({}) nor a column of the parcel \
                 schema",
                groups.join(", ")
            ));
        };
        if let Some(flag) = on_request(c.name) {
            return Err(format!("--field '{field}': {flag} writes this column"));
        }
        if matches!(c.group, "identity" | "geometry") {
            return Err(format!(
                "--field '{field}': the identity and the geometry are always written"
            ));
        }
        if c.property.is_none() {
            return Err(format!(
                "--field '{field}': this column is not a parcel property; --owners writes it"
            ));
        }
        wanted.insert(c.name);
    }
    // An amount without its currency says nothing.
    if wanted
        .iter()
        .any(|c| AMOUNTS.contains(c) || *c == SALE_PRICE)
    {
        wanted.insert("currency");
    }
    Ok(contract::columns()
        .iter()
        .filter(|c| match on_request(c.name) {
            Some("--provenance") => provenance,
            Some(_) => raw,
            None => {
                c.property.is_some()
                    && (c.group == "identity" || fields.is_empty() || wanted.contains(c.name))
            }
        })
        .collect())
}

/// Whether an area column belongs to another country than `country`.
fn elsewhere(c: &Column, country: &str) -> bool {
    c.group == "area"
        && contract::area_kinds()
            .iter()
            .any(|a| a.column == c.name && a.country != country)
}

fn text<'a>(f: &'a Feature, column: &str) -> Option<&'a str> {
    f.props.get(column).and_then(Value::as_str)
}

fn value(f: &Feature, column: &str) -> Value {
    f.props.get(column).cloned().unwrap_or(Value::Null)
}

impl Shape {
    /// The columns the run reads from each file.
    pub fn read(&self) -> Vec<&'static str> {
        let mut names = ALWAYS.to_vec();
        names.extend(self.columns.iter().map(|c| c.name));
        names.extend(self.record_columns());
        names
    }

    /// The columns the owner, assessment and sale records come from.
    fn record_columns(&self) -> Vec<&'static str> {
        let mut names = Vec::new();
        if self.owners {
            names.extend(OWNER_COLUMNS);
        }
        if self.history {
            names.push("roll_year");
            names.extend(ASSESSED);
        }
        if self.sales {
            names.extend(SALE_COLUMNS.iter().map(|(c, _)| c));
        }
        names
    }

    /// The parcel's node row, or why it cannot be stored.
    pub fn parcel(&self, f: &Feature) -> Result<Value, String> {
        let Some(key) = text(f, "key").filter(|k| !k.is_empty()) else {
            return Err(format!("parcel '{}' has no key", f.key));
        };
        let named = |e: String| format!("parcel '{key}': {e}");
        if !matches!(
            f.geometry,
            Geometry::Polygon(_) | Geometry::MultiPolygon(_) | Geometry::Point(_)
        ) {
            return Err(named(
                "its geometry is neither a polygon nor a point".to_string(),
            ));
        }
        let simplified;
        let geometry = if self.simplify_m > 0.0 {
            simplified = relate_geo::simplify::simplify_m(&f.geometry, self.simplify_m);
            &simplified
        } else {
            &f.geometry
        };
        // A boundary is not thinned unasked: over the cap, the parcel is
        // left out and named.
        let vertices = vertex_count(geometry);
        if self.max_vertices != 0 && vertices > self.max_vertices {
            return Err(named(format!(
                "its geometry has {vertices} vertices, over --max-vertices {} (raise it, or \
                 thin the boundary with --simplify-m)",
                self.max_vertices
            )));
        }
        let stored = StoredGeometry::encode(geometry).map_err(|e| named(e.to_string()))?;
        let country = text(f, "country").unwrap_or_default();
        // A null is sent as a null, which removes what an earlier import
        // stored there. Nothing is said about another country's areas.
        let mut props: Map<String, Value> = self
            .columns
            .iter()
            .filter(|c| !elsewhere(c, country))
            .filter_map(|c| {
                let property = c.property.or_else(|| on_request(c.name).map(|_| c.name))?;
                (property != "key").then(|| (property.to_string(), value(f, c.name)))
            })
            .collect();
        if let Some(id) = &self.release {
            props.insert(contract::RELEASE_PROPERTY.into(), id.clone());
        }
        let row = stored.row(key, None, props, Map::new());
        let bytes = relate_geo::budget::row_bytes(&row);
        if bytes > MAX_ROW_BYTES {
            return Err(named(format!(
                "it is {} MiB, more than one write can carry",
                bytes / (1024 * 1024)
            )));
        }
        Ok(row)
    }

    /// The parcel's owners, the first owner first.
    pub fn owners(&self, f: &Feature) -> Vec<Value> {
        let (true, Some(parcel), Some(jurisdiction)) =
            (self.owners, text(f, "key"), text(f, "jurisdiction"))
        else {
            return Vec::new();
        };
        let mut rows: Vec<Value> = Vec::new();
        for (rank, column) in [(1, "owner_name"), (2, "owner_name_2")] {
            let Some(name) = text(f, column) else {
                continue;
            };
            let Some(key) = owner_key(jurisdiction, name) else {
                continue;
            };
            // One owner under two spellings keeps the first place.
            if rows.iter().any(|r| r["key"] == key.as_str()) {
                continue;
            }
            // The file's kind and mailing address are the first owner's.
            let first = |c| if rank == 1 { value(f, c) } else { Value::Null };
            rows.push(json!({
                "parcel": parcel,
                "key": key,
                "name": name,
                "kind": first("owner_kind"),
                "rank": rank,
                "mailing": first("owner_mailing"),
            }));
        }
        rows
    }

    /// The parcel's assessment for the roll the file carries.
    pub fn assessment(&self, f: &Feature) -> Option<Value> {
        if !self.history || AMOUNTS.iter().all(|c| value(f, c).is_null()) {
            return None;
        }
        let (parcel, year) = (text(f, "key")?, value(f, "roll_year").as_i64()?);
        let mut props = Map::new();
        props.insert("year".into(), json!(year));
        for c in contract::columns()
            .iter()
            .filter(|c| ASSESSED.contains(&c.name))
        {
            props.insert(c.property?.to_string(), value(f, c.name));
        }
        Some(json!({"parcel": parcel, "key": format!("{parcel}/{year}"), "props": props}))
    }

    /// The parcel's last sale, keyed by the most exact date there is.
    pub fn sale(&self, f: &Feature) -> Option<Value> {
        if !self.sales {
            return None;
        }
        let (parcel, year) = (text(f, "key")?, value(f, "last_sale_year").as_i64()?);
        let when = match (
            text(f, "last_sale_date"),
            value(f, "last_sale_month").as_i64(),
        ) {
            (Some(date), _) => date.to_string(),
            (None, Some(month)) => format!("{year:04}-{month:02}"),
            (None, None) => format!("{year:04}"),
        };
        let props: Map<String, Value> = SALE_COLUMNS
            .iter()
            .map(|(column, name)| (name.to_string(), value(f, column)))
            .collect();
        Some(json!({"parcel": parcel, "key": format!("{parcel}/{when}"), "props": props}))
    }

    /// Queries to start from, over what this run wrote.
    pub fn starters(&self, label: &str) -> Result<Vec<String>, String> {
        let l = ident(label).map_err(|e| e.to_string())?;
        let has = |name: &str| self.columns.iter().any(|c| c.name == name);
        let mut out = vec![format!(
            "MATCH (p:{l}) RETURN p.jurisdiction, count(p) AS parcels ORDER BY parcels DESC"
        )];
        if has("use_class") {
            out.push(format!(
                "MATCH (p:{l}) RETURN p.useClass, count(p) AS parcels, \
                 sum(p.areaM2) AS areaM2 ORDER BY parcels DESC"
            ));
        }
        if self.owners {
            out.push(format!(
                "MATCH (p:{l})-[:OWNED_BY]->(o:Owner) RETURN o.name, o.kind, \
                 count(p) AS parcels ORDER BY parcels DESC LIMIT 20"
            ));
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use relate_geo::wkt_io::parse;

    fn shape(fields: &[&str]) -> Shape {
        let fields: Vec<String> = fields.iter().map(|f| f.to_string()).collect();
        Shape {
            columns: choose(&fields, false, false).unwrap(),
            owners: true,
            history: true,
            sales: true,
            simplify_m: 0.0,
            max_vertices: 50_000,
            release: None,
        }
    }

    fn parcel(extra: Value) -> Feature {
        let g = parse("POLYGON((0 0,0.001 0,0.001 0.001,0 0.001,0 0))").unwrap();
        let mut f = Feature::new("us/99001/1", g);
        f.props = json!({
            "key": "us/99001/1", "parcel_id": "1", "country": "us", "region": "zz",
            "jurisdiction": "99001", "source_id": "s", "stack_size": 1, "stack_lead": true,
            "area_county": "99001",
        })
        .as_object()
        .unwrap()
        .clone();
        f.props.extend(extra.as_object().unwrap().clone());
        f
    }

    #[test]
    fn a_row_is_the_convention_and_the_contract_s_properties() {
        let row = shape(&[])
            .parcel(&parcel(
                json!({"use_class": "residential", "total_value": 5.5}),
            ))
            .unwrap();
        assert_eq!(row["key"], "us/99001/1");
        assert_eq!(row["geomType"], "Polygon");
        assert!(row["areaM2"].as_f64().unwrap() > 10_000.0);
        let props = row["props"].as_object().unwrap();
        for (name, expected) in [
            ("parcelId", json!("1")),
            ("source", json!("s")),
            ("useClass", json!("residential")),
            ("totalValue", json!(5.5)),
            ("stackLead", json!(true)),
            ("areaCounty", json!("99001")),
            // Null, so that an earlier import's value goes.
            ("taxAmount", Value::Null),
            ("areaPlace", Value::Null),
        ] {
            assert_eq!(props.get(name), Some(&expected), "{name}");
        }
        // No column name, nothing of another country, nothing unasked.
        for absent in ["parcel_id", "key", "areaLad", "areaCsd", "retrieved", "raw"] {
            assert!(!props.contains_key(absent), "{absent}");
        }
        assert!(props.keys().all(|k| !k.starts_with("src_")), "{props:?}");

        // Only --provenance says which release, or that there is none.
        assert!(!props.contains_key("releaseId"));
        for id in [json!("2027.01"), Value::Null] {
            let mut s = shape(&[]);
            s.release = Some(id.clone());
            let row = s.parcel(&parcel(json!({}))).unwrap();
            assert_eq!(row["props"].get("releaseId"), Some(&id));
        }
    }

    #[test]
    fn fields_narrow_the_properties_and_never_the_identity() {
        let names = |fields: &[&str]| -> Vec<&str> {
            shape(fields).columns.iter().map(|c| c.name).collect()
        };
        let identity = names(&["tax_year"]);
        assert_eq!(
            identity,
            [
                "key",
                "parcel_id",
                "country",
                "region",
                "jurisdiction",
                "source_id",
                "roll_year",
                "tax_year"
            ]
        );
        // Money is never written without its currency.
        for money in ["tax", "sale", "value", "last_sale_price"]
            .iter()
            .chain(AMOUNTS)
        {
            assert!(names(&[money]).contains(&"currency"), "{money}");
        }
        assert!(!names(&["use", "last_sale_date"]).contains(&"currency"));
        // `address` is a group and a column of it: the group wins.
        assert!(names(&["address"]).contains(&"postcode"));
        assert!(names(&["area"]).contains(&"area_lsoa"));
        for (field, says) in [
            ("geometry", "always written"),
            ("parcel_id", "always written"),
            ("raw", "--raw-props"),
            ("retrieved", "--provenance"),
            ("owner_name", "--owners"),
            ("zoning", "address, use, value"),
        ] {
            let e = choose(&[field.to_string()], false, false).unwrap_err();
            assert!(e.contains(says), "{field}: {e}");
        }
        let extra = choose(&["use".into()], true, true).unwrap();
        assert!(extra.iter().any(|c| c.name == "raw"));
        assert!(extra.iter().any(|c| c.name == "retrieved"));
    }

    #[test]
    fn owners_have_ranks_and_one_owner_twice_is_one() {
        let s = shape(&[]);
        let rows = s.owners(&parcel(json!({
            "owner_name": "Town of Example", "owner_kind": "government",
            "owner_name_2": "Jordan Example", "owner_mailing": "PO Box 0",
        })));
        assert_eq!(rows.len(), 2);
        assert_eq!(
            (&rows[0]["rank"], &rows[0]["kind"]),
            (&json!(1), &json!("government"))
        );
        assert_eq!(rows[0]["mailing"], "PO Box 0");
        assert_eq!(
            (&rows[1]["rank"], &rows[1]["kind"]),
            (&json!(2), &Value::Null)
        );
        assert_eq!(rows[1]["mailing"], Value::Null);
        let same = s.owners(&parcel(json!({
            "owner_name": "Alder Row Holdings LLC", "owner_name_2": "ALDER ROW HOLDINGS, L.L.C."
        })));
        assert_eq!(same.len(), 1);
        assert_eq!(same[0]["rank"], 1);
        // A withheld name has a kind and no owner.
        assert!(s
            .owners(&parcel(json!({"owner_kind": "individual"})))
            .is_empty());
    }

    #[test]
    fn an_assessment_needs_a_year_and_an_amount() {
        let s = shape(&["use"]);
        let a = s
            .assessment(&parcel(
                json!({"roll_year": 2026, "tax_amount": 10.0, "currency": "USD"}),
            ))
            .unwrap();
        assert_eq!(a["key"], "us/99001/1/2026");
        assert_eq!(a["props"]["year"], 2026);
        assert_eq!(a["props"]["taxAmount"], 10.0);
        assert_eq!(a["props"]["landValue"], Value::Null);
        assert!(s.assessment(&parcel(json!({"roll_year": 2026}))).is_none());
        assert!(s.assessment(&parcel(json!({"total_value": 1.0}))).is_none());
    }

    #[test]
    fn a_sale_is_keyed_by_the_most_exact_date() {
        let s = shape(&[]);
        for (props, when) in [
            (
                json!({"last_sale_date": "2024-05-24", "last_sale_year": 2024, "last_sale_month": 5}),
                "2024-05-24",
            ),
            (
                json!({"last_sale_year": 2024, "last_sale_month": 5}),
                "2024-05",
            ),
            (
                json!({"last_sale_year": 2024, "last_sale_price": 1.0}),
                "2024",
            ),
        ] {
            let sale = s.sale(&parcel(props)).unwrap();
            assert_eq!(sale["key"], format!("us/99001/1/{when}"));
            assert_eq!(sale["props"]["year"], 2024);
        }
        assert!(s.sale(&parcel(json!({"last_sale_price": 1.0}))).is_none());
    }

    #[test]
    fn a_parcel_that_cannot_be_stored_is_named() {
        let mut s = shape(&[]);
        s.max_vertices = 4;
        let e = s.parcel(&parcel(json!({}))).unwrap_err();
        assert!(
            e.contains("'us/99001/1'") && e.contains("--max-vertices 4"),
            "{e}"
        );
        s.max_vertices = 0;
        assert!(s.parcel(&parcel(json!({}))).is_ok());
        let mut line = parcel(json!({}));
        line.geometry = parse("LINESTRING(0 0,1 1)").unwrap();
        assert!(s
            .parcel(&line)
            .unwrap_err()
            .contains("neither a polygon nor a point"));
        assert!(s
            .parcel(&parcel(json!({"key": null})))
            .unwrap_err()
            .contains("no key"));
    }

    #[test]
    fn a_point_parcel_has_no_area() {
        let mut f = parcel(json!({}));
        f.geometry = parse("POINT(-87.5 43.2)").unwrap();
        let row = shape(&[]).parcel(&f).unwrap();
        assert_eq!(row["geomType"], "Point");
        assert_eq!(row["lon"], -87.5);
        assert!(row.get("areaM2").is_none());
    }
}
