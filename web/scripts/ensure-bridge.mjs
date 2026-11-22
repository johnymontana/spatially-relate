// Copies the wasm-bindgen package of crates/relate-geo-web into
// web/src/gen/ (gitignored), building it with wasm-pack when missing.
// Runs as the predev/prebuild hook, so `npm run dev` and
// `npm run build` work without a manual bridge build.

import { cpSync, existsSync } from "node:fs";
import { execSync } from "node:child_process";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const web = dirname(dirname(fileURLToPath(import.meta.url)));
const crate = join(web, "..", "crates", "relate-geo-web");
const pkg = join(crate, "pkg");

if (!existsSync(join(pkg, "relate_geo_web.js"))) {
  console.log(
    "building the relate-geo-web bridge (wasm-pack build --target web)…",
  );
  const env = { ...process.env };
  if (process.platform === "darwin" && !env.AR) {
    // The zstd C objects need an llvm-ar archiver on macOS (ADR 0014).
    env.AR = join(web, "scripts", "wasm-ar.sh");
  }
  execSync("wasm-pack build --target web", {
    cwd: crate,
    stdio: "inherit",
    env,
  });
}

cpSync(pkg, join(web, "src", "gen"), { recursive: true });
console.log("relate-geo-web bridge ready in web/src/gen/");
