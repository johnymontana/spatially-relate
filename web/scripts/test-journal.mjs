import {expect} from "@playwright/test";
import assert from "node:assert/strict";
import {readFileSync,writeFileSync} from "node:fs";
import {execFileSync} from "node:child_process";
import {fileURLToPath} from "node:url";
import {join} from "node:path";

export async function inspect(page,round,folder) {
  const manager=page.locator("#manager"),capture=page.locator("#capture");
  for (const section of [manager,capture]) if (!(await section.evaluate(el=>el.open))) await section.locator(":scope > summary").click();
  await page.check("#assisted");
  await page.selectOption("#project","warehouse1.json");
  await page.click("#claim");
  await expect(page.locator("#journalInfo")).toContainText("writer ready",{timeout:20000});
  await expect(page.locator("#activate")).toBeEnabled({timeout:20000});
  const rows=page.locator("#history li"),status=page.locator("#result");
  if (round===1) {
    await expect(page.locator("#mode")).toContainText("permission denied");
    await page.click("#walk");
    await expect(page.locator("#transitions")).toContainText("entered at 6 s, exited at 12 s");
    await page.fill("#accuracy","2");
    await page.fill("#level","0");
    await page.fill("#note","PRIVATE-TEST");
    await page.selectOption("#kind","closure");
    await page.click("#assess");
    await expect(page.locator("#decision")).toContainText("candidate");
    await page.evaluate(()=>{
      const write=IDBObjectStore.prototype.put;
      IDBObjectStore.prototype.put=function(value,key){
        if (this.transaction.db.name==="spatial-field-observations") {
          IDBObjectStore.prototype.put=write;
          this.transaction.abort();
          return;
        }
        return write.call(this,value,key);
      };
    });
    await page.click("#save");
    await expect(status).toContainText("No save confirmed");
    await expect(rows).toHaveCount(0);
    await page.click("#save");
    await expect(status).toContainText("Saved locally");
    await expect(rows).toHaveCount(1);
    const download=page.waitForEvent("download");
    await page.click("#counts");
    const counts=readFileSync(await (await download).path(),"utf8");
    assert.equal(JSON.parse(counts).pending,1);
    assert.doesNotMatch(counts,/PRIVATE-TEST|C-01|long|1000/);
    const evidence=(await rows.first().textContent()).match(/[a-f0-9-]{36}/)[0];
    writeFileSync(join(folder,"known"),evidence);
    console.log("Private local capture and interrupted save verified");
    return;
  }
  const known=readFileSync(join(folder,"known"),"utf8");
  await expect(rows).toHaveCount(1);
  await expect(rows.first()).toContainText(known);
  await expect(rows.first()).toContainText("pending");
  const archive=page.waitForEvent("download");
  await page.click("#backup");
  const backup=await (await archive).path();
  page.once("dialog",d=>d.accept());
  await page.click("#remove");
  await expect(page.locator("#inventory")).toContainText("warehouse · active none");
  await expect(rows.first()).toContainText(known);
  await page.setInputFiles("#restore",backup);
  await expect(page.locator("#writer")).toContainText("Backup restored",{timeout:15000});
  await expect(rows).toHaveCount(1);
  await page.selectOption("#project","warehouse2.json");
  await page.click("#activate");
  await expect(page.locator("#status")).toContainText("verified warehouse2",{timeout:20000});
  await expect(rows.first()).toContainText("source changed");
  await expect(page.locator("#visits")).toHaveText(/^shared/);
  const download=page.waitForEvent("download");
  page.once("dialog",d=>d.accept());
  await page.click("#outbox");
  const file=await (await download).path();
  const receive=fileURLToPath(new URL("../../examples/field/receive.mjs",import.meta.url));
  const work=join(folder,"recipient");
  const run=(...args)=>execFileSync(process.execPath,[receive,work,"warehouse2.json",file,...args]);
  const state=()=>JSON.parse(readFileSync(join(work,"state.json")));
  run();
  assert.ok(state().review["C-01"].reasons.includes("source changed"));
  const decisions=join(folder,"decisions.json");
  writeFileSync(decisions,JSON.stringify({"C-01":{event:known,feature:"shared"}}));
  run(decisions);
  const accepted=state();
  run();
  assert.deepEqual(state(),accepted);
  assert.equal(accepted.facts["C-01"].feature,"shared");
  assert.equal(Object.keys(accepted.events).length,1);
  for (let j=0;j<2;j++) {
    await page.setInputFiles("#receipt",join(work,"receipt.json"));
    await expect(status).toContainText("acknowledgement applied");
    await expect(page.locator("#receipt")).toBeEnabled();
  }
  await expect(rows).toHaveCount(1);
  await expect(rows.first()).toContainText("recipient acknowledged");
  await page.click("#rollback");
  await expect(page.locator("#status")).toContainText("verified warehouse1",{timeout:20000});
  await expect(rows.first()).toContainText(known);
  await page.reload();
  await page.locator("#capture > summary").click();
  await expect(rows.first()).toContainText(known);
  await expect(rows.first()).toContainText("recipient acknowledged");
  console.log("Restart, backup, update, relink, receipt, rollback verified");
}
