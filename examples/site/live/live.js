// The part of the live page that is not reactive: load the engine, read a
// store pack into it, run a statement, and find the geometry in a result.
//
// `live.qmd` imports this module from its Observable JS cells, which hold
// everything the reader interacts with (the query box, the examples, the
// result table and the map).
//
// The engine is Relate compiled to WebAssembly (`@relate/relate-wasm`, from
// jsDelivr). The pack format is the browser app's (ADR 0016;
// `web/src/store/pack.ts` is its reader). This file carries a small reader
// of its own for format 1: the site is static and does not build against
// the app's sources.

export const ENGINE = "https://cdn.jsdelivr.net/npm/@relate/relate-wasm@1.7.0/relate.js";
const PACK_FORMAT = 1;
const BATCH = 2000;

const ident = (name) => "`" + String(name).replace(/`/g, "``") + "`";

/** `SET` items that turn a row's encoded points and temporals back into values. */
function rebuilds(part, target, source) {
  const items = [];
  for (const [name, crs] of Object.entries(part.points || {})) {
    const v = `${source}.${ident(name)}`;
    const wgs = crs.startsWith("wgs-84");
    const xy = wgs ? `longitude: ${v}[0], latitude: ${v}[1]` : `x: ${v}[0], y: ${v}[1]`;
    const z = crs.endsWith("-3d") ? `, ${wgs ? "height" : "z"}: ${v}[2]` : "";
    items.push(`${target}.${ident(name)} = CASE WHEN ${v} IS NULL THEN null ELSE point({${xy}${z}}) END`);
  }
  for (const [name, kind] of Object.entries(part.temporals || {})) {
    const v = `${source}.${ident(name)}`;
    items.push(`${target}.${ident(name)} = CASE WHEN ${v} IS NULL THEN null ELSE ${kind}(${v}) END`);
  }
  return items.map((i) => `, ${i}`).join("");
}

/** The statement that loads one batch of a part into an empty store. */
export function loadStatement(part) {
  if (part.kind === "node") {
    const labels = part.labels.map((l) => `:${ident(l)}`).join("");
    return `UNWIND $rows AS row CREATE (n${labels}) SET n = row${rebuilds(part, "n", "row")}`;
  }
  return (
    `UNWIND $rows AS row MATCH (a:${ident(part.from)} {key: row.a}) MATCH (b:${ident(part.to)} {key: row.b}) ` +
    `CREATE (a)-[r:${ident(part.type)}]->(b) SET r = row.p${rebuilds(part, "r", "row.p")}`
  );
}

/** True when a statement would change the store. Comments and quoted text
 * are set aside first, so a keyword inside a string does not count. */
export function writes(statement) {
  const bare = statement
    .replace(/\/\*[\s\S]*?\*\//g, " ")
    .replace(/\/\/[^\n]*/g, " ")
    .replace(/'(?:[^'\\]|\\.)*'/g, "''")
    .replace(/"(?:[^"\\]|\\.)*"/g, '""')
    .replace(/`(?:[^`]|``)*`/g, "``");
  return /\b(CREATE|MERGE|SET|DELETE|REMOVE|DROP|APPLY|FOREACH|LOAD\s+CSV)\b/i.test(bare);
}

/** Run a statement and return the engine's envelope (`columns`, `rows`,
 * `stats`, or `error`). Throws only when the engine itself traps. */
export function execute(db, statement, params, readOnly = false) {
  return JSON.parse(db.execute(statement, params ? JSON.stringify(params) : null, { readOnly }));
}

function run(db, statement, params) {
  const envelope = execute(db, statement, params);
  if (envelope.error) throw new Error(envelope.error);
  return envelope;
}

async function fetchOk(url) {
  const response = await fetch(url);
  if (!response.ok) throw new Error(`${url.pathname}: HTTP ${response.status}`);
  return response;
}

/** Load every part of a pack into `db`: nodes, then key indexes, then relationships. */
async function loadPack(db, base) {
  const manifest = await (await fetchOk(new URL("manifest.json", base))).json();
  if (manifest.format !== PACK_FORMAT) {
    throw new Error(`store pack format ${manifest.format}; this page reads format ${PACK_FORMAT}`);
  }
  const ordered = [...manifest.parts.filter((p) => p.kind === "node"), ...manifest.parts.filter((p) => p.kind !== "node")];
  let indexed = false;
  for (const part of ordered) {
    if (part.kind !== "node" && !indexed) {
      // Relationship rows name their endpoints by key: index the keys first.
      for (const node of manifest.parts.filter((p) => p.kind === "node")) {
        const label = node.labels[0];
        run(db, `CREATE INDEX ${ident(`${label}_key`)} IF NOT EXISTS FOR (n:${ident(label)}) ON (n.key)`);
        if ((node.located || 0) > 0 && node.points && node.points.loc) {
          run(db, `CREATE POINT INDEX ${ident(`${label}_loc`)} IF NOT EXISTS FOR (n:${ident(label)}) ON (n.loc)`);
        }
      }
      indexed = true;
    }
    const response = await fetchOk(new URL(part.file, base));
    // A part is JSON Lines, gzip-compressed unless the pack was dumped --plain.
    const stream = part.file.endsWith(".gz") ? response.body.pipeThrough(new DecompressionStream("gzip")) : response.body;
    const text = await new Response(stream).text();
    const rows = text.split("\n").filter((line) => line.trim() !== "").map((line) => JSON.parse(line));
    const statement = loadStatement(part);
    for (let i = 0; i < rows.length; i += BATCH) run(db, statement, { rows: rows.slice(i, i + BATCH) });
  }
  return manifest;
}

/** A fresh in-memory database with the pack at `base` loaded into it:
 * `{db, name, nodes, relationships, ms}`. Rejects when the engine or the
 * pack cannot be fetched, or when what loaded is not what the pack lists. */
export async function openStore(base) {
  const started = performance.now();
  const engine = await import(ENGINE);
  await engine.default();
  const db = new engine.RelateDb(false, "ontology");
  try {
    const dir = new URL(base, document.baseURI);
    const manifest = await loadPack(db, dir);
    const doc = await (await fetchOk(new URL("../../ontologies/fixtures.json", dir))).text();
    run(db, "CALL db.ontology.set($doc)", { doc });
    const nodes = run(db, "MATCH (n) RETURN count(n) AS n").rows[0].n;
    const relationships = run(db, "MATCH ()-[r]->() RETURN count(r) AS n").rows[0].n;
    if (nodes !== manifest.nodes || relationships !== manifest.relationships) {
      throw new Error(
        `the pack lists ${manifest.nodes} nodes and ${manifest.relationships} relationships; ${nodes} and ${relationships} loaded`,
      );
    }
    return { db, name: manifest.store, revision: manifest.revision ?? "unknown (legacy pack)", nodes, relationships, ms: Math.round(performance.now() - started) };
  } catch (error) {
    db.free();
    throw error;
  }
}

/** A cell's value as text: scalars plainly, a point as its pair, a node or
 * relationship as its labels or type with its key and name, everything
 * else as compact JSON. */
export function show(value) {
  if (value === null || value === undefined) return "null";
  if (typeof value === "string") return value.length > 160 ? value.slice(0, 157) + "…" : value;
  if (typeof value === "number" || typeof value === "boolean") return String(value);
  const xy = position(value);
  if (xy) return `(${xy[0]}, ${xy[1]})`;
  if (value.properties && typeof value.properties === "object" && !Array.isArray(value)) {
    const { key, name } = value.properties;
    const what = [key, name].filter((v) => v !== undefined && v !== null).map((v) => JSON.stringify(v)).join(" ");
    const count = Object.keys(value.properties).length;
    const rest = `${count} propert${count === 1 ? "y" : "ies"}`;
    if (Array.isArray(value.labels)) return `(:${value.labels.join(":")} ${what}, ${rest})`;
    if (typeof value.type === "string") return `[:${value.type} ${what}, ${rest}]`;
  }
  const text = JSON.stringify(value);
  return text.length > 160 ? text.slice(0, 157) + "…" : text;
}

/** The `[longitude, latitude]` of a WGS 84 point value, else null. A point
 * in a local frame (`x`/`y`) has no place on this page's map. */
function position(value) {
  if (value && typeof value === "object" && Number.isFinite(value.longitude) && Number.isFinite(value.latitude)) {
    return [value.longitude, value.latitude];
  }
  return null;
}

/** "x y, x y, …" as positions. */
function coordinates(text) {
  const out = [];
  for (const pair of text.split(",")) {
    const [x, y] = pair.trim().split(/\s+/).map(Number);
    if (Number.isFinite(x) && Number.isFinite(y)) out.push([x, y]);
  }
  return out;
}

/** The parenthesised groups at the top level of a WKT body. */
function groups(body) {
  const out = [];
  let depth = 0;
  let start = -1;
  for (let i = 0; i < body.length; i++) {
    if (body[i] === "(") {
      if (depth === 0) start = i + 1;
      depth += 1;
    } else if (body[i] === ")") {
      depth -= 1;
      if (depth === 0 && start >= 0) out.push(body.slice(start, i));
    }
  }
  return out;
}

/** The convention's WKT (lon/lat order) as `{kind, parts}`: `point` with
 * positions, `line` with lines, `area` with rings (holes are drawn with
 * the even-odd rule). Null for anything else. */
export function parseWkt(text) {
  const match = /^\s*(MULTIPOINT|MULTILINESTRING|MULTIPOLYGON|POINT|LINESTRING|POLYGON)\s*(?:Z\s*)?\(([\s\S]*)\)\s*$/i.exec(text);
  if (!match) return null;
  const type = match[1].toUpperCase();
  const body = match[2];
  let kind;
  let parts;
  if (type === "POINT") [kind, parts] = ["point", coordinates(body).map((p) => [p])];
  else if (type === "MULTIPOINT") [kind, parts] = ["point", coordinates(body.replace(/[()]/g, "")).map((p) => [p])];
  else if (type === "LINESTRING") [kind, parts] = ["line", [coordinates(body)]];
  else if (type === "MULTILINESTRING") [kind, parts] = ["line", groups(body).map(coordinates)];
  else if (type === "POLYGON") [kind, parts] = ["area", groups(body).map(coordinates)];
  else [kind, parts] = ["area", groups(body).flatMap((polygon) => groups(polygon).map(coordinates))];
  parts = parts.filter((part) => part.length > 0);
  return parts.length ? { kind, parts } : null;
}

/** What one value has to draw: a point value, a WKT string, or a node or
 * relationship carrying the convention's `geom` or `loc`. */
function shapeOf(value) {
  if (typeof value === "string") return /^\s*(MULTI)?(POINT|LINESTRING|POLYGON)/i.test(value) ? parseWkt(value) : null;
  const xy = position(value);
  if (xy) return { kind: "point", parts: [[xy]] };
  const props = value && typeof value === "object" && value.properties;
  if (props) {
    return (typeof props.geom === "string" && parseWkt(props.geom)) || shapeOf(props.loc);
  }
  return null;
}

/** The located rows of a result: one `{row, kind, parts, label}` per row
 * that has a geometry in any column (the first one found). The label is
 * the row's first text value that is not itself a geometry. */
export function shapes(envelope) {
  const out = [];
  const columns = envelope.columns || [];
  (envelope.rows || []).forEach((row, index) => {
    let shape = null;
    let label = null;
    for (const column of columns) {
      const value = row[column];
      const found = shape ? null : shapeOf(value);
      if (found) {
        shape = found;
        const props = value && value.properties;
        if (props && label === null) label = props.name || props.key || null;
      } else if (label === null && typeof value === "string" && !/^\s*(MULTI)?(POINT|LINESTRING|POLYGON)/i.test(value)) {
        label = value;
      }
    }
    if (shape) out.push({ row: index, ...shape, label: label === null ? `row ${index + 1}` : String(label) });
  });
  return out;
}

/** A flat projection framed on some shapes: degrees to a drawing at most
 * `maxWidth` by `maxHeight`, a degree of longitude shortened by the cosine
 * of the middle latitude. The frame is the shapes' extent with a margin
 * round it (a share of the extent, and never less than about 70 m), so a
 * single point still has surroundings. Returns `{width, height, project}`. */
export function fit(all, maxWidth, maxHeight, margin = 0.3) {
  let west = Infinity;
  let south = Infinity;
  let east = -Infinity;
  let north = -Infinity;
  for (const shape of all) {
    for (const part of shape.parts) {
      for (const [x, y] of part) {
        if (x < west) west = x;
        if (x > east) east = x;
        if (y < south) south = y;
        if (y > north) north = y;
      }
    }
  }
  if (!Number.isFinite(west)) return { width: 0, height: 0, project: () => [0, 0] };
  const k = Math.cos(((south + north) / 2) * (Math.PI / 180));
  const least = 0.00065;
  const padY = Math.max((north - south) * margin, least);
  const padX = Math.max((east - west) * margin, least / k);
  west -= padX;
  east += padX;
  south -= padY;
  north += padY;
  const scale = Math.min(maxWidth / ((east - west) * k), maxHeight / (north - south));
  return {
    width: Math.round((east - west) * k * scale),
    height: Math.round((north - south) * scale),
    project: ([x, y]) => [(x - west) * k * scale, (north - y) * scale],
  };
}

/** An SVG path for a line or the rings of an area. */
export function path(parts, project, closed) {
  return parts
    .map((part) => part.map((p, i) => `${i ? "L" : "M"}${project(p).map((v) => v.toFixed(1)).join(",")}`).join("") + (closed ? "Z" : ""))
    .join("");
}
