// Exercise the public package boundary (exports, .d.ts, emitted WASM URLs and
// OPFS) using this app's existing Vite, TypeScript and Playwright dependencies.
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { cpSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { roadside } from "./test-roadside.mjs";
import { join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { chromium } from "@playwright/test";
import { build, preview } from "vite";
import { readdirSync as listAssets } from "node:fs";
import { testRaster } from "./test-raster.mjs";
import { testModules } from "./test-modules.mjs";
import { testLocal } from "./test-local.mjs";

const pkg = fileURLToPath(new URL("../../browser/", import.meta.url));
const root = mkdtempSync(join(tmpdir(), "spatial-consumer-"));
let browser, server;
try {
  // A consumer outside the repository cannot accidentally use undeclared
  // dependencies or files excluded from the tarball.
  const archive = process.argv[2] ? resolve(process.argv[2]) : join(root, execFileSync("npm", ["pack", "--ignore-scripts", "--silent", "--pack-destination", root],
    { cwd: pkg, encoding: "utf8" }).trim());
  writeFileSync(join(root, "package.json"), '{"name":"consumer","private":true,"type":"module"}');
  execFileSync("npm", ["install", "--prefer-offline", "--ignore-scripts", "--no-fund", "--no-audit",
    archive], { cwd: root, stdio: "inherit" });
  if (process.env.SPATIAL_PARITY === "1") {
    const web = join(pkg, "../web");
    execFileSync(process.execPath, ["scripts/test-guide-snippets.mjs", root],
      {cwd:web, stdio:"inherit"});
  }
  cpSync(join(pkg, "../examples/route-worker.ts"), join(root, "route-worker.ts"));
  for (const file of ["scenarios.mjs", "scenarios.worker.mjs"]) {
    cpSync(join(pkg, "../examples/routing", file), join(root, file));
  }
  for (const file of ["preview.mjs", "preview.worker.mjs"]) {
    cpSync(join(pkg, "../examples/predicates", file), join(root, file));
  }
  cpSync(join(pkg, "test/consumer.ts"), join(root, "consumer.ts"));
  cpSync(join(pkg, "example/review.ts"),join(root,"review.ts"));
  cpSync(join(pkg, "../fixtures"), join(root, "public/fixtures"), { recursive: true });
  if (process.env.SPATIAL_PARITY === "1") {
    cpSync(join(pkg, "../examples/roadside/public"), join(root,"public"), {recursive:true});
    cpSync(join(pkg, "../tests/parity"), join(root,"parity"), {recursive:true});
    execFileSync(process.execPath, ["parity/replay.mjs", resolve(pkg,"..")], {cwd:root,stdio:"inherit"});
  }
  writeFileSync(join(root, "index.html"), '<script type="module" src="/main.js"></script>');
  const main = `
    const worker = new Worker(new URL("./consumer.ts", import.meta.url), { type: "module" });
    worker.onmessage = ({ data }) => { worker.terminate(); window.answer = data; };
    worker.onerror = (event) => { window.answer = { error: event.message || "Worker failed" }; };
  `;
  writeFileSync(join(root, "main.js"), main + `
    window.scenarios = () => new Promise((resolve, reject) => {
      const job = new Worker(new URL("./scenarios.worker.mjs", import.meta.url), { type: "module" });
      job.onmessage = ({data}) => { job.terminate(); resolve(data); };
      job.onerror = event => { job.terminate(); reject(Error(event.message)); };
    });
    window.compare = async () => {
      const load = async name => new File([await (await fetch("/fixtures/predicates/" + name)).blob()], name);
      const left = await load("items.csv"), right = await load("zone.csv");
      return new Promise((resolve, reject) => {
        const job = new Worker(new URL("./preview.worker.mjs", import.meta.url), { type: "module" });
        job.onmessage = ({data}) => { job.terminate(); resolve(data); };
        job.onerror = event => { job.terminate(); reject(Error(event.message)); };
        job.postMessage({left, right, options:{frame:"Bench"}});
      });
    };
  `);
  execFileSync(process.execPath, [fileURLToPath(import.meta.resolve("typescript/bin/tsc")),
    "--noEmit", "--strict", "--module", "esnext", "--target", "esnext",
    "--moduleResolution", "bundler", "--lib", "esnext,webworker", "consumer.ts", "route-worker.ts"],
    { cwd: root, stdio: "inherit" });
  // Vite may mutate nested environment options during a build. Isolate every consumer.
  const config = () => ({ root, configFile: false, logLevel: "warn", worker: { format: "es" } });
  await build(config());
  assert.ok(!listAssets(join(root, "dist/assets")).some(f => f.includes("relate_geo_raster")),
    "Vector-only applications must not include raster WASM");
  server = await preview({ ...config(), preview: { host: "127.0.0.1", port: 0 } });
  browser = await chromium.launch(process.env.CHROME_BIN
    ? { executablePath: process.env.CHROME_BIN } : { channel: "chrome" });
  const page = await browser.newPage();
  page.setDefaultTimeout(60_000);
  page.on("pageerror", e => console.error(e));
  await page.goto(server.resolvedUrls.local[0]);
  await page.waitForFunction(() => window.answer !== undefined);
  const result = await page.evaluate(() => window.answer);
  if (result.error) throw new Error(result.stack || result.error);
  const { runs, ...facts } = result;
  assert.equal(runs.length, 3);
  assert.deepEqual(facts, {
    commands: 10, positional: "FILE", joined: 4, reopened: 4, csv: true,
    fixture: "spatially-relate-fixtures", profile: "spatially-relate-workspace",
    isolated: 0, layers: 2, sites: 5, places: 5, bands: 2, stops: 2,
    fetched: 4, ranged: 6, zarr: [36, 19, "degC", 1363, 1300, 7],
    // Nothing for the gzip store, then only the decoder that each store needs.
    codecs: [[], [1363, 1300, "zstd"], ...Array(3).fill([1363, 1300, "blosc,zstd"])], hasSite: true, hasZone: false,
  });
  const compared = await page.evaluate(() => window.compare());
  assert.ifError(compared.error);
  assert.equal(compared.report.candidates, 11);
  assert.equal(compared.report.refinements, 11);
  assert.equal(compared.report.pairs, 9);
  assert.match(compared.warning, /Dense/);
  const scenario = await page.evaluate(() => window.scenarios());
  assert.ifError(scenario.error);
  assert.deepEqual(scenario.results, [["yard",1,10], ["yard",2,5], ["plant",1,16], ["plant",2,8]]);
  await roadside(browser,root,pkg);
  console.log("Packed ESM and TypeScript consumer passed in Chromium (nine commands, OPFS, memory and ontologies).");
  // The raster-only build must have just the original single-worker entry.
  writeFileSync(join(root, "main.js"), main);
  await testRaster(config(), page, server.resolvedUrls.local[0]);
  const full = await testModules(config(), page, pkg);
  const local = await testLocal(config(), page, pkg);
  assert.equal(local.pair.from, full.pair.from);
  assert.equal(local.pair.to, full.pair.to);
  assert.ok(Math.abs(local.pair.distanceM - full.pair.distanceM) < 1e-5);
  console.log("First join in a new worker with URL assets", { full, local });
  if (process.argv[3]) writeFileSync(process.argv[3], JSON.stringify({ full, local }));
} finally {
  await browser?.close();
  await server?.close();
  rmSync(root, { recursive: true, force: true });
}
