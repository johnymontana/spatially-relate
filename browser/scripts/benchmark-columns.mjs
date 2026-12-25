// Run after building the browser package. No network, store files, or external data.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { setImmediate } from "node:timers/promises";
import { serialize } from "node:v8";
import { openSpatial, transferList } from "../index.js";

if (!global.gc) throw Error("Run node --expose-gc scripts/benchmark-columns.mjs");
const [size = 1024, limit = 256, trials = 5] = process.argv.slice(2).map(Number);
const valid = (v, max) => Number.isInteger(v) && v > 0 && v <= max;
if (!valid(size, 2048) || !valid(limit, 2048) || !valid(trials, 50)) {
  throw Error("Expected 1–2,048 buildings, 1–2,048 per page, and 1–50 trials");
}
const spatialWasm = readFileSync(new URL("../generated/relate_geo_web_bg.wasm", import.meta.url));
const store = await openSpatial({
  ontology: false, spatialWasm,
  relateWasm: readFileSync(new URL(import.meta.resolve("@relate/relate-wasm/relate_bg.wasm"))),
});

function fixture() {
  const buildings = [], sections = [];
  for (let i = 0; i < size; i++) {
    const row = Math.floor(i / 16);
    const x = -122 + i % 16 * 0.001, y = 45 + row * 0.002;
    const square = r => [[x-r,y-r],[x+r,y-r],[x+r,y+r],[x-r,y+r],[x-r,y-r]];
    const rings = [square(0.0001)];
    if (i % 2 === 0) rings.push(square(0.00005).reverse());
    buildings.push({
      type: "Feature",
      properties: { code: String(9007199254740993n + BigInt(i)), height: i % 3 === 1 ? null : i % 21 },
      geometry: { type: "Polygon", coordinates: rings },
    });
    if (i % 16 === 0) for (const side of [-1, 1]) {
      const lat = y + side * 0.0003;
      sections.push({
        type: "Feature", properties: { code: "s" + row + "/" + side },
        geometry: { type: "LineString", coordinates: [[-122.001,lat],[-121.984,lat]] },
      });
    }
  }
  return { Building: buildings, Section: sections };
}

async function load() {
  for (const [label, features] of Object.entries(fixture())) {
    const file = new File([JSON.stringify({ type: "FeatureCollection", features })], label + ".geojson");
    await store.run("geo-import", { label, key: "code" }, file);
  }
  await store.run("geo-enrich", {
    from: "Section", to: "Building", predicate: "dwithin", geometry: true,
    "distance-m": 40, props: ["distanceM"],
  });
}

function parseText(wire) {
  const [geometry, links] = wire.map(s => JSON.parse(s));
  return { features: geometry.features, links };
}

async function exportText() {
  const { out } = await store.run("geo-export", { label: "Building", format: "geojson", props: ["height"] });
  const { rows } = await store.query(`MATCH (a:Section)-[r:NEAR]->(b:Building)
    RETURN b.key AS target, a.key AS source, r.distanceM AS distanceM ORDER BY target, source`);
  const wire = [out, JSON.stringify(rows)];
  return { result: parseText(structuredClone(wire)), wire };
}

async function exportColumns() {
  const pages = [];
  let after;
  do {
    const page = await store.featurePage({
      label: "Building", properties: ["height"], after, limit,
      join: { from: "Section", type: "NEAR" },
    });
    after = page.next;
    pages.push(structuredClone(page, { transfer: transferList(page) }));
  } while (after != null);
  return { result: pages, wire: pages };
}

// Compare key, attributes, ring order, every coordinate and each association.
// This reconstruction runs outside the benchmark.
function verify({ features, links }, pages) {
  assert.equal(features.length, size);
  assert.equal(links.length, 2 * size);
  const objects = new Map(features.map(f => [f.id, f]));
  const joined = [];
  for (const p of pages) {
    assert.equal(p.frame, "WGS84");
    assert.equal(p.units, "degrees");
    for (const [i, key] of p.keys.entries()) {
      const f = objects.get(key);
      assert.ok(f && objects.delete(key), "Missing or duplicated key " + key);
      const height = f.properties.height ?? null;
      assert.ok(p.attributes.height.values instanceof Float64Array);
      assert.equal(p.attributes.height.values[i], height ?? 0);
      assert.equal(p.attributes.height.valid[i], Number(height !== null));
      assert.equal(p.types[i], 3);
      assert.equal(p.featureOffsets[i + 1] - p.featureOffsets[i], 1);
      const first = p.partOffsets[p.featureOffsets[i]];
      const end = p.partOffsets[p.featureOffsets[i + 1]];
      assert.equal(end - first, f.geometry.coordinates.length);
      for (let j = first; j < end; j++) {
        const coords = p.coordinates.subarray(2 * p.ringOffsets[j], 2 * p.ringOffsets[j + 1]);
        assert.deepEqual([...coords], f.geometry.coordinates[j - first].flat());
      }
    }
    p.sources.forEach((source, i) => joined.push({ source, target: p.keys[p.targets[i]], distanceM: p.distanceM[i] }));
  }
  assert.equal(objects.size, 0);
  assert.deepEqual(joined, links);
}

function liveHeap() {
  global.gc();
  return process.memoryUsage().heapUsed;
}

async function measure(operation) {
  await setImmediate();
  global.gc();
  const start = performance.now();
  const { result, wire } = await operation();
  const elapsed = performance.now() - start;
  const serialized = serialize(wire).byteLength;
  // Measure the receiver separately from the query, whose caches and
  // temporary allocations otherwise overwhelm the size of a small page.
  const pages = Array.isArray(result);
  const owned = pages
    ? result.flatMap(page => transferList(page)).reduce((sum, buf) => sum + buf.byteLength, 0)
    : 0;
  await setImmediate();
  const copies = [];
  const before = liveHeap();
  for (let i = 0; i < 8; i++) {
    copies.push(pages ? structuredClone(result) : parseText(wire));
  }
  const retained = Math.round((liveHeap() - before) / copies.length) + owned;
  // Keep the original result, payload and each decoded copy live throughout.
  assert.ok(wire.length && (result.length || result.features.length));
  assert.ok(copies.every(c => c.length || c.features.length));
  return { serialized, elapsed, retained, owned };
}

function median(values) {
  const sorted = [...values].sort((a,b) => a-b);
  return (sorted[Math.floor(sorted.length/2)] + sorted[Math.floor((sorted.length-1)/2)]) / 2;
}

try {
  await load();
  verify((await exportText()).result, (await exportColumns()).result);
  const operations = { text: exportText, columns: exportColumns };
  const samples = { text: [], columns: [] };
  for (let i = 0; i < trials; i++) {
    const order = Object.keys(operations);
    if (i % 2) order.reverse();
    for (const name of order) samples[name].push(await measure(operations[name]));
  }
  const summary = {};
  for (const [name, rows] of Object.entries(samples)) {
    summary[name] = {
      serializedBytes: median(rows.map(r => r.serialized)),
      milliseconds: Number(median(rows.map(r => r.elapsed)).toFixed(2)),
      ownedBufferBytes: median(rows.map(r => r.owned)),
      retainedBytes: median(rows.map(r => r.retained)),
    };
  }
  console.log(JSON.stringify({ node: process.version, wasmBytes: spatialWasm.length,
    buildings: size, sections: 2 * Math.ceil(size / 16), links: 2 * size, limit, trials, summary }, null, 2));
} finally {
  await store.close();
}
