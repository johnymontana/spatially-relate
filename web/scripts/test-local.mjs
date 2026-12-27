import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { mkdirSync, cpSync, readdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { build, preview } from "vite";

export async function testLocal(config, page, pkg) {
  const root = join(config.root, "local-consumer");
  mkdirSync(root, { recursive: true });
  writeFileSync(join(root, "index.html"), '<script type="module" src="/main.js"></script>');
  cpSync(join(pkg, "example/local.worker.ts"), join(root, "local.worker.ts"));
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
      "local.worker.ts",
    ],
    { cwd: root, stdio: "inherit" },
  );
  writeFileSync(
    join(root, "main.js"),
    `
   window.start=source=>new Promise((resolve,reject)=>{
     const worker=new Worker(new URL("./local.worker.ts",import.meta.url),{type:"module"});
     worker.onmessage=({data})=>{worker.terminate();resolve({...data,blocked:Array.from(data.blocked??[])})};
     worker.onerror=e=>{worker.terminate();reject(Error(e.message))};
     worker.postMessage(source);
   });
 `,
  );
  const options = {
    ...config,
    root,
    base: "/local/",
    build: { outDir: join(root, "dist"), copyPublicDir: false },
  };
  await build(options);
  const assets = readdirSync(join(root, "dist/assets")).filter((n) => n.endsWith(".wasm"));
  assert.equal(assets.length, 1);
  assert.match(assets[0], /relate_geo_local/);
  const server = await preview({ ...options, preview: { host: "127.0.0.1", port: 0 } });
  try {
    const requests = [];
    page.on("request", (r) => requests.push(r.url()));
    await page.goto(server.resolvedUrls.local[0]);
    const start = performance.now();
    const single = await page.evaluate(() => window.start({ pairOnly: true }));
    const coldMs = performance.now() - start;
    assert.ifError(single.error);
    const wasm = requests.filter((url) => url.endsWith(".wasm"));
    assert.equal(wasm.length, 1);
    assert.ok(requests.every((url) => url.startsWith(server.resolvedUrls.local[0])));
    const first = await page.evaluate(() => window.start());
    assert.ifError(first.error);
    assert.deepEqual(first.pairs, single.pairs);
    assert.deepEqual(first.visits, [
      [5, 25],
      [35, 55],
    ]);
    assert.deepEqual([first.area, first.overlap, first.owner, first.blocked], [384, 72, "a", [1]]);
    assert.ok(first.faces.some((face) => face.owner === "a" && face.coordinates[0][0].length >= 4));
    assert.ok(first.pairs[0].distanceM > 10 && first.pairs[0].distanceM < 12);
    assert.deepEqual(
      await page.evaluate(async (url) => {
        const blob = URL.createObjectURL(await (await fetch(url)).blob());
        try {
          return await window.start({ localWasm: blob });
        } finally {
          URL.revokeObjectURL(blob);
        }
      }, wasm[0]),
      first,
    );
    return { coldMs, assets, pair: first.pairs[0] };
  } finally {
    await server.close();
  }
}
