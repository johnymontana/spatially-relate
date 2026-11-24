// Copies the wasm-bindgen package of crates/relate-geo-web into
// web/src/gen/ (gitignored), building it with wasm-pack when it is missing
// or older than its Rust sources.
// Runs as the predev/prebuild hook, so `npm run dev` and
// `npm run build` work without a manual bridge build.

import { cpSync, existsSync, readdirSync, statSync } from "node:fs";
import { execSync } from "node:child_process";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const web = dirname(dirname(fileURLToPath(import.meta.url)));
const crate = join(web, "..", "crates", "relate-geo-web");
const pkg = join(crate, "pkg");

/** The newest modification time under a source tree (skipping build output). */
function newest(dir) {
  let at = 0;
  for (const entry of readdirSync(dir, { withFileTypes: true })) {
    if (["target", "pkg", "node_modules", ".git"].includes(entry.name)) continue;
    const path = join(dir, entry.name);
    if (entry.isDirectory()) at = Math.max(at, newest(path));
    else if (/\.(rs|toml)$/.test(entry.name)) at = Math.max(at, statSync(path).mtimeMs);
  }
  return at;
}

// Build when the package is missing, or older than the Rust it is built
// from (the bridge compiles the packages under extensions/ too).
const built = join(pkg, "relate_geo_web_bg.wasm");
const root = join(web, "..");
const stale =
  !existsSync(built) ||
  statSync(built).mtimeMs <
    Math.max(newest(join(root, "crates")), newest(join(root, "extensions")));

if (stale) {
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
