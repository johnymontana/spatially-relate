/** The "One way out" story, on its own pack: the streets of Paradise,
 * California through `osm-to-graph`, CAL FIRE's hazard zones joined to the
 * junctions, and the pockets one closed street cuts off. The pack is not
 * committed (`examples/tools/build_data.sh one-way-out` builds it), so the
 * test skips where it is not there. Every step runs; the last closes the
 * largest pocket's gate in the router held in memory, which must cut off
 * exactly the junctions the build stored for that pocket. */

import { existsSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { test, expect } from "@playwright/test";

const MANIFEST = fileURLToPath(
  new URL("../public/stores/one-way-out/manifest.json", import.meta.url),
);

type Row = Record<string, unknown>;

interface App {
  currentStore: string | null;
  resultCount: number;
  tours: Array<{ id: string; steps: unknown[] }>;
  layers: () => Array<{ id: string; visible: boolean; count: number; scale?: { prop: string } | null }>;
  runTourStep: (id: string, step: number) => Promise<{ error: string | null; rows: Row[] } | null>;
  build: { closures: { cutOff: number; closed: unknown[] } | null; routed: unknown };
  client: { rows: (cypher: string) => Promise<Row[]> };
}

test("One way out: a town as a graph, the hazard zones, the pockets, and one street closed", { tag: "@generated" }, async ({
  page,
}) => {
  test.skip(!existsSync(MANIFEST), "the one-way-out pack is not built (build_data.sh one-way-out)");
  await page.goto("/?tour=one-way-out&step=1");
  await page.waitForFunction(
    () => (window as unknown as { __app: App }).__app?.currentStore === "one-way-out",
    null,
    { timeout: 60_000 },
  );
  const app = await page.evaluateHandle(() => (window as unknown as { __app: App }).__app);
  await expect(page.locator("#status")).toContainText("step 1 of 7");
  await expect(page.locator("#tour-summary")).toContainText("Never use this for evacuation");
  await expect(page.locator("#tour-steps")).toContainText("1,668");
  await expect(page.locator("#tour-steps")).toContainText("1,673");
  const layer = (id: string) => app.evaluate((a, id) => a.layers().find((l) => l.id === id), id);
  const shot = async (name: string, wait = 1800) => {
    await page.waitForTimeout(wait);
    await page.screenshot({ path: `test-results/one-way-out-${name}.png` });
  };

  // The network: one relationship per direction of 4,087 pieces of street.
  const network = await app.evaluate((a) => a.runTourStep("one-way-out", 0));
  expect(network?.error ?? null).toBeNull();
  expect(network!.rows[0]).toMatchObject({ class: "residential", pieces: 2446, km: 382 });
  expect(network!.rows.reduce((n, r) => n + (r.pieces as number), 0)).toBe(4087);
  const streets = await layer("r:SEGMENT");
  expect(streets).toMatchObject({ visible: true, count: 8174 });
  expect(streets?.scale?.prop).toBe("class");
  await shot("1-network");

  // The hazard zones, and the junctions geo-enrich put in each.
  const zones = await app.evaluate((a) => a.runTourStep("one-way-out", 1));
  expect(zones!.rows).toEqual([
    { zone: "Very High", responsibility: "LRA", junctions: 2720 },
    { zone: "Very High", responsibility: "SRA", junctions: 664 },
    { zone: "High", responsibility: "SRA", junctions: 73 },
    { zone: null, responsibility: null, junctions: 60 },
  ]);
  expect(await layer("n:HazardZone")).toMatchObject({ visible: true, count: 20 });
  await shot("2-zones");

  // Dead ends are a degree: the junctions with one neighbour are drawn.
  const degrees = await app.evaluate((a) => a.runTourStep("one-way-out", 2));
  expect(degrees!.rows[0]).toEqual({ neighbours: 1, junctions: 1130 });
  expect(degrees!.rows.reduce((n, r) => n + (r.junctions as number), 0)).toBe(3258);
  expect(await app.evaluate((a) => a.resultCount)).toBe(1130);
  await shot("3-dead-ends");

  // The pockets, largest first, coloured by how many junctions they hold.
  const pockets = await app.evaluate((a) => a.runTourStep("one-way-out", 3));
  expect(pockets!.rows[0]).toEqual({
    gateStreet: "Sawmill Road",
    junctions: 42,
    streetM: 4088,
    farthestM: 1135,
  });
  expect(await app.evaluate((a) => a.resultCount)).toBe(864);
  await shot("4-pockets");

  // In the hazard zone with one way out: one query over both joins.
  const trapped = await app.evaluate((a) => a.runTourStep("one-way-out", 4));
  expect(trapped!.rows[0]).toEqual({
    zone: "Very High",
    responsibility: "LRA",
    junctions: 2720,
    oneWayOut: 1306,
    pockets: 718,
  });
  expect(trapped!.rows[1]).toMatchObject({ responsibility: "SRA", junctions: 664, oneWayOut: 283 });
  expect(await app.evaluate((a) => a.resultCount)).toBe(354);
  await shot("5-in-the-zone");

  // The way out of the largest pocket: one street leaves it.
  const out = await app.evaluate((a) => a.runTourStep("one-way-out", 5));
  expect(out!.rows).toEqual([
    { gateStreet: "Sawmill Road", junctions: 42, streetsOut: 1, farthestM: 1135 },
  ]);
  await expect(page.locator("#route-info")).toContainText("7,710 m through 77 junctions");
  // The pocket itself is drawn: one feature, its streets.
  expect(await app.evaluate((a) => a.resultCount)).toBe(1);
  expect(await app.evaluate((a) => a.build.closures?.closed.length ?? 0)).toBe(0);
  await shot("6-way-out", 2500);

  // Close that street in memory: the router cuts off exactly the junctions
  // the build's bridge search stored for the pocket, and writes nothing.
  const closed = await app.evaluate((a) => a.runTourStep("one-way-out", 6));
  expect(closed?.error ?? null).toBeNull();
  // Its streets by name, each piece once: 4,087 m, the pocket's own total.
  expect(closed!.rows[1]).toEqual({ street: "Sawmill Road", metres: 938 });
  expect(closed!.rows.reduce((n, r) => n + (r.metres as number), 0)).toBe(4087);
  await expect(page.locator("#closure-info")).toContainText(
    "1 street closed. 42 junctions are cut off from the network",
  );
  expect(await app.evaluate((a) => a.build.closures?.cutOff)).toBe(42);
  // The route's start is cut off, so it snaps to the nearest open street.
  await expect(page.locator("#route-info")).toContainText("8,200 m through 83 junctions");
  const stored = await app.evaluate((a) =>
    a.client.rows("MATCH (:Junction)-[s:SEGMENT]->(:Junction) RETURN count(s) AS n"),
  );
  expect(stored[0].n).toBe(8174);
  await expect(page.locator("#status")).toContainText("step 7 of 7");
  await shot("7-closed", 2500);
});
