import {test} from "node:test";
import assert from "node:assert/strict";
import {readFileSync} from "node:fs";
import {openSpatial, transferList} from "../index.js";
const fixture = path => new File([readFileSync(new URL("../../"+path,import.meta.url))],path.split("/").pop());
async function open(t) {
  const store=await openSpatial({
    ontology:false,
    relateWasm:readFileSync(new URL(import.meta.resolve("@relate/relate-wasm/relate_bg.wasm"))),
    spatialWasm:readFileSync(new URL("../generated/relate_geo_web_bg.wasm",import.meta.url)),
  });
  t.after(()=>store.close());
  return store;
}

test("matching separates union, coverage, ambiguity, level compatibility and lineage",async t=>{
  const s=await open(t);
  const put=(label,key,geom,layer=0)=>s.query("CREATE (n:"+label+" {frame:'Lab',key:$key,geom:$geom,layer:$layer,sourceRelease:'v1'})",{key,geom,layer});
  await put("A","a","POLYGON((0 0,10 0,10 10,0 10,0 0))");
  const b="POLYGON((2 0,12 0,12 10,2 10,2 0))";
  await put("B","b",b);
  await put("B","a",b);
  await put("A","way","LINESTRING(0 0,100 0)");
  await put("B","bridge","LINESTRING(0 0,100 0)",1);
  const read=async()=> (await s.run("geo-enrich",{from:"A",to:"B",predicate:"match"})).details.matches;
  const [footprint,road]=await read();
  assert.deepEqual(await read(),[footprint,road]);
  assert.equal(footprint.outcome,"ambiguous");
  assert.deepEqual(footprint.candidates.map(x=>x.target.key),["a","b"]);
  const best=footprint.candidates[0];
  assert.equal(best.target.release,"v1");
  assert.equal(best.components.fromCoverage,0.8);
  assert.equal(best.components.iou,80/120);
  assert.equal(road.outcome,"unmatched");
  assert.equal(road.candidates[0].compatible,false);
  await put("B","way2","LINESTRING(0 2,100 2)");
  await put("B","way1","LINESTRING(100 1,0 1)");
  assert.equal((await read())[1].outcome,"ambiguous");
  assert.equal((await s.query("MATCH (r:GeoImportRun) RETURN count(r) AS n")).rows[0].n,0);
});

test("scopes replace complete facts only, stale downstream scopes and preserve manual links",async t=>{
  const s=await open(t);
  await s.query("CREATE (a:A {key:'a',geom:'POINT(0 0)'}),(b:B {key:'b',geom:'POINT(0 0)'}),(c:B {key:'c',geom:'POINT(1 1)'}),(a)-[:NEAR]->(c)");
  const scope={owner:"maps",operation:"near",version:"v1",partition:"north",parameters:"10m",datasets:{survey:"v1"},expectedRevision:0,fromCount:1,toCount:2,complete:true};
  const flags={from:"A",to:"B",predicate:"dwithin",geometry:true,"distance-m":10};
  const first=await s.reconcile(flags,scope);
  const id=first.details.diff.scope;
  assert.equal(first.relationshipsCreated,1);
  const next={...scope,expectedRevision:1};
  assert.equal((await s.reconcile(flags,next)).rowsSent,0);
  await assert.rejects(s.reconcile(flags,scope),/stale writer/);
  await assert.rejects(s.reconcile(flags,{...next,toCount:1}),/incomplete/);
  await assert.rejects(s.reconcile({...flags,"from-limit":1},next),/unwindowed/);
  const downstream={...scope,owner:"visibility",dependencies:[id],toCount:1,factCount:1};
  await s.reconcile({from:"A",to:"B"},downstream,[{from:"a",to:"b",predicate:"VISIBLE"}]);
  await s.query("MATCH (b:B {key:'b'}),(c:B {key:'c'}) SET b.geom='POINT(1 1)',c.geom='POINT(0 0)'");
  const dry=await s.reconcile({...flags,"dry-run":true},next);
  const changed=await s.reconcile(flags,next);
  assert.deepEqual(changed.details.diff,dry.details.diff);
  assert.equal(changed.relationshipsDeleted,1);
  assert.equal(changed.relationshipsCreated,1);
  assert.equal(changed.details.diff.staleScopes.length,1);
  await assert.rejects(s.reconcile({from:"A",to:"B"},{...downstream,expectedRevision:1},
    [{from:"a",to:"b",predicate:"VISIBLE"}]),/stale writer/);
  assert.equal((await s.query("MATCH (d:GeoDerivation {stale:true}) RETURN count(d) AS n")).rows[0].n,1);
  await s.query("MATCH (c:B {key:'c'}) SET c.geom='POINT(1 1)'");
  assert.equal((await s.reconcile(flags,{...scope,expectedRevision:2})).relationshipsDeleted,1);
  assert.equal((await s.query("MATCH (:A)-[r]->(:B) RETURN count(r) AS n")).rows[0].n,2);
});

test("owned, paged join buffers preserve holes and associations after close",async t=>{
  const s=await open(t);
  const flags={label:"Section",key:"section"};
  await s.run("geo-import",flags,fixture("examples/roadside/public/sections.geojson"));
  await s.run("overture-to-graph",{theme:"buildings"},fixture("examples/roadside/public/buildings.parquet"));
  await s.run("geo-enrich",{from:"Section",to:"Building",predicate:"dwithin",geometry:true,"distance-m":100,props:["distanceM"]});
  const request={label:"Building",join:{from:"Section",type:"NEAR"},properties:["height","missing"],limit:1};
  const p=await s.featurePage(request);
  const copy=structuredClone(p,{transfer:transferList(p)});
  assert.equal(p.coordinates.byteLength,0);
  const q=await s.featurePage({...request,after:p.next});
  const all=await s.featurePage({...request,limit:5});
  await s.close();
  assert.deepEqual(all.keys,["long","shared"]);
  assert.deepEqual([...all.coordinates],[...copy.coordinates,...q.coordinates]);
  assert.deepEqual([...q.ringOffsets],[0,5,10]);
  assert.deepEqual([...all.targets],[0,0,1,1]);
  assert.deepEqual([...all.attributes.missing.valid],[0,0]);
  assert.equal(all.units,"degrees");
});

test("transfer columns preserve local coordinates, numeric nulls, large string keys and multipart boundaries",async t=>{
  const s=await open(t);
  await s.query("CREATE (:Shape {frame:'Lab',key:'9007199254740993123',geom:'POINT(1 2)'}),(:Shape {frame:'Lab',key:'b',geom:'MULTIPOLYGON(((0 0,1 0,1 1,0 0)),((3 3,4 3,4 4,3 3)))'}),(:Shape {frame:'Lab',key:'z',geom:'LINESTRING(1 2,2 3)',score:0})");
  const page=await s.featurePage({label:"Shape",properties:["score"]});
  assert.equal(page.keys[0],"9007199254740993123");
  assert.equal(page.frame,"Lab");
  assert.deepEqual([...page.types],[1,6,2]);
  assert.deepEqual([...page.featureOffsets],[0,1,3,4]);
  assert.deepEqual([...page.attributes.score.valid],[0,0,1]);
  assert.ok(page.attributes.score.values instanceof Float64Array);
  assert.ok(transferList(page).includes(page.attributes.score.values.buffer));
  await assert.rejects(s.featurePage({label:"Shape",limit:2049}),/limit/);
});

test("replacement verifies unique endpoints, repairs missing links and survives cancellation",async t=>{
  const s=await open(t);
  await s.query("CREATE (:A {key:'a'}),(:B {key:'b'}),(:B {key:'b'})");
  const flags={from:"A",to:"B"};
  const scope={owner:"test",operation:"review",version:"v1",partition:"west",parameters:"source",
    datasets:{survey:"v1"},expectedRevision:0,fromCount:1,toCount:1,factCount:1,complete:true};
  const facts=[{from:"a",to:"b",predicate:"MATCHED"}];
  await assert.rejects(s.reconcile(flags,scope,facts),/duplicate/);
  await s.query("MATCH (b:B) DETACH DELETE b");
  await assert.rejects(s.reconcile(flags,scope,facts),/missing/);
  await s.query("CREATE (:B {key:'b'})");
  await s.reconcile(flags,scope,facts);
  const cancel=new AbortController();
  await assert.rejects(s.reconcile(flags,{...scope,fromCount:0,toCount:0,factCount:0,expectedRevision:1},[],
    {signal:cancel.signal,onProgress:e=>{if(e.phase==="decode")cancel.abort();}}),{name:"AbortError"});
  assert.equal((await s.query("MATCH ()-[r:GEO_ASSERTION]->() RETURN count(r) AS n")).rows[0].n,1);
  await s.query("MATCH (b:B) DETACH DELETE b");
  await s.query("CREATE (:B {key:'b'})");
  assert.equal((await s.reconcile(flags,{...scope,expectedRevision:1},facts)).relationshipsCreated,1);
});
