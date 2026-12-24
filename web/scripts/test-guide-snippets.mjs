// Execute the same snippets readers copy into browser ES modules.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { chromium } from "@playwright/test";

const read = name => readFileSync(new URL("../../" + name, import.meta.url));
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
const opfs = guide("", "opfs");
const html = [`<script type="importmap">${JSON.stringify({ imports })}</script>`,
  ...opfs.html, ...data.html, ...routing.html];
// Capture the console output of the standalone tutorials for assertions.
const capture = `export const output = [];
  const save = (...args) => output.push(...args);
  const console = { log: save, table: save };`;
// Module workers do not inherit the page's import map. Resolve their bare
// imports to the same package exports while keeping the real WASM URLs.
const resolve = code => code.replace(/from "(@[^"]+)"/g, (_, name) => `from "${imports[name]}"`);
// The routing guide asks readers to reuse the data guide's GTFS feed.
const modules = new Map([
  ...["first-graph", "stores", "borrow", "ontology"].map(id => [`/${id}.js`, [capture, ...guide("", id).js]]),
  ["/bridge.js", [capture, guide("", "bundle").js.find(code => code.includes("/bridge"))]],
  ["/survey.js", [capture, opfs.js[1]]],
  ["/project.worker.js", [resolve(opfs.js[0])]],
  [imports[pkg.name], [resolve(read("browser/index.js").toString())]],
  ["/data.js", [...data.js, "export { feed, graph, layers, preview };"]],
  ["/routing.js", ['import { feed } from "./data.js";', ...routing.js,
    "export { layer, steps, snapped, bus, collection, streets, assignments, removeDownload };"]],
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
try {
  const page = await browser.newPage();
  await page.route("**/*", route => {
    const url = new URL(route.request().url());
    if (url.hostname.endsWith(".amazonaws.com")) return overture(route, url);
    if (url.hostname !== "localhost") return route.abort();
    const path = url.pathname;
    if (path === "/") return route.fulfill({ body: html.join("\n"), contentType: "text/html" });
    if (modules.has(path)) return route.fulfill({ body: modules.get(path).join("\n"), contentType: "text/javascript" });
    if (!/^\/(browser|fixtures)\//.test(path)) return route.abort();
    return route.fulfill({ path: ".." + path });
  });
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

  const imported = await page.evaluate(async () => {
    const { graph, layers, preview } = await import("/data.js");
    const count = async pattern => (await graph.query(`MATCH ${pattern} RETURN count(*) AS n`)).rows[0].n;
    return {
      layers: layers.map(x => x.name), preview: preview.details.pairs,
      joined: await count("(:Building)-[:WITHIN]->(:Zone)"), visible: await count("(:VisibleBuilding)"),
      sites: await count("(:ProjectedSite)"), shelves: await count("(:Shelf)-[:NEAREST]->(:Charger)"),
      segments: await count("()-[:SEGMENT]->()"), rides: await count("()-[:RIDE]->()"),
    };
  });
  assert.deepEqual(imported, {
    layers: ["sites", "sites_utm"], preview: 4, joined: 4, visible: 3, sites: 5, shelves: 84, segments: 27, rides: 1,
  });
  await page.locator("#source").setInputFiles("../fixtures/downtown-buildings.geojson");
  await page.waitForFunction(() => document.querySelector("#report").textContent.includes("GeoJSON"));
  await page.evaluate(async () => (await import("/data.js")).graph.close());

  const routes = await page.evaluate(async () => {
    const { layer, steps, snapped, bus, collection, streets, assignments, removeDownload } = await import("/routing.js");
    const csv = await (await fetch(document.querySelector("a[download='pois.csv']").href)).text();
    removeDownload();
    return {
      junctions: layer.nodes, steps: steps.rows.map(r => r.junction), metres: steps.rows[0].metres,
      unsnapped: snapped.details.unsnapped, transit: bus.details.found, areas: collection.features.length,
      streets: streets.out.trim().split("\n").map(line => JSON.parse(line)).length,
      assignments: JSON.parse(assignments.out).features.length, header: csv.split("\n")[0].trim(),
    };
  });
  assert.deepEqual(routes, {
    junctions: 13, steps: ["n1", "n3", "n4", "n5"], metres: 313, unsnapped: 1, transit: true,
    areas: 3, streets: 18, assignments: 3, header: "key,geom,kind",
  });
  console.log(`Chromium verified setup and OPFS, ${data.js.length} import and ${routing.js.length} routing guide snippets.`);
} finally {
  await browser.close();
}
