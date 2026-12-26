import { features } from "./fixture.js";

const now = () => performance.timeOrigin + performance.now();
const linear = new Set();
// Observe only this isolated benchmark worker. Keep the original calls and
// return values. Read the current buffer after every possible memory growth.
for (const k of ["instantiateStreaming", "instantiate"]) {
  const original = WebAssembly[k];
  WebAssembly[k] = async (...args) => {
    const result = await original(...args);
    const memory = (result.instance ?? result).exports.memory;
    if (memory) linear.add(memory);
    return result;
  };
}
const memory = () => [...linear].map(m => m.buffer.byteLength);
const timing = () => performance.getEntriesByType("resource").map(
  ({name,transferSize,decodedBodySize,duration})=>({file:name.split("/").at(-1),transferSize,decodedBodySize,duration}));
let store, transferList;
const links = "MATCH (a:Section)-[r:NEAR]->(b:Building) RETURN b.key AS target, a.key AS source, r.distanceM AS distanceM ORDER BY target, source";

async function task({action, options, format, limit}) {
  const start = now();
  if (action === "start") {
    const api = await import("@johnymontana/spatially-relate");
    transferList = api.transferList;
    let cached = {};
    if (options.cache === "storage") {
      const cache = await caches.open("pinned-control");
      for (const [name,key] of Object.entries(options.assets)) {
        const response = await cache.match(key);
        if (!response) throw Error("Missing cached module");
        cached[name] = response;
      }
    }
    store = await api.openSpatial({ontology:false, ...cached});
    const openMs = now()-start, opened = memory();
    for (const [label,items] of Object.entries(features(options))) {
      const file = new File([JSON.stringify({type:"FeatureCollection",features:items})],label+".geojson");
      const report = await store.run("geo-import",{key:"code",label},file);
      if (report.status !== "complete" || report.skipped) throw Error("Import failed");
    }
    const join = await store.run("geo-enrich", {from:"Section",to:"Building",predicate:"dwithin",
      geometry:true,"distance-m":40,props:["distanceM"]});
    if (join.status !== "complete") throw Error(join.message);
    postMessage({openMs, opened, importJoinMs:now()-start-openMs, loaded:memory(), resources:timing()});
  } else if (action === "raster") {
    const {openRaster} = await import("@johnymontana/spatially-relate/raster");
    const band = await openRaster({frame:"yard",source:"test",layer:"plane",kind:"ground",width:5,height:5,
      pixel:"center",affine:[1,0,0,0,1,0],units:"m",datum:"D"}, {data:new Float32Array(25)});
    if (!band) throw Error("Missing raster");
    postMessage({rasterMs:now()-start, withRaster:memory(), resources:timing()});
  } else if (action === "query") {
    // Independent join-only query. Neither public exporter exposes internal
    // engine vs encoder timing, so time each public operation without subtraction.
    const {rows} = await store.query(links);
    postMessage({queryMs:now()-start, rows:rows.length});
  } else if (action === "send") {
    const payload = [], buffers = [];
    let bytes = 0;
    if (format === "text") {
      const {out} = await store.run("geo-export",{label:"Building",format:"geojson",props:["height"]});
      payload.push(out,JSON.stringify((await store.query(links)).rows));
    } else {
      let after;
      do {
        const page = await store.featurePage({label:"Building",properties:["height"],limit,after,
          join:{from:"Section",type:"NEAR"}});
        if (page.keys.length > limit || (page.next && page.next === after)) throw Error("Page bound violated");
        after = page.next;
        payload.push(page);
        buffers.push(...transferList(page));
      } while (after != null);
    }
    const encodeMs = now()-start;
    for (const buffer of buffers) bytes += buffer.byteLength;
    const buffersBytes = bytes;
    const encoder = new TextEncoder();
    if (format === "text") bytes = payload.reduce((n,s)=>n+encoder.encode(s).length,0);
    else bytes += encoder.encode(JSON.stringify(payload.map(p=>[p.keys,p.sources]))).length;
    postMessage({payload,format,encodeMs,bytes,buffersBytes,bufferCount:buffers.length,
      pages:payload.length,linear:memory(),sent:now()},buffers);
    if (buffers.some(b=>b.byteLength)) throw Error("Transfer left attached buffers");
  } else {
    await store.close();
    postMessage({closed:memory()});
  }
}
onmessage = ({data}) => task(data).catch(error => postMessage({error:String(error)}));
