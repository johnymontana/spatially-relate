// Validates the committed tour definitions (src/tours.ts) against an
// in-memory `@relate/relate-wasm` store: every prebuilt query in every tour
// must execute without error (a syntax/semantic check), and queries of the
// tours pinned to a committed store (`fixtures`, `warehouse`) must return rows
// against that store's pack (public/stores/<id>/), loaded the way the worker
// loads it.
//
// Run from web/: `npm run test:tours` (needs `npm ci` first).
// Exits non-zero and lists every failing query on failure.

import { createRequire } from "node:module";
import { readFileSync, mkdtempSync } from "node:fs";
import { execFileSync } from "node:child_process";
import { gunzipSync } from "node:zlib";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { pathToFileURL } from "node:url";

const appRoot = new URL("..", import.meta.url).pathname;

// The relate-geo-web node-test pattern (crates/relate-geo-web/js/relate.js):
// `init()` fetches the .wasm over HTTP, so node loads it from disk instead.
const require = createRequire(`${appRoot}/`);
const relate = require("@relate/relate-wasm");
relate.initSync({
  module: new WebAssembly.Module(
    readFileSync(require.resolve("@relate/relate-wasm/relate_bg.wasm")),
  ),
});

// src/tours.ts and src/store/pack.ts are TypeScript with extensionless
// imports; bundle them with the esbuild vite already depends on, then import
// the bundles.
const outdir = mkdtempSync(join(tmpdir(), "tours-"));
execFileSync(join(appRoot, "node_modules", ".bin", "esbuild"), [
  join(appRoot, "src", "tours.ts"),
  join(appRoot, "src", "store", "pack.ts"),
  "--bundle",
  "--format=esm",
  `--outdir=${outdir}`,
]);
const { TOURS } = await import(pathToFileURL(join(outdir, "tours.js")).href);
const { ensurePart, namesInQuery, resolveParts } = await import(
  pathToFileURL(join(outdir, "store", "pack.js")).href
);

// The committed stores, each loaded from its pack by the shared loader
// (src/store/pack.ts): the same statements the worker runs. Tours of a
// store that is not committed (pdx, h3-fusion) are checked for syntax
// against the fixtures store.
const COMMITTED = ["fixtures", "warehouse", "borders"];
const stores = new Map();
for (const id of COMMITTED) {
  const packDir = join(appRoot, "public", "stores", id);
  const manifest = JSON.parse(readFileSync(join(packDir, "manifest.json"), "utf8"));
  const db = new relate.RelateDb();
  for (const part of manifest.parts) {
    const bytes = readFileSync(join(packDir, part.file));
    const text = (part.file.endsWith(".gz") ? gunzipSync(bytes) : bytes).toString("utf8");
    await ensurePart(db, part, async function* () {
      yield text;
    });
  }
  const loaded = JSON.parse(db.execute("MATCH (n) RETURN count(n) AS n", null));
  if (loaded.rows[0].n !== manifest.nodes) {
    console.error(`the ${id} pack loaded ${loaded.rows[0].n} of ${manifest.nodes} nodes`);
    process.exit(1);
  }
  console.log(`${id} loaded: ${loaded.rows[0].n} nodes`);
  const drawable = new Set();
  for (const part of manifest.parts) {
    if (part.kind === "node") for (const label of part.labels) drawable.add(`n:${label}`);
    else if (part.drawable) drawable.add(`r:${part.type}`);
  }
  stores.set(id, { db, manifest, drawable });
}
const db = stores.get("fixtures").db;

// A tour query on a committed store must name only parts its pack has:
// the app loads what a query names, and a typo would silently load nothing.
for (const tour of TOURS.filter((t) => stores.has(t.store))) {
  const { manifest } = stores.get(tour.store);
  for (const step of tour.steps) {
    const names = namesInQuery(step.query);
    const known = resolveParts(manifest, names);
    if (names.length > 0 && known.length === 0) {
      console.error(`FAIL ${tour.id} (${step.title}): names no part of the pack: ${names}`);
      process.exit(1);
    }
  }
}

// A step's view directives: layer ids have the app's shape, and on a
// committed store every one names something the pack can draw (or a
// result layer a tool writes while the tour runs).
const LAYER_ID = /^[nr]:[A-Za-z_][A-Za-z0-9_]*$/;
const TOOLS = new Set(["morph", "day", "cube", "reach", "route", "transit", "hexagons", "run"]);
const WRITTEN = new Set(["n:Isochrone", "n:RoutePath"]);
let directed = 0;
for (const tour of TOURS) {
  const committed = stores.get(tour.store);
  for (const step of tour.steps) {
    const ids = [...(step.show ?? []), ...(step.hide ?? []), ...Object.keys(step.style ?? {})];
    for (const id of ids) {
      directed += 1;
      if (!LAYER_ID.test(id)) {
        console.error(`FAIL ${tour.id} (${step.title}): '${id}' is not a layer id (n:Label, r:TYPE)`);
        process.exit(1);
      }
      if (committed && !committed.drawable.has(id) && !WRITTEN.has(id)) {
        console.error(`FAIL ${tour.id} (${step.title}): the ${tour.store} pack draws no layer '${id}'`);
        process.exit(1);
      }
    }
    if (step.tool && !TOOLS.has(step.tool.kind)) {
      console.error(`FAIL ${tour.id} (${step.title}): unknown tool '${step.tool.kind}'`);
      process.exit(1);
    }
    if (step.view && !(step.view.center?.length === 2 && Number.isFinite(step.view.zoom))) {
      console.error(`FAIL ${tour.id} (${step.title}): a view needs a center and a zoom`);
      process.exit(1);
    }
  }
}
console.log(`${directed} layer directives checked`);

let failures = 0;
let checked = 0;
for (const tour of TOURS) {
  // A committed store's tour runs against its own store, and must find rows.
  const own = stores.get(tour.store);
  const db = (own ?? stores.get("fixtures")).db;
  for (const [i, step] of tour.steps.entries()) {
    if (step.highlight) {
      checked += 1;
      const drawn = JSON.parse(db.execute(step.highlight, null));
      if (drawn.error) {
        failures += 1;
        console.error(`FAIL ${tour.id} step ${i} highlight: ${drawn.error}`);
      }
    }
    checked += 1;
    const env = JSON.parse(db.execute(step.query, null));
    if (env.error) {
      failures += 1;
      console.error(`FAIL ${tour.id} step ${i} (${step.title}): ${env.error}`);
      continue;
    }
    if (own && env.rows.length === 0) {
      failures += 1;
      console.error(
        `FAIL ${tour.id} step ${i} (${step.title}): no rows on the ${tour.store} store`,
      );
      continue;
    }
    console.log(
      `ok   ${tour.id} step ${i} (${step.title}): ${env.rows.length} rows`,
    );
  }
}
console.log(`${checked} queries checked, ${failures} failed`);
process.exit(failures === 0 ? 0 : 1);
