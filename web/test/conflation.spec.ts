/** The Same place, two names story, on the `conflation` pack: named
 * OpenStreetMap points against Overture places in two Portland
 * neighbourhoods. Every step is run and its numbers checked: the candidate
 * pairs, the name scores, the matching rule recomputed against what the
 * build stored, the address check, the conflicts and the review queue.
 *
 * The pack is generated (`examples/tools/build_data.sh conflation`), not
 * committed: without it the test skips. */

import { existsSync } from "node:fs";
import { test, expect } from "@playwright/test";

const PACK = new URL("../public/stores/conflation/manifest.json", import.meta.url).pathname;

type Row = Record<string, unknown>;

interface ConflationApp {
  currentStore: string | null;
  resultCount: number;
  morph: () => { nodes: number; edges: number };
  layers: () => Array<{
    id: string;
    visible: boolean;
    count: number;
    scale?: { kind: string; prop: string; values?: string[] } | null;
  }>;
  runTourStep: (id: string, step: number) => Promise<{ error: string | null; rows: Row[] } | null>;
}

test("the Same place, two names story: candidates, matches, conflicts, a review queue", { tag: "@generated" }, async ({
  page,
}) => {
  test.skip(!existsSync(PACK), "the conflation pack is not built (build_data.sh conflation)");
  test.setTimeout(240_000);

  await page.goto("/?tour=conflation&step=1");
  await page.waitForFunction(
    () => (window as unknown as { __app: ConflationApp }).__app?.currentStore === "conflation",
    null,
    { timeout: 90_000 },
  );
  const app = await page.evaluateHandle(() => (window as unknown as { __app: ConflationApp }).__app);
  await expect(page.locator("#status")).toContainText("step 1 of 7", { timeout: 60_000 });
  const layer = (id: string) => app.evaluate((a, id) => a.layers().find((l) => l.id === id), id);
  const step = async (n: number): Promise<Row[]> => {
    const ran = await app.evaluate((a, n) => a.runTourStep("conflation", n), n);
    expect(ran?.error ?? null).toBeNull();
    await page.waitForTimeout(2200);
    await page.screenshot({ path: `test-results/conflation-${n + 1}.png` });
    return ran!.rows;
  };

  // 1. The two sides, each its own layer; nothing relates them yet.
  const sides = await step(0);
  expect(sides[0]).toMatchObject({ osmPoints: 2115, named: 818, overturePlaces: 5117 });
  expect(await layer("n:OsmPoi")).toMatchObject({ visible: true, count: 2115 });
  expect(await layer("n:Place")).toMatchObject({ visible: true, count: 5117 });
  expect((await layer("r:SAME_AS"))?.visible).toBe(false);

  // 2. The candidate pairs, loaded when the step names them.
  const candidates = await step(1);
  expect(candidates[0]).toMatchObject({
    pointsWithCandidates: 815,
    candidates: 22696,
    perPoint: 27.8,
    most: 118,
  });
  const drawn = await layer("r:CANDIDATE");
  expect(drawn).toMatchObject({ visible: true, count: 22696 });
  expect(drawn?.scale ?? null).toBeNull();

  // 3. The name scores: most pairs share nothing, 367 share everything.
  const scores = await step(2);
  expect(scores.length).toBe(11);
  expect(scores[0]).toMatchObject({ nameSim: 0, pairs: 16028 });
  expect(scores[10]).toMatchObject({ nameSim: 1, pairs: 367 });
  expect(scores.reduce((n, r) => n + Number(r.pairs), 0)).toBe(22696);
  expect((await layer("r:CANDIDATE"))?.scale?.prop).toBe("nameSim");

  // 4. The rule, applied by the query, gives exactly the stored matches.
  const accepted = await step(3);
  expect(accepted).toEqual([
    expect.objectContaining({ rule: "leading words", accepted: 116, stored: 116 }),
    expect.objectContaining({ rule: "name", accepted: 420, stored: 420 }),
  ]);
  const same = await layer("r:SAME_AS");
  expect(same).toMatchObject({ visible: true, count: 536 });
  expect(same?.scale).toMatchObject({ kind: "categorical", prop: "rule" });
  expect((await layer("r:CANDIDATE"))?.visible).toBe(false);

  // 5. House numbers, which the matcher did not read; the 30 that differ
  // are drawn.
  const houses = await step(4);
  expect(houses[0]).toMatchObject({ accepted: 536, bothHaveOne: 507, agree: 477, differ: 30 });
  expect(await app.evaluate((a) => a.resultCount)).toBe(30);

  // 6. The conflicts, each with who took the place it wanted.
  const taken = await step(5);
  expect(taken.length).toBe(14);
  const supermarket = taken.find((r) => r.osmPoint === "Safeway" && r.kind === "supermarket" && r.wanted === "Safeway");
  expect(supermarket).toMatchObject({ wentToThe: "pharmacy", matchedInstead: null });
  const branch = taken.find((r) => r.osmPoint === "U.S. Bank" && r.kind === "bank" && r.wanted === "US Bank");
  expect(branch).toMatchObject({ wentToThe: "atm", matchedInstead: null });
  const review = await layer("r:REVIEW");
  expect(review).toMatchObject({ visible: true, count: 59 });
  expect(review?.scale).toMatchObject({ kind: "categorical", prop: "reason" });

  // 7. What is left, and the matches and the queue as a graph.
  const left = await step(6);
  expect(left).toEqual([
    { state: "matched", points: 536 },
    { state: "nothing close in name", points: 232 },
    { state: "for review", points: 50 },
  ]);
  await expect
    .poll(() => app.evaluate((a) => a.morph().edges), { timeout: 30_000 })
    .toBeGreaterThan(50);
  await page.waitForTimeout(3200);
  await page.screenshot({ path: "test-results/conflation-7-morph.png" });
});
