export { decodedRouter } from "./routes.js";
import { crossings } from "./crossings.js";
export { interiorMetres } from "./crossings.js";
import { linear, routing, trackParts } from "./routes.js";
import initRelate, { RelateDb } from "@relate/relate-wasm";
import initBridge, { privateTrack, Router, geoPackageLayers, featurePage as readPage } from "./generated/relate_geo_web.js";
import { commands as manifests } from "./generated/commands.js";
import { executeOperation } from "./execution.js";
export { RangeCache } from "./execution.js";
import { bytes } from "./commands.js";
import { execute, readOntology, syncOntology } from "./metadata.js";

export { spatialOntology, storeOntology, isSpatialOntology, ontologyProfiles } from "./ontology/index.js";
export const commands = Object.freeze(Object.keys(manifests));

/** Inspect the native flag names, kinds, defaults and positional argument. */
export function commandSpec(command) {
  if (!Object.hasOwn(manifests, command)) throw new Error("Unknown spatial command: " + command);
  return structuredClone(manifests[command]);
}

// wasm-bindgen caches its instance, but simultaneous initializations could
// otherwise race and invalidate handles allocated by the other opener.
let engine, bridge;
function init(relateWasm, spatialWasm, borrowed) {
  if (!borrowed) engine ??= initRelate({ module_or_path: relateWasm }).catch((error) => {
    engine = undefined;
    throw error;
  });
  bridge ??= initBridge({ module_or_path: spatialWasm }).catch((error) => {
    bridge = undefined;
    throw error;
  });
  return Promise.all([borrowed ? undefined : engine, bridge]);
}

/** One independent Relate instance. Use opfs://name in a dedicated worker. */
export async function openSpatial(options = {}) {
  const { db: supplied, uri, profile = "workspace", ontology = true, readOnly = false,
    relateWasm, spatialWasm, engineOptions } = options;
  if (supplied && (uri || readOnly || engineOptions || relateWasm)) {
    throw new Error("Configure storage, read-only access and engine options on the supplied RelateDb");
  }
  if (uri != null && !/^opfs:\/\/[A-Za-z0-9_-]{1,64}$/.test(uri)) {
    throw new Error("Use opfs://name or omit uri for a new in-memory store");
  }
  await init(relateWasm, spatialWasm, !!supplied);
  const db = supplied ?? (uri
    ? await RelateDb.open(uri, readOnly, "ontology", engineOptions)
    : new RelateDb(readOnly, "ontology", engineOptions));
  try {
    if (ontology && !readOnly) syncOntology(db, profile);
  } catch (error) {
    if (!supplied) db.free();
    throw error;
  }

  // Serialize asynchronous reads and writes per handle. A failed job must
  // not poison the queue, and close waits for accepted jobs before free().
  let pending = Promise.resolve();
  let closing;
  function enqueue(operation, signal) {
    if (closing) return Promise.reject(new Error("The spatial store is closed"));
    // Only reject early while waiting. Once the job starts, its controller
    // must reconcile confirmed commits before the abort reaches the caller.
    let start = operation;
    let early;
    if (signal) {
      early = new Promise((_, reject) => {
        const stop = () => reject(new DOMException("Queued spatial operation cancelled", "AbortError"));
        if (signal.aborted) stop();
        else signal.addEventListener("abort", stop, {once: true});
        start = () => {
          signal.removeEventListener("abort", stop);
          if (!signal.aborted) return operation();
        };
      });
    }
    const job = pending.then(start);
    pending = job.catch(() => {});
    return early ? Promise.race([early, job]) : job;
  }

  return {
    db,
    ...linear,
    ...crossings,
    plan(command, flags = {}, input, options) {
      return enqueue(() => executeOperation(db, command, flags, input, options, true), options?.signal);
    },
    run(command, flags = {}, input, options) {
      return enqueue(async () => {
        const result = await executeOperation(db, command, flags, input, options);
        if (ontology && !readOnly && result.recorded) {
          try {
            syncOntology(db, profile, true);
          } catch (error) {
            // Per-batch data writes have already committed. Retrying the
            // import is not the remedy for a metadata failure.
            result.ontologyWarning = String(error);
          }
        }
        return result;
      }, options?.signal);
    },
    featurePage(options) {
      return enqueue(() => {
        const page = readPage(db, JSON.stringify(options));
        for (const column of Object.values(page.attributes)) {
          if (column.values.every(v => v === null || Number.isFinite(v))) {
            column.values = Float64Array.from(column.values, v => v ?? 0);
          }
        }
        return page;
      });
    },
    reconcile(flags, scope, facts, options) {
      const supplied = facts === undefined ? {} : {predicate: "facts", facts: JSON.stringify(facts)};
      return this.run("geo-enrich", {...flags, scope: JSON.stringify(scope), ...supplied}, undefined, options);
    },
    query(statement, params) {
      return enqueue(() => execute(db, statement, params));
    },
    getOntology() {
      return enqueue(() => readOntology(db));
    },
    refreshOntology(discovery) {
      return enqueue(() => syncOntology(db, profile, true, discovery));
    },
    layers(input) {
      return enqueue(async () => JSON.parse(geoPackageLayers(await bytes(input))));
    },
    router(flags = {}) {
      return enqueue(() => routing(Router.load(db, JSON.stringify(flags))));
    },
    close() {
      closing ??= pending.then(() => { if (!supplied) db.free(); });
      return closing;
    },
  };
}

/** Pass these owned buffers as postMessage's transfer list once per page. */
export function transferList(page) {
  return [...Object.values(page), ...Object.values(page.attributes).flatMap(a => [a.valid, a.values])]
    .filter(ArrayBuffer.isView).map(v => v.buffer);
}

/** No engine, DB, filename, inferred format, URL or import history. */
export async function readTrackParts(blob, {
  format, spatialWasm, signal, maxBytes=8*1024*1024, maxPoints=100000,
  maxParts=1000, maxTracks=100, part, startM, endM,
}) {
  const abort=()=>{ if (signal?.aborted) throw new DOMException("Track read cancelled","AbortError"); };
  abort();
  try {
    if (!(blob instanceof Blob) || !["gpx","geojson"].includes(format) ||
        ![maxBytes,maxPoints,maxParts,maxTracks].every(n=>Number.isSafeInteger(n) && n>0 && n<=0xffffffff) ||
        !blob.size || blob.size>maxBytes ||
        (part!==undefined && (!Number.isSafeInteger(part) || part<0)) ||
        [startM,endM].some(m=>m!==undefined && (part===undefined || !Number.isFinite(m)))) throw Error();
    if (!bridge && !(spatialWasm instanceof WebAssembly.Module ||
        spatialWasm instanceof ArrayBuffer || ArrayBuffer.isView(spatialWasm))) throw Error();
    await init(undefined, spatialWasm, true);
    abort();
    const reader=blob.stream().getReader();
    const cancel=()=>{void reader.cancel().catch(()=>{});};
    signal?.addEventListener("abort",cancel,{once:true});
    const decoder=new TextDecoder("utf-8",{fatal:true});
    let contents="";
    try {
      while(true) {
        const {value,done}=await reader.read();
        abort();
        if(done) break;
        contents+=decoder.decode(value,{stream:true});
      }
      contents+=decoder.decode();
    } finally {
      signal?.removeEventListener("abort",cancel);
      reader.releaseLock();
    }
    let text=contents.trimStart();
    if(format==="geojson") {
      const input=JSON.parse(text);
      if (typeof input!=="object" || (input.type==="FeatureCollection"?input.features.length:1)>maxTracks) throw Error();
      const parsed=await trackParts(input);
      if(parsed.frame!=="WGS84") throw Error();
      text=parsed.text;
    } else if(!text.startsWith("<")) throw Error();
    abort();
    const result=JSON.parse(privateTrack(text,JSON.stringify({maxTracks,maxParts,maxPoints,part,startM,endM})));
    await new Promise(resolve=>setTimeout(resolve,0));
    abort();
    return result;
  } catch {
    abort();
    throw RangeError("Invalid track, limits or local module");
  }
}
