import {test} from "node:test";
import assert from "node:assert/strict";
import {readFileSync} from "node:fs";
import {openSpatial} from "../index.js";

const fixture = name => readFileSync(new URL("../../fixtures/predicates/" + name, import.meta.url));

test("predicate pairs agree with the native Shapely matrix in the Bench metre frame", async t => {
  const graph = await openSpatial({
    ontology: false,
    relateWasm: readFileSync(new URL(import.meta.resolve("@relate/relate-wasm/relate_bg.wasm"))),
    spatialWasm: readFileSync(new URL("../generated/relate_geo_web_bg.wasm", import.meta.url)),
  });
  t.after(() => graph.close());
  for (const [label, file] of [["Item", "items.csv"], ["Zone", "zone.csv"]]) {
    const report = await graph.run("geo-import", {
      frame: "Bench", key: "name", "wkt-column": "shape", label,
    }, new File([fixture(file)], file));
    assert.equal(report.skipped, 0);
  }
  const join = flags => graph.run("geo-enrich", flags);
  for (const [name, expected] of Object.entries(JSON.parse(fixture("expected.json")))) {
    const reverse = ["contains", "covers"].includes(name);
    const direction = reverse ? {from:"Zone", to:"Item"} : {from:"Item", to:"Zone"};
    const options = name === "tolerant" ? {predicate:"touches", type:"SOFT_TOUCH"}
      : {predicate:name, "tolerance-m":"0"};
    const report = await join({...direction, ...options});
    const kind = {coveredBy:"COVERED_BY", tolerant:"SOFT_TOUCH"}[name] ?? name.toUpperCase();
    const match = reverse ? "MATCH (i:Item)<-[r]-(:Zone)" : "MATCH (i:Item)-[r]->(:Zone)";
    const {rows} = await graph.query(match + " WHERE type(r) = $kind RETURN i.key AS key", {kind});
    assert.deepEqual(rows.map(r => r.key).sort(), expected, name);
    assert.equal(report.relationshipsCreated, expected.length);
  }
  const self = {from:"Item", to:"Item", predicate:"coveredBy",
    "from-where":"n.key = 'gate'", "to-where":"n.key = 'same'"};
  assert.deepEqual((await join({...self, "dry-run":true})).details.samplePairs, [["gate","same"]]);
  await join(self);
  assert.deepEqual((await graph.query(
    "MATCH (a:Item)-[:COVERED_BY]->(b:Item) RETURN a.key AS a, b.key AS b"
  )).rows, [{a:"gate", b:"same"}]);
  for (const geometry of [false, true]) {
    const report = await join({from:"Item", to:"Zone", predicate:"dwithin",
      "from-where":"n.key = 'road'", geometry, "distance-m":2, props:["distanceM"]});
    assert.equal(report.relationshipsCreated, Number(geometry));
  }
  const {rows} = await graph.query("MATCH (:Item {key:'road'})-[r:NEAR]->(:Zone) RETURN r.distanceM AS m");
  assert.equal(rows[0].m, 2);
  await graph.query(fixture("network.cypher").toString());
  await graph.run("geo-route", {mode:"snap", "snap-label":"Item", profile:"walk", "max-snap-m":20});
  const snap = await graph.query(
    "MATCH (:Item {key:'gate'})-[s:NEAREST_NODE]->(j:Junction) " +
    "RETURN j.key AS id, s.distanceM AS offset, s.alongM AS along"
  );
  assert.deepEqual(snap.rows, [{id:"ground", offset:2, along:0}]);
  const walk = async (...stops) => (await graph.run("geo-route", {
    mode:"waypoints", profile:"walk", request:JSON.stringify({stops}),
  })).details.result;
  assert.equal((await walk("west","east")).lengthM, 12);
  assert.equal((await walk("west","north")).reason, "unreachable");
  assert.equal((await walk("lobby","upper")).reason, "unreachable");
  await graph.query(fixture("connectors.cypher").toString());
  assert.equal((await walk("west","north")).lengthM, 36);
  assert.equal((await walk("lobby","upper")).lengthM, 6);
});
