import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { interiorMetres, openSpatial } from "../index.js";

const assets = {
  relateWasm: readFileSync(new URL(import.meta.resolve("@relate/relate-wasm/relate_bg.wasm"))),
  spatialWasm: readFileSync(new URL("../generated/relate_geo_web_bg.wasm", import.meta.url)),
};
const input = name => JSON.parse(readFileSync(new URL("../../fixtures/terrain/" + name + ".json", import.meta.url)));

test("ordered encounters, shared vertices, union coverage and WGS84", async t => {
  const db = await openSpatial(assets);
  t.after(() => db.close());
  const query = input("overlay");
  const rows = db.overlay(query);
  assert.deepEqual([...db.overlayWindows(query, 1)].flatMap(w => w.rows), rows);
  assert.equal(interiorMetres(rows), 60);
  assert.deepEqual(rows.filter(r => r.target === "forest" && r.kind === "inside")
    .map(r => [r.startM,r.endM]), [[10,30],[40,80]]);
  assert.equal(rows.find(r => r.target === "river").kind, "crossing");
  assert.equal(rows.find(r => r.target === "wall").kind, "boundary");
  assert.equal(rows.find(r => r.target === "tangent").kind, "touch");
  query.routes[0].frame = "WGS84";
  assert.throws(() => db.overlay(query), /mixed/);
  query.targets = [{ id: "river", frame: "WGS84", geom: "LINESTRING(0.0005 -1,0.0005 1)" }];
  query.routes[0].geom = "LINESTRING(0 0,0.001 0)";
  assert.ok(Math.abs(db.overlay(query)[0].startM - 55.659745) < 1e-5);
  query.routes[0].geom = "LINESTRING(-179 0,179 0)";
  assert.throws(() => db.overlay(query), /antimeridian/);
});

test("crossing evidence remains scoped, reversible and independent of reachability", async t => {
  const db = await openSpatial(assets);
  t.after(() => db.close());
  const q = input("crossing");
  const result = db.assessCrossing(q);
  assert.deepEqual(result.structures, ["unknown",{ known: "bridge" }]);
  assert.equal(result.vertical, "secondAbove");
  assert.equal(result.topology, "unknown");
  assert.deepEqual(db.assessCrossing({ ...q, pair: [...q.pair].reverse() }), result);
  const rev = db.assessCrossing({ ...q, reverse: true });
  assert.equal(rev.vertical, result.vertical);
  assert.deepEqual(rev.windowM, [65,75]);
  assert.equal(rev.atM, 70);
  assert.deepEqual(db.assessCrossing({ ...q, atM: 55 }).applied, []);
  for (const a of q.assertions) {
    delete a.elevation;
    delete a.structure;
    a.vertex = { authority: "osm:r1", key: "42" };
    a.level = { system: "osm:layer", value: 0 };
  }
  assert.equal(db.assessCrossing(q).topology, "connected");
  q.assertions[0].vertex.key = "43";
  q.assertions[0].level.value = 1;
  assert.equal(db.assessCrossing(q).topology, "separate");
  assert.deepEqual(db.assessCrossing(q).structures, ["unknown","unknown"]);
  q.assertions[0].level.system = "other";
  q.assertions[0].structure = "ford";
  assert.equal(db.assessCrossing(q).vertical, "unknown");
  assert.deepEqual(db.assessCrossing(q).structures, ["unknown",{ known: "ford" }]);
  assert.equal((await db.query("MATCH ()-[r:SEGMENT]->() RETURN count(r) AS n")).rows[0].n, 0);
});

test("reviewed repeat visits retain separate raw evidence and no new routing edges", async t => {
  const { crossingFacts } = await import("../../examples/terrain/review.mjs");
  const db = await openSpatial({ ...assets, ontology: false });
  t.after(() => db.close());
  const query = input("overlay");
  query.routes[0].geom = "LINESTRING(0 0,100 0,0 0)";
  query.targets = query.targets.filter(r => r.id === "river");
  await db.query("CREATE (:Road {key:'s',frame:'yard',geom:$route}),(:Water {key:'river',frame:'yard',geom:$target})",
    { route: query.routes[0].geom, target: query.targets[0].geom });
  const visits = crossingFacts(db, db.overlay(query), () => input("crossing").assertions);
  assert.deepEqual(visits.map(v => v.evidence.assessment.applied), [["deck","stream"],[]]);
  const scope = {
    owner: "test", operation: "water", partition: "yard", version: "v1",
    parameters: "reviewed", datasets: { survey: "r1" },
    expectedRevision: 0, complete: true, fromCount: 1, toCount: 1, factCount: 2,
  };
  const flags = { from: "Road", to: "Water" };
  const published = await db.reconcile(flags, scope, visits);
  assert.equal(published.relationshipsCreated, 2);
  const again = await db.reconcile(flags, { ...scope, expectedRevision: 1 }, visits);
  assert.equal(again.rowsSent, 0);
  assert.equal((await db.query("MATCH ()-[r:SEGMENT]->() RETURN count(r) AS n")).rows[0].n, 0);
});

test("directed Overture intervals localize the bridge and leave other crossings unresolved", async t => {
  const { segmentAssertions } = await import("../../examples/terrain/review.mjs");
  const db = await openSpatial({ ...assets, ontology: false });
  t.after(() => db.close());
  const streets = ["segment","connector"].map(type => {
    const path = "transportation/type=" + type + "/data.parquet";
    return new File([readFileSync(new URL("../../fixtures/overture/regional/" + path, import.meta.url))], path);
  });
  await db.run("overture-to-graph", { theme: "transportation", intervals: true }, streets);
  const { rows } = await db.query("MATCH ()-[r:SEGMENT {key:'seg-oak/0/r'}]->() RETURN r.key AS key, r.roadIntervals AS roadIntervals");
  const assertions = segmentAssertions(rows[0], { source: "sample", subject: "s", startM: 0, endM: 500 });
  const bridge = assertions.find(a => a.structure === "bridge");
  assert.ok(Math.abs(bridge.startM - 430) < 1e-7 && Math.abs(bridge.endM - 440) < 1e-7);
  const q = { ...input("crossing"), lengthM: 500, assertions };
  assert.equal(db.assessCrossing({ ...q, atM: 435 }).structures[1].known, "bridge");
  assert.equal(db.assessCrossing({ ...q, atM: 420 }).structures[1], "unknown");
  const osm = segmentAssertions({ key: "n1", osm_ford: "yes", osmLayer: 0 },
    { source: "sample", subject: "river", startM: 0, endM: 500 });
  const mixed = db.assessCrossing({ ...q, atM: 435, assertions: [...assertions, ...osm] });
  assert.equal(mixed.vertical, "unknown");
  assert.equal(mixed.structures[0].known, "ford");
});
