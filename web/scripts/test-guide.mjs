// Exercise the actual Quarto output at the same subpath as GitHub Pages.
import assert from "node:assert/strict";
import { chromium, expect } from "@playwright/test";
import { preview } from "vite";

const site = await preview({
  configFile: false, base: "/spatially-relate/", build: { outDir: "../examples/site/_site" },
  preview: { host: "127.0.0.1", port: 0 },
});
const base = site.resolvedUrls.local[0];
let browser;
try {
  browser = await chromium.launch(process.env.CHROME_BIN
    ? { executablePath: process.env.CHROME_BIN } : { channel: "chrome" });
  const page = await browser.newPage();
  const errors = [];
  const binaries = new Set();
  page.on("pageerror", error => errors.push(error.message));
  page.on("response", response => {
    if (response.ok() && response.url().endsWith(".wasm")) binaries.add(response.url());
  });
  const lab = page.locator("#spatial-lab");
  const action = name => lab.locator(`[data-action="${name}"]`);
  const status = lab.locator(".lab-bar [role=status]");
  const editor = lab.locator("textarea");
  const stage = lab.locator(".lab-stage");
  const map = lab.locator(".lab-map");
  const results = async text => {
    await expect(status).toContainText(text, { timeout: 30000 });
    await expect(action("run")).toBeEnabled();
  };
  const query = async statement => {
    await editor.fill(statement);
    await editor.press("Control+Enter");
  };

  await page.goto(base + "javascript.html#zoning");
  await results("4 rows · 6 nodes · 4 edges");
  assert.equal(binaries.size, 2, "The page should load both WASM modules");
  await expect(lab.locator(".lab-canvas canvas").first()).toBeAttached();
  await expect(map.locator("path.road")).toBeVisible();
  await expect(lab.locator(".lab-labels")).toContainText("Pioneer Tower");
  await expect(lab.locator("tbody tr")).toHaveCount(4);

  // The center of the first footprint should actually hit the NVL node.
  // Zooming changes its screen position. A stale SVG transform will miss.
  await stage.scrollIntoViewIfNeeded();
  const tower = map.locator(".polygon").first();
  const before = await tower.boundingBox();
  await action("in").click();
  await expect.poll(async () => (await tower.boundingBox()).width).toBeGreaterThan(before.width * 1.15);
  const box = await tower.boundingBox();
  await page.mouse.click(box.x + box.width / 2, box.y + box.height / 2);
  await expect(lab.locator(".lab-inspector")).toContainText("Pioneer Tower");
  await action("fit").click();
  await action("base").click();
  await expect(map).toBeHidden();
  await action("base").click();
  await expect(map).toBeVisible();
  await action("force").click();
  await expect(map).toBeHidden();
  await expect(lab.locator(".lab-legend")).toContainText("Force layout");
  await action("coordinates").click();
  await expect(map).toBeVisible();

  await query((await editor.inputValue()).replace(">= 6", ">= 10"));
  await results("2 rows · 3 nodes · 2 edges");
  await query("MATCH (");
  await expect(status).toHaveClass(/lab-error/);
  await query("MATCH (b:Building) RETURN count(b) AS buildings");
  await results("1 row · 0 nodes");
  await expect(stage).toBeHidden();
  await expect(lab.locator("td")).toHaveText("4");
  await query("MATCH (x:Absent) RETURN x");
  await results("0 rows");
  await query("CREATE (b:Building {name:'Temporary'}) RETURN b");
  await results("1 row · 1 node");
  await action("reset").click();
  await results("4 rows · 6 nodes");
  await query("MATCH (b:Building) RETURN count(b) AS buildings");
  await results("1 row · 0 nodes");
  await expect(lab.locator("td")).toHaveText("4");

  await lab.locator("#streets").click();
  await results("6 rows · 10 nodes · 6 edges");
  await expect(lab.locator("tbody")).toContainText("Oak Avenue");
  await lab.locator("#transit").click();
  await results("1 row · 2 nodes · 1 edge");
  await expect(lab.locator("td")).toHaveText(["First", "NEXT_STOP", "Second", "120", "60"]);
  await query("MATCH p=(:StopTime)-[:RIDE]->(:StopTime) RETURN p");
  await results("1 row · 2 nodes · 1 edge");
  await expect(lab.locator("td")).toContainText("RIDE");
  await expect(action("coordinates")).toBeDisabled();
  await lab.locator("#warehouse").click();
  await results("12 rows · 14 nodes · 12 edges");
  await expect(map.locator(".room")).toHaveCount(3);
  await expect(map.locator(".road")).toHaveCount(0);
  await expect(lab.locator(".lab-credit")).toBeHidden();
  await lab.locator("#divisions").click();
  await results("6 rows · 7 nodes · 6 edges");
  await expect(action("coordinates")).toBeDisabled();
  await expect(map).toBeHidden();
  await query("MATCH p=(:Division)-[:PART_OF*2]->(:Division) RETURN p");
  await results("4 rows · 7 nodes · 6 edges");
  await expect(lab.locator(".lab-labels")).toContainText("Farpoint");

  await page.setViewportSize({ width: 360, height: 780 });
  for (const name of ["javascript-data", "javascript-routing", "javascript"]) {
    await page.goto(base + name + ".html");
    if (name === "javascript") await results("4 rows · 6 nodes");
    assert.ok(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth), name + " overflows");
  }
  assert.deepEqual(errors, []);
  console.log("Rendered JavaScript guide passed in Chrome with five databases, edited queries and NVL overlays.");
} finally {
  await browser?.close();
  site.httpServer.close();
}
