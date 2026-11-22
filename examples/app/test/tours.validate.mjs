// Validates the committed tour definitions (src/tours.ts) against an
// in-memory `@relate/relate-wasm` store: every prebuilt query in every tour
// must execute without error (a syntax/semantic check), and queries of the
// tours pinned to the `fixtures` store must return rows against the fixtures
// replay script (public/stores/fixtures.cypher).
//
// Run from examples/app: `npm run test:tours` (needs `npm ci` first).
// Exits non-zero and lists every failing query on failure.

import { createRequire } from "node:module";
import { readFileSync, mkdtempSync } from "node:fs";
import { execFileSync } from "node:child_process";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { pathToFileURL } from "node:url";

const appRoot = new URL("..", import.meta.url).pathname;

// The relate-geo-web node-test pattern (crates/relate-geo-web/js/relate.js):
// `init()` fetches the .wasm over HTTP, so node loads it from disk instead.
const require = createRequire(`${appRoot}/`);
const relate = require("@relate/relate-wasm");
relate.initSync(
  new WebAssembly.Module(
    readFileSync(require.resolve("@relate/relate-wasm/relate_bg.wasm")),
  ),
);

// src/tours.ts is TypeScript with extensionless imports; bundle it with the
// esbuild vite already depends on, then import the bundle.
const bundle = join(mkdtempSync(join(tmpdir(), "tours-")), "tours.mjs");
execFileSync(join(appRoot, "node_modules", ".bin", "esbuild"), [
  join(appRoot, "src", "tours.ts"),
  "--bundle",
  "--format=esm",
  `--outfile=${bundle}`,
]);
const { TOURS } = await import(pathToFileURL(bundle).href);

// The fixtures store, replayed the way the worker does it (one statement per
// line, `//` header comments stripped, `;`-terminated).
const script = readFileSync(
  join(appRoot, "public", "stores", "fixtures.cypher"),
  "utf8",
);
const statements = script
  .split("\n")
  .map((line) => line.trim())
  .filter((line) => line !== "" && !line.startsWith("//"));
const db = new relate.RelateDb();
const REPLAY_CHUNK = 25; // the worker's chunk size (src/worker.ts)
for (let i = 0; i < statements.length; i += REPLAY_CHUNK) {
  for (const wire of db.executeScript(
    statements.slice(i, i + REPLAY_CHUNK).join("\n"),
    null,
  )) {
    const env = JSON.parse(wire);
    if (env.error) throw new Error(`fixtures replay failed: ${env.error}`);
  }
}
const loaded = JSON.parse(db.execute("MATCH (n) RETURN count(n) AS n", null));
console.log(`fixtures replayed: ${loaded.rows[0].n} nodes`);

let failures = 0;
let checked = 0;
for (const tour of TOURS) {
  for (const [i, step] of tour.steps.entries()) {
    checked += 1;
    const env = JSON.parse(db.execute(step.query, null));
    if (env.error) {
      failures += 1;
      console.error(`FAIL ${tour.id} step ${i} (${step.title}): ${env.error}`);
      continue;
    }
    if (tour.store === "fixtures" && env.rows.length === 0) {
      failures += 1;
      console.error(
        `FAIL ${tour.id} step ${i} (${step.title}): no rows on the fixtures store`,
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
