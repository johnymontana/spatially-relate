import {requireValid as guard} from "./verify.mjs";

const storage=()=>navigator.storage;
const attempt=async fn=>{
  try {return await fn()??"unknown";} catch {return "unavailable";}
};
const permission=name=>attempt(async()=>(await navigator.permissions.query({name})).state);

// No camera or location is opened. OPFS probes only the root in this origin.
export async function capabilities() {
  const info=await attempt(()=>storage().estimate());
  const persistent=await attempt(()=>storage().persisted());
  const rows=[
    ["Secure context",isSecureContext],["Offline controller",Boolean(navigator.serviceWorker?.controller)],
    ["Worker API",Boolean(globalThis.Worker)],["WASM API",Boolean(globalThis.WebAssembly?.compile)],
    ["Web Locks",Boolean(navigator.locks?.request)],["IndexedDB API",Boolean(globalThis.indexedDB)],
    ["OPFS root",await attempt(async()=>(await storage().getDirectory()).kind)],
    ["Persistent storage",persistent],["Quota bytes",info.quota??"unknown"],
    ["Used bytes",info.usage??"unknown"],["Location",await permission("geolocation")],
    ["Camera",await permission("camera")],["Installed display",matchMedia("(display-mode: standalone)").matches||
      navigator.standalone===true],["Diagram","SVG and text, no WebGL dependency"]
  ];
  return rows;
}

export async function admitWrite() {
  guard(isSecureContext && navigator.locks?.request && globalThis.indexedDB && storage()?.estimate,
    "Read-only. Web Locks, IndexedDB and secure storage are required.");
  guard(navigator.serviceWorker?.controller && crypto.randomUUID,
    "Read-only. Verify offline installation and event ID support.");
  const persistent=await attempt(()=>storage().persisted());
  guard(persistent===true || persistent===false,
    "Read-only. Persistence status unavailable. Export existing records before leaving.");
  guard(persistent || document.getElementById("assisted").checked,
    "Read-only. Request persistence or opt in to assisted training with an independent backup.");
}
