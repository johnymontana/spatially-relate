/** The Drawing districts story, on the `districts` pack: Multnomah
 * County's census tracts as a dual graph and two districting plans stored
 * on the tracts. Every step is run and its numbers checked: the plan that
 * passes, the plan in seven pieces, and the morph of what that plan keeps.
 *
 * The pack is generated (`examples/tools/build_data.sh districts`), not
 * committed: without it the test skips. */

import { existsSync } from "node:fs";
import { test, expect } from "@playwright/test";

const PACK = new URL("../public/stores/districts/manifest.json", import.meta.url).pathname;

type Row = Record<string, unknown>;

interface DistrictsApp {
  currentStore: string | null;
  resultCount: number;
  featureCount: number;
  morph: () => { nodes: number; edges: number };
  layers: () => Array<{
    id: string;
    visible: boolean;
    count: number;
    scale?: { kind: string; prop: string; values?: string[] } | null;
  }>;
  runTourStep: (id: string, step: number) => Promise<{ error: string | null; rows: Row[] } | null>;
}

test("the Drawing districts story: a dual graph, a plan that passes, a plan in pieces", { tag: "@generated" }, async ({
  page,
}) => {
  test.skip(!existsSync(PACK), "the districts pack is not built (build_data.sh districts)");
  test.setTimeout(180_000);

  await page.goto("/?tour=districts&step=1");
  await page.waitForFunction(
    () => (window as unknown as { __app: DistrictsApp }).__app?.currentStore === "districts",
    null,
    { timeout: 60_000 },
  );
  const app = await page.evaluateHandle(() => (window as unknown as { __app: DistrictsApp }).__app);
  await expect(page.locator("#status")).toContainText("step 1 of 7");
  const layer = (id: string) => app.evaluate((a, id) => a.layers().find((l) => l.id === id), id);
  const step = async (n: number): Promise<Row[]> => {
    const ran = await app.evaluate((a, n) => a.runTourStep("districts", n), n);
    expect(ran?.error ?? null).toBeNull();
    await page.waitForTimeout(1800);
    await page.screenshot({ path: `test-results/districts-${n + 1}.png` });
    return ran!.rows;
  };

  // 1. The tracts: the importer's area agrees with the Census Bureau's.
  const tracts = await step(0);
  expect(tracts[0]).toMatchObject({ tracts: 197, people: 815428, fewest: 55, most: 8087 });
  expect(Math.abs(Number(tracts[0].measuredM2) - Number(tracts[0].censusM2))).toBeLessThan(1000);
  expect(await layer("n:Tract")).toMatchObject({ visible: true, count: 197 });
  expect((await layer("n:Tract"))?.scale).toMatchObject({ kind: "numeric", prop: "population" });
  expect((await layer("r:TOUCHES"))?.visible).toBe(false);

  // 2. The dual graph, weighted by the boundary shared.
  const dual = await step(1);
  expect(dual[0]).toMatchObject({ pairs: 610, shareALine: 510, meetAtACorner: 100 });
  const touches = await layer("r:TOUCHES");
  expect(touches).toMatchObject({ visible: true, count: 610 });
  expect(touches?.scale?.prop).toBe("sharedBoundaryM");

  // 3. A plan is a property: four districts, balanced, coloured by it,
  // with the four seed tracts drawn.
  const grown = await step(2);
  expect(grown.map((r) => r.district)).toEqual(["D1", "D2", "D3", "D4"]);
  expect(grown.reduce((n, r) => n + Number(r.people), 0)).toBe(815428);
  for (const r of grown) expect(Math.abs(Number(r.percentOffEqual))).toBeLessThanOrEqual(0.6);
  const byPlan = (await layer("n:Tract"))?.scale;
  expect(byPlan).toMatchObject({ kind: "categorical", prop: "grown" });
  expect([...(byPlan?.values ?? [])].sort()).toEqual(["D1", "D2", "D3", "D4"]);
  expect(await app.evaluate((a) => a.resultCount)).toBe(4);

  // 4. Contiguity: every district of the grown plan is one piece.
  const pieces = await step(3);
  expect(pieces.map((r) => r.pieces)).toEqual([1, 1, 1, 1]);
  expect(pieces.reduce((n, r) => n + Number(r.tracts), 0)).toBe(197);
  expect(await layer("r:KEPT_GROWN")).toMatchObject({ visible: true, count: 442 });

  // 5. Compactness from stored measures.
  const compact = await step(4);
  expect(compact.map((r) => r.polsbyPopper)).toEqual([0.331, 0.531, 0.472, 0.247]);
  expect((await layer("r:KEPT_GROWN"))?.visible).toBe(false);

  // 6. The second plan balances and fails: seven pieces, six stranded
  // tracts drawn, one district a ribbon.
  const numbered = await step(5);
  expect(numbered.map((r) => r.pieces)).toEqual([1, 2, 1, 3]);
  expect(numbered.map((r) => r.people)).toEqual([205765, 204769, 204881, 200013]);
  expect(numbered[2].polsbyPopper).toBe(0.093);
  expect((await layer("n:Tract"))?.scale).toMatchObject({ kind: "categorical", prop: "numbered" });
  expect(await app.evaluate((a) => a.resultCount)).toBe(6);

  // 7. The pieces listed, and what the plan keeps relaxed into topology.
  const listed = await step(6);
  expect(listed.map((r) => [r.district, r.tracts])).toEqual([
    ["D1", 51],
    ["D2", 54],
    ["D2", 3],
    ["D3", 48],
    ["D4", 38],
    ["D4", 2],
    ["D4", 1],
  ]);
  expect(await layer("r:KEPT_NUMBERED")).toMatchObject({ visible: true, count: 394 });
  await expect
    .poll(() => app.evaluate((a) => a.morph().edges), { timeout: 30_000 })
    .toBe(394);
  // Every tract but the one with no kept border is in the graph.
  expect(await app.evaluate((a) => a.morph().nodes)).toBe(196);
  await page.waitForTimeout(3200);
  await page.screenshot({ path: "test-results/districts-7-morph.png" });
});
