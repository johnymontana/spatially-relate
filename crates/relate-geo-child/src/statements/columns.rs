//! Keyset pagination over the unique target side of a join.
use crate::ident;
use relate_geo::Error;
pub fn features(
    label: &str,
    props: &[String],
    join: Option<(&str, &str)>,
) -> Result<String, Error> {
    let label = ident(label)?;
    let source = if let Some((from, rel)) = join {
        format!("(:{})-[:{}]->", ident(from)?, ident(rel)?)
    } else {
        String::new()
    };
    let mut cols = String::new();
    for (i, key) in props.iter().enumerate() {
        cols.push_str(&format!(", n.{} AS attr{i}", ident(key)?));
    }
    Ok(format!("MATCH {source}(n:{label}) WHERE n.key > $after RETURN DISTINCT n.key AS key, n.geom AS geom, n.frame AS frame{cols} ORDER BY key LIMIT $limit"))
}

pub fn associations(label: &str, from: &str, rel: &str) -> Result<String, Error> {
    Ok(format!("MATCH (a:{})-[r:{}]->(n:{}) WHERE n.key IN $keys RETURN n.key AS target, a.key AS source, r.distanceM AS distanceM ORDER BY target,source LIMIT 65537",ident(from)?,ident(rel)?,ident(label)?))
}
