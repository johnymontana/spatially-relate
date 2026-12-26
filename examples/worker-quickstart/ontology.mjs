import assert from "node:assert/strict";
import { open } from "./locked.mjs";

const graph = await open();
try {
  await graph.query("UNWIND range(1,10001) AS i CREATE (:Parcel {number:i})");
  await graph.query("UNWIND range(1,32) AS i CREATE (:Parcel)-[:HELD_AT]->(:Depot)");
  await graph.query("CREATE (:Parcel {chilled:true})-[:HELD_AT]->(:Locker)");
  assert.equal((await graph.getOntology()).nodes.Parcel, undefined); // direct edits
  function describe(doc) {
    const endpoints = Object.values(doc.relationships)
      .filter(r => r.type === "HELD_AT").map(r => r.to.node).sort();
    return [doc.extensions.custom.discovery, !!doc.nodes.Parcel.properties.chilled, endpoints];
  }
  const sample = describe(await graph.refreshOntology());
  const exact = describe(await graph.refreshOntology({ exact: true }));
  console.log("Discovery, chilled, HELD_AT targets", sample, exact);
  assert.deepEqual(sample, ["sample", false, ["Depot"]]);
  assert.deepEqual(exact, ["exact", true, ["Depot", "Locker"]]);

  // Test fault only. Keep all actual graph writes, fail just the metadata update.
  const execute = graph.db.execute;
  let run;
  try {
    graph.db.execute = function(statement, ...args) {
      if (statement.includes("db.ontology.set")) return JSON.stringify({ error: "metadata unavailable" });
      return execute.call(this, statement, ...args);
    };
    run = await graph.run("geo-import", { label: "Kiosk", key: "name" },
      new File(["name,lon,lat\nWest,-122,45\nEast,-121,45\n"], "kiosks.csv"));
  } finally {
    graph.db.execute = execute;
  }
  assert.equal(run.status, "complete");
  assert.match(run.ontologyWarning, /metadata unavailable/);
  const inspect = async () => ({
    kiosks: (await graph.query("MATCH (n:Kiosk) RETURN n.name AS name ORDER BY name")).rows,
    runs: (await graph.query("MATCH (n:GeoImportRun) RETURN count(n) AS n")).rows[0].n,
    links: (await graph.query("MATCH ()-[r:HELD_AT]->() RETURN count(r) AS n")).rows[0].n
  });
  const before = await inspect();
  assert.deepEqual(before, { kiosks: [{ name: "East" }, { name: "West" }], runs: 1, links: 33 });
  assert.equal((await graph.getOntology()).nodes.Kiosk, undefined);
  assert.ok((await graph.refreshOntology({ exact: true })).nodes.Kiosk);
  assert.deepEqual(await inspect(), before);
  console.log(run.ontologyWarning, "→ refreshed metadata only", before);

  const custom = { schema: (await graph.getOntology()).schema, id: "user", version: "1" };
  await graph.query("CALL db.ontology.set($doc)", { doc: JSON.stringify(custom) });
  assert.equal((await graph.refreshOntology()).id, "user");
} finally {
  await graph.close();
}

const manual = await open({ ontology: false });
try {
  await manual.query("CREATE (:Depot)");
  assert.equal(await manual.getOntology(), null);
  assert.ok((await manual.refreshOntology()).nodes.Depot);
} finally {
  await manual.close();
}
