// The zoom preference is set only in this disposable test profile.
import {mkdtempSync,rmSync,writeFileSync,mkdirSync} from "node:fs";
import {tmpdir} from "node:os";
import {join} from "node:path";
import assert from "node:assert/strict";
import {chromium,expect} from "@playwright/test";
import {preview} from "vite";

const work=mkdtempSync(join(tmpdir(),"spatial-zoom-"));
const profile=join(work,"profile"),prefs=join(profile,"Default");
mkdirSync(prefs,{recursive:true});
writeFileSync(join(prefs,"Preferences"),JSON.stringify({
  partition:{default_zoom_level:{x:Math.log(2)/Math.log(1.2)}}
}));
const site=await preview({configFile:false,base:"/spatially-relate/",build:{outDir:"../examples/site/_site"},
  preview:{host:"127.0.0.1",port:0}});
const url=site.resolvedUrls.local[0];
let ctx;
try {
  ctx=await chromium.launchPersistentContext(profile,{
    ...(process.env.CHROME_BIN?{executablePath:process.env.CHROME_BIN}:{channel:"chrome"}),
    headless:true,viewport:{width:1280,height:960},reducedMotion:"reduce",
  });
  const page=ctx.pages()[0];
  await page.route("**/*",r=>r.request().url().startsWith(url)?r.continue():r.abort());
  await page.goto(url+"javascript.html#zoning");
  // Confirm reflow at 200% with normal visual viewport scale (no pinch gesture).
  const check=async()=>{
    await expect.poll(()=>page.evaluate(()=>[devicePixelRatio,visualViewport.scale])).toEqual([2,1]);
    assert.deepEqual(await page.evaluate(()=>[innerWidth,document.documentElement.scrollWidth]),[640,640]);
  };
  const lab=page.locator("#spatial-lab");
  await expect(lab.locator(".lab-bar [role=status]")).toContainText("4 rows",{timeout:30000});
  const picker=lab.getByRole("combobox",{name:"Inspect a node"});
  await picker.press("ArrowDown");
  await expect(lab.locator(".lab-inspector")).toContainText("Pioneer Tower");
  assert.match(await lab.ariaSnapshot(),/Pioneer Tower/);
  await picker.press("Tab");
  await expect(picker).not.toBeFocused();
  await check();
  await page.goto(url+"index.html");
  const field=page.locator("#fieldwork");
  const outcome=text=>expect(field.locator(".fw-result")).toHaveText(text,{timeout:30000});
  const choose=name=>field.getByRole("button",{name,exact:true}).press("Enter");
  await outcome("First visible at 36 m");
  await check();
  await expect(field.locator("svg")).toHaveAccessibleName(/Synthetic crossing.*36 m/);
  await choose("Screen removed");
  await outcome("First visible at 0 m");
  assert.match(await field.ariaSnapshot(),/5 positions uncertain/);
  await choose("Route rehearsal");
  await outcome("2 routes to b");
  await choose("Close a–b");
  await outcome("+600 m outbound");
  assert.match(await field.ariaSnapshot(),/no driving route back/);
  await check();
  await page.goto(url+"app/?tour=fixtures-intro&step=1");
  await expect(page.locator("#status")).toContainText("step 1 of 4",{timeout:45000});
  await check();
  console.log("Chromium 200% zoom, 640 CSS pixels, reduced motion, keyboard and accessible text passed");
} finally {
  await ctx?.close();
  site.httpServer.close();
  rmSync(work,{recursive:true,force:true});
}
