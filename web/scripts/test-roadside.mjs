import {cpSync} from "node:fs";
import {join} from "node:path";
import {build,preview} from "vite";
import assert from "node:assert/strict";

export async function roadside(browser, root, pkg) {
  const example = join(root, "roadside");
  for (const path of ["index.html","main.js","worker.js","public"]) {
    cpSync(join(pkg,"../examples/roadside",path),join(example,path),{recursive:true});
  }
  const config = {root:example,configFile:false,logLevel:"warn",worker:{format:"es"}};
  await build(config);
  const server = await preview({...config,preview:{host:"127.0.0.1",port:0}});
  const page = await browser.newPage();
  try {
    const url = server.resolvedUrls.local[0];
    const blocked = [];
    await page.route("**/*", route => {
      if (route.request().url().startsWith(url)) return route.continue();
      blocked.push(route.request().url());
      return route.abort();
    });
    await page.goto(url);
    const run = page.locator("#run");
    for (const full of [true,false,true]) {
      await page.locator("#geometry").setChecked(full);
      await run.click();
      await page.waitForFunction(() => !document.querySelector("#run").disabled);
      const report = await page.locator("#report").textContent();
      assert.match(report,full ? /2 buildings · 4 associations/ : /1 buildings · 2 associations/);
      assert.match(report,/shared.*east.*west/);
      assert.equal(report.includes("long"),full);
      assert.doesNotMatch(report,/distant/);
      assert.match(report,/Transferred buffers — [1-9]/);
    }
    assert.deepEqual(blocked,[]);
    console.log("Production roadside example passed offline, including repeated worker cleanup.");
  } finally {await page.close();await server.close();}
}
