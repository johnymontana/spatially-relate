/** Public entry for the JavaScript example copied from the demo. Vite
 * resolves the versioned WASM and glue files relative to this module. */
import relateInit, { RelateDb } from "@relate/relate-wasm";
import relateUrl from "@relate/relate-wasm/relate_bg.wasm?url";
import bridgeInit, { enrich, importFile, route } from "../gen/relate_geo_web.js";

// A redraw or a second console example may arrive during the first load.
// Share the downloads but never share a graph between runs.
let ready: Promise<unknown> | undefined;

export function initDemo() {
  ready ??= Promise.all([
    relateInit({ module_or_path: relateUrl }),
    bridgeInit({ module_or_path: new URL("../gen/relate_geo_web_bg.wasm", import.meta.url) }),
  ]).catch((error) => {
    ready = undefined;
    throw error;
  });
  return ready;
}

export async function openDemo() {
  await initDemo();
  return { db: new RelateDb(), importFile, enrich, route };
}
