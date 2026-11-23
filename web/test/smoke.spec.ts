// Smoke check: drop an import onto the map (via the file input that
// shares the drop handler), see the run summary, then reload and assert
// the OPFS-backed store still holds the nodes — and that the map layer
// picked them up again.
//
// Run with `npm run test:smoke` (see README.md).

import { test, expect } from "@playwright/test";
import { dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const fixture = resolve(
  dirname(fileURLToPath(import.meta.url)),
  "../../fixtures/downtown-buildings.geojson",
);

const COUNT_FEATURES = "MATCH (n:Feature) RETURN count(n) AS c";

async function featureCount(page: import("@playwright/test").Page) {
  return page.evaluate(
    () => (window as unknown as { __app?: { featureCount?: number } }).__app?.featureCount ?? -1,
  );
}

test("import through the bridge persists across reload", async ({ page }) => {
  await page.goto("/?store=workspace");
  await expect(page.locator("#status")).toContainText("ready", {
    timeout: 60_000,
  });

  // The import: the run summary appears and the map layer has the features.
  await page.locator("#file-input").setInputFiles(fixture);
  await expect(page.locator("#summary")).toContainText('"complete"', {
    timeout: 120_000,
  });
  await expect.poll(() => featureCount(page), { timeout: 30_000 }).toBe(4);

  // The console reads them back.
  await page.locator("#console-input").fill(COUNT_FEATURES);
  await page.locator("#console-run").click();
  await expect(page.locator("#console-results")).toContainText("4");

  // A reload keeps the imported nodes (the store is opfs://-backed).
  await page.reload();
  await expect(page.locator("#status")).toContainText("ready", {
    timeout: 60_000,
  });
  await expect.poll(() => featureCount(page), { timeout: 30_000 }).toBe(4);
  await page.locator("#console-input").fill(COUNT_FEATURES);
  await page.locator("#console-run").click();
  await expect(page.locator("#console-results")).toContainText("4");
});
