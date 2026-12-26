import {test} from "node:test";
import assert from "node:assert/strict";
import {readFileSync} from "node:fs";
import {openSpatial} from "../index.js";
import {preview as compare} from "../../examples/predicates/preview.mjs";

const preview = compare.bind(null, openSpatial);
const options = {
  frame:"Bench",
  relateWasm:readFileSync(new URL(import.meta.resolve("@relate/relate-wasm/relate_bg.wasm"))),
  spatialWasm:readFileSync(new URL("../generated/relate_geo_web_bg.wasm", import.meta.url)),
};
const fixture = name => readFileSync(new URL("../../fixtures/predicates/" + name, import.meta.url));
const csv = name => new File([fixture(name)], name);
const items = csv("items.csv"), yard = csv("zone.csv");

test("preview reports real candidates and protects an independent open store", async t => {
  const caller = await openSpatial({...options, ontology:false});
  t.after(() => caller.close());
  await caller.query("CREATE (:GeoImportRun {key:'original'})");
  const before = async () => (await caller.query("MATCH (n) RETURN n.key AS key")).rows;
  const snapshot = await before();
  const report = await preview(items, yard, options);
  assert.equal(report.candidates, 11);
  assert.equal(report.refinements, 11);
  assert.equal(report.possible, 15);
  assert.equal(report.density, 0.6);
  assert.equal(report.dense, true);
  assert.deepEqual(report.samplePairs.map(pair => pair[0]).sort(),
    JSON.parse(fixture("expected.json")).intersects);
  const filtered = await preview(items, yard, {...options, fromWhere:"n.key IN ['gate','hole']",
    toWhere:"n.key = 'yard'"});
  assert.deepEqual(filtered.samplePairs, [["gate", "yard"]]);
  const small = await preview(items, yard, {...options, sample:3});
  assert.equal(small.scope, "loaded keys only");
  assert.equal(small.pairs, 2);
  await assert.rejects(preview(items, yard, {...options, signal:AbortSignal.abort()}), {name:"AbortError"});
  await assert.rejects(preview(items, yard, {...options, sample:257}), RangeError);
  await assert.rejects(preview(items, new File([new Uint8Array(2 ** 21 + 1)],"large.csv"), options), /budget/);
  const dense = new File(["name,shape\n" + Array.from({length:20}, (_, i) =>
    "x" + i + ",POINT(1 1)\n").join("")], "dense.csv");
  const full = await preview(dense, dense, options);
  assert.equal(full.pairs, 400);
  assert.equal(full.samplePairs.length, 300);
  assert.ok(full.sampleTruncated);
  assert.deepEqual(await before(), snapshot);
});
