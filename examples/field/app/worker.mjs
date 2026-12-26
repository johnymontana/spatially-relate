import {openSpatial,decodedRouter} from "../../../browser/index.js";
import {loadGraph,routeCheck} from "../graph.mjs";
import {schema,local,verify} from "./verify.mjs";
let store,raw,router,revision,position,snapshot;
const cache=new Map();
const identity=(catalog,p,part)=>[catalog.host,catalog.engine,p.file,part.sha256,"drive"].join("|");
async function release() {
  cache.clear();
  snapshot=null;
  raw?.free();
  raw=router=revision=null;
  await store?.close();
  store=null;
}

async function handle({op,catalog,project,bytes,closed,reduced,index}) {
  if (op==="release") return release();
  const parts=schema(catalog);
  const part=parts.get(reduced?project.coreFile:project.file);
  const key=identity(catalog,project,part);
  if (!(Date.parse(project.expires)>Date.now())) throw Error("Expired");
  if (op==="open") {
    await release();
    await verify(bytes,part);
    const pack=JSON.parse(new TextDecoder().decode(bytes));
    if (pack.revision!==project.revision || pack.project!==project.project) throw Error("Wrong project");
    const wasm=async file=>new Uint8Array(await local(file,parts.get(file)));
    const started=performance.now();
    store=await openSpatial({relateWasm:await wasm("relate.wasm"),spatialWasm:await wasm("spatial.wasm")});
    const facts=await loadGraph(store,pack);
    const length=await routeCheck(store,pack);
    raw=await store.router({profile:"drive"});
    router=decodedRouter(raw);
    const selected=await store.query("MATCH (n:Junction {key:'b'}) RETURN n.key AS key");
    if (selected.rows[0]?.key!=="b") throw Error("Missing gate");
    position=pack.layers.Section[0][2].match(/\(([^,]+)/)[1].split(" ").map(Number);
    revision=project.file;
    snapshot=key;
    return {...facts,length,revision,frame:pack.frame,location:position,ms:performance.now()-started};
  }
  if (!router || snapshot!==key) throw Error("Recheck the current project");
  if (op==="pick") {
    const id=project.expected.visits[0];
    const result=await store.query("MATCH (b:Building {key:$id}) RETURN b.key AS id,b.name AS name",{id});
    if (result.error || result.rows.length!==1) throw Error("Missing building");
    return result.rows[0];
  }
  if (op==="page") {
    if (!Number.isInteger(index) || !project.pages[index]) throw Error("Unlisted page");
    const file=project.pages[index];
    let bytes=cache.get(file),read=0;
    if (!bytes) {
      try { bytes=await local(file,parts.get(file)); }
      catch { return {missing:true}; }
      read=bytes.byteLength;
    }
    cache.delete(file);
    cache.set(file,bytes);
    if (cache.size>2) cache.delete(cache.keys().next().value);
    return {bytes:bytes.slice(0),read,retained:[...cache.values()].reduce((s,b)=>s+b.byteLength,0)};
  }
  if (op==="route") {
    const start=performance.now();
    router.reopen();
    if (closed) router.close(...position);
    const out=raw.waypoints(["a","b"]);
    const back=raw.waypoints(["a","b","a"]);
    return {length:out.lengthM,ok:back.ok,reason:back.reason,leg:back.leg,ms:performance.now()-start};
  }
  throw Error("Unknown command");
}

let pending=Promise.resolve();
self.onmessage=({data})=>{
  pending=pending.then(async()=>{
    try {
      const result=await handle(data);
      postMessage({id:data.id,result},result?.bytes?[result.bytes]:[]);
    }
    catch {
      await release();
      postMessage({id:data.id,error:"Graph verification failed. Check the data and both WASM files."});
    }
  });
};
