/** The stories checks (`npm run test:smoke`): the curated stores and tours. Every
 * assertion goes through the page's debug handle `window.__app` (see
 * src/main.ts) or the DOM the user sees; each test gets a fresh browser
 * context, hence a fresh OPFS origin. */

import { test, expect, type Page } from "@playwright/test";

interface SmokeApp {
  stores: string[];
  tours: Array<{ id: string; store: string; steps: Array<{ query: string }> }>;
  currentStore: string | null;
  featureCount: number;
  query: (
    cypher: string,
  ) => Promise<{ envelope: { error: string | null; rows: Array<Record<string, unknown>> } }>;
}

declare global {
  interface Window {
    __app: SmokeApp;
  }
}

/** Open the app and wait until the auto-selected fixtures store is loaded
 * (replayed from the committed script, or restored from OPFS). */
async function loadApp(page: Page): Promise<void> {
  await page.goto("/?store=fixtures");
  await page.waitForFunction(() => window.__app?.currentStore === "fixtures", null, {
    timeout: 30_000,
  });
}

test("the fixture replay script loads into relate-wasm", async ({ page }) => {
  await loadApp(page);
  // A fresh context has an empty OPFS, so the store was replayed, not restored.
  await expect(page.locator("#status")).toContainText(/replayed \d+ statements/);
  expect(await page.evaluate(() => window.__app.featureCount)).toBeGreaterThan(0);
});

test("the dataset switcher lists the registry stores", async ({ page }) => {
  await loadApp(page);
  const registered = await page.evaluate(() => window.__app.stores);
  expect(registered.length).toBeGreaterThan(0);
  const options = await page
    .locator("#store-select option")
    .evaluateAll((opts) =>
      opts.map((o) => ({ value: (o as HTMLOptionElement).value, text: o.textContent })),
    );
  expect(options.map((o) => o.value)).toEqual(registered);
  for (const o of options) expect(o.text?.trim().length).toBeGreaterThan(0);
});

test("one query per committed tour runs without error", async ({ page }) => {
  await loadApp(page);
  const tours = await page.evaluate(() =>
    window.__app.tours.map((t) => ({ id: t.id, query: t.steps[0].query })),
  );
  const committed = [
    "pdx-walkshed",
    "pdx-transit",
    "h3-fusion",
    "pdx-containment",
    "pdx-parcels",
    "pdx-cross-domain",
  ];
  expect(tours.map((t) => t.id)).toEqual(expect.arrayContaining(committed));
  // Every tour's first step query runs against the loaded store; the
  // committed fixtures store covers every relate-Cypher shape the tours use
  // (test:tours validates all of them against it).
  for (const tour of tours.filter((t) => committed.includes(t.id))) {
    const error = await page.evaluate(
      (query) => window.__app.query(query).then((r) => r.envelope.error),
      tour.query,
    );
    expect(error, `${tour.id}: ${tour.query}`).toBeNull();
  }
});

test("the console runs a count query", async ({ page }) => {
  await loadApp(page);
  await page.locator("#console-input").fill("MATCH (n) RETURN count(n) AS nodes");
  await page.locator("#console-run").click();
  await expect(page.locator("#console-stats")).toContainText("1 row");
  await expect(page.locator("#console-results .error")).toHaveCount(0);
  const nodes = await page.locator("#console-results td").first().textContent();
  expect(Number(nodes)).toBeGreaterThan(0);
});

test("the store persists across reload (OPFS)", async ({ page }) => {
  await loadApp(page);
  await expect(page.locator("#status")).toContainText(/replayed/);
  await page.reload();
  await page.waitForFunction(() => window.__app?.currentStore === "fixtures", null, {
    timeout: 30_000,
  });
  // The second open found the persisted OPFS store: no replay needed.
  await expect(page.locator("#status")).toContainText("persisted store");
  const error = await page.evaluate(() =>
    window.__app.query("MATCH (n) RETURN count(n) AS nodes").then((r) => r.envelope.error),
  );
  expect(error).toBeNull();
});
