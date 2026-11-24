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

test("Time: reach by transit depends on when you leave, and a journey is its legs", async ({
  page,
}) => {
  await page.goto("/?store=workspace");
  await expect(page.locator("#status")).toContainText("ready", { timeout: 60_000 });
  // Two trips of one route over three stops (08:00 and 08:15), and a
  // fourth stop two minutes' walk from the third.
  const error = await page.evaluate(async () => {
    const app = (window as unknown as {
      __app: { query: (c: string) => Promise<{ envelope: { error: string | null } }> };
    }).__app;
    for (const statement of [
      "MATCH (n) DETACH DELETE n",
      "CREATE (:Stop {key: 's1', name: 'First', loc: point({longitude: -122.680, latitude: 45.520})}), " +
        "(:Stop {key: 's2', name: 'Second', loc: point({longitude: -122.676, latitude: 45.521})}), " +
        "(s3:Stop {key: 's3', name: 'Third', loc: point({longitude: -122.672, latitude: 45.523})}), " +
        "(s4:Stop {key: 's4', name: 'Fourth', loc: point({longitude: -122.671, latitude: 45.524})}), " +
        "(s3)-[:TRANSFER {minTransferS: 120, distanceM: 130.0, source: 'proximity'}]->(s4)",
      "UNWIND [['t1', 28800], ['t2', 29700]] AS trip " +
        "UNWIND [['s1', 1, 0], ['s2', 2, 300], ['s3', 3, 720]] AS call " +
        "MATCH (s:Stop {key: call[0]}) " +
        "CREATE (:StopTime {key: trip[0] + '/' + toString(call[1]), tripKey: trip[0], " +
        "routeKey: 'r1', stopKey: call[0], seq: call[1], arrivesS: trip[1] + call[2], " +
        "departsS: trip[1] + call[2]})-[:AT]->(s)",
    ]) {
      const { envelope } = await app.query(statement);
      if (envelope.error) return envelope.error;
    }
    return null;
  });
  expect(error).toBeNull();
  await page.locator('[data-tab="time"]').click();
  await page.locator("#time-load").click();
  await expect(page.locator("#time-info")).toContainText("2 trips", { timeout: 60_000 });

  interface TimeApp {
    time: {
      reachFrom: (stop: string) => void;
      journeyTo: (stop: string) => void;
      reach: { stops: Array<[string, number]>; legs: Array<Record<string, unknown>> | null };
    };
  }
  const time = () => page.evaluate(() => (window as unknown as { __app: TimeApp }).__app.time.reach);
  await page.locator("#transit-budget").selectOption("15");

  // Leaving the first stop at 08:00: the 08:00 trip takes you to the
  // second (08:05) and the third (08:12), and a walk to the fourth (08:14).
  await page.locator("#time-clock").fill("28800");
  await page.evaluate(() => (window as unknown as { __app: TimeApp }).__app.time.reachFrom("s1"));
  expect(new Map((await time()).stops)).toEqual(
    new Map([
      ["s1", 28800],
      ["s2", 29100],
      ["s3", 29520],
      ["s4", 29640],
    ]),
  );
  await expect(page.locator("#transit-info")).toContainText("From First at 08:00: 3 stops within 15 min");
  await expect(page.locator("#transit-day button")).toHaveCount(1);
  await expect(page.locator("#transit-day button")).toHaveAttribute("data-stops", "3");
  // The small multiples: one panel per hour, drawn, with the same count.
  const panels = page.locator("#transit-multiples figure");
  await expect(panels).toHaveCount(1);
  await expect(panels.first()).toHaveAttribute("data-stops", "3");
  await expect(panels.first().locator("figcaption")).toHaveText("08:003");
  const inked = await panels.first().locator("canvas").evaluate((c: HTMLCanvasElement) => {
    const data = c.getContext("2d")!.getImageData(0, 0, c.width, c.height).data;
    let n = 0;
    for (let i = 3; i < data.length; i += 4) if (data[i] > 200) n += 1;
    return n;
  });
  expect(inked).toBeGreaterThan(40);

  // The journey to the fourth stop: one ride, then the walk.
  await page.evaluate(() => (window as unknown as { __app: TimeApp }).__app.time.journeyTo("s4"));
  const legs = (await time()).legs!;
  expect(legs.map((l) => [l.kind, l.from, l.to, l.dep, l.arr])).toEqual([
    ["ride", "s1", "s3", 28800, 29520],
    ["walk", "s3", "s4", 29520, 29640],
  ]);
  await expect(page.locator("#transit-info")).toContainText(
    "To Fourth: ride r1 08:00 First → 08:12 Third; walk 2 min to Fourth — arriving 08:14",
  );

  // A minute later the 08:00 trip has gone: the next leaves at 08:15 and
  // reaches nothing inside the quarter hour.
  await page.locator("#time-clock").fill("28860");
  expect((await time()).stops).toEqual([["s1", 28860]]);
  await expect(page.locator("#transit-info")).toContainText("0 stops within 15 min");
  await expect(page.locator("#transit-info")).toContainText("Fourth is not reached in that time");

  // The cube carries the reach too, and clearing takes it away.
  await page.locator("#time-clock").fill("28800");
  await page.locator("#time-cube").click();
  expect((await time()).stops).toHaveLength(4);
  await page.locator("#transit-clear").click();
  await expect(page.locator("#transit-info")).toHaveText("");
  await page.evaluate(async () => {
    const app = (window as unknown as {
      __app: { query: (c: string) => Promise<unknown> };
    }).__app;
    await app.query("MATCH (n) DETACH DELETE n");
  });
});
