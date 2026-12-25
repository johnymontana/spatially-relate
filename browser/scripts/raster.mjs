// Build separately so importing the vector package cannot pull in a raster engine.
import { execFileSync } from "node:child_process";
import { copyFileSync, existsSync, readdirSync, statSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { join } from "node:path";
import { newest } from "./bridge.mjs";

export function buildRaster(dir) {
  const cwd = fileURLToPath(new URL("../../crates/relate-geo-raster", import.meta.url));
  const built = join(cwd, "pkg", "relate_geo_raster_bg.wasm");
  const root = join(cwd, "../..");
  if (!existsSync(built) || statSync(built).mtimeMs < Math.max(
    newest(cwd), newest(join(root, "crates/relate-geo")),
    statSync(join(root, "Cargo.lock")).mtimeMs, statSync(join(root, "Cargo.toml")).mtimeMs)) {
    execFileSync("wasm-pack", ["build", "--target", "web", "--release", "--", "--locked"],
      { cwd, stdio: "inherit" });
  }
  for (const name of readdirSync(join(cwd, "pkg"))) {
    if (name.startsWith("relate_geo_raster")) copyFileSync(join(cwd, "pkg", name), join(dir, name));
  }
}
