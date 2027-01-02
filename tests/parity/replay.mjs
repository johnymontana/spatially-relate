// This file runs in the isolated npm consumer. Its only external imports
// are the API under test and Node built-ins. Network access is unnecessary.
import { isMainThread, Worker, workerData, parentPort } from "node:worker_threads";
import { readFileSync, writeFileSync, mkdirSync, cpSync } from "node:fs";
import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import { join } from "node:path";
import { equivalent } from "./compare.mjs";
import { analyses, browserAnalysis } from "./analysis.mjs";
import assert from "node:assert/strict";

const queries = {
  streets:"MATCH (n:Street) RETURN n.key AS key, n.geom AS geom, n.lengthM AS lengthM",
  buildings:"MATCH (n:Building) RETURN n.key AS key, n.geom AS geom, n.areaM2 AS areaM2, n.height AS height",
  arcs:"MATCH (a:Junction)-[r:SEGMENT]->(b:Junction) RETURN r.key AS key,a.key AS a,b.key AS b,r.foot AS foot,r.bike AS bike,r.car AS car,r.geom AS geom,r.lengthM AS lengthM",
  joins:"MATCH (a:Street)-[r:NEAR]->(b:Building) RETURN a.key + '/' + b.key AS key,r.distanceM AS distanceM",
  touches:"MATCH (a:Area)-[r:TOUCHES]->(b:Area) RETURN a.key + '/' + b.key AS key,r.sharedBoundaryM AS sharedBoundaryM",
  within:"MATCH (a:Area)-[:WITHIN]->(b:Area) RETURN a.key + '/' + b.key AS key",
  routes:"MATCH (n:RoutePath) RETURN n.key AS key,n.geom AS geom,n.cost AS cost,n.lengthM AS lengthM,n.unit AS unit",
  steps:"MATCH (p:RoutePath)-[r:ROUTE_STEP]->(j) RETURN r.seq AS key,j.key AS junction"
};
async function workflow(command,query,resume,analyze) {
  const totals = { nodes:0, relationships:0, skipped:0, warnings:[] };
  async function run(name,flags,filename) {
    const result = await command(name,flags,filename);
    if (flags["dry-run"]) assert.equal(result.status,"dry-run",result.message);
    else assert.ok(["window","complete"].includes(result.status),result.message);
    totals.nodes += result.nodesCreated;
    totals.relationships += result.relationshipsCreated;
    totals.skipped += result.skipped;
    totals.warnings.push(...result.warnings.map(w => w.replace(/.*[/\\]([^/\\]*\.parquet)/g,"$1")));
    return result;
  }
  await run("osm-to-graph",{},"public/fixtures/osm/contract.osm.pbf");
  await run("overture-to-graph",{theme:"buildings"},"public/buildings.parquet");
  let offset = 0;
  do {
    const r = await run("geo-import",{label:"Street",key:"street",...(resume ? {limit:3,offset} : {})},"streets.geojson");
    assert.ok(r.nextOffset == null || r.nextOffset > offset);
    offset = r.nextOffset;
  } while (offset != null);
  await run("geo-enrich",{from:"Street",to:"Building",predicate:"dwithin",geometry:true,"distance-m":100,props:["distanceM"]});
  await run("geo-route",{mode:"pairs",steps:true,pairs:"pairs.csv"});
  // A feature count alone would miss the wrong side of a dateline cut,
  // reversed source ownership and an exclusive boundary at exactly zero.
  await run("geo-import",{label:"Seam",key:"id"},"public/fixtures/antimeridian.csv");
  const inside = await run("geo-enrich", {from:"Seam",to:"Seam",predicate:"within",
    "from-where":"n.key IN ['east','west','zero','minus','plus']",
    "to-where":"n.key = 'zone'", "dry-run":true});
  assert.deepEqual(inside.details.samplePairs.map(p=>p[0]).sort(), ["east","minus","plus","west"]);
  const owner = await run("geo-enrich", {from:"Seam",predicate:"dwithin",
    "from-where":"n.key = 'track'","to-where":"n.key = 'pin'",geometry:true,"distance-m":23,
    type:"CLOSE_PAIR"});
  assert.equal(owner.details.pairs,1);
  const pairs = await query("MATCH (a:Seam)-[:CLOSE_PAIR]->(b:Seam) RETURN a.key AS a,b.key AS b");
  assert.deepEqual(pairs,[{a:"pin",b:"track"}]);
  // Use the same unfiltered self-joins as the MCP comparison.
  await run("geo-import",{label:"Area",key:"id",strict:true},"public/fixtures/circumpolar.csv");
  await run("geo-enrich",{from:"Area",to:"Area",predicate:"touches",props:["sharedBoundaryM"]});
  await run("geo-enrich",{from:"Area",to:"Area",predicate:"within"});
  const local = {key:"name",frame:"Bench","wkt-column":"shape"};
  await run("geo-import",{...local,label:"Item"},"public/fixtures/predicates/items.csv");
  await run("geo-import",{...local,label:"Yard"},"public/fixtures/predicates/zone.csv");
  const boundary = await run("geo-enrich",{from:"Item",to:"Yard",predicate:"coveredBy",
    "from-where":"n.key IN ['inside','gate','hole','outside']", "dry-run":true});
  assert.deepEqual(boundary.details.samplePairs.map(p=>p[0]).sort(),["gate","inside"]);
  for (const report of [inside,boundary]) {
    assert.equal(report.recorded,false);
    assert.equal(report.rowsSent,0);
  }
  const graph = {totals, pairs, seam:inside.details.samplePairs, boundary:boundary.details.samplePairs};
  for (const [name,statement] of Object.entries(queries)) {
    const rows = await query(statement);
    const byKey = Object.fromEntries(rows.map(({key,...other}) => [key,other]));
    assert.equal(rows.length,Object.keys(byKey).length, name);
    assert.ok(rows.length, name);
    graph[name] = byKey;
  }
  assert.ok(graph.buildings.shared.geom.includes("),("),"lost hole");
  assert.ok(Object.values(graph.arcs).filter(r => r.a === "n3").length > 1);
  assert.ok(graph.touches["boreal/siberia"].sharedBoundaryM > 0);
  assert.ok(graph.within["cap/arctic"]);
  graph.analyses = await analyses(analyze);
  return graph;
}

if (!isMainThread) {
  globalThis.fetch = () => { throw Error("Parity workflow must be offline"); };
  const {openSpatial, interiorMetres} = await import("@johnymontana/spatially-relate");
  const store = await openSpatial({
    relateWasm:readFileSync(new URL(import.meta.resolve("@relate/relate-wasm/relate_bg.wasm"))),
    spatialWasm:readFileSync(new URL(import.meta.resolve("@johnymontana/spatially-relate/spatial.wasm"))),
  });
  try {
    const command=(name,flags,file) => {
      const input = file ? new File([readFileSync(file)],file.split("/").pop()) :
        flags.pairs ? readFileSync(flags.pairs,"utf8") : undefined;
      return store.run(name,flags,input);
    };
    parentPort.postMessage(await workflow(command,async stmt => (await store.query(stmt)).rows,
      workerData, browserAnalysis(store, interiorMetres)));
  } finally { await store.close(); }
} else {
  const root = process.argv[2];
  cpSync(join(root,"examples/geometry"), "geometry", {recursive:true});
  const dist = process.env.SPATIAL_BIN_DIR || join(root,"target/debug");
  const source=readFileSync(join(root,"web/src/guide/portland.json"));
  assert.equal(createHash("sha256").update(source).digest("hex"),"2ece0cf22d205493f70837b47c0f62bce9318e6a39fe269b9eaf3c221a8c0ec0");
  const roads=JSON.parse(source).streets.filter(s=>s.some(([x,y])=>Math.abs(x+122.68)<.003 && Math.abs(y-45.52)<.003)).slice(0,12);
  assert.ok(roads.length===12);
  // These two grade-separated lines have no shared vertex and introduce
  // no routable junction. The OSM network supplies the actual topology.
  roads.push([[-122.6805,45.52],[-122.6795,45.52]],[[-122.68,45.5195],[-122.68,45.5205]]);
  writeFileSync("streets.geojson",JSON.stringify({type:"FeatureCollection",features:roads.map((coordinates,i)=>({
    type:"Feature",properties:{street:"line"+i},geometry:{type:"LineString",coordinates}}))}));
  writeFileSync("pairs.csv","fromKey,toKey\nn3,n4\n");
  const env={...process.env, XDG_CONFIG_HOME:join(process.cwd(),"config"), RELATE_AGENT_MODE:"0", RELATE_MAX_ROWS:"0"};
  const cli=(...args)=>execFileSync(env.RELATE_BIN||"relate",args,{env,encoding:"utf8"}).trim();
  cli("telemetry","off");
  for (const name of ["geo-import","geo-enrich","geo-route","osm-to-graph","overture-to-graph","geo-analyze"]) {
    mkdirSync(name);
    cpSync(join(dist,name),join(name,name));
    cpSync(join(root,"extensions",name,"package/extension.json"),join(name,"extension.json"));
    cli("extension","install",name,"--from",join(process.cwd(),name));
  }
  // The checked-in terrain example uses the separate raster WASM build.
  execFileSync(process.execPath, [join(root,"examples/terrain/native/compare.mjs")], {env,stdio:"inherit"});
  const version=JSON.parse(readFileSync("node_modules/@johnymontana/spatially-relate/package.json")).version;
  let expected;
  for (const resume of [false,true]) {
    const db=resume?"windows":"full";
    const cmd=(name,flags,file)=>{
      const args=Object.entries(flags).flatMap(([k,v])=>["--"+k,...(v===true?[]:[String(v)])]);
      const result=cli("run",name,...(file?[file]:[]),...args,"--json","-d",db);
      return JSON.parse(result.split("\n").find(line=>line.startsWith("{")));
    };
    const query=stmt=>JSON.parse(cli("query","-d",db,"--mode","json",stmt)).data;
    const analyze=(operation,input)=>{
      const report=cmd("geo-analyze",{operation,request:JSON.stringify(input)});
      assert.equal(report.recorded,false);
      assert.equal(report.rowsSent,0);
      return report.details.result;
    };
    const native=await workflow(cmd,query,resume,analyze);
    expected??=native;
    equivalent(native,expected,"native."+db);
    const worker=new Worker(new URL(import.meta.url),{workerData:resume});
    const observed=await new Promise((resolve,reject)=>{worker.once("message",resolve);worker.once("error",reject);});
    equivalent(observed,expected,"worker."+db);
  }
  console.log("Offline parity passed",version,cli("--version").split("\n")[0],"OSM contract, synthetic buildings, Portland 2026-11-18.0",expected.totals);
}
