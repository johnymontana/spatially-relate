// A Cypher box with no server and no kernel behind it.
//
// The page loads the Relate engine compiled to WebAssembly
// (`@relate/relate-wasm`, from jsDelivr), loads the committed `fixtures`
// store pack into an in-memory database in this tab, and runs the statement
// in the box each time it changes.
//
// The pack format is the browser app's (ADR 0016; `web/src/store/pack.ts`
// is its reader). This file carries a small reader of its own for format 1:
// the site is static and does not build against the app's sources.

const ENGINE = "https://cdn.jsdelivr.net/npm/@relate/relate-wasm@1.2.0/relate.js";
const PACK_FORMAT = 1;
const BATCH = 2000;
const MAX_ROWS = 200;

const EXAMPLES = [
  ["What is in the store", "MATCH (n)\nUNWIND labels(n) AS label\nRETURN label, count(*) AS nodes\nORDER BY nodes DESC"],
  [
    "Nearest places",
    "MATCH (p:Place)\nWITH p, point.distance(p.loc, point({longitude: -122.6775, latitude: 45.5189})) AS metres\nRETURN p.name AS place, p.category AS category, round(metres) AS metres\nORDER BY metres\nLIMIT 5",
  ],
  ["Buildings by zone", "MATCH (b:Building)-[:WITHIN]->(z:Zone)\nRETURN z.zone AS zone, z.desc AS description, collect(b.name) AS buildings\nORDER BY zone"],
  [
    "A street, arc by arc",
    "MATCH (a:Junction)-[s:SEGMENT {name: 'Main St'}]->(b:Junction)\nRETURN a.key AS from, b.key AS to, round(s.lengthM, 1) AS metres, s.car AS car, s.foot AS foot\nORDER BY from, to",
  ],
  ["Up the hierarchy", "MATCH (d:Division)-[:PART_OF*]->(parent)\nWHERE NOT (parent)-[:PART_OF]->()\nRETURN d.name AS division, d.subtype AS subtype, parent.name AS top\nORDER BY subtype, division"],
  ["How it was built", "MATCH (r:GeoImportRun)\nRETURN r.tool AS tool, r.status AS status, r.written AS written, r.skipped AS skipped\nORDER BY r.startedAtMs"],
];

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
  return /\b(CREATE|MERGE|SET|DELETE|REMOVE|DROP|FOREACH|LOAD\s+CSV)\b/i.test(bare);
}

function run(db, statement, params) {
  const envelope = JSON.parse(db.execute(statement, params ? JSON.stringify(params) : null));
  if (envelope.error) throw new Error(envelope.error);
  return envelope;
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

async function fetchOk(url) {
  const response = await fetch(url);
  if (!response.ok) throw new Error(`${url.pathname}: HTTP ${response.status}`);
  return response;
}

/** A cell's value as text: scalars plainly, everything else as compact JSON. */
function show(value) {
  if (value === null || value === undefined) return "null";
  if (typeof value === "string") return value;
  if (typeof value === "number" || typeof value === "boolean") return String(value);
  const text = JSON.stringify(value);
  return text.length > 160 ? text.slice(0, 157) + "…" : text;
}

const STYLE = `
.rl { font: 14px/1.45 system-ui, sans-serif; }
.rl textarea { width: 100%; box-sizing: border-box; min-height: 9.5em; font: 13px/1.5 ui-monospace, Menlo, Consolas, monospace;
  padding: 8px 10px; border: 1px solid #b9c0c8; border-radius: 6px; resize: vertical; }
.rl .rl-bar { display: flex; flex-wrap: wrap; gap: 6px; margin: 0 0 8px; }
.rl button { font: inherit; font-size: 13px; padding: 3px 9px; border: 1px solid #b9c0c8; border-radius: 6px; background: #f6f7f8; cursor: pointer; }
.rl button:hover { background: #e9ecef; }
.rl .rl-status { margin: 6px 0; color: #4a5560; min-height: 1.5em; }
.rl .rl-status.rl-error { color: #b42318; white-space: pre-wrap; font-family: ui-monospace, Menlo, Consolas, monospace; font-size: 13px; }
.rl .rl-result { overflow-x: auto; }
.rl table { border-collapse: collapse; font-size: 13px; }
.rl th, .rl td { border: 1px solid #d9dee3; padding: 3px 8px; text-align: left; vertical-align: top; max-width: 34em; overflow-wrap: anywhere; }
.rl th { background: #f1f3f5; }
.rl td.rl-num { text-align: right; font-variant-numeric: tabular-nums; }
`;

/** Build the page inside `root` and start it. */
export async function mount(root) {
  const base = new URL(root.dataset.pack || "app/stores/fixtures/", document.baseURI);
  root.classList.add("rl");
  root.replaceChildren();
  const style = document.createElement("style");
  style.textContent = STYLE;
  const bar = document.createElement("div");
  bar.className = "rl-bar";
  const box = document.createElement("textarea");
  box.spellcheck = false;
  box.setAttribute("aria-label", "Cypher statement");
  const actions = document.createElement("div");
  actions.className = "rl-bar";
  actions.style.marginTop = "8px";
  const runButton = document.createElement("button");
  runButton.textContent = "Run";
  runButton.title = "Run the statement (Ctrl-Enter or Cmd-Enter)";
  const resetButton = document.createElement("button");
  resetButton.textContent = "Reset the store";
  resetButton.title = "Throw the in-memory store away and load the pack again";
  actions.append(runButton, resetButton);
  const about = document.createElement("div");
  about.className = "rl-status";
  const status = document.createElement("div");
  status.className = "rl-status";
  status.setAttribute("role", "status");
  const result = document.createElement("div");
  result.className = "rl-result";
  root.append(style, about, bar, box, actions, status, result);

  const say = (text, error = false) => {
    status.textContent = text;
    status.classList.toggle("rl-error", error);
  };

  let db = null;

  async function load() {
    about.textContent = "Loading the engine and the store…";
    const started = performance.now();
    const engine = await import(ENGINE);
    await engine.default();
    if (db) db.free();
    db = new engine.RelateDb();
    const manifest = await loadPack(db, base);
    const nodes = run(db, "MATCH (n) RETURN count(n) AS n").rows[0].n;
    const rels = run(db, "MATCH ()-[r]->() RETURN count(r) AS n").rows[0].n;
    if (nodes !== manifest.nodes || rels !== manifest.relationships) {
      throw new Error(`the pack lists ${manifest.nodes} nodes and ${manifest.relationships} relationships; ${nodes} and ${rels} loaded`);
    }
    about.textContent = `Store “${manifest.store}”: ${nodes} nodes and ${rels} relationships, loaded into this tab in ${Math.round(performance.now() - started)} ms.`;
    root.dataset.state = "ready";
  }

  function table(envelope) {
    const columns = envelope.columns || [];
    const rows = envelope.rows || [];
    const el = document.createElement("table");
    const head = el.createTHead().insertRow();
    for (const column of columns) {
      const th = document.createElement("th");
      th.textContent = column;
      head.append(th);
    }
    const body = el.createTBody();
    for (const row of rows.slice(0, MAX_ROWS)) {
      const tr = body.insertRow();
      for (const column of columns) {
        const td = tr.insertCell();
        td.textContent = show(row[column]);
        if (typeof row[column] === "number") td.className = "rl-num";
      }
    }
    return el;
  }

  /** Run what is in the box. `live` is a run caused by editing: it does
   * not execute a statement that would change the store. */
  function execute(live) {
    if (!db) return;
    const statement = box.value.trim();
    root.dataset.ran = "";
    if (statement === "") {
      result.replaceChildren();
      say("");
      return;
    }
    if (live && writes(statement)) {
      say("This statement would change the store, so it is not run as you type. Press Run (Ctrl-Enter) to run it once.");
      return;
    }
    const started = performance.now();
    let envelope;
    try {
      envelope = JSON.parse(db.execute(statement, null));
    } catch (error) {
      // A trap in the engine, not a query error: the instance is gone.
      say(`The engine stopped: ${error}. Reset the store to carry on.`, true);
      return;
    }
    const ms = (performance.now() - started).toFixed(1);
    if (envelope.error) {
      // Keep the last good result on screen while a statement is half typed.
      say(envelope.error, true);
      return;
    }
    const rows = envelope.rows || [];
    result.replaceChildren(table(envelope));
    const shown = rows.length > MAX_ROWS ? ` (the first ${MAX_ROWS} shown)` : "";
    const stats = envelope.stats || {};
    const changed = Object.entries(stats).filter(([, n]) => typeof n === "number" && n > 0).map(([k, n]) => `${k.replace(/_/g, " ")} ${n}`);
    say(`${rows.length} row${rows.length === 1 ? "" : "s"}${shown} in ${ms} ms.` + (changed.length ? ` Changed: ${changed.join(", ")}.` : ""));
    root.dataset.ran = statement;
  }

  for (const [label, statement] of EXAMPLES) {
    const button = document.createElement("button");
    button.textContent = label;
    button.addEventListener("click", () => {
      box.value = statement;
      execute(false);
    });
    bar.append(button);
  }

  let timer = 0;
  box.addEventListener("input", () => {
    clearTimeout(timer);
    timer = setTimeout(() => execute(true), 250);
  });
  box.addEventListener("keydown", (event) => {
    if (event.key === "Enter" && (event.ctrlKey || event.metaKey)) {
      event.preventDefault();
      clearTimeout(timer);
      execute(false);
    }
  });
  runButton.addEventListener("click", () => execute(false));
  const start = async () => {
    root.dataset.state = "loading";
    try {
      await load();
      execute(false);
    } catch (error) {
      root.dataset.state = "failed";
      about.textContent = "";
      result.replaceChildren();
      say(
        `Could not start: ${error.message || error}. The page needs the network for the engine (${new URL(ENGINE).host}) ` +
          `and the store pack at ${base.pathname}, which is copied in with the app when the site is rendered.`,
        true,
      );
    }
  };
  resetButton.addEventListener("click", start);

  box.value = EXAMPLES[0][1];
  await start();
}

const root = document.getElementById("relate-live");
if (root) mount(root);
