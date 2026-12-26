import {meter,sample} from "./field-sample.mjs";
import {inspect} from "./test-journal.mjs";
import {exerciseStorage} from "./test-vault.mjs";
import {chromium,expect} from "@playwright/test";
import assert from "node:assert/strict";
import {mkdtempSync,rmSync,readFileSync} from "node:fs";
import {tmpdir} from "node:os";
import {join} from "node:path";
import {createServer} from "node:http";
import {schema,verify} from "../../examples/field/app/verify.mjs";

const root=process.argv[2],restarts=Number(process.argv[3]??2);
const profile=mkdtempSync(join(tmpdir(),"field-test-"));
const catalog=JSON.parse(readFileSync(join(root,"catalog.json")));
const files=schema(catalog);
for (const mutate of [m=>m.format++,m=>m.projects[0].marginM--,
  m=>m.parts.splice(0,1),m=>m.operations.query.push("absent")]) {
  const copy=structuredClone(catalog);
  mutate(copy);
  assert.throws(()=>schema(copy));
}
const changed=readFileSync(join(root,"warehouse1.json"));
changed[100]^=1;
await assert.rejects(verify(changed,files.get("warehouse1.json")),/Invalid/);
const external=[],errors=[],requests=[],records=[];
const types={js:"application/javascript",wasm:"application/wasm",html:"text/html",css:"text/css",
  json:"application/json",webmanifest:"application/manifest+json",svg:"image/svg+xml"};
const server=createServer((req,res)=>{
  const file=req.url==="/crew/"?"index.html":req.url.slice(6);
  if (!req.url.startsWith("/crew/") || !/^[a-z0-9_-]+\.[a-z0-9]+$/.test(file)) {
    res.writeHead(404);res.end();return;
  }
  requests.push(file);
  res.writeHead(200,{"content-type":types[file.split(".").at(-1)]??"application/octet-stream"});
  res.end(readFileSync(join(root,file)));
});
await new Promise(resolve=>server.listen(0,"127.0.0.1",resolve));
const url="http://127.0.0.1:"+server.address().port+"/crew/";
const options=process.env.CHROME_BIN?{executablePath:process.env.CHROME_BIN}:{channel:"chrome"};
async function session(round) {
  const profileRun=Boolean(process.env.FIELD_PROFILE);
  const tier=profileRun && (round%4===0 || round%4===3)?"visits":"full";
  const monitor=profileRun && round?meter():null;
  const start=performance.now();
  const ctx=await chromium.launchPersistentContext(profile,{...options,offline:round>0,
    viewport:{width:390,height:844}});
  ctx.on("request",req=>{
    if (/^https?:/.test(req.url()) && !req.url().startsWith(url)) external.push(req.url());
  });
  const [page,...restored]=ctx.pages();
  // Persistent Chromium can restore its last session alongside a new tab.
  // Keep exactly one tab before running the workload in this throwaway profile.
  await Promise.all(restored.map(tab=>tab.close()));
  assert.equal(ctx.pages().length,1);
  if (round===1) await ctx.grantPermissions([],{origin:new URL(url).origin});
  page.on("pageerror",e=>errors.push(e.message));
  page.on("console",message=>{if (message.type()==="error") console.error(message.text().slice(0,250));});
  try {
    await page.goto(url,{timeout:20000});
    const status=page.locator("#status");
    if (!round) {
      await expect(status).toContainText("Review storage");
      await page.click("#install");
      await expect(status).toContainText("Installed",{timeout:40000});
    }
    await expect(page.locator("#base")).toContainText("synthetic grid");
    if (round && tier==="visits") {
      await page.locator("#limits").evaluate(el=>el.open=true);
      await page.selectOption("#tier",tier);
    }
    if (round===1) {
      await expect(page.locator("#details")).toContainText("Survey layers");
      const notice=await page.evaluate(async()=>(await fetch("./notice.txt")).text());
      assert.match(notice,/Apache-2.0/);
    }
    const list=catalog.projects.map(p=>p.file);
    const selection=round?[round%2===0 && list.includes("region1.json")?"region1.json":"warehouse1.json"]:list;
    for (const file of selection) {
      await page.selectOption("#project",file);
      await page.click("#check");
      await expect(status).toContainText("Ready offline",{timeout:30000});
      await expect(page.locator("#visits")).toHaveText(new RegExp(file.includes("1.")?"^long · shared":"^shared"));
      await expect(page.locator("#route")).toContainText("1000 m");
      records.push({round,file,ms:Math.round(performance.now()-start)});
      await page.click("#pan");
      await page.click("#close");
      await expect(page.locator("#route")).toContainText("1600 m");
      await expect(page.locator("#route")).toContainText("leg 1 is unreachable");
      await page.click("#close");
      await expect(page.locator("#route")).toContainText("1000 m");
      assert.ok(await page.evaluate(()=>document.documentElement.scrollWidth<=innerWidth));
      console.log(records.at(-1));
      if (monitor) assert.equal(ctx.pages().length,1);
      if (monitor) await sample({ctx,page,round,file,ms:records.at(-1).ms,tier,
        project:catalog.projects.find(p=>p.file===file),parts:files,monitor});
    }
    if (round===1) {
      await page.locator("#limits").evaluate(el=>el.open=true);
      await page.fill("#limit","1");
      await page.locator("#limit").blur();
      await page.click("#check");
      await expect(status).toContainText("Working memory budget exceeded");
      await expect(page.locator("#close")).toBeDisabled();
      await page.selectOption("#tier","list");
      await page.click("#check");
      await expect(status).toContainText("Read-only reference");
      for (const id of ["claim","save","activate","close"]) await expect(page.locator("#"+id)).toBeDisabled();
      await page.selectOption("#tier","visits");
      await page.fill("#limit","1792");
      await page.locator("#limit").blur();
      await page.click("#check");
      await expect(status).toContainText("Ready offline",{timeout:30000});
      await page.click("#assets");
      await expect(page.locator("#range")).toContainText("Page 1");
      await page.click("#pick");
      await expect(page.locator("#picked")).toContainText("long");
      await page.selectOption("#project","warehouse2.json");
      await expect(page.locator("#close")).toBeDisabled();
      await page.click("#check");
      await expect(status).toContainText("verified warehouse2",{timeout:30000});
      await page.click("#pick");
      await expect(page.locator("#picked")).toContainText("shared");
      await page.reload();
    }
    if (round===restarts && tier==="visits") {
      await page.selectOption("#tier","full");
    }
    if (round===1) {
      await page.locator("#manager > summary").click();
      await page.click("#probe");
      await expect(page.locator("#probeInfo")).toContainText("Offline controller · true");
      await expect(page.locator("#probeInfo")).toContainText("Camera");
      await page.evaluate(()=>Object.defineProperty(navigator.storage,"persisted",{configurable:true,value:undefined}));
      await page.click("#claim");
      await expect(page.locator("#writer")).toContainText("Persistence status unavailable");
      await page.evaluate(()=>Object.defineProperty(navigator.storage,"persisted",{configurable:true,value:async()=>false}));
      await page.click("#activate");
      await expect(page.locator("#writer")).toContainText("independent backup");
      await page.setViewportSize({width:844,height:390});
      await page.locator("#check").focus();
      await page.keyboard.press("Enter");
      await expect(status).toContainText("Ready offline",{timeout:30000});
      await page.setViewportSize({width:390,height:844});
      await exerciseStorage(ctx,page,url);
      await inspect(page,round,profile);
      await page.reload();
      await page.click("#check");
      await expect(status).toContainText("Ready offline",{timeout:30000});
    }
    if (round===2) await inspect(page,round,profile);
    if (round>2) {
      await page.selectOption("#project","warehouse1.json");
      await page.locator("#capture").evaluate(el=>el.open=true);
      const rows=page.locator("#history li");
      await expect(rows).toHaveCount(1);
      await expect(rows).toContainText(readFileSync(join(profile,"known"),"utf8"));
      await expect(rows).toContainText("recipient acknowledged");
    }
    if (round===restarts) {
      await page.evaluate(async()=>{
        for (const key of await caches.keys()) if (key.startsWith("spatial-field:")) {
          const cache=await caches.open(key);
          await cache.delete("./grid.pmtiles");
          await cache.delete("./island1.json");
        }
      });
      await page.reload();
      await expect(page.locator("#base")).toContainText("Grid unavailable");
      await page.selectOption("#project","island1.json");
      await page.click("#check");
      await expect(status).toContainText("missing files from the verified package: island1.json");
      await page.selectOption("#project","warehouse1.json");
      await page.click("#check");
      await expect(status).toContainText("Ready offline",{timeout:30000});
    }
  } catch(e) {
    console.error((await page.locator("body").textContent()).slice(0,800));
    throw e;
  } finally {monitor?.stop();await ctx.close();}
}
try {
  await session(0);
  await new Promise(resolve=>server.close(resolve));
  const before=requests.length;
  for (let i=1;i<=restarts;i++) await session(i);
  assert.equal(before,requests.length);
  assert.deepEqual(errors,[]);
  assert.deepEqual(external,[]);
  console.log("Offline process restarts",restarts,"external requests",external.length);
} finally {
  if (server.listening) server.close();
  rmSync(profile,{recursive:true,force:true});
}
