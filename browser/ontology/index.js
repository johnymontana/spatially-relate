import { geometry, nodes, osm, parcel, relationships, spatialMeasures } from "./model.js";
import { profiles } from "./profiles.js";

export const ontologyProfiles = Object.freeze(Object.keys(profiles));

/** Check the ownership marker on a decoded document before replacing it. */
export function isSpatialOntology(document) {
  const custom = document?.extensions?.custom;
  return custom?.managedBy === "spatially-relate" && typeof custom.profile === "string" &&
    Object.hasOwn(profiles, custom.profile) && document.id === "spatially-relate-" + custom.profile;
}

function empty(profile, discovery) {
  if (typeof profile !== "string" || !Object.hasOwn(profiles, profile)) {
    throw new RangeError("Unknown ontology profile " + profile);
  }
  const { name, description } = profiles[profile];
  return {
    schema: "https://neo4j.com/docs/ontology-graph-spec/2.0.0/schema.json",
    id: "spatially-relate-" + profile, version: "1", name, description,
    nodes: Object.create(null),
    relationships: Object.create(null),
    extensions: { custom: {
      managedBy: "spatially-relate", profile, discovery,
      convention: "https://github.com/johnymontana/spatially-relate/blob/main/docs/conventions.md",
    } },
  };
}

function nodeFor(profile, label) {
  if (!Object.hasOwn(nodes, label)) return { description: "Source label in this store.", properties: {} };
  if (profile === "osm-to-graph" && label === "Place") {
    return {
      description: "Tagged OpenStreetMap node. The key is n followed by the source node id. Additional tags are string properties.",
      properties: structuredClone({ ...geometry, ...osm }),
    };
  }
  if (profile === "parcel-to-graph" && label === "Parcel") {
    return {
      description: "One piece of land as a land or tax office records it. Its source can publish a polygon or only a point.",
      properties: structuredClone({ ...geometry, ...parcel }),
    };
  }
  const entry = structuredClone(nodes[label]);
  if (profile === "warehouse") {
    if (entry.properties.loc) {
      delete entry.properties.srid;
      delete entry.properties.sourceSrid;
      entry.properties.loc.description = "Cartesian point in warehouse metres (SRID 7203).";
      entry.properties.geom.description = "WKT in local metres, rounded to millimetres.";
      entry.properties.bbox.description = "Local minX, minY, maxX, maxY bounds in metres.";
    }
    if (label === "StopTime") {
      entry.description = "Robot reservation at a waypoint. Times are seconds from the start of the plan.";
      const p = entry.properties;
      p.tripKey.description = p.routeKey.description = "Robot id.";
      p.stopKey.description = "Key of the reserved Waypoint.";
      p.arrivesS.description = "Arrival time in seconds from the start of the plan.";
      p.departsS.description = "Release time in seconds from the start of the plan.";
    }
  }
  return entry;
}

// Graph Spec ids must be distinct even when one type joins several label
// pairs, e.g. PART_OF for administrative hierarchies and GTFS stations.
function addEdge(doc, src, type, dst, properties) {
  const entries = doc.relationships;
  let id = type;
  for (let i = 2; Object.hasOwn(entries, id); i++) {
    if (entries[id].type === type && entries[id].from.node === src && entries[id].to.node === dst) return;
    id = type + "_" + i;
  }
  const def = Object.hasOwn(relationships, type) ? structuredClone(relationships[type]) :
    { description: "Directed relationship in this store.", properties: {} };
  if (type === "PART_OF") {
    if (src === "Stop") def.description = "GTFS platform or stop to its parent station.";
    if (src === "Division") def.description = "Administrative child to its direct parent, including ancestors represented by stubs.";
  }
  if (type === "ADJACENT" && src === "H3Cell") {
    def.description = "Neighbouring occupied cells at the same resolution. Both directions are present.";
    def.properties = {};
  }
  if (properties) def.properties = observed(properties, { ...spatialMeasures, ...def.properties });
  entries[id] = { ...def, type, from: { node: src }, to: { node: dst } };
}

/** A command's vocabulary or a complete pack, including unloaded parts.
 * Building this document never opens a database or runs a query. */
export function spatialOntology(profile = "all") {
  const doc = empty(profile, "template");
  const { labels, edges } = profiles[profile];
  for (const label of new Set([...labels, ...edges.flatMap(([a, , b]) => [a, b])])) {
    doc.nodes[label] = { label, ...nodeFor(profile, label) };
  }
  for (const triple of edges) addEdge(doc, ...triple);
  return doc;
}

const graphCounts = "CALL db.stats.retrieve('GRAPH COUNTS') YIELD data " +
  "RETURN data.nodes AS nodes, data.relationships AS edges";
const endpoints = "CALL db.schema.visualization(false) YIELD relationships " +
  "UNWIND relationships AS r RETURN startNode(r).name AS src, type(r) AS kind, endNode(r).name AS dst";
const ident = (name) => "`" + name.replaceAll("`", "``") + "`";
const sampleSize = 16;
const scanLimit = 10000;
const scalar = /^(BOOLEAN|DATE|DURATION|FLOAT|INTEGER|LOCAL DATETIME|LOCAL TIME|POINT|STRING|ZONED DATETIME|ZONED TIME)$/;

function normalized(types, known) {
  const found = new Set(types.map((t) => t.replaceAll(" NOT NULL", "")));
  if (found.has("LIST<NOTHING>")) {
    if (found.size === 1 && known?.startsWith("LIST<")) return known;
    if (found.size > 1 && [...found].every((t) => t.startsWith("LIST<"))) found.delete("LIST<NOTHING>");
  }
  const [type] = found;
  if (found.size === 1 && (scalar.test(type) || scalar.test(/^LIST<(.+)>$/.exec(type)?.[1]))) return type;
  return found.size && [...found].every((t) => t.startsWith("LIST<")) ? "LIST<ANY>" : "ANY";
}

function observed(properties, definitions) {
  const result = Object.create(null);
  for (const [name, types] of properties) {
    const known = Object.hasOwn(definitions, name) ? definitions[name] : null;
    const h3 = /^h3r([0-9]|1[0-5])$/.exec(name);
    const description = h3 ? "H3 index of the representative point at resolution " + h3[1] + "." :
      name.startsWith("raw_") ? "Preserved source field, with nested structures encoded as JSON." :
      name.startsWith("src_") ? "Source attribute renamed to protect a convention property." :
      "Additional attribute observed on this source.";
    // A sample cannot establish uniqueness, required fields or closed enums.
    const type = normalized(types, known?.type);
    result[name] = { type, description: known?.description ?? description };
  }
  return result;
}

function record(map, name, types) {
  if (name == null) return;
  if (!map.has(name)) map.set(name, []);
  map.get(name).push(...types);
}

function inspectSchema(query, labels, kinds, edges) {
  const nodeRows = query("CALL db.schema.nodeTypeProperties()");
  for (const row of nodeRows) {
    for (const label of row.nodeLabels) record(labels.get(label), row.propertyName, row.propertyTypes);
  }
  for (const row of query("CALL db.schema.relTypeProperties()")) {
    // Relate renders each type as [:TYPE].
    record(kinds.get(row.relType.slice(2, -1)), row.propertyName, row.propertyTypes);
  }
  for (const { src, kind, dst } of query(endpoints)) edges.push([src, kind, dst]);
  return labels.has("Connector") && nodeRows.every((row) =>
    !row.nodeLabels.includes("Connector") || row.nodeLabels.includes("Junction"));
}

function sampleSchema(query, labels, kinds, edges) {
  // Return keys, types and endpoint labels only. No feature values (in
  // particular multi-megabyte WKT strings) cross the JS/WASM boundary.
  for (const [label, properties] of labels) {
    const rows = query("MATCH (n:" + ident(label) + ") WITH n LIMIT " + sampleSize +
      " RETURN DISTINCT [k IN keys(n) | [k, valueType(n[k])]] AS fields");
    for (const row of rows) for (const [k, type] of row.fields) record(properties, k, [type]);
  }
  for (const [kind, properties] of kinds) {
    const rows = query("MATCH (a)-[r:" + ident(kind) + "]->(b) WITH a, r, b LIMIT " + sampleSize +
      " RETURN DISTINCT labels(a) AS src, labels(b) AS dst, [k IN keys(r) | [k, valueType(r[k])]] AS fields");
    for (const row of rows) {
      for (const [k, type] of row.fields) record(properties, k, [type]);
      for (const src of row.src) for (const dst of row.dst) edges.push([src, kind, dst]);
    }
  }
}

/** Describe a live RelateDb, including caller-defined labels, edges and
 * additional properties. Large graphs sample at most 16 records per label
 * and relationship type. Set exact to scan every entity, including
 * infrequent properties or endpoint pairs that a sample could miss. */
export function storeOntology(db, profile = "workspace", { exact = false } = {}) {
  const doc = empty(profile, "exact");
  function query(statement) {
    const result = JSON.parse(db.execute(statement, null, { readOnly: true }));
    if (result.error) throw new Error(result.error);
    return result.rows;
  }
  const [counts] = query(graphCounts);
  const labels = new Map(counts.nodes.slice(1).map(({ label }) => [label, new Map()]));
  const kinds = new Map(counts.edges.slice(1).map(({ relationshipType }) => [relationshipType, new Map()]));
  const edges = [];
  let connectorsAreJunctions = false;
  if (!exact && counts.nodes[0].count + counts.edges[0].count > scanLimit) {
    doc.extensions.custom.discovery = "sample";
    doc.extensions.custom.sampleSize = sampleSize;
    sampleSchema(query, labels, kinds, edges);
  } else {
    connectorsAreJunctions = inspectSchema(query, labels, kinds, edges);
  }
  for (const [label, fields] of labels) {
    const def = nodeFor(profile, label);
    const spatial = fields.has("geom") || fields.has("loc");
    if (!Object.hasOwn(nodes, label) && spatial) {
      def.description = fields.has("frame")
        ? "Spatial features in a named local frame. Measure distances on the plane in metres."
        : "Spatial features under a source-defined label. Use loc for proximity and geom for full geometry.";
    }
    doc.nodes[label] = {
      label, description: def.description,
      properties: observed(fields, spatial ? { ...geometry, ...def.properties } : def.properties),
    };
  }
  if (connectorsAreJunctions) doc.nodes.Connector.labels = { implied: ["Junction"] };
  for (const [src, kind, dst] of edges) addEdge(doc, src, kind, dst, kinds.get(kind));
  return doc;
}
