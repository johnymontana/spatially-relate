// Versioned offline shell. Only the first install reads from this origin.
// A waiting update does not take control of existing pages.
const revision="__TRUSTED__";
const prefix="spatial-field:"+self.registration.scope;
const name=prefix+revision;
const url=file=>new URL(file,self.registration.scope).href;
async function add(cache,file,expected,size) {
  const response=await fetch(url(file),{cache:"no-store",credentials:"omit",redirect:"error"});
  if (!response.ok) throw Error("Missing "+file);
  const raw=await response.arrayBuffer();
  if (size && raw.byteLength!==size) throw Error("Incomplete "+file);
  const bytes=new Uint8Array(await crypto.subtle.digest("SHA-256",raw));
  const hash=Array.from(bytes,x=>x.toString(16).padStart(2,"0")).join("");
  if (hash!==expected) throw Error("Unverified "+file);
  const headers=new Headers(response.headers);
  headers.delete("content-encoding");
  headers.delete("content-length");
  await cache.put(url(file),new Response(raw,{headers}));
  return raw;
}
self.addEventListener("install",event=>event.waitUntil((async()=>{
  const cache=await caches.open(name);
  const raw=await add(cache,"catalog.json",revision);
  const catalog=JSON.parse(new TextDecoder().decode(raw));
  for (const part of catalog.parts) {
    try { await add(cache,part.file,part.sha256,part.bytes); }
    catch (err) { if (part.required) throw err; }
  }
})()));
self.addEventListener("activate",event=>event.waitUntil(self.clients.claim()));
self.addEventListener("fetch",event=>event.respondWith((async()=>{
  const request=event.request;
  const path=new URL(request.url);
  path.search="";
  if (request.method!=="GET" || !path.href.startsWith(self.registration.scope))
    return new Response("Offline field mode",{status:403});
  const cache=await caches.open(name);
  const key=path.href===self.registration.scope?url("index.html"):path.href;
  const response=await cache.match(key);
  return response || new Response("Not provisioned. Restore the verified field package on this origin.",{status:503});
})()));
self.addEventListener("message",event=>{
  if (!Array.isArray(event.data?.check) || !event.ports.length) return;
  event.waitUntil((async()=>{
    const cache=await caches.open(name);
    const keys=new Set((await cache.keys()).map(k=>k.url));
    event.ports[0].postMessage(event.data.check.filter(file=>!keys.has(url(file))));
  })());
});
