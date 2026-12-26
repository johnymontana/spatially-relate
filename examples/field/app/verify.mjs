export function requireValid(value,reason) {
  if (!value) throw Error(reason);
}

export async function hash(bytes) {
  return Array.from(new Uint8Array(await crypto.subtle.digest("SHA-256",bytes)),
    byte=>byte.toString(16).padStart(2,"0")).join("");
}

export async function verify(bytes,part) {
  requireValid(bytes.byteLength===part.bytes && await hash(bytes)===part.sha256,
    "Invalid bytes for "+part.file);
}

export function schema(m) {
  requireValid(m.format===1 && m.host==="1.7.0" && m.engine==="0.4.0" && m.operations &&
    Array.isArray(m.projects) && m.projects.length && m.projects.length<=8,"Unsupported build");
  const index=new Map();
  for (const part of m.parts) {
    requireValid(/^[a-z0-9_-]+\.[a-z0-9]+$/.test(part.file) && !index.has(part.file) &&
      /^[a-f0-9]{64}$/.test(part.sha256) && Number.isSafeInteger(part.bytes) && part.bytes>0 &&
      part.bytes<=96*1024**2 && typeof part.required==="boolean","Invalid asset");
    index.set(part.file,part);
  }
  for (const file of ["index.html","app.js","worker.js","relate.wasm","spatial.wasm","style.css","icon.svg","license.txt","notice.txt","manifest.webmanifest"]) {
    requireValid(index.get(file)?.required,"Missing dependency "+file);
  }
  for (const operation of ["query","route","map"]) {
    const deps=m.operations[operation];
    requireValid(Array.isArray(deps) && deps.length>0 && deps.every(k=>index.get(k)?.required),
      "Missing dependency for "+operation);
  }
  const projects=new Set();
  for (const p of m.projects) {
    requireValid(["city","island","region","warehouse"].includes(p.project) &&
      [1,2].includes(p.revision) && p.file===p.project+p.revision+".json" && !projects.has(p.file)
      && index.get(p.file)?.required && p.coverage==="fixture only" &&
      Number.isFinite(p.marginM) && p.marginM>=100 && p.contextM>=100 &&
      p.extentM.length===4 && p.extentM.every(Number.isFinite) &&
      p.extentM[2]-p.extentM[0]>=1200 && p.extentM[3]-p.extentM[1]>=700 &&
      p.source && p.projection && p.crs && p.terms && Date.parse(p.expires)>Date.parse(p.date),
      "Incomplete or incompatible coverage");
    const stem=p.file.slice(0,-5);
    requireValid(p.coreFile===stem+"-visits.json" && index.get(p.coreFile)?.required &&
      Number.isSafeInteger(p.fields.Asset) && p.fields.Asset>0 && p.fields.Asset<=10000 &&
      p.pages.length===Math.ceil(p.fields.Asset/256) &&
      p.pages.every((file,i)=>file===stem+"-assets-"+i+".json" && index.get(file)?.bytes<=65536),
      "Missing projection or page");
    projects.add(p.file);
  }
  requireValid(m.parts.reduce((sum,p)=>sum+p.bytes,0)===m.bytes && m.bytes<=192*1024**2,"Disk estimate");
  return index;
}

export async function local(file,part) {
  const response=await fetch(new URL(file,location.href),{redirect:"error",credentials:"omit"});
  requireValid(response.ok,"Unavailable "+file);
  const bytes=await response.arrayBuffer();
  if (part) await verify(bytes,part);
  return bytes;
}
