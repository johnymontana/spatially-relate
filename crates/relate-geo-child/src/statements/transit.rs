//! `gtfs-to-graph`'s statements (`docs/conventions.md`, "Transit").
//!
//! Stops are written with the shared [`super::merge_feature`] so they
//! carry the full geometry convention; everything else transit-specific
//! is here. The labels and relationship types are the fixed GTFS
//! vocabulary of the convention, so only [`merge_walk`] and
//! [`prune_walk`] take an identifier (the street-network label named by
//! `--walk-to`).

use crate::ident::ident;

/// `(:Route {key, shortName, longName, type, agency})` from routes.txt.
pub fn merge_route() -> &'static str {
    "UNWIND $rows AS row \
     MERGE (n:`Route` {key: row.key}) \
     SET n += row.props, n.key = row.key"
}

/// `(:Trip {key, routeKey, serviceId, headsign, directionId})`: one node
/// per trip running on the service day (a frequency-based trip is one
/// node per departure).
pub fn merge_trip() -> &'static str {
    "UNWIND $rows AS row \
     MERGE (n:`Trip` {key: row.key}) \
     SET n += row.props, n.key = row.key"
}

/// `(:Stop)-[:PART_OF]->(:Stop)`: a platform, entrance or boarding area
/// to its `parent_station`.
pub fn merge_part_of() -> &'static str {
    "UNWIND $rows AS row \
     MATCH (a:`Stop` {key: row.a}) MATCH (b:`Stop` {key: row.b}) \
     MERGE (a)-[:`PART_OF`]->(b)"
}

/// The aggregated `(:Stop)-[:NEXT_STOP {key, routeKey, directionId,
/// trips, minSeconds, medianSeconds, headwaySeconds, firstDepartsS,
/// lastDepartsS}]->(:Stop)`: one relationship per route, direction and
/// consecutive stop pair, merged on its `key`.
pub fn merge_next_stop() -> &'static str {
    "UNWIND $rows AS row \
     MATCH (a:`Stop` {key: row.a}) MATCH (b:`Stop` {key: row.b}) \
     MERGE (a)-[r:`NEXT_STOP` {key: row.key}]->(b) \
     SET r += row.props, r.key = row.key"
}

/// `(:Stop)-[:TRANSFER {distanceM, minTransferS, source}]->(:Stop)`: one
/// relationship per direction (`row.a` to `row.b`), whether it came from
/// transfers.txt or from proximity.
pub fn merge_transfer() -> &'static str {
    "UNWIND $rows AS row \
     MATCH (a:`Stop` {key: row.a}) MATCH (b:`Stop` {key: row.b}) \
     MERGE (a)-[r:`TRANSFER`]->(b) \
     SET r += row.props"
}

/// `(:Stop)-[:WALK {distanceM}]->(:<street label>)`. The target is
/// addressed by the `id(n)` the session read moments earlier, so it needs
/// neither a `key` nor an index on one.
pub fn merge_walk(street_label: &str) -> Result<String, relate_geo::Error> {
    let l = ident(street_label)?;
    Ok(format!(
        "UNWIND $rows AS row \
         MATCH (a:`Stop` {{key: row.a}}) MATCH (b:{l}) WHERE id(b) = row.b \
         MERGE (a)-[r:`WALK`]->(b) \
         SET r.distanceM = row.distanceM"
    ))
}

/// Remove a stop's `WALK` relationships to nodes of the street label
/// other than the one it snaps to now (`row.b`, or `-1` for none), so a
/// re-run against a changed network leaves one access point per stop.
pub fn prune_walk(street_label: &str) -> Result<String, relate_geo::Error> {
    let l = ident(street_label)?;
    Ok(format!(
        "UNWIND $rows AS row \
         MATCH (a:`Stop` {{key: row.a}})-[w:`WALK`]->(o:{l}) WHERE id(o) <> row.b \
         DELETE w"
    ))
}

/// `--time-expanded`: `(:StopTime {key, tripKey, stopKey, routeKey, seq,
/// arrivesS, departsS})` and its `(:StopTime)-[:AT]->(:Stop)`, one of
/// each per row.
pub fn merge_stop_time() -> &'static str {
    "UNWIND $rows AS row \
     MERGE (n:`StopTime` {key: row.key}) \
     SET n.tripKey = row.tripKey, n.stopKey = row.stopKey, n.routeKey = row.routeKey, \
         n.seq = row.seq, n.arrivesS = row.arrivesS, n.departsS = row.departsS \
     WITH n, row \
     MATCH (s:`Stop` {key: row.stopKey}) \
     MERGE (n)-[:`AT`]->(s)"
}

/// `--time-expanded`: `(:StopTime)-[:RIDE {seconds}]->(:StopTime)`,
/// staying on the vehicle from one call to the trip's next.
pub fn merge_ride() -> &'static str {
    "UNWIND $rows AS row \
     MATCH (a:`StopTime` {key: row.a}) MATCH (b:`StopTime` {key: row.b}) \
     MERGE (a)-[r:`RIDE`]->(b) \
     SET r.seconds = row.seconds"
}

/// `--time-expanded`: `(:StopTime)-[:WAIT {seconds}]->(:StopTime)`, from
/// one call to the next departure at the same stop.
pub fn merge_wait() -> &'static str {
    "UNWIND $rows AS row \
     MATCH (a:`StopTime` {key: row.a}) MATCH (b:`StopTime` {key: row.b}) \
     MERGE (a)-[r:`WAIT`]->(b) \
     SET r.seconds = row.seconds"
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transit_statements_merge_on_stable_keys() {
        let s = merge_route();
        assert!(s.contains("MERGE (n:`Route` {key: row.key})"), "{s}");
        assert!(s.contains("n += row.props, n.key = row.key"), "{s}");
        let s = merge_trip();
        assert!(s.contains("MERGE (n:`Trip` {key: row.key})"), "{s}");
        let s = merge_part_of();
        assert!(s.contains("MERGE (a)-[:`PART_OF`]->(b)"), "{s}");
        // NEXT_STOP merges on the aggregate's key, never on a trip.
        let s = merge_next_stop();
        assert!(
            s.contains("MERGE (a)-[r:`NEXT_STOP` {key: row.key}]->(b)"),
            "{s}"
        );
        assert!(!s.contains("tripKey"), "{s}");
        // TRANSFER is directed: the row names its own ends.
        let s = merge_transfer();
        assert!(s.contains("MATCH (a:`Stop` {key: row.a})"), "{s}");
        assert!(s.contains("MERGE (a)-[r:`TRANSFER`]->(b)"), "{s}");
        let s = merge_stop_time();
        assert!(s.contains("MERGE (n:`StopTime` {key: row.key})"), "{s}");
        assert!(s.contains("n.stopKey = row.stopKey"), "{s}");
        assert!(s.contains("MERGE (n)-[:`AT`]->(s)"), "{s}");
        let s = merge_ride();
        assert!(s.contains("MERGE (a)-[r:`RIDE`]->(b)"), "{s}");
        let s = merge_wait();
        assert!(s.contains("MERGE (a)-[r:`WAIT`]->(b)"), "{s}");
        assert!(s.contains("r.seconds = row.seconds"), "{s}");
    }

    #[test]
    fn the_walk_label_is_quoted() {
        assert!(merge_walk("F` DETACH DELETE n //").is_err());
        assert!(merge_walk("a b").is_err());
        assert!(prune_walk("a b").is_err());
        let s = merge_walk("WayPoint").unwrap();
        assert!(
            s.contains("MATCH (b:`WayPoint`) WHERE id(b) = row.b"),
            "{s}"
        );
        assert!(s.contains("MERGE (a)-[r:`WALK`]->(b)"), "{s}");
        let s = prune_walk("Junction").unwrap();
        assert!(s.contains("-[w:`WALK`]->(o:`Junction`)"), "{s}");
        assert!(s.contains("DELETE w"), "{s}");
    }
}
