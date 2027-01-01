// Validate the packed files, not the source checkout. The archive passed to
// the clean consumer is the one we fingerprint and attach to the release.
import { execFileSync } from "node:child_process";
import { readFileSync, mkdirSync, writeFileSync, existsSync } from "node:fs";
import { createHash } from "node:crypto";
import { constants, gzipSync, brotliCompressSync } from "node:zlib";
import { resolve, join } from "node:path";
import assert from "node:assert/strict";

const read = path => JSON.parse(readFileSync(path,"utf8"));
const pkg = read("package.json");
const version = process.argv[2] ?? pkg.version;
const runtime = pkg.dependencies["@relate/relate-wasm"];
assert.equal(pkg.name,"@johnymontana/spatially-relate");
assert.match(version,/^\d+\.\d+\.\d+$/);
assert.equal(version,pkg.version,"release version must match package.json");
assert.equal(version,read("package-lock.json").version);
const spatial = read("../extensions/geo-import/package/extension.json").version;
assert.equal(spatial,read("../crates/relate-geo-web/package.json").version);
assert.equal(runtime,read("node_modules/@relate/relate-wasm/package.json").version);
for (const path of ["../web","../crates/relate-geo-web"]) {
  const dep = read(path+"/package.json");
  assert.equal((dep.dependencies ?? dep.devDependencies)["@relate/relate-wasm"],runtime);
}
const out = resolve("../dist/browser-v"+version);
mkdirSync(out,{recursive:true});
const [packed] = JSON.parse(execFileSync("npm",["pack","--ignore-scripts","--pack-destination",out,"--json"]));
const archive = join(out,packed.filename);
const entries = new Set(packed.files.map(f=>f.path));
for (const name of [".","./bridge","./ontology","./local","./local.wasm","./analysis","./raster","./zarr","./spatial.wasm","./raster.wasm"]) {
  const item = pkg.exports[name];
  for (const path of typeof item === "string" ? [item] : [item.default,item.types]) {
    assert.ok(entries.has(path.slice(2)),path+" missing from package");
  }
}
for (const file of ["LICENSE","NOTICE","CHANGELOG.md","generated/flags.d.ts","generated/commands.js","operations.d.ts","zstd.js","blosc.js"]) assert.ok(entries.has(file),file);
const sizes = data => ({raw:data.length,gzip:gzipSync(data).length,brotli:brotliCompressSync(data,{ params: { [constants.BROTLI_PARAM_QUALITY]: 6 } }).length});
const report = {version,runtime,spatialVersion:spatial,archive:packed.size,integrity:packed.integrity,
  js:sizes(Buffer.concat([...entries].filter(p=>p.endsWith(".js")).sort().map(p=>readFileSync(p)))),
  spatial:sizes(readFileSync(pkg.exports["./spatial.wasm"])),
  local:sizes(readFileSync(pkg.exports["./local.wasm"])),
  raster:sizes(readFileSync(pkg.exports["./raster.wasm"])),
  relate:sizes(readFileSync(new URL(import.meta.resolve("@relate/relate-wasm/relate_bg.wasm"))))};
assert.ok(report.local.gzip < 600000 && report.local.raw < report.spatial.raw / 4, "local geometry size budget");
report.localSavings = { gzip: report.spatial.gzip-report.local.gzip, raw: report.spatial.raw-report.local.raw };
if (process.argv[3] && existsSync(process.argv[3])) {
  const previous = read(process.argv[3]);
  report.previous = previous.version;
  report.delta = {archive:report.archive-previous.archive};
  for (const key of ["js","spatial","local","raster","relate"]) if (previous[key])
    report.delta[key] = Object.fromEntries(Object.keys(report[key]).map(k=>[k,report[key][k]-previous[key][k]]));
}
console.log(report);
const timings = join(out,"workers.json");
execFileSync(process.execPath,["../web/scripts/test-package.mjs",archive,timings],{stdio:"inherit"});
report.workers = read(timings);
const save = (name,text) => writeFileSync(join(out,name),text+"\n");
save("sizes.json",JSON.stringify(report,null,2));
save("compatibility.md",pkg.name+" "+version+" includes spatial modules "+spatial+" and requires @relate/relate-wasm "+runtime+
  ". Serve the WASM assets as application/wasm. OPFS requires a secure worker context.");
save("SHA256SUMS",createHash("sha256").update(readFileSync(archive)).digest("hex")+"  "+packed.filename);
