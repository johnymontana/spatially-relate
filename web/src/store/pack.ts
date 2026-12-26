/** Store packs: how a store built by the CLI reaches the browser.
 *
 * A pack (`examples/tools/dump_pack.py`) is a directory of static files:
 * `manifest.json`, and one JSON Lines part per node label set and per
 * (start label, relationship type, end label). A part loads through the
 * engine's public API in batches (`UNWIND $rows AS row …`), and only the
 * parts something needs are loaded: a story's queries, a layer switched
 * on, a statement typed into the console.
 *
 * This module is the format's reader: the manifest's types, the statement
 * that loads each part, and which parts a set of names resolves to. It has
 * no browser or engine dependency, so the worker and the Node tour
 * validator share it. */

export const PACK_FORMAT = 1;

/** Rows per `execute` call. */
export const BATCH = 2000;

export interface PackPart {
  /** `n:<Label>[:<Label>…]` or `r:<From>-<TYPE>-<To>`. */
  id: string;
  kind: "node" | "rel";
  count: number;
  file: string;
  bytes: number;
  decodedBytes?: number;
  sha256?: string;
  /** Every property name its rows carry. */
  properties?: string[];
  /** Properties to rebuild as points: name → CRS. */
  points: Record<string, string>;
  /** Properties to rebuild as temporals: name → datetime |
   * localdatetime | date | time | localtime (the constructor to call). */
  temporals: Record<string, string>;
  // Node parts.
  labels?: string[];
  /** Rows carrying a `loc` or a `geom`. */
  located?: number;
  // Relationship parts.
  type?: string;
  from?: string;
  to?: string;
  withGeom?: number;
  drawable?: boolean;
  /** The node parts holding its endpoints. */
  needs?: string[];
}

export interface PackManifest {
  format: number;
  revision?: string;
  store: string;
  nodes: number;
  relationships: number;
  bytes: number;
  parts: PackPart[];
  credits?: {
    review: string;
    layers: Record<string, string[]>;
    sources: Record<string, {provider: string; source: string; revision: string; terms: string}>;
  };
  timetable?: import("./timetable").TimetableCoverage;
  walkshed?: import("../walkshed").Walkshed;
}

function ident(name: string): string {
  return "`" + name.replace(/`/g, "``") + "`";
}

/** The `SET` items that turn a row's encoded points and temporals back
 * into values: `target.<p> = point({…})`, with a null staying null. */
function rebuilds(part: PackPart, target: string, source: string): string {
  const items: string[] = [];
  for (const [name, crs] of Object.entries(part.points)) {
    const v = `${source}.${ident(name)}`;
    const xy = crs.startsWith("wgs-84")
      ? `longitude: ${v}[0], latitude: ${v}[1]`
      : `x: ${v}[0], y: ${v}[1]`;
    const z = crs.endsWith("-3d")
      ? `, ${crs.startsWith("wgs-84") ? "height" : "z"}: ${v}[2]`
      : "";
    items.push(
      `${target}.${ident(name)} = CASE WHEN ${v} IS NULL THEN null ELSE point({${xy}${z}}) END`,
    );
  }
  for (const [name, kind] of Object.entries(part.temporals)) {
    const v = `${source}.${ident(name)}`;
    items.push(
      `${target}.${ident(name)} = CASE WHEN ${v} IS NULL THEN null ELSE ${kind}(${v}) END`,
    );
  }
  return items.map((i) => `, ${i}`).join("");
}

function labelPattern(part: PackPart): string {
  return (part.labels ?? []).map((l) => `:${ident(l)}`).join("");
}

/** The statement that loads one batch of a part (binds `$rows`). A node
 * part that is being loaded into an empty label is created; one that is
 * already partly there is merged on `key`. */
export function loadStatement(part: PackPart, merge: boolean): string {
  if (part.kind === "node") {
    const head = merge
      ? `MERGE (n${labelPattern(part)} {key: row.key})`
      : `CREATE (n${labelPattern(part)})`;
    return `UNWIND $rows AS row ${head} SET n = row${rebuilds(part, "n", "row")}`;
  }
  return (
    `UNWIND $rows AS row MATCH (a:${ident(part.from!)} {key: row.a}) ` +
    `MATCH (b:${ident(part.to!)} {key: row.b}) ` +
    `CREATE (a)-[r:${ident(part.type!)}]->(b) SET r = row.p${rebuilds(part, "r", "row.p")}`
  );
}

/** How many of the part's rows the store holds already (column `n`). */
export function countStatement(part: PackPart): string {
  if (part.kind === "node") {
    return (
      `MATCH (n${labelPattern(part)}) WHERE size(labels(n)) = ${part.labels!.length} ` +
      "RETURN count(n) AS n"
    );
  }
  return (
    `MATCH (:${ident(part.from!)})-[r:${ident(part.type!)}]->(:${ident(part.to!)}) ` +
    "RETURN count(r) AS n"
  );
}

/** Drop a relationship part's rows (a half-loaded part starts over:
 * relationships have no key to merge on). */
export function clearStatement(part: PackPart): string {
  return (
    `MATCH (:${ident(part.from!)})-[r:${ident(part.type!)}]->(:${ident(part.to!)}) DELETE r`
  );
}

/** The indexes a node part wants before it loads: the key lookup every
 * relationship part matches its endpoints with, and the point index
 * behind bounding-box reads. */
export function indexStatements(part: PackPart): string[] {
  if (part.kind !== "node") return [];
  const label = part.labels![0];
  const out = [
    `CREATE INDEX ${ident(`${label}_key`)} IF NOT EXISTS FOR (n:${ident(label)}) ON (n.key)`,
  ];
  if ((part.located ?? 0) > 0 && part.points.loc) {
    out.push(
      `CREATE POINT INDEX ${ident(`${label}_loc`)} IF NOT EXISTS FOR (n:${ident(label)}) ON (n.loc)`,
    );
  }
  return out;
}

/** The parts behind a set of names — a part id, a label, or a
 * relationship type — with the node parts their relationships need,
 * nodes first. An unknown name resolves to nothing.
 *
 * A relationship type can join several label pairs, each its own part.
 * When the names also say which labels are involved, only the parts
 * between those labels are taken: `(:Place)-[:IN_WALKSHED]->(:Isochrone)`
 * does not load the parcels that are in a walk-shed too. */
export function resolveParts(manifest: PackManifest, names: Iterable<string>): PackPart[] {
  const named = new Set(names);
  const byId = new Map(manifest.parts.map((p) => [p.id, p]));
  // An endpoint is recorded by its node part's first label; that part's
  // other labels name the same nodes.
  const aliases = new Map<string, Set<string>>();
  for (const part of manifest.parts) {
    if (part.kind !== "node") continue;
    const known = aliases.get(part.labels![0]) ?? new Set<string>();
    for (const label of part.labels!) known.add(label);
    aliases.set(part.labels![0], known);
  }
  const isNamed = (anchor: string): boolean =>
    [...(aliases.get(anchor) ?? [anchor])].some((label) => named.has(label));

  const wanted = new Set<string>();
  const add = (part: PackPart): void => {
    for (const need of part.needs ?? []) {
      if (byId.has(need)) wanted.add(need);
    }
    wanted.add(part.id);
  };
  for (const name of named) {
    const exact = byId.get(name);
    if (exact) {
      add(exact);
      continue;
    }
    for (const part of manifest.parts) {
      if (part.kind === "node" && part.labels!.includes(name)) add(part);
    }
    const ofType = manifest.parts.filter((p) => p.kind === "rel" && p.type === name);
    const both = ofType.filter((p) => isNamed(p.from!) && isNamed(p.to!));
    const either = ofType.filter((p) => isNamed(p.from!) || isNamed(p.to!));
    for (const part of both.length > 0 ? both : either.length > 0 ? either : ofType) add(part);
  }
  // Manifest order is nodes first, then relationships.
  return manifest.parts.filter((p) => wanted.has(p.id));
}

/** Which parts a store holds already, from two counts of what is in it
 * (`MATCH (n) RETURN labels(n), count(*)` and the same per relationship
 * pattern): a reopened store knows what it loaded before. */
export function partsHeld(
  manifest: PackManifest,
  nodeCounts: Array<{ labels: string[]; n: number }>,
  relCounts: Array<{ a: string[]; t: string; b: string[]; n: number }>,
): string[] {
  const nodes = new Map<string, number>();
  for (const row of nodeCounts) {
    const id = `n:${[...row.labels].sort().join(":")}`;
    nodes.set(id, (nodes.get(id) ?? 0) + Number(row.n));
  }
  const rels = new Map<string, number>();
  for (const row of relCounts) {
    const id = `r:${[...row.a].sort()[0]}-${row.t}-${[...row.b].sort()[0]}`;
    rels.set(id, (rels.get(id) ?? 0) + Number(row.n));
  }
  return manifest.parts
    .filter((p) => ((p.kind === "node" ? nodes : rels).get(p.id) ?? 0) >= p.count)
    .map((p) => p.id);
}

/** The `:Label` and `:TYPE` names a Cypher statement mentions (string
 * literals and comments skipped): what a query needs loaded. */
export function namesInQuery(cypher: string): string[] {
  const bare = cypher
    .replace(/\/\/[^\n]*/g, " ")
    .replace(/\/\*[\s\S]*?\*\//g, " ")
    .replace(/'(?:[^'\\]|\\.)*'|"(?:[^"\\]|\\.)*"/g, " ");
  const names = new Set<string>();
  // After a `(`, `[`, a variable, or another label: `:Name`, `:`Name``,
  // and the `|` alternation of relationship types.
  const re = /[:|]\s*(?:`([^`]+)`|([A-Za-z_][A-Za-z0-9_]*))/g;
  let m: RegExpExecArray | null;
  while ((m = re.exec(bare)) !== null) names.add(m[1] ?? m[2]);
  return [...names];
}

/** Split a part's text stream into batches of parsed rows. */
export async function* rowBatches(
  chunks: AsyncIterable<string>,
  batch = BATCH,
): AsyncGenerator<unknown[]> {
  let pending = "";
  let rows: unknown[] = [];
  for await (const chunk of chunks) {
    pending += chunk;
    let at: number;
    while ((at = pending.indexOf("\n")) >= 0) {
      const line = pending.slice(0, at);
      pending = pending.slice(at + 1);
      if (line.length > 0) rows.push(JSON.parse(line));
      if (rows.length >= batch) {
        yield rows;
        rows = [];
      }
    }
  }
  if (pending.trim().length > 0) rows.push(JSON.parse(pending));
  if (rows.length > 0) yield rows;
}

/** The engine handle a part loads through (`RelateDb.execute`). */
export interface Engine {
  execute(query: string, paramsJson?: string | null): string;
}

function run(db: Engine, statement: string, params?: unknown): Record<string, unknown>[] {
  const env = JSON.parse(db.execute(statement, params ? JSON.stringify(params) : null)) as {
    rows: Record<string, unknown>[];
    error: string | null;
  };
  if (env.error) throw new Error(env.error);
  return env.rows;
}

/** Load one part unless the store holds it already. `text` yields the
 * part file's decoded text. Returns the rows loaded (0 when it was there). */
export async function ensurePart(
  db: Engine,
  part: PackPart,
  text: () => AsyncIterable<string>,
  onRows?: (done: number) => void,
): Promise<number> {
  const existing = Number(run(db, countStatement(part))[0]?.n ?? 0);
  if (existing >= part.count) return 0;
  // A relationship part that stopped half-way starts over.
  if (part.kind === "rel" && existing > 0) run(db, clearStatement(part));
  for (const ddl of indexStatements(part)) run(db, ddl);
  const statement = loadStatement(part, part.kind === "node" && existing > 0);
  let done = 0;
  for await (const rows of rowBatches(text())) {
    run(db, statement, { rows });
    done += rows.length;
    onRows?.(done);
  }
  const stored = Number(run(db, countStatement(part))[0]?.n ?? 0);
  if (done !== part.count || stored !== part.count) {
    throw new Error(part.id + " expected " + part.count + " rows, read " + done + ", stored " + stored);
  }
  return done;
}
