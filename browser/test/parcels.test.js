import {test} from "node:test";
import assert from "node:assert/strict";
import {createHash} from "node:crypto";
import {existsSync, readFileSync} from "node:fs";
import {openSpatial} from "../index.js";

const base = "https://parcels.spatially-relate.org";
const fixtures = new URL("../../fixtures/parcels/", import.meta.url);
const county = {release: "latest", area: ["us/county/99001"]};
const assets = {
  relateWasm: readFileSync(new URL(import.meta.resolve("@relate/relate-wasm/relate_bg.wasm"))),
  spatialWasm: readFileSync(new URL("../generated/relate_geo_web_bg.wasm", import.meta.url)),
};

async function open(t) {
  const store = await openSpatial({ontology: false, ...assets});
  t.after(() => store.close());
  return store;
}

const count = async (store, pattern) =>
  (await store.query(`MATCH ${pattern} RETURN count(*) AS n`)).rows[0].n;

/** Serve the synthetic release. `change` may replace the bytes of a path. */
function serve(t, change = (_, bytes) => bytes) {
  const original = globalThis.fetch;
  t.after(() => { globalThis.fetch = original; });
  const log = [];
  globalThis.fetch = async (uri, init) => {
    assert.ok(uri.startsWith(base + "/"), uri);
    assert.equal(init.credentials, "omit");
    assert.equal(init.redirect, "error");
    const path = uri.slice(base.length + 1);
    const range = init.headers.Range;
    log.push([path, range]);
    const file = new URL("release/" + path, fixtures);
    const bytes = change(path, existsSync(file) ? readFileSync(file) : undefined);
    if (!bytes) return new Response("none", {status: 404});
    const etag = `"${createHash("md5").update(bytes).digest("hex")}"`;
    if (!range) return new Response(bytes, {headers: {etag, "content-length": bytes.length}});
    const [a, b] = range.slice(6).split("-");
    const start = a ? +a : Math.max(0, bytes.length - b), end = a ? +b : bytes.length - 1;
    return new Response(bytes.subarray(start, end + 1), {status: 206, headers: {
      etag, "content-range": `bytes ${start}-${end}/${bytes.length}`, "content-length": end + 1 - start,
    }});
  };
  return log;
}

test("an area of a release is imported with its checks and its credits", async t => {
  const log = serve(t);
  const store = await open(t);
  const result = await store.run("parcel-to-graph", county);
  assert.equal(result.status, "complete");
  assert.equal(result.source, base + "/2027.01");
  assert.equal(result.details.release, "2027.01");
  assert.ok(result.rowsSent > 0);
  assert.ok(result.details.sources.length);
  assert.match(result.message, /Sources: /);
  assert.equal(await count(store, "(p:Parcel)"), result.nodesCreated);
  assert.equal(await count(store, "(p:Parcel) WHERE p.areaCounty <> '99001'"), 0);
  assert.equal(await count(store, "(r:GeoImportRun {tool: 'parcel-to-graph'})"), 1);
  // The release is found through its own files, and no object is read twice.
  assert.deepEqual(log.slice(0, 3).map(([path]) => path),
    ["latest.json", "2027.01/manifest.json", "2027.01/areas.parquet"]);
  assert.equal(new Set(log.map(String)).size, log.length);
  // Running it again changes nothing.
  assert.equal((await store.run("parcel-to-graph", county)).nodesCreated, 0);
});

test("windows equal one full run and keep to one release", async t => {
  const log = serve(t);
  const [full, cut] = [await open(t), await open(t)];
  const whole = await full.run("parcel-to-graph", county);
  log.length = 0;
  const last = await cut.run("parcel-to-graph", county, undefined, {windowSize: 2});
  assert.equal(last.status, "complete");
  assert.equal(last.details.execution.totals.nodesCreated, whole.nodesCreated);
  assert.equal(log.filter(([path]) => path === "latest.json").length, 1);
  const keys = "MATCH (p:Parcel) RETURN p.key AS key ORDER BY key";
  assert.deepEqual((await cut.query(keys)).rows, (await full.query(keys)).rows);
});

test("a box or a polygon selects parcels", async t => {
  serve(t);
  const store = await open(t);
  await store.run("parcel-to-graph", {release: "latest", area: ["us/state/99", "us/county/99001"]});
  const {rows: [{x, y}]} = await store.query(
    "MATCH (p:Parcel) RETURN p.loc.longitude AS x, p.loc.latitude AS y ORDER BY p.key LIMIT 1");
  const d = 0.0005, ring = [[x-d, y-d], [x+d, y-d], [x+d, y+d], [x-d, y+d], [x-d, y-d]];
  const boxed = await open(t);
  const box = await boxed.run("parcel-to-graph", {release: "2027.01", bbox: [x-d, y-d, x+d, y+d].join(",")});
  const shaped = await open(t);
  const shape = await shaped.run("parcel-to-graph", {release: "2027.01"},
    {polygon: {type: "Polygon", coordinates: [ring]}});
  assert.ok(box.rowsSent > 0);
  assert.equal(shape.rowsSent, box.rowsSent);
});

test("areas are listed without a write", async t => {
  const log = serve(t);
  const store = await open(t);
  const all = await store.run("parcel-to-graph", {release: "latest", "list-areas": true});
  assert.ok(all.details.areas.some(a => a.area === "us/county"));
  assert.equal(all.recorded, false);
  assert.ok(!log.some(([path]) => path.includes("/part-")), "the index is enough");
  const some = await store.run("parcel-to-graph", {...county, "list-areas": true});
  assert.ok(some.details.parcels > 0 && some.details.parcels < all.details.parcels);
  assert.equal(await count(store, "(n)"), 0);
});

test("a plan reads no parcel, and a limit stops the import before its first write", async t => {
  serve(t);
  const store = await open(t);
  const plan = await store.plan("parcel-to-graph", county);
  assert.equal(plan.release, "2027.01");
  assert.ok(plan.files.length && plan.rowUpperBound > 0);
  const result = await store.run("parcel-to-graph", county, undefined, {plan});
  assert.ok(result.rowsSent <= plan.rowUpperBound);
  const other = await open(t);
  await assert.rejects(other.run("parcel-to-graph", county, undefined, {limits: {maxTransferBytes: 1000}}),
    /maxTransferBytes/);
  assert.equal(await count(other, "(n:Parcel)"), 0);
});

test("a file that is not the one the manifest describes is refused", async t => {
  const part = path => path.includes("/part-");
  for (const [change, message] of [
    [(path, b) => path === "latest.json" ? undefined : b, /no public parcel release/],
    [(path, b) => path.endsWith("manifest.json") ? Buffer.concat([b, Buffer.from(" ")]) : b, /size or digest/],
    [(path, b) => part(path) ? undefined : b, /404/],
    [(path, b) => {
      if (!part(path)) return b;
      const changed = Buffer.from(b);
      changed[100] ^= 1;
      return changed;
    }, /digest differs/],
  ]) {
    const store = await open(t);
    serve(t, change);
    await assert.rejects(store.run("parcel-to-graph", county), message);
    assert.equal(await count(store, "(n:Parcel)"), 0);
  }
});

test("a request that a browser cannot run says so", async t => {
  const log = serve(t);
  const store = await open(t);
  for (const [flags, input, message] of [
    [{}, undefined, /Set release/],
    [{}, {name: "a.parquet", bytes: new Uint8Array(4)}, /Set release/],
    [{release: "latest"}, undefined, /--area, --bbox or --polygon/],
    [{release: "./parcels", area: county.area}, undefined, /published release/],
    [{release: "http://example.org/parcels", area: county.area}, undefined, /use https/],
    [county, {name: "a.parquet", bytes: new Uint8Array()}, /no input/],
    [{...county, plan: true}, undefined, /unknown flag/],
  ]) await assert.rejects(store.run("parcel-to-graph", flags, input), message);
  assert.equal(log.length, 0);
});
