// Execute the same snippets readers copy into browser ES modules.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { chromium } from "@playwright/test";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { mockParcels } from "../test/landing-parcels.ts";

// Under the release gate every package URL must resolve in the tarball's
// consumer tree, including the worker's relative imports and WASM assets.
const checkout = fileURLToPath(new URL("../../", import.meta.url));
const consumer = process.argv[2];
const packageRoot = consumer ? join(consumer, "node_modules/@johnymontana/spatially-relate") : join(checkout, "browser");
function asset(name) {
  if (consumer && name.startsWith("browser/node_modules/")) return join(consumer, name.slice(8));
  if (name.startsWith("browser/")) return join(packageRoot, name.slice(8));
  return join(checkout, name);
}
const read = name => readFileSync(asset(name));
const pkg = JSON.parse(read("browser/package.json"));
const imports = {
  ...Object.fromEntries(Object.entries(pkg.exports).map(([key, path]) =>
    [pkg.name + key.slice(1), "/browser/" + (path.default ?? path).slice(2)])),
  "@relate/relate-wasm": "/browser/node_modules/@relate/relate-wasm/relate.js",
};

function guide(name, section) {
  const file = read(`examples/site/javascript${name}.qmd`).toString().replaceAll("\r\n", "\n");
  const source = section ? file.split(`{#${section}}`)[1].split(/^##/m)[0] : file;
  const blocks = [...source.matchAll(/^```(html|js|javascript)\n([\s\S]*?)^```$/gm)];
  const js = blocks.filter(([, lang]) => lang !== "html").map(([, , code]) => code);
  const html = blocks.filter(([, lang]) => lang === "html").map(([, , code]) => code);
  return { js, html };
}

const data = guide("-data");
const routing = guide("-routing");
const fieldwork = guide("-fieldwork");
const samples = new Map([
  ["/samples/roadside/sections.geojson", "roadside/public/sections.geojson"],
  ["/samples/roadside/buildings.parquet", "roadside/public/buildings.parquet"],
  ["/samples/routing/network.cypher", "routing/network.cypher"],
  ["/samples/routing/match-track.json", "routing/match-track.json"],
  ["/samples/terrain/visibility.json", "terrain/native/visibility.json"],
]);
const opfs = guide("-stores", "opfs");
const html = [`<script type="importmap">${JSON.stringify({ imports })}</script>`,
  ...opfs.html, ...data.html, ...routing.html];
// Capture the console output of the standalone tutorials for assertions.
const capture = `export const output = [];
  const save = (...args) => output.push(...args);
  const console = { log: save, table: save };`;
// Module workers do not inherit the page's import map. Resolve their bare
// imports to the same package exports while keeping the real WASM URLs.
const resolve = code => code.replace(/from "(@[^"]+)"/g, (_, name) => `from "${imports[name]}"`);
// The synthetic parcel release covers open water, not the guide's Madison box.
const madison = "-89.390,43.070,-89.378,43.078";
assert.ok(data.js.some(code => code.includes(madison)));
const overWater = code => code.replace(madison, "-87.500,43.200,-87.490,43.205");
// The routing guide asks readers to reuse the data guide's GTFS feed.
const modules = new Map([
  ...[["", "first-graph"], ["-stores", "stores"], ["-stores", "borrow"], ["-ontology", "ontology"]]
    .map(([name, id]) => [`/${id}.js`, [capture, ...guide(name, id).js]]),
  ["/bridge.js", [capture, guide("-setup", "bundle").js.find(code => code.includes("/bridge"))]],
  ["/survey.js", [capture, opfs.js[1]]],
  ["/fieldwork.js", [capture, ...fieldwork.js]],
  ["/project.worker.js", [resolve(opfs.js[0])]],
  [imports[pkg.name], [resolve(read("browser/index.js").toString())]],
  ["/data.js", [capture, ...data.js.map(overWater), "export { feed, graph, layers, preview };"]],
  ["/routing.js", [capture, 'import { feed } from "./data.js";', ...routing.js,
    "export { layer, steps, snapped, bus, preview, collection, streets, assignments, removeDownload };"]],
]);

// Serve the release listing and HTTP byte ranges from synthetic GeoParquet.
// Both the bounding box and polygon examples run without contacting S3.
function overture(route, url) {
  const prefix = url.searchParams.get("prefix");
  const buildings = (prefix ?? decodeURIComponent(url.pathname)).includes("theme=buildings");
  const bytes = read("fixtures/overture/" + (buildings ? "buildings.parquet" : "places/part-00000.parquet"));
  const headers = { "Access-Control-Allow-Origin": "*", "Access-Control-Expose-Headers": "Content-Range" };
  if (prefix) {
    const item = prefix === "release/"
      ? "<CommonPrefixes><Prefix>release/2026-11-18.0/</Prefix></CommonPrefixes>"
      : `<Contents><Key>${prefix}part-00000.parquet</Key><Size>${bytes.length}</Size></Contents>`;
    return route.fulfill({ headers, contentType: "application/xml", body: `<ListBucketResult>${item}</ListBucketResult>` });
  }
  const [, first, last] = /^bytes=(\d*)-(\d+)$/.exec(route.request().headers().range);
  const start = first ? Number(first) : Math.max(0, bytes.length - Number(last));
  const end = first ? Number(last) : bytes.length - 1;
  headers["Content-Range"] = `bytes ${start}-${end}/${bytes.length}`;
  return route.fulfill({ status: 206, headers, body: bytes.subarray(start, end + 1) });
}

const browser = await chromium.launch(process.env.CHROME_BIN
  ? { executablePath: process.env.CHROME_BIN } : { channel: "chrome" });
let section = "javascript*.qmd · first graph, setup, stores, OPFS and ontology";
try {
  const page = await browser.newPage();
  await page.route("**/*", route => {
    const url = new URL(route.request().url());
    if (url.hostname.endsWith(".amazonaws.com")) return overture(route, url);
    if (url.hostname !== "localhost") return route.abort();
    const path = url.pathname;
    if (path === "/") return route.fulfill({ body: html.join("\n"), contentType: "text/html" });
    if (modules.has(path)) return route.fulfill({ body: modules.get(path).join("\n"), contentType: "text/javascript" });
    if (samples.has(path)) return route.fulfill({ body: read("examples/" + samples.get(path)) });
    if (!/^\/(browser|fixtures)\//.test(path)) return route.abort();
    return route.fulfill({ path: asset(path.slice(1)) });
  });
  const parcels = await mockParcels(page);
  await page.goto("http://localhost/");

  const output = name => page.evaluate(async id => (await import(`/${id}.js`)).output, name);
  assert.deepEqual((await output("first-graph")).at(-1), [
    { site: "Park", cell: "8928f00234fffff" }, { site: "Square", cell: "8928f0004b3ffff" },
  ]);
  assert.deepEqual(await output("stores"), [{ scenarios: 0 }, { scenarios: 1 }]);
  assert.deepEqual(await output("borrow"), [[]]);
  const ontology = await output("ontology");
  assert.ok(ontology.includes(true) && ontology.includes("INTEGER"));
  assert.equal(ontology.at(-1).properties.capacity.type, "INTEGER");
  assert.deepEqual((await output("bridge"))[0].runs, []);

  await page.locator("#survey").setInputFiles("../fixtures/downtown-pois.csv");
  await page.waitForFunction(() => !document.querySelector("#survey").disabled);
  const [survey] = await output("survey");
  assert.equal(survey.error, undefined);
  assert.equal(survey.inventory.labels.find(layer => layer.label === "Site").nodes, 4);

  section = "javascript-data.qmd · zoning and imports";
  const imported = await page.evaluate(async () => {
    const { graph, layers, preview, output } = await import("/data.js");
    // The parcel snippet logs its node count, then the credits to show.
    const credits = output.findIndex(value => JSON.stringify(value)?.includes("us-zz-example"));
    const count = async pattern => (await graph.query(`MATCH ${pattern} RETURN count(*) AS n`)).rows[0].n;
    return {
      zones: (await graph.query("MATCH (b:Building)-[:WITHIN]->(z:Zone) RETURN b.key AS b,z.key AS z ORDER BY b")).rows,
      layers: layers.map(x => x.name), preview: preview.details.pairs,
      joined: await count("(:Building)-[:WITHIN]->(:Zone)"), visible: await count("(:VisibleBuilding)"),
      sites: await count("(:ProjectedSite)"), shelves: await count("(:Shelf)-[:NEAREST]->(:Charger)"),
      parcels: credits > 0 && output[credits - 1] > 0,
      segments: await count("()-[:SEGMENT]->()"), rides: await count("()-[:RIDE]->()"),
    };
  });
  if (process.env.SPATIAL_TEST_WRONG_PAIR === "1") imported.zones[0].z = "wrong-zone";
  assert.deepEqual(imported, {
    zones: [{b:"b1",z:"z-cx"},{b:"b2",z:"z-cx"},{b:"b3",z:"z-cx"},{b:"b4",z:"z-rx"}],
    layers: ["sites", "sites_utm"], preview: 4, joined: 4, visible: 3, sites: 5, shelves: 84, parcels: true, segments: 27, rides: 1,
  });
  assert.ok(parcels.some(path => path.endsWith(".parquet") && path.includes("jurisdiction=")), parcels.join(", "));
  await page.locator("#source").setInputFiles("../fixtures/downtown-buildings.geojson");
  await page.waitForFunction(() => document.querySelector("#report").textContent.includes("GeoJSON"));
  await page.evaluate(async () => (await import("/data.js")).graph.close());

  section = "javascript-routing.qmd · closure, no-write, transit and export";
  const routes = await page.evaluate(async () => {
    const { layer, steps, snapped, bus, preview, output, collection, streets, assignments, removeDownload } = await import("/routing.js");
    const csv = await (await fetch(document.querySelector("a[download='pois.csv']").href)).text();
    removeDownload();
    return {
      preview: [preview.recorded, preview.rowsSent],
      closure: output.filter(v => typeof v === "number").map(n => Number(n.toFixed(2))),
      junctions: layer.nodes, steps: steps.rows.map(r => r.junction), metres: steps.rows[0].metres,
      unsnapped: snapped.details.unsnapped, transit: bus.details.found, areas: collection.features.length,
      streets: streets.out.trim().split("\n").map(line => JSON.parse(line)).length,
      assignments: JSON.parse(assignments.out).features.length, header: csv.split("\n")[0].trim(),
    };
  });
  const {closure, ...rest} = routes;
  assert.ok(closure.some((m,i) => m === 312.52 && closure[i+1] === 534.8),
    "expected 312.52 m → 534.80 m, saw " + closure.join(", "));
  assert.ok(closure.some((arrival,i) => arrival === 28920 && closure[i+1] === 180),
    "expected S2 at 08:02 after 180 s, saw " + closure.join(", "));
  assert.deepEqual(rest, {
    preview: [false, 0],
    junctions: 13, steps: ["n1", "n3", "n4", "n5"], metres: 313, unsnapped: 1, transit: true,
    areas: 3, streets: 18, assignments: 3, header: "key,geom,kind",
  });
  section = "javascript-fieldwork.qmd · buildings, failed leg and crossing";
  const [sections, buildings, points, walls, lengths, stop, matched, gaps, failure, views,
    uncertain, pair, vertical, structures, topology] = await output("fieldwork");
  for (const upload of [sections, buildings]) {
    const source = samples.get("/samples/roadside/" + upload.name);
    assert.equal(upload.bytes, read("examples/" + source).length);
    assert.equal(upload.rows, null);
  }
  assert.deepEqual(points.map(p => p.building), ["shared", "shared"]);
  assert.deepEqual(walls.map(p => [p.section, p.building, p.metres]), [
    ["east", "long", 79], ["west", "long", 78], ["east", "shared", 11], ["west", "shared", 11],
  ]);
  assert.deepEqual(lengths, [1000, 1600]);
  assert.equal(stop, "search-exhausted");
  assert.equal(matched, 150);
  assert.deepEqual(gaps, [{ index: 2, reason: "no-plausible-transition" }]);
  assert.deepEqual(failure, { leg: 2, problem: "unreachable" });
  assert.deepEqual(views.map(v => v.state), ["blocked", "blocked", "outOfView", "visible"]);
  assert.equal(views.at(-1).reason, "partialModel");
  assert.equal(uncertain, "unknown");
  assert.deepEqual(pair, ["creek", "road"]);
  assert.equal(vertical, "secondAbove");
  assert.deepEqual(structures, ["unknown", { known: "bridge" }]);
  assert.equal(topology, "unknown");
  console.log(`Chromium verified setup and OPFS, ${data.js.length} import, ${routing.js.length} routing and ${fieldwork.js.length} fieldwork guide snippets.`);
} catch (error) {
  throw Error(`${section} · Chromium · ${pkg.name}@${pkg.version} · ${consumer ? "packed" : "checkout"}: ${error.message}`, {cause:error});
} finally {
  await browser.close();
}
