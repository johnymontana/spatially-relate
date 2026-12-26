import {test} from "node:test";
import assert from "node:assert/strict";
import {readFileSync} from "node:fs";
import {openSpatial,RangeCache} from "../index.js";

const file = path => readFileSync(new URL("../../fixtures/"+path,import.meta.url));
const buildings=file("overture/buildings.parquet");
const local=new File([file("downtown-buildings.geojson")],"buildings.geojson");
const bbox="-123,45,-122,46", flags={theme:"buildings",bbox};
const url="https://fixture.invalid/buildings.parquet";
const run="overture-to-graph";
async function open(t) {
  const store=await openSpatial({
    ontology:false,
    relateWasm:readFileSync(new URL(import.meta.resolve("@relate/relate-wasm/relate_bg.wasm"))),
    spatialWasm:readFileSync(new URL("../generated/relate_geo_web_bg.wasm",import.meta.url)),
  });
  t.after(()=>store.close());
  return store;
}
const count=async (s,label)=> (await s.query("MATCH (n:"+label+") RETURN count(n) AS n")).rows[0].n;

function server(t, handler) {
  const original=globalThis.fetch;
  t.after(()=>globalThis.fetch=original);
  const log=[];
  globalThis.fetch=async (uri,init)=>{
    assert.equal(init.credentials,"omit");
    log.push([uri,init.headers.Range]);
    return handler(uri,init,log);
  };
  return log;
}
function reply(data,range,etag='"v1"',policy="public") {
  const [a,b]=range.slice(6).split("-");
  const start=a ? +a : Math.max(0,data.length-b);
  const end=a ? +b : data.length-1;
  return new Response(data.slice(start,end+1),{status:206,headers:{
    "content-range":"bytes "+start+"-"+end+"/"+data.length,
    etag, "cache-control":policy
  }});
}
// Keep the original column offsets but move the footer beyond the initial suffix.
const footer=buildings.length-buildings.readUInt32LE(buildings.length-8)-8;
const padded=Buffer.concat([buildings.subarray(0,footer),Buffer.alloc(300000),buildings.subarray(footer)]);

test("upload preflight verifies content and enforces inclusive limits before writes",async t=>{
  const s=await open(t);
  const request=["geo-import",{label:"Sample"},local];
  const plan=await s.plan(...request);
  assert.equal(plan.uploadBytes,local.size);
  assert.equal(await count(s,"GeoImportRun"),0);
  await assert.rejects(s.run(...request,{limits:{maxTransferBytes:local.size-1}}),/maxTransferBytes/);
  await assert.rejects(s.run(...request,{limits:{maxFeatures:3}}),/maxFeatures/);
  await assert.rejects(s.run(...request,{limits:{maxDecodedBytes:5}}),/maxDecodedBytes/);
  assert.equal(await count(s,"Sample"),0);
  await assert.rejects(s.run("geo-import",{},local,{plan}),/plan/);
  await assert.rejects(s.run("geo-import",request[1],new File(["oops"],local.name),{plan}),/plan/);
  const summary=await s.run(...request,{plan,limits:{maxTransferBytes:local.size,maxFeatures:4}});
  assert.equal(summary.nodesCreated,4);
});

test("range preflight does not fetch data, over-budget requests stop and cache validates every retry",async t=>{
  const s=await open(t);
  let tag='"one"', policy="public";
  const log=server(t,(_,init)=>reply(padded,init.headers.Range,tag,policy));
  const plan=await s.plan(run,flags,url);
  assert.ok(plan.transferBytes>0 && plan.metadataBytes>0 && plan.uncompressedBytes>0);
  assert.equal(plan.rowUpperBound,6);
  assert.ok(log.every(([,range])=>range.startsWith("bytes=-")));
  const total=plan.transferBytes+plan.metadataBytes;
  await assert.rejects(s.run(run,flags,url,{plan,limits:{maxTransferBytes:total-1}}),/maxTransferBytes/);
  assert.equal(await count(s,"GeoImportRun"),0);
  const cache=new RangeCache();
  const cold=await s.run(run,flags,url,{cache,plan,limits:{maxTransferBytes:total}});
  assert.equal(cold.details.execution.networkBytes,total);
  assert.ok(cache.size>0);
  const warm=await s.run(run,flags,url,{cache});
  assert.equal(warm.details.execution.reusedBytes,plan.transferBytes);
  assert.equal(warm.nodesCreated,0);
  tag='"two"';
  assert.equal((await s.run(run,flags,url,{cache})).details.execution.reusedBytes,0);
  policy="no-store";
  await s.run(run,flags,url,{cache});
  assert.equal(cache.size,0);
  cache.clear();
});

test("index pruning keeps unknown and touching extents, and caches only a pinned release",async t=>{
  const s=await open(t);
  const log=server(t,(uri,init)=>{
    if (uri.includes("collections.parquet")) return new Response(file("overture/collections.parquet"));
    if (uri.includes("list-type")) throw Error("unexpected fallback");
    return reply(buildings,init.headers.Range);
  });
  const args={...flags,release:"2000-01-01.0"};
  const plan=await s.plan(run,args);
  assert.equal(plan.indexes[0].skippedFooters,1);
  assert.equal(plan.indexes[0].candidates,3);
  const result=await s.run(run,args,undefined,{plan});
  assert.equal(result.nodesCreated,6);
  assert.equal(log.filter(([uri])=>uri.includes("collections.parquet")).length,1);
  assert.equal(log.filter(([uri])=>uri.endsWith("/b.parquet")).length,0);
  assert.ok(!log.some(([uri])=>uri.includes("unused.invalid")));
});

test("an unreadable index falls back to bounded listing, and whole documents have unknown costs",async t=>{
  const s=await open(t);
  server(t,(uri,init)=>{
    if (uri.includes("collections.parquet")) return new Response("corrupt");
    if (uri.includes("list-type")) return new Response("<ListBucketResult><IsTruncated>false</IsTruncated><Contents><Key>release/2000-02-01.0/theme=buildings/type=building/a.parquet</Key><Size>123</Size></Contents></ListBucketResult>");
    return reply(buildings,init.headers.Range);
  });
  const plan=await s.plan(run,{...flags,release:"2000-02-01.0"});
  assert.ok(plan.indexes[0].fallback);
  const whole=await s.plan("geo-import",{bbox},"https://fixture.invalid/test.geojson");
  assert.ok(whole.unknown.includes("transferBytes"));
});

test("combined network plan accounts for the outside connector directory",async t=>{
  const s=await open(t);
  server(t,(uri,init)=>reply(file("overture/transportation/type="+(uri.includes("segments")?"segment":"connector")+"/part-00000.parquet"),init.headers.Range));
  const args={theme:"transportation",bbox,segments:"https://fixture.invalid/segments.parquet",connectors:"https://fixture.invalid/connectors.parquet"};
  const plan=await s.plan(run,args);
  assert.deepEqual(plan.files.map(f=>f.phase),["segments","connectors"]);
  await assert.rejects(s.run(run,args,undefined,{limits:{maxTransferBytes:plan.networkBytes-1}}),/maxTransferBytes/);
  assert.equal(await count(s,"Junction"),0);
  assert.equal((await s.run(run,args,undefined,{plan})).relationshipsCreated,20);
});

test("cancellation interrupts a fetch and leaves the queue usable",async t=>{
  const s=await open(t);
  const cancel=new AbortController();
  server(t,(_,init)=>new Promise((_,reject)=>{
    init.signal.addEventListener("abort",()=>reject(init.signal.reason),{once:true});
    cancel.abort();
  }));
  await assert.rejects(s.run(run,flags,url,{signal:cancel.signal}),{name:"AbortError"});
  await assert.rejects(s.run("geo-import",{},local,{signal:cancel.signal}),{name:"AbortError"});
  assert.equal(await count(s,"GeoImportRun"),0);
});

test("cancellation between CPU windows reports committed counts and supports retry",async t=>{
  const s=await open(t);
  const cancel=new AbortController();
  const events=[];
  await assert.rejects(s.run("geo-import",{label:"Place"},local,{windowSize:1,signal:cancel.signal,
    onProgress:e=>{events.push(e.phase);if(e.phase==="write")setTimeout(()=>cancel.abort(),0);}}),
    e=>e.name==="AbortError" && e.execution.committed.nodesCreated===1 && e.execution.resume.offset===1);
  assert.equal(await count(s,"Place"),1);
  assert.deepEqual(events,["start","query","decode","write"]);
  await s.run("geo-import",{label:"Place",offset:1},local);
  assert.equal(await count(s,"Place"),4);
});

test("a failed second pass can retry from validated segment bytes without duplicating arcs", async t => {
  const s = await open(t);
  const cache = new RangeCache();
  const pad = part => {
    const bytes = file("overture/transportation/type="+part+"/part-00000.parquet");
    const at = bytes.length-bytes.readUInt32LE(bytes.length-8)-8;
    return Buffer.concat([bytes.subarray(0,at),Buffer.alloc(300000),bytes.subarray(at)]);
  };
  const segment = pad("segment"), connector = pad("connector");
  let interrupted = true;
  const log = server(t,(uri,init) => {
    const range = init.headers.Range;
    if (interrupted && uri.includes("connectors") && !range.startsWith("bytes=-")) {
      return new Response(null,{status:503,headers:{"Retry-After":"0"}});
    }
    return reply(uri.includes("segments") ? segment : connector,range);
  });
  const args = {theme:"transportation", bbox, segments:"https://fixture.invalid/segments.parquet",
    connectors:"https://fixture.invalid/connectors.parquet"};
  const load = () => s.run(run,args,undefined,{cache});
  await assert.rejects(load(),/503/);
  assert.ok(cache.size > 0);
  assert.equal(await count(s,"Junction"),0);
  interrupted = false;
  log.length = 0;
  const retried = await load();
  assert.ok(retried.details.execution.reusedBytes > 0);
  assert.equal(retried.relationshipsCreated,20);
  assert.equal(log.filter(([uri,r])=>uri.includes("segments") && !r.startsWith("bytes=-")).length,0);
  assert.equal((await load()).relationshipsCreated,0);
});

test("changed validators, invalid ranges and truncated bytes never populate a cache",async t=>{
  const s = await open(t);
  const cache = new RangeCache();
  let mode = "valid";
  server(t,(_,init)=>{
    const range = init.headers.Range;
    if (mode === "ignored") return new Response(padded,{headers:{"Content-Length":String(padded.length)}});
    if (mode === "unsatisfied") return new Response(null,{status:416});
    const response = reply(padded,range,mode === "changed" ? '"v2"' : '"v1"');
    if (mode === "wrong") response.headers.set("Content-Range","bytes 1-4/5");
    if (mode === "truncated") {
      response.headers.set("Retry-After","0");
      return new Response(null,{status:206,headers:response.headers});
    }
    return response;
  });
  const plan = await s.plan(run,flags,url);
  for (const [name,reason] of [["changed",/source, filters or schema/],["ignored",/ignored Range/],
    ["unsatisfied",/416/],["wrong",/Invalid Content-Range/],["truncated",/Truncated/]]) {
    mode = name;
    await assert.rejects(s.run(run,flags,url,{plan,cache}),reason);
    assert.equal(cache.size,0);
  }
  mode = "valid";
  assert.equal((await s.run(run,flags,url,{cache:new RangeCache(1)})).nodesCreated,6);
});

test("queued jobs abort independently and a retry delay can be interrupted",async t=>{
  const s = await open(t);
  const first = new AbortController(), queued = new AbortController();
  const started = Promise.withResolvers();
  const log = server(t,()=>{
    started.resolve();
    return new Response(null,{status:503,headers:{"Retry-After":"30"}});
  });
  const active = s.run(run,flags,url,{signal:first.signal});
  await started.promise;
  const waiting = s.run("geo-import",{label:"Place"},local,{signal:queued.signal});
  queued.abort();
  await assert.rejects(waiting,{name:"AbortError"});
  first.abort();
  await assert.rejects(active,{name:"AbortError"});
  assert.equal(log.length,1);
  assert.equal(await count(s,"Place"),0);
});

test("cancelling CPU work at decode prevents the write", async t=>{
  const s=await open(t);
  const cancel=new AbortController();
  await assert.rejects(s.run("geo-import",{label:"Place"},local,{signal:cancel.signal,
    onProgress:e=>{if(e.phase==="decode")cancel.abort();}}),
    e=>e.name==="AbortError" && e.execution.committed.rowsSent===0);
  assert.equal(await count(s,"Place"),0);
});

test("an evolving latest pointer cannot change a planned release during STAC fallback",async t=>{
  const store = await open(t);
  let lookups = 0;
  const log = server(t,(uri,init)=>{
    const prefix = new URL(uri).searchParams.get("prefix");
    if (prefix === "release/") {
      const version = ++lookups === 1 ? "2000-03-01.0" : "2000-04-01.0";
      return new Response("<ListBucketResult><CommonPrefixes><Prefix>release/"+version+"/</Prefix></CommonPrefixes></ListBucketResult>");
    }
    if (uri.includes("collections.parquet")) throw Error("CORS blocked index");
    if (prefix) return new Response("<ListBucketResult><Contents><Key>"+prefix+"a.parquet</Key><Size>123</Size></Contents></ListBucketResult>");
    return reply(buildings,init.headers.Range);
  });
  const args = {...flags,release:"latest"};
  const plan = await store.plan(run,args);
  assert.equal(plan.release,"2000-03-01.0");
  assert.ok(plan.indexes[0].fallback);
  const result = await store.run(run,args,undefined,{plan});
  assert.equal(result.details.execution.release,plan.release);
  assert.equal(lookups,1);
  assert.ok(!log.some(([u])=>u.includes("2000-04-01")));
  await assert.rejects(store.plan(run,args,undefined,{limits:{maxTransferBytes:1}}),/maxTransferBytes/);
});

test("an incompatible index schema uses the original prefix within budget",async t=>{
  const store = await open(t);
  server(t,(uri,init)=>{
    if (uri.includes("collections.parquet")) return new Response(buildings);
    const prefix = new URL(uri).searchParams.get("prefix");
    if (prefix) return new Response("<ListBucketResult><Contents><Key>"+prefix+"a.parquet</Key><Size>123</Size></Contents></ListBucketResult>");
    return reply(buildings,init.headers.Range);
  });
  const args = {...flags,release:"2000-05-01.0"};
  const plan = await store.plan(run,args);
  assert.match(plan.indexes[0].fallback,/schema/);
  await assert.rejects(store.run(run,args,undefined,{limits:{maxTransferBytes:plan.networkBytes-1}}),/maxTransferBytes/);
  assert.equal(await count(store,"GeoImportRun"),0);
});

test("private URL material stays out of retry diagnostics, cancellations and history", async t=>{
  const s=await open(t);
  const privateUrl=url+"?signature=CANARY-field";
  let fails=1;
  const requests=server(t,(uri,init)=>{
    if (fails-->0) throw new TypeError("Retry "+uri);
    return reply(padded,init.headers.Range);
  });
  const safe=value=>assert.doesNotMatch(JSON.stringify(value),/CANARY/);
  const plan=await s.plan(run,flags,privateUrl);
  safe(plan);
  assert.ok(requests.length>1);
  safe(await s.run(run,flags,privateUrl,{plan}));
  const abort=new AbortController();
  await assert.rejects(s.run(run,flags,privateUrl,{signal:abort.signal,onProgress:()=>abort.abort()}),
    error=>{safe([error.execution,String(error)]);return error.name==="AbortError";});
  fails=5;
  await assert.rejects(s.run(run,flags,privateUrl),error=>{
    safe([error.execution,String(error)]);
    return true;
  });
  const rows=(await s.query("MATCH (r:GeoImportRun) RETURN properties(r) AS props")).rows;
  assert.ok(rows.length);
  safe(rows);
});

test("operation totals retain earlier diagnostics and zero pair windows",async t=>{
  const s=await open(t);
  const csv=rows=>new File(["id,lon,lat\n"+rows],"points.csv");
  for (const [i,size] of [1,2,3].entries()) {
    const r=await s.run("geo-import",{label:"Section"+i,key:"id"},csv("a,7,44\nb,7.01,44\n"),{windowSize:size});
    const {totals}=r.details.execution;
    assert.equal(totals.complete,true);
    assert.equal(totals.rowsSent,2);
    assert.equal(totals.nodesCreated,2);
  }
  const empty=await s.run("geo-import",{label:"Empty"},csv(""),{windowSize:1});
  assert.equal(empty.details.execution.totals.rowsSent,0);
  const bad=await s.run("geo-import",{label:"Point",key:"id"},csv(",7,44\na,7,44\n"),{windowSize:1});
  const {totals,windows}=bad.details.execution;
  assert.equal(totals.skipped,1);
  assert.ok(windows[0].warnings.length);
  const join=await s.run("geo-enrich",{from:"Section0",to:"Point",predicate:"dwithin","distance-m":1},
    undefined,{windowSize:1});
  assert.equal(join.details.execution.totals.pairs,1);
  assert.equal(join.details.execution.totals.relationshipsCreated,1);
  assert.equal((await s.query("MATCH (:Section0)-[r:NEAR]->(:Point) RETURN count(r) AS n")).rows[0].n,1);
});

test("broker survives port replacement and cannot refill a cleared cache from a late read",async t=>{
  const s=await open(t), owner=new RangeCache();
  let clear=true;
  server(t,(_,init)=>{
    if (clear && !init.headers.Range.startsWith("bytes=-")) owner.clear();
    return reply(padded,init.headers.Range);
  });
  const read=async()=>{
    const port=owner.connect();
    try { return (await s.run(run,flags,url,{cache:port})).details.execution; }
    finally {port.close();}
  };
  await read();
  assert.equal(owner.size,0);
  clear=false;
  await read();
  assert.ok(owner.size);
  assert.equal((await read()).reusedBytes,owner.size);
  owner.evict(url);
  assert.equal(owner.size,0);
  assert.equal((await read()).reusedBytes,0);
});

test("a cancelled client and tampered range cannot affect a replacement worker",async t=>{
  const s=await open(t), cache=new RangeCache();
  const controller=new AbortController();
  server(t,(_,init)=>reply(padded,init.headers.Range));
  const cold=await s.run(run,flags,url,{cache});
  const port=cache.connect();
  t.after(()=>port.close());
  // Simulate corruption after structured clone but before the borrower reads.
  port.addEventListener("message",({data})=>{
    const bytes=data.value?.item?.data;
    if (bytes) bytes[0]^=1;
  });
  const repaired=await s.run(run,flags,url,{cache:port});
  assert.equal(repaired.details.execution.reusedBytes,0);
  assert.equal(repaired.details.execution.networkBytes,cold.details.execution.networkBytes);
  const stalled=new MessageChannel();
  t.after(()=>{stalled.port1.close();stalled.port2.close();});
  stalled.port1.onmessage=()=>controller.abort();
  await assert.rejects(s.run(run,flags,url,{cache:stalled.port2,signal:controller.signal}),{name:"AbortError"});
  assert.equal((await s.run(run,flags,url,{cache})).status,"complete");
});
