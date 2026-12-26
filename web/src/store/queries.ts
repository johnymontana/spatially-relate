/** Every Cypher statement the app itself issues (the console and the
 * tours run the user's and the committed stories' own). One file, so the
 * app's reads of the convention (`docs/conventions.md`) can be audited
 * in one place. Labels and relationship types are backtick-quoted through
 * `ident`; values always travel as parameters. */

/** A label or relationship type as a quoted identifier. */
export function ident(name: string): string {
  return "`" + name.replace(/`/g, "``") + "`";
}

export const COUNT_RELS = "MATCH ()-[r]->() RETURN count(r) AS n";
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
    "labels(a)[0] AS fromLabel, labels(b)[0] AS toLabel, a.loc AS fromLoc, b.loc AS toLoc, " +
    "a.frame AS fromFrame, b.frame AS toFrame " +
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

/** The relationships of these nodes (by id), either way, each with the
 * node at its other end (binds $ids, $limit): what the graph view draws
 * around a selection, or among the nodes the map has in view. */
export const GRAPH_AROUND =
  "UNWIND $ids AS i MATCH (a) WHERE id(a) = i MATCH (a)-[r]-(b) " +
  "RETURN id(r) AS id, id(startNode(r)) AS `from`, id(endNode(r)) AS `to`, type(r) AS type, " +
  "id(b) AS other, labels(b)[0] AS label, b.key AS key, b.name AS name, b.loc AS loc, " +
  "b.frame AS frame LIMIT $limit";

/** Nodes of one label by their keys (binds $keys). */
export function nodesByKeys(label: string): string {
  return (
    `MATCH (n:${ident(label)}) WHERE n.key IN $keys ` +
    "RETURN id(n) AS id, n.key AS key, n.name AS name, n.loc AS loc, n.frame AS frame"
  );
}

/** A node's relationships, either way, with the node at the other end
 * (binds $key, $limit): what the inspector lists and fans out on the map. */
export function neighbours(label: string): string {
  return (
    `MATCH (n:${ident(label)} {key: $key})-[r]-(m) ` +
    "RETURN type(r) AS type, startNode(r) = n AS out, labels(m)[0] AS label, " +
    "m.key AS key, m.name AS name, m.loc AS loc, m.frame AS frame LIMIT $limit"
  );
}

/** The walkable interchanges between stops, with the seconds each takes
 * (`docs/conventions.md`, "Transit"). */
export const TRANSFERS =
  "MATCH (a)-[t:TRANSFER]->(b) RETURN a.key AS a, b.key AS b, t.minTransferS AS s, " +
  "b.name AS name, b.loc AS loc, b.frame AS frame";

/** Nodes whose `name` contains a lower-cased needle (binds $q, $limit):
 * the search box's read. A scan, in any store, with no index to build. */
export const FIND_BY_NAME =
  "MATCH (n) WHERE n.name IS NOT NULL AND toLower(toString(n.name)) CONTAINS $q " +
  "RETURN labels(n)[0] AS label, n.key AS key, toString(n.name) AS name, n.loc AS loc, " +
  "n.frame AS frame LIMIT $limit";

/** The store's run records, first to last: how it was built. */
export const RUNS =
  "MATCH (r:GeoImportRun) RETURN properties(r) AS props ORDER BY r.startedAtMs, r.key";

/** The nodes of a hierarchy's label, each with how many features the
 * store has directly `WITHIN` it (of what is loaded). */
export function hierarchyNodes(label: string): string {
  return (
    `MATCH (d:${ident(label)}) OPTIONAL MATCH (x)-[:WITHIN]->(d) ` +
    "RETURN d.key AS key, d.name AS name, count(x) AS own"
  );
}

/** A hierarchy's child-to-parent links within one label. */
export function hierarchyLinks(label: string, type: string): string {
  return (
    `MATCH (c:${ident(label)})-[:${ident(type)}]->(p:${ident(label)}) ` +
    "RETURN c.key AS child, p.key AS parent"
  );
}

/** How many of a label's features each H3 cell of one resolution holds
 * (binds $res): the `IN_CELL` relationships `geo-enrich --predicate h3`
 * writes. */
export function cellCounts(label: string): string {
  return (
    `MATCH (n:${ident(label)})-[:IN_CELL]->(c:H3Cell) WHERE c.res = $res ` +
    "RETURN c.key AS cell, count(n) AS n"
  );
}

/** What a walk-shed recipe scored: features per label and band. */
export const WALKSHED_SCORE =
  "MATCH (n)-[:IN_WALKSHED]->(i:Isochrone) " +
  "RETURN labels(n)[0] AS label, i.band AS band, count(*) AS n ORDER BY band, n DESC";

/** The local frames the store records, with their georeference when
 * they have one (`docs/conventions.md`, "Local frames"). */
export const FRAMES =
  "MATCH (f:Frame) RETURN f.key AS key, f.origin AS origin, f.bearingDeg AS bearingDeg " +
  "ORDER BY key";

/** The extent of every frame's features, in the frame's metres. */
export const FRAME_EXTENTS =
  "MATCH (n) WHERE n.frame IS NOT NULL AND n.loc IS NOT NULL " +
  "RETURN n.frame AS frame, min(coalesce(n.bbox[0], n.loc.x)) AS west, " +
  "min(coalesce(n.bbox[1], n.loc.y)) AS south, max(coalesce(n.bbox[2], n.loc.x)) AS east, " +
  "max(coalesce(n.bbox[3], n.loc.y)) AS north";

/** Whether the store holds any located feature that is not in a frame
 * (so: whether it has something for a basemap to sit under). */
export const HAS_WGS84 =
  "MATCH (n) WHERE n.loc IS NOT NULL AND n.frame IS NULL RETURN count(n) > 0 AS any";

/** The frame a label's nodes are in, from one of them (null: WGS 84). */
export function labelFrame(label: string): string {
  return `MATCH (n:${ident(label)}) RETURN n.frame AS frame LIMIT 1`;
}

/** One page of the timetable's calls, each with where it happens (binds
 * $after, $limit): `(:StopTime)-[:AT]->(:Stop)` of `docs/conventions.md`.
 * The place a call is `AT` is not held to the `Stop` label: a robot's
 * plan over a building's waypoints has the same shape, in a local frame.
 * Times are seconds since the service day's midnight. */
export const STOP_TIME_PAGE =
  "MATCH (st:StopTime)-[:AT]->(s) WHERE id(st) > $after " +
  "RETURN id(st) AS id, st.tripKey AS trip, st.routeKey AS route, st.seq AS seq, " +
  "st.arrivesS AS arrives, st.departsS AS departs, s.key AS stop, " +
  "s.name AS name, s.loc AS loc, s.frame AS frame " +
  "ORDER BY id(st) LIMIT $limit";
