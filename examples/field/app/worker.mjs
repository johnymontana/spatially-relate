import {openSpatial,decodedRouter} from "../../../browser/index.js";
import {loadGraph,routeCheck} from "../graph.mjs";
import {schema,local,verify} from "./verify.mjs";
let store,raw,router,revision,position;
async function release() {
  raw?.free();
  raw=router=revision=null;
  await store?.close();
  store=null;
}

async function handle({op,catalog,project,bytes,closed}) {
  if (op==="open") {
    await release();
    const parts=schema(catalog);
    await verify(bytes,parts.get(project.file));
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
    return {...facts,length,revision,frame:pack.frame,location:position,ms:performance.now()-started};
  }
  if (op==="release") return release();
  if (!router || revision!==project.file) throw Error("Recheck the current project");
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
    try { postMessage({id:data.id,result:await handle(data)}); }
    catch {
      await release();
      postMessage({id:data.id,error:"Graph verification failed. Check the data and both WASM files."});
    }
  });
};
