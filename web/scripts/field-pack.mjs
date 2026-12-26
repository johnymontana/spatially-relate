// Build with the same checked-out WASMs as the web app. No downloads.
import {build} from "esbuild";
import {readFileSync as read,writeFileSync as write,mkdirSync,copyFileSync} from "node:fs";
import {fileURLToPath} from "node:url";
import {join,resolve} from "node:path";
import {deflateSync,crc32} from "node:zlib";
import {PMTiles,FileSource} from "pmtiles";
import {schema,verify,hash} from "../../examples/field/app/verify.mjs";

const root=fileURLToPath(new URL("../../",import.meta.url));
const app=join(root,"examples/field/app");
const [action,outDir,sourceDir]=process.argv.slice(2);
if (!outDir || !["build","verify"].includes(action)) throw Error("Use build|verify OUTPUT [SOURCES]");
const out=resolve(outDir), src=sourceDir?resolve(sourceDir):join(app,"../packs");
const text=path=>read(path,"utf8");
const json=path=>JSON.parse(text(path));
const at=name=>join(out,name);
const u32=n=>{const a=Buffer.alloc(4);a.writeUInt32BE(n);return a;};

// A single synthetic PNG at z0 in an uncompressed PMTiles v3 archive.
function chart() {
  function chunk(label,bytes) {
    const data=Buffer.concat([Buffer.from(label),bytes]);
    return Buffer.concat([u32(bytes.length),data,u32(crc32(data))]);
  }
  const raw=Buffer.alloc(256*769);
  for (let y=0;y<256;y++) for (let x=0;x<256;x++) {
    raw.set(x%32===0||y%32===0?[205,219,211]:[239,244,239],y*769+1+x*3);
  }
  const png=Buffer.concat([Buffer.from("89504e470d0a1a0a","hex"),
    chunk("IHDR",Buffer.concat([u32(256),u32(256),Buffer.from([8,2,0,0,0])])),
    chunk("IDAT",deflateSync(raw)),chunk("IEND",Buffer.alloc(0))]);
  const length=png.length;
  if (length>=16384||length<128) throw Error("Unexpected PNG size");
  const dir=Buffer.from([1,0,1,128|(length&127),length>>7,1]);
  const header=Buffer.alloc(127);
  header.write("PMTiles");header[7]=3;
  const offset=127+dir.length+2;
  [127,dir.length,127+dir.length,2,offset,0,offset,length,1,1,1].forEach((n,i)=>
    header.writeBigUInt64LE(BigInt(n),8+i*8));
  header.set([1,1,1,2,0,0],96);
  [-180,-85,180,85].forEach((v,i)=>header.writeInt32LE(v*1e7,102+i*4));
  return Buffer.concat([header,dir,Buffer.from("{}"),png]);
}

if (action==="build") {
  mkdirSync(out);
  const parts=[],projects=[];
  const record=async(file,required=true)=>{
    const raw=read(at(file));
    parts.push({file,bytes:raw.length,sha256:await hash(raw),required});
  };
  for (const file of ["index.html","icon.svg","style.css","manifest.webmanifest"]) {
    copyFileSync(join(app,file),at(file));
    await record(file);
  }
  for (const [source,dest] of [["browser/generated/relate_geo_web_bg.wasm","spatial.wasm"],
    ["browser/node_modules/@relate/relate-wasm/relate_bg.wasm","relate.wasm"],["browser/LICENSE","license.txt"],["browser/NOTICE","notice.txt"]]) {
    copyFileSync(join(root,source),at(dest));
    await record(dest);
  }
  for (const key of ["app","worker"]) {
    await build({entryPoints:[join(app,key+".mjs")],outfile:at(key+".js"),
      bundle:true,format:"esm",platform:"browser",target:"es2022",minify:true});
    await record(key+".js");
  }
  write(at("grid.pmtiles"),chart());
  await record("grid.pmtiles",false);
  for (const [file,sha256] of Object.entries(json(join(src,"sha256.json")))) {
    if (!/^(city|island|warehouse|region)[12]\.json$/.test(file)) throw Error("Unexpected pack");
    const bytes=read(join(src,file));
    if (await hash(bytes)!==sha256) throw Error("Source digest mismatch");
    const {project,revision,title,source,date,crs,projection,extentM,marginM,coverage,layers,expected}=JSON.parse(bytes);
    const allowed=["Junction","Building","Section","Asset","Rail","Buoy","Coast"];
    if (Object.keys(layers).some(name=>!allowed.includes(name)) || source!=="original fictional survey")
      throw Error("Unattributed layer or source");
    const fields=Object.fromEntries(Object.entries(layers).map(([k,v])=>[k,v.length]));
    const stem=file.slice(0,-5);
    const coreFile=stem+"-visits.json",pages=[];
    const {Asset,...visits}=layers;
    const compact={...JSON.parse(bytes),layers:visits};
    write(at(coreFile),JSON.stringify(compact));
    await record(coreFile);
    for (let i=0;i<Asset.length;i+=256) {
      const page=stem+"-assets-"+pages.length+".json";
      write(at(page),JSON.stringify(Asset.slice(i,i+256)));
      await record(page,false);
      pages.push(page);
    }
    projects.push({file,coreFile,pages,project,revision,title,source,date,crs,projection,extentM,marginM,coverage,
      contextM:100,fields,expected,expires:"2030-01-01T00:00:00Z",terms:"Original synthetic exercise. Retain project notices."});
    write(at(file),bytes);
    await record(file);
  }
  const core=["worker.js","relate.wasm","spatial.wasm"];
  const m={format:1,host:"1.7.0",engine:"0.4.0",parts,projects,bytes:parts.reduce((n,p)=>n+p.bytes,0),
    operations:{query:core,route:core,map:["app.js","style.css"],grid:["grid.pmtiles"]},
    attribution:"Spatially-relate fictional survey, grid and icon. System fonts. Spatially-relate and Relate WASM declare Apache-2.0. Confirm data rights before redistribution.",
    embedded:["spatial ontology in worker.js","system fonts","SVG symbols in app.js"]};
  schema(m);
  write(at("catalog.json"),JSON.stringify(m,null,2)+"\n");
  const digest=await hash(read(at("catalog.json")));
  write(at("sw.js"),text(join(app,"sw.js")).replace("__TRUSTED__",digest));
  write(at("receipt.json"),JSON.stringify({catalog:digest,worker:await hash(read(at("sw.js")))})+"\n");
}

const receipt=json(at("receipt.json"));
if (receipt.worker!==await hash(read(at("sw.js"))) || receipt.catalog!==await hash(read(at("catalog.json"))))
  throw Error("Bootstrap digest mismatch");
if (process.env.FIELD_RECEIPT && await hash(read(at("receipt.json")))!==process.env.FIELD_RECEIPT)
  throw Error("Receipt differs from the independently supplied digest");
const catalog=json(at("catalog.json"));
schema(catalog);
for (const part of catalog.parts) {
  try {
    const bytes=read(at(part.file));
    await verify(bytes,part);
    if (part.file==="grid.pmtiles") {
      const tile=await new PMTiles(new FileSource(new File([bytes],part.file))).getZxy(0,0,0);
      if (!tile || new Uint8Array(tile.data)[0]!==137) throw Error("Missing grid");
    }
  } catch (e) {
    if (part.required || e.code!=="ENOENT") throw e;
    console.log("Optional grid absent");
  }
}
console.log(catalog.projects.length,"editions",catalog.bytes,"payload bytes","receipt SHA-256",await hash(read(at("receipt.json"))));
