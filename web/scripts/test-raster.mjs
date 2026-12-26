import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { cpSync, readdirSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { build } from "vite";

// Use a fresh build of the packed module. Reuse the test host only for serving.
export async function testRaster(config, page, origin) {
  const { root } = config;
  cpSync(fileURLToPath(new URL("../../examples/terrain/worker.ts", import.meta.url)), join(root, "consumer.ts"));
  execFileSync(process.execPath, [fileURLToPath(import.meta.resolve("typescript/bin/tsc")),
    "--noEmit", "--strict", "--module", "esnext", "--target", "esnext",
    "--moduleResolution", "bundler", "--lib", "esnext,webworker", "consumer.ts"],
    { cwd: root, stdio: "inherit" });
  await build({ ...config, base: "/raster/", build: { outDir: "dist/raster", copyPublicDir: false } });
  const wasm = readdirSync(join(root, "dist/raster/assets")).filter(f => f.endsWith(".wasm"));
  assert.equal(wasm.length, 1);
  assert.match(wasm[0], /relate_geo_raster/);
  await page.goto(new URL("/raster/index.html", origin).href);
  await page.waitForFunction(() => window.answer !== undefined);
  const result = await page.evaluate(() => window.answer);
  assert.ok(!result.error, result.error);
  assert.deepEqual([result.joined,result.seam,result.seamCoverage,result.reads,result.rmse], [4,1,1,1,0]);
  assert.equal(result.sampledMetres, 4);
  assert.equal(result.coverage, 1);
  assert.deepEqual(result.slopes, [2, 2, 2, 2, 2]);
  assert.ok(result.decodedBytes <= 200 && result.peakCacheBytes <= 128);
  console.log("Packed raster worker passed in Chromium", result);
}
