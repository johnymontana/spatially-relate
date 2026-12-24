import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import init, { RelateDb } from "@relate/relate-wasm";
import {
  isSpatialOntology, ontologyProfiles, spatialOntology, storeOntology,
} from "../ontology/index.js";

await init({
  module_or_path: readFileSync(new URL(import.meta.resolve("@relate/relate-wasm/relate_bg.wasm"))),
});

function query(db, cypher, params = {}) {
  const env = JSON.parse(db.execute(cypher, JSON.stringify(params)));
  assert.equal(env.error, null, env.error);
  return env.rows;
}

function roundtrip(db, doc) {
  query(db, "CALL db.ontology.set($document)", { document: JSON.stringify(doc) });
  const stored = JSON.parse(query(db, "CALL db.ontology.get('json')")[0].ontology);
  assert.ok(isSpatialOntology(stored));
  assert.equal(stored.id, doc.id);
  assert.equal(stored.schema, doc.schema);
  for (const [id, node] of Object.entries(doc.nodes)) {
    assert.equal(stored.nodes[id].labels.identifier, node.label);
    assert.equal(stored.nodes[id].description, node.description);
    for (const [name, field] of Object.entries(node.properties)) {
      assert.equal(stored.nodes[id].properties[name].description, field.description);
    }
  }
  for (const [id, edge] of Object.entries(doc.relationships)) {
    const actual = stored.relationships[id];
    assert.ok(doc.nodes[actual.from.node] && doc.nodes[actual.to.node]);
    assert.equal(actual.type, edge.type);
    assert.equal(actual.description, edge.description);
  }
  return stored;
}

test("Relate accepts every command and story ontology without materializing nodes", () => {
  const db = new RelateDb(false, "ontology");
  try {
    assert.equal(ontologyProfiles.length, 21);
    for (const profile of ontologyProfiles) roundtrip(db, spatialOntology(profile));
    assert.equal(query(db, "MATCH (n) RETURN count(*) AS n")[0].n, 0);
    const doc = spatialOntology("pdx");
    const expected = JSON.parse(readFileSync(
      new URL("../../examples/bench/ground_truth.json", import.meta.url), "utf8",
    )).store;
    assert.deepEqual(Object.keys(doc.nodes).sort(), Object.keys(expected.nodes).sort());
    assert.deepEqual([...new Set(Object.values(doc.relationships).map((r) => r.type))].sort(),
      Object.keys(expected.relationships).sort());
    const raw = spatialOntology("pdx-raw");
    for (const label of ["Parcel", "Building", "Place", "StopTime"]) assert.ok(raw.nodes[label]);
    assert.equal(raw.nodes.Isochrone, undefined);
    for (const type of ["SEGMENT", "NEXT_STOP", "WALK", "WAIT"]) assert.ok(raw.relationships[type]);
    for (const type of ["IN_WALKSHED", "REACHABLE", "WITHIN"]) assert.equal(raw.relationships[type], undefined);
    const hierarchies = Object.values(doc.relationships).filter((edge) => edge.type === "PART_OF");
    assert.deepEqual(hierarchies.map((r) => r.from.node).sort(), ["Division", "Stop"]);
    assert.deepEqual(doc.nodes.Connector.labels.implied, ["Junction"]);
    doc.nodes.Stop.properties.key.description = "changed";
    assert.notEqual(spatialOntology("pdx").nodes.Stop.properties.key.description, "changed");
    assert.equal(isSpatialOntology({ id: "spatially-relate-pdx" }), false);
    assert.throws(() => spatialOntology("unlisted"), /Unknown ontology profile/);
  } finally {
    db.free();
  }
});

test("templates cover every committed pack label, property and directed relationship", () => {
  for (const profile of ["fixtures", "warehouse", "borders"]) {
    const url = new URL("../../web/public/stores/" + profile + "/manifest.json", import.meta.url);
    const manifest = JSON.parse(readFileSync(url, "utf8"));
    const doc = spatialOntology(profile);
    for (const part of manifest.parts) {
      const records = part.kind === "node" ? part.labels.map((l) => doc.nodes[l]) :
        [Object.values(doc.relationships).find((r) =>
          r.type === part.type && r.from.node === part.from && r.to.node === part.to)];
      for (const record of records) {
        assert.ok(record, part.id);
        for (const key of part.properties) assert.ok(record.properties[key]?.description, part.id + "." + key);
      }
    }
  }
});

test("live discovery describes arbitrary labels and type pairs without leaking property values", () => {
  const db = new RelateDb(false, "ontology");
  try {
    roundtrip(db, storeOntology(db));
    query(db, "CREATE (a:Landmark {loc:point({x:1,y:2}), src_key:'private', floor:2, tags:['a']})" +
      "-[:IN_TOUR {seq:1,distanceM:5.0}]->(b:Itinerary), (a)-[:IN_TOUR {seq:2}]->(:Route), " +
      "(:Landmark {floor:'ground'}), (:Building {h3r9:'cell'}), (:GeoImportRun {warnings:[]}), " +
      "(:Connector:Junction)-[:SEGMENT {car:true}]->(:Connector:Junction)");
    const doc = storeOntology(db);
    assert.equal(doc.extensions.custom.discovery, "exact");
    assert.equal(doc.nodes.Landmark.properties.loc.type, "POINT");
    assert.deepEqual(doc.nodes.Connector.labels.implied, ["Junction"]);
    assert.equal(doc.nodes.GeoImportRun.properties.warnings.type, "LIST<STRING>");
    assert.equal(doc.nodes.Landmark.properties.tags.type, "LIST<STRING>");
    assert.equal(doc.nodes.Landmark.properties.floor.type, "ANY");
    assert.equal(doc.nodes.Landmark.properties.src_key.type, "STRING");
    assert.equal(doc.nodes.Landmark.properties.geom, undefined);
    assert.match(doc.nodes.Building.properties.h3r9.description, /resolution 9/);
    const links = Object.values(doc.relationships).filter((r) => r.type === "IN_TOUR");
    assert.deepEqual(links.map((r) => r.to.node).sort(), ["Itinerary", "Route"]);
    assert.equal(links[0].properties.seq.type, "INTEGER");
    assert.match(links[0].properties.distanceM.description, /metres/);
    assert.equal(doc.relationships.SEGMENT.properties.car.type, "BOOLEAN");
    assert.ok(!JSON.stringify(doc).includes("private"));
    roundtrip(db, doc);
  } finally {
    db.free();
  }
});

test("large stores sample field names and types with an explicit bound", () => {
  const db = new RelateDb(false, "ontology");
  try {
    query(db, "UNWIND range(1,10001) AS i CREATE (:Box {number:i})");
    query(db, "CREATE (:Box)-[:HANDLED_BY {priority: 3}]->(:Robot)");
    query(db, "CREATE (:Box {rareField: true})");
    const doc = storeOntology(db);
    assert.equal(doc.extensions.custom.discovery, "sample");
    assert.equal(doc.extensions.custom.sampleSize, 16);
    assert.equal(doc.nodes.Box.properties.number.type, "INTEGER");
    assert.equal(doc.relationships.HANDLED_BY.properties.priority.type, "INTEGER");
    assert.equal(doc.relationships.HANDLED_BY.to.node, "Robot");
    const complete = storeOntology(db, "workspace", { exact: true });
    assert.equal(complete.extensions.custom.discovery, "exact");
    assert.equal(complete.nodes.Box.properties.rareField.type, "BOOLEAN");
    roundtrip(db, doc);
  } finally {
    db.free();
  }
});
