/** A store in a local frame (`npm run test:smoke`): the committed
 * warehouse pack, whose coordinates are metres from a corner of the floor
 * (docs/conventions.md, "Local frames"). The app draws it as a floor plan:
 * placed on a blank sheet, measured in metres, with the same layers,
 * inspector and routing tools as a store on the globe. */

import { test, expect, type Page } from "@playwright/test";

interface Placement {
  key: string;
  origin: [number, number];
  placed: boolean;
  extent: [number, number, number, number] | null;
}

interface FramesApp {
  currentStore: string | null;
  featureCount: number;
  resultCount: number;
  spokeCount: number;
  planMode: boolean;
  frames: Placement[];
  map: {
    getZoom(): number;
    getCenter(): { lng: number; lat: number };
    getLayoutProperty(layer: string, name: string): unknown;
    getStyle(): { layers: Array<{ id: string }> };
    querySourceFeatures(source: string): Array<{ properties: Record<string, unknown> }>;
  };
  layers: () => Array<{ id: string; kind: string; visible: boolean; count: number }>;
  selectStore: (id: string) => Promise<void>;
  inspect: (label: string, key: string) => Promise<void>;
  query: (
    cypher: string,
  ) => Promise<{ envelope: { error: string | null; rows: Array<Record<string, unknown>> } }>;
  client: {
    nodeLayer: (label: string) => Promise<{ features: GeoJSON.Feature[] }>;
    relLayer: (type: string) => Promise<{ features: GeoJSON.Feature[] }>;
    loadNetwork: (opts: Record<string, unknown>) => Promise<{ frame: string | null; nodes: number }>;
    isochrone: (
      lon: number,
      lat: number,
      limits: number[],
    ) => Promise<{
      origin: { key: string; at: [number, number]; snapM: number };
      bands: GeoJSON.FeatureCollection;
      reached: number[];
    }>;
    path: (a: [number, number], b: [number, number]) => Promise<GeoJSON.Feature | null>;
    route: (opts: Record<string, unknown>) => Promise<{ status: string; details?: Record<string, unknown> }>;
    rows: (cypher: string) => Promise<Array<Record<string, unknown>>>;
  };
  tripCount: () => number;
  showTab: (name: string) => void;
}

const app = (page: Page) => page.evaluateHandle(() => (window as unknown as { __app: FramesApp }).__app);

/** Metres per degree on the plan sheet (frames.ts). */
const M = (6371008.8 * Math.PI) / 180;

async function openWarehouse(page: Page): Promise<void> {
  await page.goto("/?store=warehouse");
  await page.waitForFunction(
    () => (window as unknown as { __app: FramesApp }).__app?.currentStore === "warehouse",
    null,
    { timeout: 30_000 },
  );
}

test("a store in a local frame is drawn as a floor plan, in metres", async ({ page }) => {
  await openWarehouse(page);
  const handle = await app(page);
  const state = await handle.evaluate((a) => ({
    planMode: a.planMode,
    frames: a.frames,
    features: a.featureCount,
    zoom: a.map.getZoom(),
    centre: a.map.getCenter(),
    basemap: a.map
      .getStyle()
      .layers.filter((l) => l.id.startsWith("basemap-"))
      .map((l) => a.map.getLayoutProperty(l.id, "visibility")),
  }));
  // One frame, with no georeference: a plan, and nothing for a basemap
  // to sit under.
  expect(state.planMode).toBe(true);
  expect(state.frames).toHaveLength(1);
  expect(state.frames[0].key).toBe("warehouse");
  expect(state.frames[0].placed).toBe(false);
  expect(state.frames[0].extent).toEqual([0, -8, 56, 48]);
  expect(state.features).toBeGreaterThan(100);
  expect(state.basemap.every((v) => v === "none")).toBe(true);
  // The map went to the plan: a building fills the view, not a continent.
  expect(state.zoom).toBeGreaterThan(17);
  expect(Math.abs(state.centre.lng * M - 28)).toBeLessThan(15);
  expect(Math.abs(state.centre.lat * M - 20)).toBeLessThan(15);

  // The hall is 56 m by 36 m on the sheet: its ring, read back in metres.
  const hall = await handle.evaluate(async (a) => {
    const rooms = await a.client.nodeLayer("Room");
    const f = rooms.features.find((x) => x.properties?.key === "hall");
    return (f?.geometry as GeoJSON.Polygon).coordinates[0];
  });
  const metres = hall.map(([lon, lat]) => [Math.round(lon * M * 1000) / 1000, Math.round(lat * M * 1000) / 1000]);
  expect(metres).toEqual([
    [0, 0],
    [56, 0],
    [56, 36],
    [0, 36],
    [0, 0],
  ]);

  // A lane is drawn between its waypoints, four metres apart.
  const lane = await handle.evaluate(async (a) => {
    const lanes = await a.client.relLayer("LANE");
    const f = lanes.features.find(
      (x) => x.properties?.from === "a0b1" && x.properties?.to === "a0b2",
    );
    return (f?.geometry as GeoJSON.LineString).coordinates;
  });
  const dx = (lane[1][0] - lane[0][0]) * M;
  const dy = (lane[1][1] - lane[0][1]) * M;
  expect(Math.hypot(dx, dy)).toBeCloseTo(4, 3);

  // The readout is the frame's metres, not a longitude and latitude.
  await expect(page.locator("#map-coords")).toContainText(/x -?[\d.]+ m, y -?[\d.]+ m · frame warehouse/);
  // The sheet's grid is on the map.
  const grid = await handle.evaluate(
    (a) => a.map.querySourceFeatures("plan-grid").filter((f) => f.properties.kind === "major").length,
  );
  expect(grid).toBeGreaterThan(4);
});

test("a query's results and a node's neighbours are placed through the frame", async ({ page }) => {
  await openWarehouse(page);
  const handle = await app(page);
  await page.locator("#console-input").fill(
    "MATCH (s:Shelf)-[:NEAR_CHARGER]->(c:Charger {key: 'charger1'}) RETURN s",
  );
  await handle.evaluate((a) => a.showTab("query"));
  await page.locator("#console-run").click();
  await page.waitForFunction(
    () => (window as unknown as { __app: FramesApp }).__app.resultCount > 0,
  );
  const count = await handle.evaluate((a) => a.resultCount);
  const stored = await handle.evaluate(
    async (a) =>
      (await a.client.rows("MATCH (:Shelf)-[r:NEAR_CHARGER]->(:Charger {key: 'charger1'}) RETURN count(r) AS n"))[0].n,
  );
  expect(count).toBe(stored);

  // A bare Cartesian point is read in the store's one frame.
  await page.locator("#console-input").fill("MATCH (d:Dock {key: 'd1'}) RETURN d.loc AS at");
  await page.locator("#console-run").click();
  await page.waitForFunction(
    () => (window as unknown as { __app: FramesApp }).__app.resultCount === 1,
  );

  // The inspector fans a shelf out to what it is related to.
  await handle.evaluate((a) => a.inspect("Shelf", "s-a0b1L"));
  await page.waitForFunction(
    () => (window as unknown as { __app: FramesApp }).__app.spokeCount > 0,
  );
  await expect(page.locator("#inspector")).toContainText("warehouse");
});

test("reach and route on the lanes go in and come out in map coordinates", async ({ page }) => {
  await openWarehouse(page);
  const handle = await app(page);
  const result = await handle.evaluate(async (a) => {
    const M = (6371008.8 * Math.PI) / 180;
    const at = (x: number, y: number): [number, number] => [x / M, y / M];
    const net = await a.client.loadNetwork({
      "node-label": "Waypoint",
      "edge-type": "LANE",
      weight: "distance",
    });
    // One metre from dock 1, twelve metres of reach.
    const reach = await a.client.isochrone(...at(8, -3), [12]);
    // Dock 1 to the cold room: 88 m of lanes (tests/e2e/tests/frames.rs).
    const path = await a.client.path(at(8, -4), at(48, 44));
    const line = (path!.geometry as GeoJSON.LineString).coordinates;
    return {
      frame: net.frame,
      junctions: net.nodes,
      snapM: reach.origin.snapM,
      originM: [reach.origin.at[0] * M, reach.origin.at[1] * M],
      band: reach.bands.features.length,
      reached: reach.reached.length / 3,
      reachedSpan: Math.max(...reach.reached.filter((_, i) => i % 3 === 1)) * M,
      cost: (path!.properties as Record<string, number>).cost,
      lengthM: (path!.properties as Record<string, number>).lengthM,
      first: [line[0][0] * M, line[0][1] * M],
      last: [line[line.length - 1][0] * M, line[line.length - 1][1] * M],
    };
  });
  expect(result.frame).toBe("warehouse");
  expect(result.junctions).toBe(59);
  expect(result.snapM).toBeCloseTo(1, 6);
  expect(result.originM[0]).toBeCloseTo(8, 3);
  // The origin snaps to the nearest place on a lane: where it already is.
  expect(result.originM[1]).toBeCloseTo(-3, 3);
  expect(result.band).toBe(1);
  expect(result.reached).toBeGreaterThan(2);
  // Twelve metres of lanes from y = -4 cannot reach past y = 8.
  expect(result.reachedSpan).toBeLessThanOrEqual(8.001);
  expect(result.cost).toBeCloseTo(88, 6);
  expect(result.lengthM).toBeCloseTo(88, 6);
  expect(result.first[0]).toBeCloseTo(8, 3);
  expect(result.first[1]).toBeCloseTo(-4, 3);
  expect(result.last[0]).toBeCloseTo(48, 3);
  expect(result.last[1]).toBeCloseTo(44, 3);

  // Stored through geo-route itself: the origin picked on the map reaches
  // the package in the frame's metres, and the band names its frame.
  const stored = await handle.evaluate(async (a) => {
    const M = (6371008.8 * Math.PI) / 180;
    const summary = await a.client.route({
      mode: "isochrone",
      origin: `${(8 / M).toFixed(9)},${(-3 / M).toFixed(9)}`,
      bands: ["12"],
      "node-label": "Waypoint",
      "edge-type": "LANE",
      weight: "distance",
    });
    const rows = await a.client.rows(
      "MATCH (i:Isochrone) RETURN i.frame AS frame, i.originSnapM AS snap, i.areaM2 AS area",
    );
    return { status: summary.status, frame: summary.details?.frame, rows };
  });
  expect(stored.status).toBe("complete");
  expect(stored.frame).toBe("warehouse");
  expect(stored.rows).toHaveLength(1);
  expect(stored.rows[0].frame).toBe("warehouse");
  expect(Number(stored.rows[0].snap)).toBeCloseTo(1, 2);
});

test("the warehouse story runs: rooms, lanes, a live reach, the fleet's plan", async ({ page }) => {
  await page.goto("/?tour=warehouse&step=1");
  await page.waitForFunction(
    () => (window as unknown as { __app: FramesApp }).__app?.currentStore === "warehouse",
    null,
    { timeout: 30_000 },
  );
  const handle = await app(page);
  const steps = await handle.evaluate(
    (a) => (a as unknown as { tours: Array<{ id: string; steps: unknown[] }> }).tours.find((t) => t.id === "warehouse")!.steps.length,
  );
  expect(steps).toBe(10);
  const shots: Record<number, string> = { 0: "rooms", 3: "lanes", 4: "reach", 6: "whatif", 8: "fleet", 9: "cube" };
  for (let i = 0; i < steps; i++) {
    const envelope = await handle.evaluate(
      (a, step) =>
        (a as unknown as { runTourStep: (id: string, n: number) => Promise<{ error: string | null; rows: unknown[] } | null> }).runTourStep("warehouse", step),
      i,
    );
    expect(envelope?.error ?? null).toBeNull();
    expect(envelope!.rows.length).toBeGreaterThan(0);
    await expect(page.locator("#status")).toContainText(`step ${i + 1} of ${steps}`);
    if (i === 3) {
      // The lanes are on the plan, as flat lines (not arcs over a floor).
      const lanes = await handle.evaluate((a) => a.layers().find((l) => l.id === "r:LANE"));
      expect(lanes?.visible).toBe(true);
      expect(lanes?.count).toBe(126);
    }
    if (i === 4) {
      // The reach was computed on the lanes, from a point given in metres.
      await expect(page.locator("#reach-info")).toContainText(/junctions within 30 m/);
    }
    if (i === 5) {
      // The route, and the search behind it.
      await expect(page.locator("#route-info")).toContainText(/88 m .* The search \(A\*\) expanded \d+ of 59 junctions/);
    }
    if (i === 6) {
      // The lane inside the cold room's door is closed in memory: one
      // waypoint is cut off and the route stops at the door.
      await expect(page.locator("#closure-info")).toContainText(
        "1 street closed. 1 junction is cut off from the network",
      );
      await expect(page.locator("#route-info")).toContainText(/^82 m/);
      const stored = await handle.evaluate((a) =>
        a.client.rows("MATCH (:Waypoint)-[l:LANE]->(:Waypoint) RETURN count(l) AS n"),
      );
      expect(stored[0].n).toBe(126);
    }
    if (i === 7) {
      // Leaving the what-if reopened the lane.
      await expect(page.locator("#closure-info")).toHaveText("");
    }
    if (i === 8) expect(await handle.evaluate((a) => a.tripCount())).toBe(3);
    if (i === 9) {
      expect((envelope!.rows[0] as { conflicts: number }).conflicts).toBe(0);
      await expect(page.locator("#time-moving")).toContainText(/3 trips between 0:00 and/);
    }
    if (shots[i]) {
      await page.waitForTimeout(i === 8 ? 2600 : 1600);
      await page.screenshot({ path: `test-results/warehouse-${shots[i]}.png` });
    }
  }
});

test("a georeferenced frame is drawn where it is, turned to its bearing", async ({ page }) => {
  await page.goto("/?store=workspace");
  await page.waitForFunction(
    () => (window as unknown as { __app: FramesApp }).__app?.currentStore === "workspace",
    null,
    { timeout: 30_000 },
  );
  const handle = await app(page);
  const out = await handle.evaluate(async (a) => {
    // A frame placed in Portland with its +y axis pointing east, and a
    // desk 100 m up that axis; beside it, something on the globe.
    for (const cypher of [
      "MATCH (n) DETACH DELETE n",
      "CREATE (:Frame {key: 'office', unit: 'm', bearingDeg: 90.0, " +
        "origin: point({longitude: -122.6794, latitude: 45.5189})})",
      "CREATE (:Desk {key: 'd1', frame: 'office', loc: point({x: 0.0, y: 100.0}), " +
        "geom: 'POINT(0 100)', geomType: 'Point'})",
      "CREATE (:Desk {key: 'd2', frame: 'office', loc: point({x: 50.0, y: 0.0})})",
      "CREATE (:Cafe {key: 'c1', loc: point({longitude: -122.68, latitude: 45.52})})",
    ]) {
      const { envelope } = await a.query(cypher);
      if (envelope.error) throw new Error(envelope.error);
    }
    const desks = await a.client.nodeLayer("Desk");
    const found = await (a.client as unknown as { frames: () => Promise<{ frames: Placement[]; wgs84: boolean }> }).frames();
    const at = (key: string) =>
      (desks.features.find((f) => f.properties?.key === key)!.geometry as GeoJSON.Point).coordinates;
    return { d1: at("d1"), d2: at("d2"), frames: found.frames, wgs84: found.wgs84 };
  });
  expect(out.frames).toHaveLength(1);
  expect(out.frames[0].placed).toBe(true);
  expect(out.frames[0].origin).toEqual([-122.6794, 45.5189]);
  // The store also holds something on the globe: the basemap stays.
  expect(out.wgs84).toBe(true);
  // A degree of longitude at this latitude is about 78.1 km, of latitude 111.1 km.
  const east = (lon: number) => (lon + 122.6794) * 78_127;
  const north = (lat: number) => (lat - 45.5189) * 111_142;
  // +y points east: 100 m up the y axis is 100 m east of the origin.
  expect(east(out.d1[0])).toBeCloseTo(100, 0);
  expect(north(out.d1[1])).toBeCloseTo(0, 1);
  // +x is a quarter turn clockwise of +y: south.
  expect(east(out.d2[0])).toBeCloseTo(0, 1);
  expect(north(out.d2[1])).toBeCloseTo(-50, 0);
  // Leave the workspace as it was found.
  await handle.evaluate((a) => a.query("MATCH (n) DETACH DELETE n"));
});

test("leaving a floor plan brings the basemap back", async ({ page }) => {
  await openWarehouse(page);
  const handle = await app(page);
  await handle.evaluate((a) => a.selectStore("fixtures"));
  await page.waitForFunction(
    () => (window as unknown as { __app: FramesApp }).__app.currentStore === "fixtures",
  );
  const state = await handle.evaluate((a) => ({
    planMode: a.planMode,
    frames: a.frames.length,
    hidden: a.map
      .getStyle()
      .layers.filter((l) => l.id.startsWith("basemap-"))
      .filter((l) => a.map.getLayoutProperty(l.id, "visibility") === "none").length,
  }));
  expect(state).toEqual({ planMode: false, frames: 0, hidden: 0 });
  await expect(page.locator("#map-coords")).not.toContainText("frame");
});

test("a story scrolls: bringing a step to the reading line runs it", async ({ page }) => {
  await page.goto("/?tour=warehouse&step=1");
  await page.waitForFunction(
    () => (window as unknown as { __app: FramesApp }).__app?.currentStore === "warehouse",
    null,
    { timeout: 30_000 },
  );
  type TourApp = { tourStep: number };
  const step = () =>
    page.evaluate(() => (window as unknown as { __app: TourApp }).__app.tourStep);
  await expect.poll(step).toBe(0);
  // Every step's prose is on the page, the active one lit.
  await expect(page.locator("#tour-steps li")).toHaveCount(10);
  await expect(page.locator("#tour-steps li.active .step-body p")).toContainText(
    "geo-import --frame warehouse stored these rooms",
  );
  // A reader can scroll immediately after explicit navigation. No timer
  // should discard this move to the fourth heading at the reading line.
  await expect(page.locator("#status")).toContainText("step 1 of 10");
  await page.evaluate(() => {
    const pane = document.querySelector<HTMLElement>('.pane[data-pane="stories"]')!;
    const li = document.querySelectorAll<HTMLElement>("#tour-steps li")[3];
    const box = pane.getBoundingClientRect();
    pane.scrollTop += li.getBoundingClientRect().top - (box.top + box.height * 0.33) + 4;
  });
  await expect.poll(step, { timeout: 15_000 }).toBe(3);
  await expect(page.locator("#status")).toContainText("step 4 of 10");
  await expect(page.locator("#tour-steps li.active button")).toHaveText("The lanes a robot drives");
  // The step's directives ran: the lanes are on the plan.
  expect(
    await page.evaluate(
      () =>
        (window as unknown as { __app: FramesApp }).__app
          .layers()
          .find((l) => l.id === "r:LANE")?.visible,
    ),
  ).toBe(true);

  // Next still works, and brings its step into view.
  await page.locator("#step-next").click();
  await expect.poll(step).toBe(4);
  await expect(page.locator("#tour-steps li.active")).toBeInViewport();
});
