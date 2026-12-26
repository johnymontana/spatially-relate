// Use the app's locked Vite and Playwright to profile the published npm package.
import { chromium } from "@playwright/test";
import {build, preview} from "vite";
import {fileURLToPath} from "node:url";
import {join} from "node:path";
import {mkdtempSync,readFileSync,readdirSync,rmSync,writeFileSync,appendFileSync} from "node:fs";
import {tmpdir,cpus,platform} from "node:os";
import {gzipSync} from "node:zlib";
import {createHash} from "node:crypto";

const root = fileURLToPath(new URL("../../examples/performance/pages/",import.meta.url));
const outDir = mkdtempSync(join(tmpdir(),"page-control-"));
const [output,mode] = process.argv.slice(2);
if (!output || (mode && mode!=="--smoke")) throw Error("Expected new JSONL file and optional --smoke");
const config = {root,configFile:false,logLevel:"error",worker:{format:"es"},
  build:{outDir,assetsInlineLimit:0},preview:{host:"127.0.0.1",port:0,
  headers:{"Cache-Control":"public, max-age=3600, immutable"}}};
const hash = data=>createHash("sha256").update(data).digest("hex");
const record = data => appendFileSync(output,JSON.stringify(data)+"\n");
let browser, site;
try {
  await build(config);
  const files = readdirSync(join(outDir,"assets")).sort().map(file=>{
    const buf = readFileSync(join(outDir,"assets",file));
    return {file,bytes:buf.length,gzip:gzipSync(buf).length,sha256:hash(buf)};
  });
  if (files.filter(f=>f.file.endsWith(".wasm")).length !== 3) throw Error("Expected three WASM modules");
  site = await preview(config);
  browser = await chromium.launch({...(process.env.CHROME_BIN ? {executablePath:process.env.CHROME_BIN} :
    {channel:"chrome"}),args:["--enable-precise-memory-info"]});
  const cdp = await browser.newBrowserCDPSession();
  async function rss() {
    if (platform()!=="linux") return null;
    const {processInfo} = await cdp.send("SystemInfo.getProcessInfo");
    let total=0;
    for (const p of processInfo) {
      try {
        const status = readFileSync("/proc/"+p.id+"/status","utf8");
        total += Number(status.match(/^VmRSS:\s+(\d+)/m)?.[1]??0)*1024;
      } catch { /* process exited between reads */ }
    }
    return total || null;
  }
  writeFileSync(output,"",{flag:"wx"});
  record({schema:1,cpu:cpus()[0].model,os:platform(),browser:browser.version(),node:process.version,
    locks:["../package-lock.json","../../../web/package-lock.json"].map(f=>hash(readFileSync(join(root,f)))),
    files,package:"0.4.0",gpuBytes:null,mode:mode??"full"});
  for (let trial=0;trial<(mode ? 1 : 3);trial++) for (const [subdivisions,nullable] of (mode ? [[1,true]] : [[1,true],[4,true],[1,false]])) {
    const context = await browser.newContext();
    const page = await context.newPage();
    page.setDefaultTimeout(90000);
    page.on("pageerror",e=>console.error(e.message));
    const options = {trial,subdivisions,size:mode?64:1024,nullable,
      repeats:mode?1:3, limits:mode?[32]:[64,256,1024]};
    const assets = Object.fromEntries(["relateWasm","spatialWasm"].map((name,i) => [name,
      "/assets/"+files.find(f=>f.file.startsWith(i ? "relate_geo_web_bg-" : "relate_bg-")).file]));
    for (const cache of ["new","reopened","storage"]) {
      await page.goto(site.resolvedUrls.local[0]);
      await page.waitForFunction(()=>!!window.sweep);
      if (cache === "storage") await page.evaluate(async assets => {
        const store = await caches.open("pinned-control");
        await store.addAll(Object.values(assets));
      },assets);
      const session = await context.newCDPSession(page);
      const before = await rss();
      let peak=before, sampling=false;
      const meter = setInterval(async ()=>{
        if (sampling) return;
        sampling=true;
        try {
          const bytes = await rss();
          if (bytes) peak = Math.max(peak??0,bytes);
        } catch { /* teardown */ }
        finally { sampling=false; }
      },100);
      try {
        const run = await page.evaluate(opts=>window.sweep(opts),{...options,cache,assets});
        await session.send("HeapProfiler.collectGarbage");
        await page.waitForTimeout(200);
        const after = await rss(), released = await page.evaluate(()=>performance.memory?.usedJSHeapSize??null);
        if (run.startup.resources.some(r=>r.file.includes("raster"))) throw Error("Raster eagerly fetched");
        if (cache === "storage" && run.startup.resources.some(r=>r.file.endsWith(".wasm")))
          throw Error("Preloaded modules unexpectedly fetched");
        record({cache,options,before,peak,after,released,...run});
        console.log(trial,subdivisions,cache,run.sends.length,run.startup.firstPickMs,run.startup.opened);
      } finally {
        clearInterval(meter);
        await session.detach();
      }
    }
    await context.close();
  }
} finally {
  await browser?.close();
  site?.httpServer.close();
  rmSync(outDir,{recursive:true,force:true});
}
