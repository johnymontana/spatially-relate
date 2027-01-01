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
  const page = await browser.newPage({reducedMotion: "reduce"});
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

  const picker = lab.getByRole("combobox", {name:"Inspect a node"});
  await picker.focus();
  await picker.press("ArrowDown");
  await expect(lab.locator(".lab-inspector")).toContainText("Pioneer Tower");
  await picker.press("Tab");
  await expect(picker).not.toBeFocused();
  await expect(lab.locator(".lab-storage")).toContainText("in memory");
  await expect(lab.locator(".lab-storage")).toContainText("first 100 rows");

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
  await query("UNWIND range(1, 125) AS i RETURN i");
  await results("First 100 of 125 rows");
  await expect(lab.locator("tbody tr")).toHaveCount(100);
  await expect(lab.locator("tbody tr").last()).toHaveText("100");
  const params = lab.locator("#lab-params");
  await params.fill("[]");
  await query("RETURN $limit AS bound");
  await expect(status).toContainText("JSON object");
  await params.fill('{"limit":17}');
  await query("RETURN $limit AS bound");
  await results("1 row · 0 nodes");
  await expect(lab.locator("td")).toHaveText("17");
  await params.fill("{}");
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

  await lab.locator("#counts").click();
  await results("3 rows · 3 nodes · 3 edges");
  const counts = await (await page.request.get(base + "fixtures/counts.json")).json();
  for (const test of counts.tests) {
    await query(test.query);
    await expect(lab.locator("th")).toHaveText(Object.keys(test.rows[0]));
    await expect(lab.locator("td")).toHaveText(test.rows.flatMap(row =>
      Object.values(row).map(value => value == null ? "—" : String(value))));
  }

  // Run the same experiments as notebooks 21–23 from the real Pages subpath.
  // Isolate the fieldwork binary budget from the independent live map
  // worker and external tile requests. landing.spec.ts covers the iframe.
  await page.route("**/app/demo.html", route => route.fulfill({contentType:"text/html", body:""}));
  binaries.clear();
  await page.goto(base + "index.html");
  await expect(page.locator('iframe[src="app/demo.html"]')).toHaveCount(1);
  await expect(page.locator(".home-wrap .intro h1")).toHaveText("Turn maps into graphs.");
  const field = page.locator("#fieldwork");
  const outcome = text => expect(field.locator(".fw-result")).toHaveText(text, { timeout: 30000 });
  const choose = async name => {
    const button = field.getByRole("button", { name, exact: true });
    await button.click();
    await expect(button).toHaveAttribute("aria-pressed", "true");
  };
  await outcome("First visible at 36 m");
  assert.equal(binaries.size, 1, "Only the raster binary loads on the initial overview");
  await expect(field.locator(".fw-insight")).toHaveText(/last blocked view is at 34 m.*5 positions uncertain/);
  await expect(field.locator('svg rect[fill="#ffd779"]')).toHaveCount(5);
  await expect(field.locator("svg")).toHaveAccessibleName(/Synthetic crossing.*36 m/);
  await expect(field.locator("svg text.station").filter({hasText:"?"})).toHaveCount(5);
  await expect(field.locator(".fw-caption")).toContainText("× blocked");
  await page.route("**/samples/routing/valley.csv", route => route.fulfill({
    body: "id,x,y,grade,deckM,waterM\nV1,30,0,0,10,5.2\n",
  }), { times: 1 });
  await field.getByRole("button", { name: "Prepare visit CSV" }).click();
  const retry = field.getByRole("button", { name: "Retry visit CSV" });
  await expect(retry).toHaveAttribute("title", "Uncertain deck position", { timeout: 30000 });
  await retry.click();
  const download = field.getByRole("link", { name: "Download visit CSV" });
  await expect(download).toHaveAttribute("download", "valley-V1.csv", { timeout: 30000 });
  const csv = decodeURIComponent((await download.getAttribute("href")).split(",")[1]);
  assert.deepEqual(csv.trim().split(/\r?\n/), [
    "key,geom,datum,deckM,direction,edgeFraction,endM,first,frame,grade,occurrence,part,second,segment,startM,topology,vertical,waterM",
    "V1,POINT(30 0),local-benchmark,10,east,0.25,30,creek,valley,1,0,0,road,deck/0/f,30,unknown,secondAbove,5.2",
  ]);
  await choose("Roadside buildings");
  await expect(download).toHaveCount(0);
  await outcome("2 buildings · 4 links");
  await expect(field.locator("svg")).toContainText("78 m");
  await choose("Points");
  await outcome("1 building · 2 links");
  await expect(field.locator("svg")).toContainText("189 m");
  await choose("Route rehearsal");
  await outcome("2 routes to b");
  const insight = field.locator(".fw-insight");
  const original = await insight.innerText();
  assert.match(original, /long, shared.*2000 m round trip/);
  await expect(field.locator(".fw-caption")).toHaveText(/Lab-1 · Building import \S+ · Footprint join \S+/);
  await choose("Close a–b");
  await outcome("+600 m outbound");
  await expect(field.getByRole("status")).toHaveText(/\+600 m outbound.*no driving route back/);
  await expect(field.locator(".fw-insight")).toContainText("no driving route back");
  await expect(insight).toHaveText(/long, shared.*1600 m.*C-01.*leg 1.*Zero round trips/);
  await choose("Reset · open");
  await outcome("2 routes to b");
  await expect(insight).toHaveText(original);
  await choose("GPS track");
  await outcome("150 m matched");
  await choose("Line of sight");
  await outcome("First visible at 36 m");
  const remove = field.getByRole("button", {name:"Screen removed"});
  await remove.press("Enter");
  await outcome("First visible at 0 m");
  await expect(field.getByRole("status")).toHaveText(/First visible at 0 m.*5 positions uncertain/);
  await expect(field.locator(".fw-insight")).toContainText("5 positions uncertain");
  await field.getByRole("link", { name: "Notebook 23" }).click();
  await expect(page.locator("h1")).toContainText("Reading a crossing");
  await page.getByRole("link", { name: "Try the interactive example" }).click();
  await outcome("First visible at 36 m");

  // A missing fixture should leave a retry path, without reloading the site.
  await page.route("**/samples/roadside/sections.geojson", route => route.fulfill({ status: 404 }), { times: 1 });
  await choose("Roadside buildings");
  await expect(field.locator(".fw-insight")).toContainText("HTTP 404", { timeout: 30000 });
  await field.getByRole("button", { name: "Try again" }).click();
  await outcome("2 buildings · 4 links");
  await page.goto(base + "javascript-fieldwork.html");
  const samples = await page.locator("main a[download]").evaluateAll(links =>
    Promise.all(links.map(async a => {
      const response = await fetch(a.href);
      return response.ok && !response.headers.get("Content-Type")?.includes("text/html")
        && (await response.arrayBuffer()).byteLength > 0;
    })));
  assert.deepEqual(samples, [true, true, true, true, true]);

  await page.setViewportSize({ width: 360, height: 780 });
  await page.goto(base + "gallery.html");
  const latest = page.locator(".nb-card").nth(20);
  await expect(page.locator(".nb-card")).toHaveCount(23);
  const topics = page.getByLabel("Show topic");
  await topics.selectOption("Field");
  await expect(page.locator(".nb-card:visible")).toHaveCount(5);
  await expect(page.getByRole("status").filter({hasText: "5 notebooks"})).toBeVisible();
  await topics.selectOption("");
  await expect(page.locator(".nb-card:visible")).toHaveCount(23);
  const thumbnails = page.locator(".nb-card img").last();
  await thumbnails.scrollIntoViewIfNeeded();
  await expect.poll(() => thumbnails.evaluate(img => img.naturalWidth)).toBe(480);
  await latest.getByRole("link", { name: "Roadside buildings" }).click();
  await expect(page.locator("h1")).toContainText("Roadside buildings");
  for (const name of ["index", "gallery", "notebooks/21-roadside-buildings", "notebooks/22-route-rehearsal",
    "notebooks/23-reading-a-crossing", "javascript-fieldwork", "javascript-data", "javascript-routing", "javascript-setup", "javascript-stores",
    "javascript-ontology", "javascript-visualization", "javascript-api", "javascript"]) {
    await page.goto(base + name + ".html");
    if (name === "javascript") await results("4 rows · 6 nodes");
    if (name === "index") {
      await outcome("First visible at 36 m");
      await choose("Roadside buildings");
      await outcome("2 buildings · 4 links");
      await choose("Route rehearsal");
      await outcome("2 routes to b");
    }
    assert.ok(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth), name + " overflows");
  }
  assert.deepEqual(errors, []);

  // A missing image used to remove itself from the card, hiding a Pages 404.
  const stories = await browser.newPage();
  const cover = base + "app/gallery/h3-fusion.jpg";
  const failures = [];
  stories.on("response", response => {
    if (response.url() === cover && !response.ok()) failures.push(response.status());
  });
  await stories.goto(base + "app/?store=fixtures");
  const image = stories.locator('[data-tour="h3-fusion"] .tour-thumb');
  await expect(image, "Missing " + cover + " on " + stories.url()).toBeAttached({ timeout: 30000 });
  await image.scrollIntoViewIfNeeded();
  await expect.poll(() => image.evaluate(img => [img.currentSrc, img.naturalWidth, img.naturalHeight]))
    .toEqual([cover, 480, 300]);
  assert.deepEqual(failures, [], stories.url() + " → " + cover);
  await stories.close();
  console.log("Rendered JavaScript guide passed in Chrome with six databases, NVL overlays and three fieldwork experiments.");
} finally {
  await browser?.close();
  site.httpServer.close();
}
