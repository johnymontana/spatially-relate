/** The Borders story (`npm run test:smoke`), on the committed borders
 * pack: Natural Earth's countries and the `TOUCHES` relationships
 * between them. A world-scale store on a globe, a path query drawn, and
 * the map relaxing into the border graph. */

import { test, expect } from "@playwright/test";

interface BordersApp {
  currentStore: string | null;
  globe: boolean;
  resultCount: number;
  featureCount: number;
  morph: () => { nodes: number; edges: number };
  layers: () => Array<{ id: string; visible: boolean; count: number; scale?: { prop: string } | null }>;
  runTourStep: (
    id: string,
    step: number,
  ) => Promise<{ error: string | null; rows: Array<Record<string, unknown>> } | null>;
}

test("the Borders story: a globe, borders as a graph, a chain of borders, the morph", async ({
  page,
}) => {
  await page.goto("/?tour=borders&step=1");
  await page.waitForFunction(
    () => (window as unknown as { __app: BordersApp }).__app?.currentStore === "borders",
    null,
    { timeout: 30_000 },
  );
  const app = await page.evaluateHandle(() => (window as unknown as { __app: BordersApp }).__app);
  await expect(page.locator("#status")).toContainText("step 1 of 6");
  // The whole world is one layer, on a globe.
  expect(await app.evaluate((a) => a.globe)).toBe(true);
  expect(await app.evaluate((a) => a.featureCount)).toBe(177);

  // Borders as relationships, weighted by the length shared.
  const longest = await app.evaluate((a) => a.runTourStep("borders", 1));
  expect(longest?.error ?? null).toBeNull();
  expect(longest!.rows[0]).toMatchObject({ country: "Canada", neighbour: "United States of America" });
  const touches = await app.evaluate((a) => a.layers().find((l) => l.id === "r:TOUCHES"));
  expect(touches).toMatchObject({ visible: true, count: 314 });
  expect(touches?.scale?.prop).toBe("sharedBoundaryM");

  // The shortest chain of borders is a path query; its countries are drawn.
  const chain = await app.evaluate((a) => a.runTourStep("borders", 3));
  expect(chain, await page.locator("#status").innerText()).not.toBeNull();
  expect(chain!.error).toBeNull();
  expect(chain!.rows[0].borders).toBe(6);
  expect(chain!.rows[0].chain).toEqual([
    "Portugal",
    "Spain",
    "France",
    "Germany",
    "Poland",
    "Russia",
    "China",
  ]);
  expect(await app.evaluate((a) => a.resultCount)).toBe(7);
  await page.waitForTimeout(1500);
  await page.screenshot({ path: "test-results/borders-chain.png" });

  // The polar outline is present on the globe but was outside the join.
  const alone = await app.evaluate((a) => a.runTourStep("borders", 4));
  expect(alone!.rows.length).toBe(20);
  expect(alone!.rows.map(row => row.country)).not.toContain("Antarctica");

  // Flat again, and the border graph laid out by its connections.
  const crossings = await app.evaluate((a) => a.runTourStep("borders", 5));
  expect(crossings?.error ?? null).toBeNull();
  expect(await app.evaluate((a) => a.globe)).toBe(false);
  await expect
    .poll(() => app.evaluate((a) => a.morph().edges), { timeout: 30_000 })
    .toBeGreaterThan(100);
  await page.waitForTimeout(3200);
  await page.screenshot({ path: "test-results/borders-morph.png" });
});
