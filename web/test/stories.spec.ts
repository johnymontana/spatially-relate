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
  layers: () => Array<{ id: string; kind: string; visible: boolean; count: number }>;
  inspect: (label: string, key: string) => Promise<void>;
  spokeCount: number;
  morph: () => { nodes: number; edges: number };
}

declare global {
  interface Window {
    __app: SmokeApp;
  }
}

/** Open the app and wait until the fixtures store is loaded (from the
 * committed pack, or restored from OPFS). */
async function loadApp(page: Page): Promise<void> {
  await page.goto("/?store=fixtures");
  await page.waitForFunction(() => window.__app?.currentStore === "fixtures", null, {
    timeout: 30_000,
  });
}

test("the fixtures pack loads into relate-wasm", async ({ page }) => {
  await loadApp(page);
  // A fresh context has an empty OPFS, so the pack was loaded, not restored.
  await expect(page.locator("#status")).toContainText(/loaded \d+ parts/);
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
  await expect(page.locator("#status")).toContainText(/loaded \d+ parts/);
  await page.reload();
  await page.waitForFunction(() => window.__app?.currentStore === "fixtures", null, {
    timeout: 30_000,
  });
  // The second open found the persisted OPFS store: nothing to load.
  await expect(page.locator("#status")).toContainText("persisted store");
  const error = await page.evaluate(() =>
    window.__app.query("MATCH (n) RETURN count(n) AS nodes").then((r) => r.envelope.error),
  );
  expect(error).toBeNull();
});

test("a relationship layer loads when it is switched on", async ({ page }) => {
  await loadApp(page);
  await page.locator('[data-tab="layers"]').click();
  // WITHIN has no geometry of its own, so it starts hidden and unread.
  const within = () =>
    page.evaluate(() => window.__app.layers().find((l) => l.id === "r:WITHIN")!);
  expect((await within()).visible).toBe(false);
  expect((await within()).count).toBe(0);
  await page.locator("#rel-list .layer-item").filter({ hasText: "WITHIN" }).locator("input").check();
  await expect.poll(async () => (await within()).count).toBe(6);
  expect((await within()).visible).toBe(true);
});

test("the inspector lists a node's relationships and fans them out on the map", async ({
  page,
}) => {
  await loadApp(page);
  await page.evaluate(() => window.__app.inspect("Building", "b1"));
  const inspector = page.locator("#inspector");
  await expect(inspector).toContainText(":Building");
  await expect(inspector).toContainText("Relationships");
  await expect(inspector).toContainText("→ WITHIN :Zone");
  // The zone has a location, so the relationship is an arc on the map.
  expect(await page.evaluate(() => window.__app.spokeCount)).toBe(1);

  // A neighbour is one click away: the zone, with the buildings in it.
  await inspector.locator("details").first().locator("summary").click();
  await inspector.locator(".neighbours button").first().click();
  await expect(inspector).toContainText(":Zone");
  await expect(inspector).toContainText("← WITHIN :Building");
  expect(await page.evaluate(() => window.__app.spokeCount)).toBeGreaterThan(1);
});

test("the morph lays out the relationships in view and closes clean", async ({ page }) => {
  await loadApp(page);
  // The street segments are drawn at load: that is the graph to morph.
  await page.locator("#morph-toggle").click();
  await expect(page.locator("#morph")).toBeVisible();
  const size = await page.evaluate(() => window.__app.morph());
  expect(size.edges).toBeGreaterThan(0);
  expect(size.nodes).toBeGreaterThan(0);
  await expect(page.locator("#morph-info")).toContainText("relationships");
  await page.locator("#morph-slider").fill("100");
  await expect(page.locator("#status")).toContainText("morph");
  await page.locator("#morph-toggle").click();
  await expect(page.locator("#morph")).toBeHidden();
  expect(await page.evaluate(() => window.__app.morph())).toEqual({ nodes: 0, edges: 0 });
});

test("Build: reach is computed in the tab, follows its bands, and stores them", async ({ page }) => {
  await loadApp(page);
  await page.locator('[data-tab="build"]').click();

  // Drop the origin on a junction of the fixtures' street lattice.
  const at = await page.evaluate(async () => {
    const { envelope } = await window.__app.query(
      "MATCH (j:Junction) RETURN j.loc.longitude AS lon, j.loc.latitude AS lat ORDER BY j.key LIMIT 1",
    );
    const { lon, lat } = envelope.rows[0] as { lon: number; lat: number };
    const map = (window.__app as unknown as { map: { project(ll: [number, number]): { x: number; y: number }; getContainer(): HTMLElement } }).map;
    const p = map.project([lon, lat]);
    const r = map.getContainer().getBoundingClientRect();
    return { x: r.left + p.x, y: r.top + p.y };
  });
  await page.locator("#reach-weight").selectOption("distance");
  await page.locator("#reach-bands").fill("150, 300");
  await page.locator("#reach-drop").click();
  await page.mouse.click(at.x, at.y);
  await expect(page.locator("#reach-info")).toContainText("junctions within 300 m", {
    timeout: 60_000,
  });
  await expect(page.locator("#route-assumptions")).toContainText("Turn restrictions ignored");
  await expect(page.locator("#route-assumptions")).toContainText("Reach polygons are approximate");
  // Nothing is in the store yet: the bands were only computed.
  const isochrones = () =>
    page.evaluate(() =>
      window.__app
        .query("MATCH (i:Isochrone) RETURN count(i) AS n")
        .then((r) => Number(r.envelope.rows[0].n)),
    );
  expect(await isochrones()).toBe(0);

  // Storing them is geo-route's own run, with its record.
  await page.locator("#reach-store").click();
  await expect(page.locator("#status")).toContainText("wrote the bands: complete", {
    timeout: 60_000,
  });
  expect(await isochrones()).toBe(2);
});

test("Build: a dry run counts the relationships a predicate would write", async ({ page }) => {
  await loadApp(page);
  await page.locator('[data-tab="build"]').click();
  await page.locator("#enrich-from").selectOption("Poi");
  await page.locator("#enrich-predicate").selectOption("within");
  await page.locator("#enrich-to").selectOption("Zone");
  const within = () =>
    page.evaluate(() =>
      window.__app
        .query("MATCH (:Poi)-[r:WITHIN]->(:Zone) RETURN count(r) AS n")
        .then((r) => Number(r.envelope.rows[0].n)),
    );
  await page.locator("#enrich-preview").click();
  await expect(page.locator("#status")).toContainText("dry run", { timeout: 60_000 });
  expect(await within()).toBe(0);

  await page.locator("#enrich-run").click();
  await expect(page.locator("#status")).toContainText("relationships: complete", {
    timeout: 60_000,
  });
  expect(await within()).toBeGreaterThan(0);
});

test("Build: a dry run draws the pairs it found before anything is written", async ({ page }) => {
  await loadApp(page);
  await page.evaluate(() => window.__app.showTab("build"));
  await page.locator("#enrich-from").selectOption("Building");
  await page.locator("#enrich-to").selectOption("Zone");
  await page.locator("#enrich-predicate").selectOption("within");
  const before = await page.evaluate(async () => {
    const rows = (await window.__app.query("MATCH ()-[r]->() RETURN count(r) AS n")).envelope.rows;
    return rows[0].n;
  });
  await page.locator("#enrich-preview").click();
  await expect(page.locator("#enrich-info")).toContainText(/dry run: 6 :WITHIN relationships would be written/);
  // Both layers are on the map, so every pair found is drawn.
  await expect(page.locator("#enrich-info")).toContainText("the first 6 drawn (dashed)");
  const state = await page.evaluate(async () => {
    const app = window.__app as unknown as {
      build: { previewCount: number };
      query: typeof window.__app.query;
    };
    const rows = (await app.query("MATCH ()-[r]->() RETURN count(r) AS n")).envelope.rows;
    return { drawn: app.build.previewCount, rels: rows[0].n };
  });
  expect(state.drawn).toBe(6);
  expect(state.rels).toBe(before);
  await expect(page.locator("#enrich-info")).toContainText("WGS 84 longitude, latitude in degrees");
  await page.locator("#enrich-predicate").selectOption("coveredBy");
  await page.locator("#enrich-preview").click();
  await expect(page.locator("#enrich-info")).toContainText("COVERED_BY");
});

test("a layer is coloured by a property with a legend, and stands up by another", async ({
  page,
}) => {
  await loadApp(page);
  await page.locator('[data-tab="layers"]').click();
  const building = page.locator("#layer-list .layer").filter({ hasText: "Building" });
  await building.locator(".layer-style-toggle").click();
  await building.locator('select[data-role="color-by"]').selectOption("class");
  // A categorical property: its values, then "other".
  await expect(building.locator(".legend li").last()).toHaveText("other");
  expect(await building.locator(".legend li").count()).toBeGreaterThan(1);

  // A numeric one stands the polygons up as a fill-extrusion layer.
  await building.locator('select[data-role="height-by"]').selectOption("height");
  const extruded = () =>
    page.evaluate(() =>
      (
        window.__app as unknown as { map: { getLayer(id: string): unknown } }
      ).map.getLayer("store:n:Building:extrude") !== undefined,
    );
  await expect.poll(extruded).toBe(true);
  await building.locator('select[data-role="height-by"]').selectOption("");
  await expect.poll(extruded).toBe(false);
});

test("a tour step directs the view: layers, styling, and a tool", async ({ page }) => {
  await loadApp(page);
  const layer = (id: string) =>
    page.evaluate((i) => window.__app.layers().find((l) => l.id === i)!, id);
  const extruded = () =>
    page.evaluate(() =>
      (
        window.__app as unknown as { map: { getLayer(id: string): unknown } }
      ).map.getLayer("store:n:Building:extrude") !== undefined,
    );
  const run = (step: number) =>
    page.evaluate(
      (s) =>
        (
          window.__app as unknown as { runTourStep(t: string, s: number): Promise<unknown> }
        ).runTourStep("fixtures-intro", s),
      step,
    );

  // "Buildings in the CX zone": the WITHIN layer is switched on (and read),
  // and the buildings stand up by their floors.
  expect((await layer("r:WITHIN")).visible).toBe(false);
  await run(2);
  expect((await layer("r:WITHIN")).visible).toBe(true);
  expect((await layer("r:WITHIN")).count).toBe(6);
  await expect.poll(extruded).toBe(true);

  // "The store at a glance": WITHIN goes off, the buildings lie flat, and
  // the morph opens on the street segments.
  await run(3);
  expect((await layer("r:WITHIN")).visible).toBe(false);
  await expect.poll(extruded).toBe(false);
  await expect(page.locator("#morph")).toBeVisible();
  expect((await page.evaluate(() => window.__app.morph())).edges).toBeGreaterThan(0);

  // Going back to an earlier step closes the tool.
  await run(1);
  await expect(page.locator("#morph")).toBeHidden();
});

test("Ask: the agent loop runs typed tools over the store and refuses writes", async ({ page }) => {
  await loadApp(page);
  await page.locator('[data-tab="ask"]').click();

  // A scripted model stands in for the in-browser one: the loop, the
  // tools and the transcript are what is under test, not a model.
  const result = await page.evaluate(async () => {
    const app = window.__app as unknown as {
      agent: {
        use(model: unknown): void;
        ask(question: string): Promise<string>;
        schema(): Promise<string>;
      };
    };
    const script = [
      { thought: "try to tidy up first", tool: "cypher", query: "MATCH (b:Building) DETACH DELETE b" },
      {
        thought: "count the buildings in each zone",
        tool: "cypher",
        query:
          "MATCH (b:Building)-[:WITHIN]->(z:Zone) RETURN z.zone AS zone, count(b) AS buildings ORDER BY zone",
      },
      { thought: "show them", tool: "show_layer", layer: "WITHIN" },
      { thought: "done", tool: "answer", text: "Five buildings are in CX and one is in RX." },
    ];
    const seen: string[] = [];
    let turn = 0;
    app.agent.use({
      name: "scripted",
      complete: async (messages: Array<{ role: string; content: string }>) => {
        seen.push(messages[messages.length - 1].content);
        return JSON.stringify(script[turn++]);
      },
    });
    const answer = await app.agent.ask("How many buildings are in each zone?");
    return { answer, seen, schema: await app.agent.schema() };
  });

  expect(result.answer).toBe("Five buildings are in CX and one is in RX.");
  // The schema the model was given names the store's labels and patterns.
  expect(result.schema).toContain("(:Building) 10 nodes");
  expect(result.schema).toContain("(:Building)-[:WITHIN]->(:Zone) 6 relationships");
  // The write was refused, and the model was told so.
  expect(result.seen[1]).toContain("this tool only reads");
  // The read ran, and its rows went back to the model.
  expect(result.seen[2]).toContain('"zone":"CX"');
  expect(result.seen[3]).toContain("WITHIN layer is on the map");

  // Nothing was deleted.
  const buildings = await page.evaluate(() =>
    window.__app
      .query("MATCH (b:Building) RETURN count(b) AS n")
      .then((r) => Number(r.envelope.rows[0].n)),
  );
  expect(buildings).toBe(10);

  // The transcript shows each step and the answer; the layer came on.
  const transcript = page.locator("#ask-transcript");
  await expect(transcript.locator(".ask-step")).toHaveCount(3);
  await expect(transcript.locator(".ask-step.failed")).toHaveCount(1);
  await expect(transcript.locator(".ask-answer")).toHaveText(
    "Five buildings are in CX and one is in RX.",
  );
  expect(
    await page.evaluate(() => window.__app.layers().find((l) => l.id === "r:WITHIN")!.visible),
  ).toBe(true);
});

test("a link opens a story at a step, and embed mode shows only the story and the map", async ({
  page,
}) => {
  await page.goto("/?tour=fixtures-intro&step=3&embed=1");
  await page.waitForFunction(() => window.__app?.currentStore === "fixtures", null, {
    timeout: 30_000,
  });
  await expect(page.locator("#step-title")).toHaveText("Buildings in the CX zone");
  // The step's directives ran: its relationship layer is on.
  await expect
    .poll(() => page.evaluate(() => window.__app.layers().find((l) => l.id === "r:WITHIN")?.visible))
    .toBe(true);
  await expect(page.locator(".topbar")).toBeHidden();
  await expect(page.locator("#dock")).toBeHidden();
  await expect(page.locator("#step-next")).toBeVisible();
});

test("loading all parts retains the source warning and explains an untimed route", async ({ page }) => {
  // Serve the small complete fixture pack with a source-level GTFS window.
  await page.route("**/stores/fixtures/manifest.json", async route => {
    const response = await route.fetch();
    const manifest = await response.json();
    manifest.timetable = {
      state: "partial", date: "2027-01-13", cap: 1, trips: 2, timedTrips: 1,
      routes: 2, timedRoutes: 1, calls: 10, runKey: "window", status: "window",
      byRoute: { "3": { trips: 1, timedTrips: 0 } },
    };
    await route.fulfill({ response, json: manifest });
  });
  await loadApp(page);
  await expect(page.locator("#load-all")).toBeHidden();
  await page.locator('[data-tab="time"]').click();
  await expect(page.locator("#time-coverage")).toContainText("1/2 trips and 1/2 routes");
  await page.locator("#console-input").fill("MATCH (s:StopTime) WHERE s.routeKey = '3' RETURN s.key");
  await page.locator("#console-run").click();
  await expect(page.locator("#console-results .timetable-note")).toContainText("no timed calls");
  await expect(page.locator("#console-results .timetable-note")).toContainText("cannot rule out service");
});
