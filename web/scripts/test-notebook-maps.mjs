// Run against the executed Pages build. Use --omit-decoder for the negative control.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { gzipSync } from "node:zlib";
import { chromium, expect } from "@playwright/test";
import { preview } from "vite";

let measuring;
const site = await preview({
  plugins: [{
    name: "notebook-transfer",
    configurePreviewServer(server) {
      server.middlewares.use((req, res, next) => {
        if (!measuring || !req.url.endsWith(measuring.path)) return next();
        res.writeHead(200, { "Content-Type": "text/html", "Content-Encoding": "gzip",
          "Content-Length": measuring.gzip.length });
        res.end(measuring.gzip);
      });
    },
  }],
  configFile: false, base: "/spatially-relate/", build: { outDir: "../examples/site/_site" },
  preview: { host: "127.0.0.1", port: 0 },
});
const base = site.resolvedUrls.local[0];
const fail = process.argv.includes("--omit-decoder");
const baseline = process.env.NOTEBOOK_BASELINE;
const browser = await chromium.launch({
  ...(process.env.CHROME_BIN ? { executablePath: process.env.CHROME_BIN } : { channel: "chrome" }),
  args: ["--enable-unsafe-swiftshader", "--disable-dev-shm-usage"],
});

async function check(name, scenes, which, before = false) {
  const page = await browser.newPage();
  const errors = [], requests = [];
  const path = "notebooks/" + name + ".html";
  const url = base + path;
  const bytes = readFileSync(before ? baseline + "/" + name + ".html" : "../examples/site/_site/" + path);
  const session = await page.context().newCDPSession(page);
  await session.send("Performance.enable");
  let peak = 0;
  const meter = setInterval(async () => {
    const data = await session.send("Performance.getMetrics").catch(() => null);
    const heap = data?.metrics.find(m => m.name === "JSHeapUsedSize");
    if (heap) peak = Math.max(peak, heap.value);
  }, 50);
  const bad = problem => errors.push(path + " → " + problem);
  page.on("pageerror", error => bad(error.message));
  page.on("response", response => {
    if (response.status() >= 400) bad(response.status() + " " + response.url());
  });
  page.on("requestfailed", request => {
    if (request.url().startsWith(base)) bad(request.url() + " " + request.failure()?.errorText);
  });
  await page.route("**/*", route => {
    const target = route.request().url();
    if (!target.startsWith(base)) {
      // The theme has an optional web font. Disable it for the offline test.
      if (!target.startsWith("https://fonts.googleapis.com/")) bad("external " + target);
      return route.abort();
    }

    if (target.includes("/notebooks/maps/")) requests.push(target);
    if (fail && target.endsWith("parquet_wasm_bg.wasm")) return route.fulfill({ status: 404 });
    return route.continue();
  });
  try {
    measuring = { path, gzip: gzipSync(bytes) };
    await page.goto(url);
    const result = page.locator(".cell-output").filter({hasText: /[0-9]/}).first();
    await expect(result).toBeAttached();
    const elapsed = await page.evaluate(() => performance.now());
    const [encoded, decoded] = await page.evaluate(() => {
      const navigation = performance.getEntriesByType("navigation")[0];
      return [navigation.encodedBodySize, navigation.decodedBodySize];
    });
    assert.equal(decoded, bytes.length);
    assert.equal(encoded, measuring.gzip.length);
    console.log(name, before ? "baseline" : "current", { html: bytes.length,
      gzip: encoded, resultMs: Math.round(elapsed), sampledHeapBytes: peak });
    if (before) return;
    assert.ok(bytes.length < 250000, path + " exceeded the initial HTML budget");
    assert.ok(!bytes.includes("widget-state+json"), path + " embeds a widget runtime");
    assert.deepEqual(requests.map(u => u.split("/").at(-1)), ["controls.js"]);
    const figure = page.locator("main img[alt]").first();
    await figure.scrollIntoViewIfNeeded();
    await expect.poll(() => figure.evaluate(img => img.naturalWidth)).toBeGreaterThan(100);
    await expect(page.locator("main table").first()).toBeVisible();
    const controls = page.locator(".notebook-map button");
    await expect(controls).toHaveCount(scenes);
    for (const i of [which, ...Array.from({length: scenes}, (_, n) => n).filter(n => n !== which)]) {
      const button = controls.nth(i);
      await button.click();
      const frame = page.frameLocator(".notebook-map iframe");
      const canvas = frame.locator("canvas").first();
      await expect.poll(async () => errors.length > 0 || await canvas.isVisible(),
        {timeout: 30000, message: path + " map " + (i + 1)}).toBe(true);
      if (fail) {
        await expect(page.locator(".notebook-map [role=status]").nth(i))
          .toContainText("Map unavailable", {timeout: 30000});
        await expect(figure).toBeVisible();
      }
      assert.deepEqual(errors, [], errors.join("\n"));
      await expect(page.locator(".notebook-map iframe")).toHaveCount(1);
      if (i === which) {
        await expect(page.locator(".notebook-map [role=status]").nth(i)).toContainText("Drag to pan");
        await canvas.scrollIntoViewIfNeeded();
        const box = await canvas.boundingBox();
        const x = box.x + box.width / 2, y = box.y + box.height / 2;
        const expected = name.startsWith("03") ? "demo/1/r" :
          (await page.locator(".cell-output").filter({ hasText: "Inspect the centre ·" }).first().innerText())
            .split("·")[1].trim();
        assert.ok(expected);
        // Check a real pick first. A canvas alone can still be empty.
        const pick = async () => {
          const here = await canvas.boundingBox();
          const cx = here.x + here.width / 2, cy = here.y + here.height / 2;
          await page.mouse.move(cx - 15, cy);
          await page.mouse.move(cx, cy);
          return frame.locator("body").innerText();
        };
        await expect.poll(pick, {timeout: 20000}).toContain(expected);
        console.log("Inspected", expected);
        const toggle = frame.getByRole("checkbox");
        await expect(toggle).toBeChecked();
        await page.mouse.move(x - 50, y + box.height / 2 + 12);
        await expect(frame.locator(".lonboard-tooltip")).toBeHidden();
        const visible = await canvas.screenshot();
        await toggle.press("Space");
        await expect(toggle).not.toBeChecked();
        await expect.poll(async () => (await canvas.screenshot()).equals(visible),
          {timeout: 15000}).toBe(false);
        await expect.poll(pick, {timeout: 15000}).not.toContain(expected);
        await toggle.check();
        await expect.poll(pick, {timeout: 20000}).toContain(expected);
        await page.mouse.move(x - 50, y + box.height / 2 + 12);
        await expect(frame.locator(".lonboard-tooltip")).toBeHidden();
        const drag = async (x1, y1, x2, y2) => {
          await page.mouse.move(x1, y1);
          await page.mouse.down();
          await page.mouse.move(x2, y2, { steps: 8 });
          await page.mouse.up();
        };
        const beforePan = await canvas.screenshot();
        await drag(x, y, x + 80, y - 40);
        await page.mouse.move(x - 50, y + box.height / 2 + 12);
        await expect.poll(async () => (await canvas.screenshot()).equals(beforePan),
          {timeout: 15000}).toBe(false);
      }
      await button.click();
      await expect(page.locator(".notebook-map iframe")).toHaveCount(0);
    }
    assert.deepEqual(errors, []);
    console.log(name, "including interactions, sampled heap bytes", peak);
  } finally {
    clearInterval(meter);
    await page.close();
  }
}

try {
  for (const [name, scenes, which] of [["03-lonboard-deckgl-maps", 3, 1], ["14-arrow-all-the-way", 2, 1]]) {
    if (baseline) await check(name, scenes, which, true);
    await check(name, scenes, which);
  }
} finally {
  await browser.close();
  site.httpServer.close();
}
