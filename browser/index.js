import initRelate, { RelateDb } from "@relate/relate-wasm";
import initBridge, { Router, geoPackageLayers } from "./generated/relate_geo_web.js";
import { commands as manifests } from "./generated/commands.js";
import { bytes, runCommand } from "./commands.js";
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
  function enqueue(operation) {
    if (closing) return Promise.reject(new Error("The spatial store is closed"));
    const job = pending.then(operation);
    pending = job.catch(() => {});
    return job;
  }

  return {
    db,
    run(command, flags = {}, input) {
      return enqueue(async () => {
        const result = await runCommand(db, command, flags, input);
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
      });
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
      return enqueue(() => Router.load(db, JSON.stringify(flags)));
    },
    close() {
      closing ??= pending.then(() => { if (!supplied) db.free(); });
      return closing;
    },
  };
}
