//! `parcel-to-graph`'s own statements beyond the shared
//! `statements::merge_feature`: the owner, assessment and sale records
//! that its options add. The parcel's label is the caller's; the other
//! labels and the relationship types are fixed vocabulary.

use crate::ident::ident;

/// The labels of the record nodes, which a parcel label must not be.
pub const RECORD_LABELS: &[&str] = &["Owner", "Assessment", "Sale"];

/// `(parcel)-[:OWNED_BY {rank, mailing}]->(:Owner {key, name, kind})`.
/// A row without a `kind` (a second owner) leaves a stored one alone.
pub fn merge_owner(label: &str) -> Result<String, relate_geo::Error> {
    let l = ident(label)?;
    Ok(format!(
        "UNWIND $rows AS row \
         MATCH (p:{l} {{key: row.parcel}}) \
         MERGE (o:`Owner` {{key: row.key}}) \
         SET o.name = row.name, o.kind = coalesce(row.kind, o.kind) \
         MERGE (p)-[r:`OWNED_BY`]->(o) \
         SET r.rank = row.rank, r.mailing = row.mailing"
    ))
}

/// Whether any parcel of `label` already names an owner.
pub fn any_owner(label: &str) -> Result<String, relate_geo::Error> {
    let l = ident(label)?;
    Ok(format!(
        "MATCH (:{l})-[r:`OWNED_BY`]->(:`Owner`) RETURN id(r) AS id LIMIT 1"
    ))
}

/// Remove a parcel's links to the owners a later file no longer names
/// (`row.owners` holds the keys it does name). Only links to nodes this
/// importer keyed are touched, and the `Owner` nodes stay.
pub fn unlink_former_owners(label: &str) -> Result<String, relate_geo::Error> {
    let l = ident(label)?;
    Ok(format!(
        "UNWIND $rows AS row \
         MATCH (:{l} {{key: row.key}})-[r:`OWNED_BY`]->(o:`Owner`) \
         WHERE o.key STARTS WITH 'owner/' AND NOT o.key IN row.owners \
         DELETE r"
    ))
}

/// `(parcel)-[:HAS_ASSESSMENT]->(:Assessment {key, year, …})`.
pub fn merge_assessment(label: &str) -> Result<String, relate_geo::Error> {
    merge_record(label, "Assessment", "HAS_ASSESSMENT")
}

/// `(parcel)-[:HAS_SALE]->(:Sale {key, date, price, …})`.
pub fn merge_sale(label: &str) -> Result<String, relate_geo::Error> {
    merge_record(label, "Sale", "HAS_SALE")
}

/// A null in `row.props` removes that property, so a corrected record
/// replaces the earlier one.
fn merge_record(label: &str, record: &str, rel: &str) -> Result<String, relate_geo::Error> {
    let (l, record, rel) = (ident(label)?, ident(record)?, ident(rel)?);
    Ok(format!(
        "UNWIND $rows AS row \
         MATCH (p:{l} {{key: row.parcel}}) \
         MERGE (n:{record} {{key: row.key}}) \
         SET n += row.props \
         MERGE (p)-[:{rel}]->(n)"
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    // The Python builder reads the fixed templates of this module directly
    // and passes the predicate through geo-enrich's fragment guard.
    #[test]
    fn store_lead_is_a_valid_read_fragment() {
        let statements: serde_json::Value =
            serde_json::from_str(include_str!("parcels/store.json")).unwrap();
        crate::check_fragment("from-where", statements["lead"].as_str().unwrap()).unwrap();
    }

    #[test]
    fn records_merge_on_their_key_and_the_label_is_quoted() {
        let s = merge_owner("Parcel").unwrap();
        assert!(s.contains("MATCH (p:`Parcel` {key: row.parcel})"), "{s}");
        assert!(s.contains("MERGE (o:`Owner` {key: row.key})"), "{s}");
        assert!(s.contains("coalesce(row.kind, o.kind)"), "{s}");
        let s = merge_assessment("Lot").unwrap();
        assert!(s.contains("MERGE (n:`Assessment` {key: row.key})"), "{s}");
        assert!(s.contains("MERGE (p)-[:`HAS_ASSESSMENT`]->(n)"), "{s}");
        assert!(merge_sale("Parcel").unwrap().contains(":`HAS_SALE`"));
    }

    #[test]
    fn hostile_labels_refuse_everywhere() {
        let bad = "P` DETACH DELETE n //";
        for made in [
            merge_owner(bad),
            any_owner(bad),
            unlink_former_owners(bad),
            merge_assessment(bad),
            merge_sale(bad),
        ] {
            assert!(made.is_err());
        }
    }

    #[test]
    fn only_links_to_our_own_owner_keys_are_removed() {
        let s = unlink_former_owners("Parcel").unwrap();
        assert!(s.contains("o.key STARTS WITH 'owner/'"), "{s}");
        assert!(s.ends_with("DELETE r"), "{s}");
    }
}
