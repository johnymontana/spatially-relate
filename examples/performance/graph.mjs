// An independent Node process per trial. Only published package exports.
import {openSpatial} from "@johnymontana/spatially-relate";
import assert from "node:assert/strict";
import {readFileSync, writeFileSync} from "node:fs";
import {join} from "node:path";

const directory = process.argv[2];
const input = name => readFileSync(join(directory, name));
const {size, probes, checks} = JSON.parse(input("plan.json"));
const ms = {}, bytes = {}, samples = {linked:[], point:[], inspection:[]};
const measure = async (name, fn) => {
  const start = performance.now();
  const result = await fn();
  ms[name] = performance.now() - start;
  return result;
};
const wasm = await measure("readModules", () => ({
  relateWasm: readFileSync(new URL(import.meta.resolve("@relate/relate-wasm/relate_bg.wasm"))),
  spatialWasm: readFileSync(new URL(import.meta.resolve("@johnymontana/spatially-relate/spatial.wasm"))),
}));
bytes.modules = wasm.relateWasm.length + wasm.spatialWasm.length;
let store = await measure("open", () => openSpatial(wasm));

async function load(label, file) {
  const report = await store.run("geo-import", {key:"id",label,frame:"Grid"},
    new File([input(file)],file));
  assert.equal(report.status,"complete");
  assert.equal(report.skipped,0);
}

const near = {from:"Site",predicate:"dwithin","distance-m":11,props:["distanceM"]};
const within = {from:"Site",to:"Yard",predicate:"within"};
async function build(file, prefix) {
  await measure(prefix+"sites", () => load("Site",file));
  await measure(prefix+"yards", () => load("Yard","yards.csv"));
  const links = await measure(prefix+"near", () => store.run("geo-enrich",near));
  const zones = await measure(prefix+"within", () => store.run("geo-enrich",within));
  assert.equal(links.status, "complete");
  assert.equal(zones.status, "complete");
}

// The comparison uses the importer's default key and point indexes. A
// planner is free to choose a scan instead of the spatial index.
const queries = {
  linked:"MATCH (s:Site {key:$id})-[r:NEAR]-(p:Site) RETURN p.key AS k,r.distanceM AS d ORDER BY k",
  point:"MATCH (s:Site {key:$id}),(p:Site) WHERE s.key <> p.key AND point.distance(s.loc,p.loc) <= 11 RETURN p.key AS k,point.distance(s.loc,p.loc) AS d ORDER BY k",
  inspection:"MATCH (s:Site {key:$id})-[r:NEAR]-(p:Site)-[:WITHIN]->(z:Yard) RETURN p.key AS k,r.distanceM AS d,z.key AS z ORDER BY k",
};
async function verify(edition) {
  const expected = checks[edition];
  const count = async pattern => (await store.query("MATCH "+pattern+" RETURN count(*) AS n")).rows[0].n;
  assert.equal(await count("(:Site)"),size);
  assert.equal(await count("(:Site)-[:NEAR]->(:Site)"),expected.pairs);
  assert.equal(await count("(:Site)-[:WITHIN]->(:Yard)"),size);
  for (const [id, correct] of Object.entries(expected.answers)) {
    for (const [kind, statement] of Object.entries(queries)) {
      const rows = (await store.query(statement,{id})).rows;
      assert.deepEqual(rows.map(r => r.k), correct.map(r => r.k), kind+" "+id);
      for (const [i,r] of rows.entries()) {
        assert.ok(Math.abs(r.d-correct[i].d) < 1e-7, kind+" metres");
        if (kind === "inspection") assert.equal(r.z,correct[i].z);
      }
    }
  }
}

try {
  await build("sites.csv","");
  await verify("base");
  for (const [i,id] of probes.entries()) {
    const order = Object.keys(queries);
    if (i % 2 === 0) order.reverse();
    for (const kind of order) {
      const start = performance.now();
      const rows = (await store.query(queries[kind],{id})).rows;
      const duration = performance.now() - start;
      if (i >= 5) samples[kind].push(duration);
      assert.deepEqual(rows.map(r=>r.k), checks.base.answers[id].map(r=>r.k));
    }
  }
  const exported = await measure("export", () => store.run("geo-export",{
    label:"Site",format:"csv",out:"sites.csv"
  }));
  assert.equal(exported.status,"complete");
  bytes.export = Buffer.byteLength(exported.out);
  bytes.joinJSON = Buffer.byteLength(JSON.stringify((await store.query(
    "MATCH (a:Site)-[r:NEAR]->(b:Site) RETURN a.key AS a,b.key AS b,r.distanceM AS m")).rows));
  await measure("editSites", async () => {
    const keys = Array.from({length:size/100}, (_,i)=>String(i*100+9));
    await store.query("MATCH (s:Site) WHERE s.key IN $keys DETACH DELETE s",{keys});
    await load("Site","edits.csv");
  });
  await measure("refresh",async () => {
    await store.run("geo-enrich",near);
    await store.run("geo-enrich",within);
  });
  await verify("edited");
  await store.close();
  store = await measure("reopenEmpty", () => openSpatial(wasm));
  await build("replacement.csv","replace_");
  await verify("edited");
} finally {
  await store.close();
}
writeFileSync(join(directory,"graph.json"), JSON.stringify({
  ms, bytes, samples, maxRssKiB:process.resourceUsage().maxRSS, version:process.version
}));
