/** Single, portable ES module for the live examples. Keep it independent of
 * the DOM and of bundler-specific asset URLs. Both hosts supply WASM bytes. */
import initStore, { RelateDb } from "@relate/relate-wasm";
import initSpatial, { importFile, enrich, route } from "../gen/relate_geo_web.js";
import { download } from "./ingest";
import type { Ring } from "./model";
import { selectFeatures, type Settings } from "./recipe";

export type Selection = Pick<Settings, "layers" | "kinds" | "limit"> & {
  release: string;
  ring: Ring;
  pairs?: string;
};

/** Every key is an application-controlled file name. Source names and
 * values never become paths, shell commands or executable JavaScript. */
export async function fetchSelection(selection: Selection) {
  const { ring, layers, release, pairs } = selection;
  const input = await download(ring, layers, new AbortController().signal, () => {}, release);
  const { steps } = selectFeatures(ring, selection, input);
  const files: Record<string, unknown> = {};
  for (const [i, step] of steps.entries()) {
    if (step.tool === "geo-import") files[step.file] = JSON.parse(step.content);
    if (step.tool === "cypher")
      for (const [key, value] of Object.entries(step.params))
        files[key + "-" + (i + 1) + ".json"] = value;
  }
  if (pairs !== undefined) files["pairs.csv"] = pairs;
  return files;
}

export async function openDemo(store: BufferSource, spatial: BufferSource) {
  await Promise.all([initStore({ module_or_path: store }), initSpatial({ module_or_path: spatial })]);
  return { db: new RelateDb(), importFile, enrich, route };
}
