import { readFileSync } from "node:fs";
import { openSpatial } from "@johnymontana/spatially-relate";

const binary = name => readFileSync(new URL(import.meta.resolve(name)));
export const open = options => openSpatial({
  relateWasm: binary("@relate/relate-wasm/relate_bg.wasm"),
  spatialWasm: binary("@johnymontana/spatially-relate/spatial.wasm"),
  ...options
});
