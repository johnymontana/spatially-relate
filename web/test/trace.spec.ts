/** The "Where the trace really went" story, on its own pack: one recorded
 * drive through north Berkeley (an OpenStreetMap public GPS trace) through
 * `geo-import`, each fix snapped to the `osm-to-graph` street network by
 * `geo-route --mode snap`, and the drive rebuilt as routed legs. The pack
 * is not committed (`examples/tools/build_data.sh trace` builds it), so the
 * test skips where it is not there. Every step runs. */

import { existsSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { test, expect } from "@playwright/test";

const MANIFEST = fileURLToPath(new URL("../public/stores/trace/manifest.json", import.meta.url));

type Row = Record<string, unknown>;

interface App {
  currentStore: string | null;
  resultCount: number;
  layers: () => Array<{ id: string; visible: boolean; count: number; scale?: { prop: string } | null }>;
  runTourStep: (id: string, step: number) => Promise<{ error: string | null; rows: Row[] } | null>;
  build: { routed: { properties: Record<string, unknown> } | null };
}

test("Where the trace really went: fixes, their streets, the rebuilt path and where it is wrong", { tag: "@generated" }, async ({
  page,
}) => {
  test.skip(!existsSync(MANIFEST), "the trace pack is not built (build_data.sh trace)");
  await page.goto("/?tour=trace&step=1");
  await page.waitForFunction(
    () => (window as unknown as { __app: App }).__app?.currentStore === "trace",
    null,
    { timeout: 60_000 },
  );
  const app = await page.evaluateHandle(() => (window as unknown as { __app: App }).__app);
  await expect(page.locator("#status")).toContainText("step 1 of 7");
  const layer = (id: string) => app.evaluate((a, id) => a.layers().find((l) => l.id === id), id);
  const shot = async (name: string, wait = 1800) => {
    await page.waitForTimeout(wait);
    await page.screenshot({ path: `test-results/trace-${name}.png` });
  };

  // The recording: one track, 497 fixes.
  const drive = await app.evaluate((a) => a.runTourStep("trace", 0));
  expect(drive?.error ?? null).toBeNull();
  expect(drive!.rows[0]).toMatchObject({ track: "osm-trace-11114865", metres: 3516, fixes: 497 });
  expect(await layer("n:Track")).toMatchObject({ visible: true, count: 1 });
  expect(await layer("n:Fix")).toMatchObject({ visible: true, count: 497 });
  await shot("1-drive");

  // The streets osm-to-graph wrote.
  const streets = await app.evaluate((a) => a.runTourStep("trace", 1));
  expect(streets!.rows[0]).toMatchObject({ class: "residential", pieces: 588, km: 64 });
  expect(streets!.rows.reduce((n, r) => n + (r.pieces as number), 0)).toBe(1396);
  expect(streets!.rows.reduce((n, r) => n + (r.oneWay as number), 0)).toBe(254);
  expect(await layer("r:SEGMENT")).toMatchObject({ visible: true, count: 2789 });
  // The drive itself is drawn over them.
  expect(await app.evaluate((a) => a.resultCount)).toBe(1);
  await shot("2-streets");

  // The snap: every fix has its street, and how far it is.
  const snap = await app.evaluate((a) => a.runTourStep("trace", 2));
  expect(snap!.rows).toEqual([
    { fixes: 497, meanM: 2.7, maxM: 7, within3m: 295, fiveOrMore: 45 },
  ]);
  const leaders = await layer("r:NEAREST_NODE");
  expect(leaders).toMatchObject({ visible: true, count: 497 });
  expect(leaders?.scale?.prop).toBe("distanceM");
  await shot("3-snap");

  // The itinerary is a join on the snap; ten cross streets got one fix each.
  const names = await app.evaluate((a) => a.runTourStep("trace", 3));
  expect(names!.rows[0]).toEqual({ street: "Cedar Street", fixes: 108, firstFix: "00001", meanM: 4.3 });
  expect(names!.rows.filter((r) => r.fixes === 1).length).toBe(10);
  expect(await app.evaluate((a) => a.resultCount)).toBe(10);
  await shot("4-names");

  // The drive rebuilt as routed legs.
  const rebuilt = await app.evaluate((a) => a.runTourStep("trace", 4));
  expect(rebuilt!.rows).toEqual([
    { legs: 64, rebuiltM: 3708, recordedM: 3516, streetPieces: 70 },
  ]);
  expect(await app.evaluate((a) => a.resultCount)).toBe(64);
  await shot("5-rebuilt");

  // Where the snap picked the other carriageway: two legs go round.
  const wrong = await app.evaluate((a) => a.runTourStep("trace", 5));
  expect(wrong!.rows).toEqual([
    { leg: 21, roadM: 50, straightM: 26, junctions: 3 },
    { leg: 22, roadM: 122, straightM: 33, junctions: 7 },
  ]);
  expect(await app.evaluate((a) => a.resultCount)).toBe(2);
  await shot("6-not-map-matching", 2500);

  // A router between the two ends alone, and the rebuilt path's streets.
  const alone = await app.evaluate((a) => a.runTourStep("trace", 6));
  expect(alone?.error ?? null).toBeNull();
  expect(alone!.rows[0]).toEqual({ street: "Marin Avenue", metres: 984 });
  // A street the car was never on: the way round the block of the step before.
  expect(alone!.rows).toContainEqual({ street: "Henry Street", metres: 49 });
  await expect(page.locator("#route-info")).toContainText("2,071 m through 24 junctions");
  await expect(page.locator("#status")).toContainText("step 7 of 7");
  await shot("7-router-alone", 2500);
});
