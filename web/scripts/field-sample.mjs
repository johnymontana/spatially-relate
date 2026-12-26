// Linux control only. Sum resident pages across the browser tree including
// renderer, network service, worker and GPU process. Shared pages count twice.
import {execFileSync} from "node:child_process";
import assert from "node:assert/strict";
import {expect} from "@playwright/test";

export function meter() {
  let peak=0;
  function measure() {
    const processes=execFileSync("ps",["-C","chrome,chromium,chrome-headless-shell","-o","ppid=,pid=,rss="],
      {encoding:"utf8"}).trim().split("\n").map(row=>row.trim().split(/\s+/).map(Number));
    const sum=parent=>processes.reduce((total,[ppid,pid,rss])=>
      total+(ppid===parent?rss+sum(pid):0),0);
    peak=Math.max(peak,sum(process.pid));
  }
  const clock=setInterval(()=>{try {measure();} catch { /* browser starting */ }},150);
  return {peak:()=>{measure();assert.ok(peak>0,"Linux browser RSS unavailable");return peak;},
    stop:()=>clearInterval(clock)};
}

export async function sample({ctx,page,round,file,ms,tier,project,parts,monitor}) {
  const client=await ctx.newCDPSession(page);
  const reroutes=[],selections=[];
  const ids=await page.textContent("#visits");
  for (let i=0;i<10;i++) {
    const result=await page.evaluate(async()=>{
      const timed=async id=>{
        const b=document.getElementById(id);
        if (b.disabled) throw Error("Unready "+id);
        const start=performance.now();
        await b.onclick();
        return performance.now()-start;
      };
      const pick=await timed("pick");
      const route=await timed("close");
      return {pick,route};
    });
    await expect(page.locator("#route")).toContainText(i%2?"1000 m":"1600 m");
    await expect(page.locator("#picked")).toContainText("long");
    reroutes.push(+result.route.toFixed(2));
    selections.push(+result.pick.toFixed(2));
  }
  let reads=0,transfers=0,retained=0;
  await page.locator("#limits").evaluate(el=>el.open=true);
  for (let i=0;i<4;i++) {
    const stats=await page.evaluate(async()=>{
      await document.querySelector("#assets").onclick();
      return {...document.querySelector("#range").dataset};
    });
    reads+=Number(stats.read);
    transfers+=Number(stats.bytes);
    retained=Number(stats.retained);
    assert.ok(retained>0 && retained<=131072);
    if (project.pages.length===1 && i>0) assert.equal(Number(stats.read),0);
  }
  const start=performance.now();
  await page.click("#check");
  await expect(page.locator("#status")).toContainText("Ready offline",{timeout:30000});
  const reopenMs=Math.round(performance.now()-start);
  assert.equal(await page.textContent("#visits"),ids);
  const {usedSize,backingStorageSize}=await client.send("Runtime.getHeapUsage");
  await client.detach();
  assert.equal(page.workers().length,1);
  const part=parts.get(tier==="visits"?project.coreFile:project.file);
  console.log("SAMPLE "+JSON.stringify({round,file,tier,sha256:part.sha256,ms,reopenMs,
    rssKiB:monitor.peak(),usedSize,backingStorageSize,input:part.bytes,reads,transfers,retained,
    selections,reroutes}));
}
