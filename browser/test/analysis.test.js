import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { openSpatial } from "../index.js";

const assets = {
  relateWasm: readFileSync(new URL(import.meta.resolve("@relate/relate-wasm/relate_bg.wasm"))),
  spatialWasm: readFileSync(new URL("../generated/relate_geo_web_bg.wasm", import.meta.url)),
};
const file = name => new File([readFileSync(new URL("../../fixtures/" + name, import.meta.url))], name);

async function open(t) {
  const store = await openSpatial(assets);
  t.after(() => store.close());
  return store;
}

async function tuples(store, statement) {
  return (await store.query(statement)).rows.map(({ tuple }) => tuple);
}

test("snapping, network distances and ranked facilities use the imported streets", async (t) => {
  const store = await open(t);
  await store.run("osm-to-graph", { pois: true }, file("osm/contract.osm.pbf"));
  await store.run("geo-import", { label: "Poi", key: "name" }, file("downtown-pois.csv"));
  const route = (mode, flags = {}) => store.run("geo-route", { mode, "snap-label": "Place", ...flags });

  assert.equal((await route("snap")).relationshipsCreated, 3);
  const closer = await route("snap", { "max-snap-m": 25 });
  assert.equal(closer.details.unsnapped, 1);
  assert.deepEqual(await tuples(store, `MATCH (p:Place)-[r:NEAREST_NODE]->(j:Junction)
    RETURN [p.key, j.key, round(r.distanceM)] AS tuple ORDER BY p.key`), [
    ["n40", "n3", 22], ["n41", "n4", 22],
  ]);

  // A smaller k should also remove the old second choices.
  assert.equal((await route("matrix", { k: 2 })).relationshipsCreated, 6);
  await route("matrix", { k: 1 });
  assert.deepEqual(await tuples(store, `MATCH (a:Place)-[r:NETWORK_DISTANCE]->(b:Place)
    RETURN [a.key, b.key, r.rank, round(r.distanceM), r.unit] AS tuple ORDER BY a.key`), [
    ["n40", "n41", 1, 78, "m"], ["n41", "n40", 1, 78, "m"], ["n42", "n41", 1, 78, "m"],
  ]);

  await route("nearest-facility", { "facility-label": "Poi", weight: "time", "speed-mps": "2", k: 2 });
  assert.deepEqual(await tuples(store, `MATCH (p:Place)-[r:NEAREST_FACILITY]->(f:Poi)
    RETURN [p.key, f.kind, r.rank, round(r.costS), r.unit] AS tuple ORDER BY p.key, r.rank`), [
    ["n40", "civic", 1, 56, "s"], ["n40", "shop", 2, 95, "s"],
    ["n41", "plaza", 1, 56, "s"], ["n41", "civic", 2, 95, "s"],
    ["n42", "plaza", 1, 95, "s"], ["n42", "civic", 2, 134, "s"],
  ]);
});

test("isochrone windows resume by origin and replace only the selected origin's bands", async (t) => {
  const store = await open(t);
  await store.run("osm-to-graph", { pois: true }, file("osm/contract.osm.pbf"));
  const flags = { mode: "isochrone", "origins-from": "Place", reachable: true, bands: ["100", "250"] };
  const first = await store.run("geo-route", { ...flags, "origins-limit": 2 });
  assert.equal(first.details.origins, 2);
  const rest = await store.run("geo-route", { ...flags, "origins-cursor": first.nextOffset });
  assert.equal(rest.details.origins, 1);
  assert.equal(rest.nextOffset, null);
  const changed = await store.run("geo-route", { ...flags, "origins-where": "n.key = 'n40'", bands: ["100"] });
  assert.equal(changed.nodesDeleted, 1);
  const { rows } = await store.query(`MATCH (j:Junction)-[:REACHABLE]->(i:Isochrone)-[:ISOCHRONE_OF]->(p:Place)
    RETURN p.key AS origin, i.band AS band, count(j) AS reached ORDER BY origin, band`);
  assert.deepEqual(rows, [
    { origin: "n40", band: 100, reached: 2 },
    { origin: "n41", band: 100, reached: 3 }, { origin: "n41", band: 250, reached: 5 },
    { origin: "n42", band: 100, reached: 2 }, { origin: "n42", band: 250, reached: 4 },
  ]);
});

test("H3 cells are shared, adjacent in both directions and reusable", async (t) => {
  const store = await open(t);
  await store.run("geo-import", { label: "Building" }, file("downtown-buildings.geojson"));
  const flags = { from: "Building", predicate: "h3", res: 8 };
  assert.equal((await store.run("geo-enrich", flags)).details.cells, 3);
  const repeat = await store.run("geo-enrich", flags);
  assert.equal(repeat.nodesCreated, 0);
  assert.equal(repeat.relationshipsCreated, 0);
  assert.deepEqual(await tuples(store, `MATCH (b:Building)-[r:IN_CELL]->(c:H3Cell)
    RETURN [b.key, c.key, c.res, r.res] AS tuple ORDER BY b.key`), [
    ["b1", "8828f00235fffff", 8, 8], ["b2", "8828f00049fffff", 8, 8],
    ["b3", "8828f0004bfffff", 8, 8], ["b4", "8828f00235fffff", 8, 8],
  ]);
  const { rows } = await store.query(`MATCH (a:H3Cell)-[:ADJACENT]->(b:H3Cell)
    WHERE a.key <> b.key RETURN a.key AS cell, count(DISTINCT b) AS neighbours`);
  assert.deepEqual(rows.map(r => r.neighbours), [2, 2, 2]);
});

test("Delaunay and Voronoi give the same measured edges on the downtown points", async (t) => {
  const store = await open(t);
  await store.run("geo-import", { label: "Poi", key: "name" }, file("downtown-pois.csv"));
  await store.run("geo-enrich", { from: "Poi", predicate: "delaunay" });
  await store.run("geo-enrich", { from: "Poi", predicate: "voronoi", type: "DUAL" });
  for (const type of ["ADJACENT", "DUAL"]) {
    assert.deepEqual(await tuples(store, `MATCH (a:Poi)-[r:${type}]->(b:Poi)
      RETURN [a.kind, b.kind, round(r.distanceM)] AS tuple ORDER BY a.kind, b.kind`), [
      ["civic", "plaza", 64], ["park", "civic", 306], ["park", "plaza", 338],
      ["park", "shop", 501], ["plaza", "shop", 562],
    ]);
  }
});

test("touches measures shared walls and geometry distance includes corner contact", async (t) => {
  const store = await open(t);
  await store.run("geo-import", { label: "Building" }, file("downtown-buildings.geojson"));
  await store.run("geo-enrich", { from: "Building", predicate: "touches", props: ["sharedBoundaryM", "distanceM"] });
  assert.deepEqual(await tuples(store, `MATCH (a:Building)-[r:TOUCHES]->(b:Building)
    RETURN [a.key, b.key, round(r.sharedBoundaryM), r.distanceM] AS tuple ORDER BY a.key, b.key`), [
    ["b1", "b2", 111, 0], ["b1", "b3", 78, 0], ["b2", "b3", 0, 0],
  ]);
  const nearby = { from: "Building", predicate: "dwithin", "distance-m": 1, directed: true };
  const centres = await store.run("geo-enrich", { ...nearby, "dry-run": true });
  assert.equal(centres.details.pairs, 0);
  const edges = await store.run("geo-enrich", { ...nearby, geometry: true });
  assert.equal(edges.relationshipsCreated, 6);
});

test("nearest shelves resume across windows and use warehouse metres", async (t) => {
  const store = await open(t);
  for (const [label, name] of [["Shelf", "shelves"], ["Charger", "chargers"]]) {
    await store.run("geo-import", { label, key: "key", frame: "warehouse" }, file("warehouse/" + name + ".csv"));
  }
  await assert.rejects(store.run("geo-enrich", { from: "Charger", predicate: "h3" }), /local frame/);
  const flags = { from: "Charger", to: "Shelf", predicate: "knn", type: "NEAREST_SHELF", k: 2, props: ["distanceM"] };
  const first = await store.run("geo-enrich", { ...flags, "from-limit": 1 });
  assert.equal(first.details.frame, "warehouse");
  assert.equal(first.relationshipsCreated, 2);
  const rest = await store.run("geo-enrich", { ...flags, "from-cursor": first.nextOffset });
  assert.equal(rest.nextOffset, null);
  assert.deepEqual(await tuples(store, `MATCH (c:Charger)-[r:NEAREST_SHELF]->(s:Shelf)
    RETURN [c.key, s.key, r.rank, round(r.distanceM)] AS tuple ORDER BY c.key, r.rank`), [
    ["charger1", "s-a0b7L", 1, 5], ["charger1", "s-a0b7R", 2, 6],
    ["charger2", "s-a5b7L", 1, 17], ["charger2", "s-a5b7R", 2, 17],
  ]);
});
