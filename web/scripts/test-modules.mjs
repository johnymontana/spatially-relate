import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { cpSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { build, preview } from "vite";

export async function testModules(config, page, pkg) {
  const { root } = config;
  for (const path of ["modules.ts", "modules.worker.ts"])
    cpSync(join(pkg, "example", path), join(root, path));
  execFileSync(
    process.execPath,
    [
      fileURLToPath(import.meta.resolve("typescript/bin/tsc")),
      "--noEmit",
      "--strict",
      "--module",
      "esnext",
      "--target",
      "esnext",
      "--moduleResolution",
      "bundler",
      "--lib",
      "esnext,webworker",
      "modules.ts",
      "modules.worker.ts",
    ],
    { cwd: root, stdio: "inherit" },
  );
  writeFileSync(
    join(root, "main.js"),
    `
    import {job} from "./modules.ts";
    import {RangeCache} from "@johnymontana/spatially-relate";
    const cache=new RangeCache();
    const urls={relateWasm:"/engine.wasm",spatialWasm:"/bridge.wasm",rasterWasm:"/grid.wasm"};
    window.go=mode=>mode==="pair"?job({relateWasm:urls.relateWasm,spatialWasm:urls.spatialWasm},{byUrl:true}):job(mode==="engine"?{relateWasm:urls.relateWasm}:urls,
      {byUrl:mode==="url",...(mode==="import"?{port:cache.connect(),source:location.origin+"/local.parquet"}:{})});
  `,
  );
  await build({ ...config, base: "/modules/", build: { outDir: "dist/modules", copyPublicDir: false } });
  const dir = join(root, "node_modules");
  const assets = [
    "@relate/relate-wasm/relate_bg.wasm",
    ...["web", "raster"].map(
      (name) => "@johnymontana/spatially-relate/generated/relate_geo_" + name + "_bg.wasm",
    ),
  ];
  const requests = [];
  // Routing disables the browser cache. Force a failure and non-WASM MIME fallback.
  await page.route(/\/(engine|bridge|grid)\.wasm$/, (route) => {
    const name = new URL(route.request().url()).pathname;
    requests.push(name);
    if (requests.length === 1) return route.fulfill({ status: 503 });
    const index = ["/engine.wasm", "/bridge.wasm", "/grid.wasm"].indexOf(name);
    return route.fulfill({
      path: join(dir, assets[index]),
      contentType: index === 1 ? "application/octet-stream" : "application/wasm",
    });
  });
  const host = await preview({
    ...config,
    base: "/modules/",
    build: { outDir: "dist/modules" },
    preview: { host: "127.0.0.1", port: 0 },
  });
  try {
    await page.goto(host.resolvedUrls.local[0]);
    const run = (mode) => page.evaluate((mode) => window.go(mode), mode);
    await assert.rejects(run("engine"), /request failed/);
    assert.deepEqual(await run("engine"), { engine: true });
    assert.deepEqual(requests, ["/engine.wasm", "/engine.wasm"]);
    const first = await run();
    assert.equal(first.before, 0);
    assert.ok(first.pairs[0].m > 10 && first.pairs[0].m < 12);
    assert.equal(first.visibility[0].state, "visible");
    assert.deepEqual(await run(), first);
    assert.deepEqual(requests.slice(2).sort(), ["/bridge.wasm", "/grid.wasm"]);
    const started = performance.now();
    const [pair] = await run("pair");
    const timing = {
      coldMs: performance.now() - started,
      assets: requests.slice(4),
      pair: { from: pair.a, to: pair.b, distanceM: pair.m },
    };
    assert.deepEqual(timing.assets.sort(), ["/bridge.wasm", "/engine.wasm"]);
    assert.deepEqual(await run("url"), first);
    const bytes = readFileSync(join(pkg, "../fixtures/overture/buildings.parquet"));
    const at = bytes.length - bytes.readUInt32LE(bytes.length - 8) - 8;
    const padded = Buffer.concat([bytes.subarray(0, at), Buffer.alloc(300000), bytes.subarray(at)]);
    await page.route("**/local.parquet", (route) => {
      const [a, b] = route.request().headers().range.slice(6).split("-");
      const first = a ? +a : padded.length - b,
        last = a ? +b : padded.length - 1;
      return route.fulfill({
        status: 206,
        body: padded.subarray(first, last + 1),
        headers: {
          etag: '"v1"',
          "cache-control": "public",
          "content-range": "bytes " + first + "-" + last + "/" + padded.length,
        },
      });
    });
    const cold = await run("import"),
      warm = await run("import");
    assert.equal(cold.nodes, warm.nodes);
    assert.ok(cold.nodes > 0 && !cold.reused && warm.reused > 0);
    return timing;
  } finally {
    await host.close();
  }
}
