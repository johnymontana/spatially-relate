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

test("Time: a stored timetable becomes trips, then the space-time cube", async ({ page }) => {
  await page.goto("/?store=workspace");
  await expect(page.locator("#status")).toContainText("ready", { timeout: 60_000 });

  // Two trips over three stops, in the convention's time-expanded shape
  // (docs/conventions.md, "Transit"): StopTime -[:AT]-> Stop.
  const error = await page.evaluate(async () => {
    const app = (window as unknown as {
      __app: { query: (c: string) => Promise<{ envelope: { error: string | null } }> };
    }).__app;
    const statements = [
      "CREATE (:Stop {key: 's1', loc: point({longitude: -122.680, latitude: 45.520})}), " +
        "(:Stop {key: 's2', loc: point({longitude: -122.676, latitude: 45.521})}), " +
        "(:Stop {key: 's3', loc: point({longitude: -122.672, latitude: 45.523})})",
      "UNWIND [['t1', 28800], ['t2', 29700]] AS trip " +
        "UNWIND [['s1', 1, 0], ['s2', 2, 300], ['s3', 3, 720]] AS call " +
        "MATCH (s:Stop {key: call[0]}) " +
        "CREATE (:StopTime {key: trip[0] + '/' + toString(call[1]), tripKey: trip[0], " +
        "routeKey: 'r1', stopKey: call[0], seq: call[1], arrivesS: trip[1] + call[2], " +
        "departsS: trip[1] + call[2]})-[:AT]->(s)",
    ];
    for (const statement of statements) {
      const { envelope } = await app.query(statement);
      if (envelope.error) return envelope.error;
    }
    return null;
  });
  expect(error).toBeNull();

  await page.locator('[data-tab="time"]').click();
  await page.locator("#time-load").click();
  await expect(page.locator("#time-info")).toContainText("2 trips, 6 calls, 08:00 to 08:27", {
    timeout: 60_000,
  });
  expect(
    await page.evaluate(() =>
      (window as unknown as { __app: { tripCount: () => number } }).__app.tripCount(),
    ),
  ).toBe(2);

  // At 08:05 the first trip is between its second and third stops.
  await page.locator("#time-clock").fill(String(8 * 3600 + 5 * 60));
  await expect(page.locator("#time-now")).toHaveText("08:05");
  await expect(page.locator("#time-moving")).toContainText("1 vehicles moving");

  // The cube: both trips fall in the hour from 08:00, over the three stops.
  await page.locator("#time-clock").fill(String(8 * 3600));
  await page.locator("#time-cube").click();
  await expect(page.locator("#time-moving")).toContainText(
    "2 trips between 08:00 and 09:00, at 3 stops",
  );
});
