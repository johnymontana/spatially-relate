// Exercise the published path, native search and keyboard navigation on narrow screens.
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
  const page = await browser.newPage({ viewport: { width: 375, height: 760 } });
  const errors = [];
  page.on("pageerror", err => errors.push(err.message));
  await page.goto(base + "reference/geo-route.html");
  const toggle = page.locator(".navbar-toggler");
  await toggle.press("Enter");
  const tasks = page.locator("#nav-menu-how-to-guides");
  await tasks.press("Enter");
  await page.keyboard.press("ArrowDown");
  await expect(page.locator(".dropdown-item:focus")).toHaveText("Find a task");
  await page.keyboard.press("Enter");
  await page.waitForURL(base + "tasks.html");
  const map = page.locator(".mobile-map");
  await expect(map).toBeVisible();
  assert.equal(new URL(await map.getAttribute("href"), page.url()).pathname.replace("index.html", ""),
    "/spatially-relate/app/");
  const terms = ["point in polygon", "snap GPS", "walk time", "changed buildings", "local processing"];
  const field = page.locator("#task-find");
  for (const term of terms) {
    await field.fill(term);
    const match = page.locator("#task-catalog > section:visible").first();
    await expect(match.locator("h2")).toHaveText(new RegExp(term, "i"));
    await expect(match.locator("pre").first()).toContainText(/relate run|python examples/);
    await expect(match).toContainText("Limit");
  }
  await field.fill("xyznomatch");
  await expect(page.locator("#task-count")).toContainText("No task");
  await field.fill("");
  await expect(page.locator("#task-catalog > section:visible")).toHaveCount(5);
  assert.ok(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth));
  await page.setViewportSize({width: 1280, height: 900});
  for (const term of terms) {
    await page.locator("#quarto-search button").first().click();
    const box = page.locator(".aa-Input:visible").first();
    await box.fill(term);
    const slug = term.toLowerCase().replaceAll(" ", "-");
    const matches = page.locator(".search-result-link");
    await expect.poll(async () => (await matches.evaluateAll(links => links.slice(0, 5).map(l => l.href)))
      .some(href => href.includes("tasks.html") && href.endsWith("#" + slug)),
      {message: term}).toBe(true);
    await page.keyboard.press("Escape");
  }
  await page.goto(base + "reference/index.html");
  const guides = page.locator("main table tbody tr");
  await expect(guides).toHaveCount(11);
  for (let i = 0; i < 11; i++) {
    const links = await guides.nth(i).locator("a").evaluateAll(nodes => nodes.map(n => n.href));
    assert.equal(links.length, 2);
    for (const url of links) {
      assert.ok(url.startsWith(base), url);
      const response = await page.request.get(url);
      assert.equal(response.status(), 200, url);
    }
  }
  assert.deepEqual(errors, []);
  console.log("Verified five task searches, keyboard navigation, mobile layout and eleven command guides.");
} finally {
  await browser?.close();
  await new Promise(resolve => site.httpServer.close(resolve));
}
