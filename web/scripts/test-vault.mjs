import {expect} from "@playwright/test";
import assert from "node:assert/strict";

export async function exerciseStorage(ctx,page,url) {
  const ready=async (p,name)=>{
    // The same edition may still be displayed while a migration is running.
    await expect(p.locator("#activate")).toBeEnabled({timeout:30000});
    await expect(p.locator("#status")).toContainText("verified "+name,{timeout:30000});
  };
  const open=async p=>{
    await p.goto(url);
    await p.locator("#manager summary").click();
    await p.check("#assisted");
    await expect(p.locator("#inventory")).toContainText("pending");
  };
  await open(page);
  await page.click("#activate");
  await ready(page,"warehouse1");
  const reader=await ctx.newPage();
  await open(reader);
  try {
    const session=await ctx.newCDPSession(page);
    await session.send("Page.setWebLifecycleState",{state:"frozen"});
    try {
      await reader.click("#claim");
      await expect(reader.locator("#writer")).toContainText("Another tab");
    } finally {await session.send("Page.setWebLifecycleState",{state:"active"});await session.detach();}
    await page.selectOption("#project","warehouse2.json");
    await page.evaluate(()=>{
      document.querySelector("#activate").click();
      setTimeout(()=>document.querySelector("#pause").click(),0);
    });
    await expect(page.locator("#writer")).toContainText("Staging paused");
    await expect(reader.locator("#writer")).toContainText("stale");
    await expect(page.locator("#inventory")).toContainText("active warehouse1.json · staged warehouse2.json");
    await page.click("#backup");
    await expect(page.locator("#writer")).toContainText("Private backup");
    // The first writer goes away without a cooperative handoff.
    await page.reload();
    await open(page);
    await reader.click("#claim");
    await expect(reader.locator("#writer")).toContainText("Writer held");
    await reader.selectOption("#project","warehouse2.json");
    await reader.click("#activate");
    await ready(reader,"warehouse2");
    await expect(reader.locator("#visits")).toHaveText(/^shared/);
    await reader.click("#rollback");
    await ready(reader,"warehouse1");
    await expect(reader.locator("#visits")).toHaveText(/^long · shared/);
    const download=reader.waitForEvent("download");
    await reader.click("#backup");
    const path=await (await download).path();
    reader.once("dialog",d=>d.accept());
    await reader.click("#remove");
    await expect(reader.locator("#inventory")).toContainText("warehouse · active none");
    await reader.setInputFiles("#restore",path);
    await expect(reader.locator("#writer")).toContainText("Backup restored.");
    await ready(reader,"warehouse1");
    await reader.click("#release");
    await expect(reader.locator("#writer")).toContainText("Writer released");
    await page.click("#claim");
    await ready(page,"warehouse1");
    await page.selectOption("#project","warehouse2.json");
    await page.evaluate(()=>Object.defineProperty(navigator.storage,"estimate",{
      configurable:true,value:async()=>({usage:4095,quota:4096})}));
    await page.click("#activate");
    await expect(page.locator("#writer")).toContainText("Low space");
    await page.evaluate(()=>{delete navigator.storage.estimate;});
    await page.click("#refresh");
    await expect(page.locator("#inventory")).toContainText("active warehouse1");
    // Mark a saved edition as written by an incompatible schema, then restore the test record.
    const version=v=>page.evaluate(async version=>{
      await new Promise((resolve,reject)=>{
        const request=indexedDB.open("spatial-field-projects");
        request.onsuccess=()=>{
          const db=request.result;
          const tx=db.transaction("entries","readwrite");
          const s=tx.objectStore("entries"),key="/crew/|warehouse",get=s.get(key);
          get.onsuccess=()=>s.put(version===0?
            {version,serial:get.result.serial,current:get.result.active}:{...get.result,version},key);
          tx.oncomplete=()=>{db.close();resolve();};
          tx.onabort=reject;
        };
      });
    },v);
    // Abort exactly at the pointer swap after the new graph has already been checked.
    const abortSwap=async()=>page.evaluate(()=>{
      const write=IDBObjectStore.prototype.put;
      IDBObjectStore.prototype.put=function(value,key){
        if (this.transaction.db.name==="spatial-field-projects" && value.active && !value.stage) {
          IDBObjectStore.prototype.put=write;
          this.transaction.abort();
          return;
        }
        return write.call(this,value,key);
      };
    });
    await abortSwap();
    await page.click("#activate");
    await expect(page.locator("#writer")).toContainText("No save confirmed",{timeout:15000});
    await page.click("#refresh");
    await expect(page.locator("#inventory")).toContainText("active warehouse1.json · staged warehouse2.json");
    await page.click("#cancel");
    await ready(page,"warehouse1");
    await version(2);
    await page.click("#claim");
    await expect(page.locator("#writer")).toContainText("Incompatible local format");
    await version(0);
    await abortSwap();
    await page.click("#claim");
    await expect(page.locator("#writer")).toContainText("No save confirmed",{timeout:15000});
    await page.click("#claim");
    await ready(page,"warehouse1");
    await page.click("#release");
    await expect(page.locator("#writer")).toContainText("Writer released");
    await reader.click("#claim");
    await ready(reader,"warehouse1");
    assert.equal(await reader.locator("#project").inputValue(),"warehouse1.json");
    console.log("Storage, competition, stage resume, rollback, low quota, version and backup passed");
  } finally {await reader.close();}
  // Closing the writer context drops its lock. Recover with the surviving tab.
  await page.click("#claim");
  await ready(page,"warehouse1");
  await page.click("#release");
  await expect(page.locator("#writer")).toContainText("Writer released");
  await page.evaluate(()=>Object.defineProperty(navigator,"locks",{configurable:true,value:null}));
  await page.click("#claim");
  await expect(page.locator("#writer")).toContainText("Read-only. Web Locks");
  await page.evaluate(()=>{delete navigator.locks;});
}
