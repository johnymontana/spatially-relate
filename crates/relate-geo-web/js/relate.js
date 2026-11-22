// Test helper: an initialised in-memory `@relate/relate-wasm` handle.
// wasm-bindgen copies this file into its test-runner temp dir and loads
// it with require(), so it must stay free of top-level await; the
// package is resolved from the process working directory (the crate
// root, where `wasm-pack test --node` runs). `init()` fetches the .wasm
// over HTTP, which Node cannot do for a file URL, so the module is read
// from disk and initialised synchronously.
import { createRequire } from "node:module";
import { readFileSync } from "node:fs";

const require = createRequire(`${process.cwd()}/`);
const relate = require("@relate/relate-wasm");
relate.initSync(
  new WebAssembly.Module(readFileSync(require.resolve("@relate/relate-wasm/relate_bg.wasm"))),
);

export function memoryDb() {
  return new relate.RelateDb();
}
