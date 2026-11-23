/** Every Cypher statement the app itself issues (the console and the
 * tours run the user's and the committed stories' own). One file, so the
 * app's reads of the convention (`docs/conventions.md`) can be audited
 * in one place. Labels and relationship types are backtick-quoted through
 * `ident`; values always travel as parameters. */

/** A label or relationship type as a quoted identifier. */
export function ident(name: string): string {
  return "`" + name.replace(/`/g, "``") + "`";
}

export const COUNT_NODES = "MATCH (n) RETURN count(n) AS n";

/** What the store holds, by label set and by relationship pattern: how a
 * reopened store tells which pack parts it loaded before. */
export const INVENTORY_NODES = "MATCH (n) RETURN labels(n) AS labels, count(*) AS n";
export const INVENTORY_RELS =
  "MATCH (a)-[r]->(b) RETURN labels(a) AS a, type(r) AS t, labels(b) AS b, count(*) AS n";

/** Labels whose nodes carry geometry, with their node counts. */
export const NODE_LAYERS =
  "MATCH (n) WHERE n.loc IS NOT NULL OR n.geom IS NOT NULL " +
  "UNWIND labels(n) AS label RETURN label, count(*) AS count ORDER BY label";

/** Relationship types that can be drawn: both endpoints located, or the
 * relationship carrying its own geometry (a street segment). */
export const REL_LAYERS =
  "MATCH (a)-[r]->(b) WHERE (a.loc IS NOT NULL AND b.loc IS NOT NULL) OR r.geom IS NOT NULL " +
  "RETURN type(r) AS type, count(*) AS count, count(r.geom) AS withGeom ORDER BY type";

/** One page of a label's geometry-bearing nodes (binds $after, $limit). */
export function nodePage(label: string): string {
  return (
    `MATCH (n:${ident(label)}) WHERE id(n) > $after ` +
    "AND (n.loc IS NOT NULL OR n.geom IS NOT NULL) " +
    "RETURN id(n) AS id, properties(n) AS props ORDER BY id(n) LIMIT $limit"
  );
}

/** One page of a relationship type with its endpoints' keys, labels and
 * locations (binds $after, $limit). */
export function relPage(type: string): string {
  return (
    `MATCH (a)-[r:${ident(type)}]->(b) WHERE id(r) > $after ` +
    "AND ((a.loc IS NOT NULL AND b.loc IS NOT NULL) OR r.geom IS NOT NULL) " +
    "RETURN id(r) AS id, properties(r) AS props, a.key AS `from`, b.key AS `to`, " +
    "labels(a)[0] AS fromLabel, labels(b)[0] AS toLabel, a.loc AS fromLoc, b.loc AS toLoc " +
    "ORDER BY id(r) LIMIT $limit"
  );
}

/** The stored node behind a map feature (binds $key). */
export function nodeByKey(label: string): string {
  return (
    `MATCH (n:${ident(label)} {key: $key}) ` +
    "RETURN labels(n) AS labels, properties(n) AS props LIMIT 1"
  );
}

/** The graph view's nodes: label, key and a caption (binds $limit). */
export const GRAPH_NODES =
  "MATCH (n) RETURN id(n) AS id, labels(n)[0] AS label, n.key AS key, n.name AS name, " +
  "n.loc AS loc LIMIT $limit";

/** The graph view's relationships between those nodes (binds $limit). */
export const GRAPH_RELS =
  "MATCH (a)-[r]->(b) RETURN id(r) AS id, id(a) AS `from`, id(b) AS `to`, type(r) AS type " +
  "LIMIT $limit";

/** A node's relationships, either way, with the node at the other end
 * (binds $key, $limit): what the inspector lists and fans out on the map. */
export function neighbours(label: string): string {
  return (
    `MATCH (n:${ident(label)} {key: $key})-[r]-(m) ` +
    "RETURN type(r) AS type, startNode(r) = n AS out, labels(m)[0] AS label, " +
    "m.key AS key, m.name AS name, m.loc AS loc LIMIT $limit"
  );
}

/** One page of the timetable's calls, each with where it happens (binds
 * $after, $limit): `(:StopTime)-[:AT]->(:Stop)` of `docs/conventions.md`.
 * Times are seconds since the service day's midnight. */
export const STOP_TIME_PAGE =
  "MATCH (st:StopTime)-[:AT]->(s:Stop) WHERE id(st) > $after " +
  "RETURN id(st) AS id, st.tripKey AS trip, st.routeKey AS route, st.seq AS seq, " +
  "st.arrivesS AS arrives, st.departsS AS departs, s.key AS stop, " +
  "s.loc.longitude AS lon, s.loc.latitude AS lat ORDER BY id(st) LIMIT $limit";
