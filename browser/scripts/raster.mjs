// Build separately so importing the vector package cannot pull in a raster engine.
import { execFileSync } from "node:child_process";
import { copyFileSync, existsSync, readdirSync, statSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { join } from "node:path";
import { newest } from "./bridge.mjs";

export function buildKernel(dir, name = 'raster') {
  const cwd = fileURLToPath(new URL("../../crates/relate-geo-"+name, import.meta.url));
  const built = join(cwd, "pkg", "relate_geo_"+name+"_bg.wasm");
  const root = join(cwd, "../..");
  if (!existsSync(built) || statSync(built).mtimeMs < Math.max(
    newest(cwd), newest(join(root, "crates/relate-geo")),
    statSync(join(root, "Cargo.lock")).mtimeMs, statSync(join(root, "Cargo.toml")).mtimeMs)) {
    execFileSync("wasm-pack", ["build", "--target", "web", "--release", "--", "--locked"],
      { cwd, stdio: "inherit" });
  }
  for (const file of readdirSync(join(cwd, "pkg"))) {
    if (file.startsWith("relate_geo_"+name)) copyFileSync(join(cwd, "pkg", file), join(dir, file));
  }
}
