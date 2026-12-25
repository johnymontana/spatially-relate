//! One compare-and-set statement publishes a complete bounded partition.
//! GEO_ASSERTION is reserved. The key and scope both identify owned facts.
use crate::ident;

pub const STATE: &str = "MATCH (s:GeoDerivation {key:$scope}) RETURN s.revision AS revision, s.descriptor AS descriptor, s.facts AS facts, s.stale AS stale";
pub const LIVE: &str = "MATCH ()-[r:GEO_ASSERTION]->() WHERE r.scope=$scope RETURN r.key AS key";
pub const DEPENDENTS: &str =
    "MATCH (s:GeoDerivation) WHERE $scope IN s.dependencies RETURN s.key AS key ORDER BY s.key";

pub fn endpoints(label: &str) -> Result<String, relate_geo::Error> {
    Ok(format!(
        "UNWIND $keys AS k MATCH (n:{} {{key:k}}) RETURN n.key AS key",
        ident(label)?
    ))
}

pub fn publish(from: &str, to: &str) -> Result<String, relate_geo::Error> {
    let (a, b) = (ident(from)?, ident(to)?);
    Ok(format!("UNWIND $rows AS change \
        MERGE (s:GeoDerivation {{key:change.scope}}) ON CREATE SET s.revision=0 \
        WITH change,s WHERE s.revision=change.previous \
        SET s.revision=change.revision, s.descriptor=change.descriptor, s.facts=change.facts, s.dependencies=change.dependencies, s.stale=false \
        WITH change,s OPTIONAL MATCH (d:GeoDerivation) WHERE s.key IN d.dependencies \
        SET d.stale=true, d.revision=d.revision+1 WITH DISTINCT change,s \
        OPTIONAL MATCH ()-[o:GEO_ASSERTION]->() WHERE o.scope=s.key AND o.key IN change.removed \
        DELETE o WITH DISTINCT change,s UNWIND change.upserts AS fact \
        MATCH (a:{a} {{key:fact.from}}) MATCH (b:{b} {{key:fact.to}}) \
        MERGE (a)-[r:GEO_ASSERTION {{key:fact.key}}]->(b) \
        SET r.scope=s.key, r.predicate=fact.predicate, r.occurrence=fact.occurrence, r.evidence=fact.evidence"))
}
