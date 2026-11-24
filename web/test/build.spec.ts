/** A view in a link, hexagon fusion and a recipe as one click
 * (`npm run test:smoke`), on the committed fixtures store. */

import { test, expect, type Page } from "@playwright/test";

interface Cell {
  cell: string;
  a: number;
  b: number;
}

interface BuildApp {
  currentStore: string | null;
  sharedApplied: boolean;
  resultCount: number;
  shareUrl: () => string;
  map: {
    getZoom(): number;
    getPitch(): number;
    getCenter(): { lng: number; lat: number };
    jumpTo(opts: Record<string, unknown>): void;
  };
  layers: () => Array<{
    id: string;
    visible: boolean;
    count: number;
    scale?: { prop: string } | null;
  }>;
  query: (
    cypher: string,
  ) => Promise<{ envelope: { error: string | null; rows: Array<Record<string, unknown>> } }>;
  showTab: (name: string) => void;
  hexagons: {
    show: (a?: string, b?: string, res?: number) => Promise<Cell[]>;
    drawn: Cell[];
  };
  build: {
    walkshed: (at: [number, number], minutes?: number[]) => Promise<Array<Record<string, unknown>>>;
  };
}

const handleOf = (page: Page) =>
  page.evaluateHandle(() => (window as unknown as { __app: BuildApp }).__app);

async function ready(page: Page): Promise<void> {
  await page.waitForFunction(
    () => (window as unknown as { __app: BuildApp }).__app?.currentStore === "fixtures",
    null,
    { timeout: 30_000 },
  );
}

test("a link carries the view: camera, layers, styling and query", async ({ page }) => {
  await page.goto("/?store=fixtures");
  await ready(page);
  const app = await handleOf(page);
  await app.evaluate((a) => a.showTab("layers"));
  // Hide the zones, colour the buildings by height, tilt and move, and
  // leave a query in the console.
  await page.locator('#layer-list .layer-item:has-text("Zone") input[type=checkbox]').uncheck();
  await page.locator('#layer-list .layer:has-text("Building") .layer-style-toggle').click();
  await page.locator('#layer-list select[data-role="color-by"]').selectOption("height");
  await app.evaluate((a) =>
    a.map.jumpTo({ center: [-122.6791, 45.5187], zoom: 16.25, pitch: 40, bearing: 30 }),
  );
  await app.evaluate((a) => a.showTab("query"));
  await page.locator("#console-input").fill("MATCH (b:Building) WHERE b.height > 30 RETURN b");
  await page.locator("#share-view").click();
  const url = page.url();
  expect(url).toContain("?store=fixtures#v=-122.6791,45.5187,16.25,40,30");
  expect(url).toMatch(/off=[^&]*n%3AZone/);
  expect(url).toContain("c=n%3ABuilding~height");

  // The link, in a fresh page.
  await page.goto("about:blank");
  await page.goto(url);
  await ready(page);
  await page.waitForFunction(() => (window as unknown as { __app: BuildApp }).__app.sharedApplied);
  const fresh = await handleOf(page);
  const state = await fresh.evaluate((a) => ({
    zoom: a.map.getZoom(),
    pitch: a.map.getPitch(),
    centre: a.map.getCenter(),
    zone: a.layers().find((l) => l.id === "n:Zone")?.visible,
    building: a.layers().find((l) => l.id === "n:Building"),
    results: a.resultCount,
  }));
  expect(state.zoom).toBeCloseTo(16.25, 2);
  expect(state.pitch).toBeCloseTo(40, 0);
  expect(state.centre.lng).toBeCloseTo(-122.6791, 4);
  expect(state.zone).toBe(false);
  expect(state.building?.visible).toBe(true);
  expect(state.building?.scale?.prop).toBe("height");
  // The query was put in the console and, since it only reads, run.
  await expect(page.locator("#console-input")).toHaveValue(
    "MATCH (b:Building) WHERE b.height > 30 RETURN b",
  );
  expect(state.results).toBeGreaterThan(0);
});

test("a link's query that writes is not run", async ({ page }) => {
  await page.goto(
    "/?store=fixtures#q=" + encodeURIComponent("MATCH (b:Building) SET b.shared = true RETURN b"),
  );
  await ready(page);
  await page.waitForFunction(() => (window as unknown as { __app: BuildApp }).__app.sharedApplied);
  const app = await handleOf(page);
  await expect(page.locator("#console-input")).toHaveValue(/SET b.shared = true/);
  const touched = await app.evaluate(
    async (a) =>
      (await a.query("MATCH (b:Building) WHERE b.shared = true RETURN count(b) AS n")).envelope
        .rows[0].n,
  );
  expect(touched).toBe(0);
});

test("hexagons: two labels counted on one lattice", async ({ page }) => {
  await page.goto("/?store=fixtures");
  await ready(page);
  const app = await handleOf(page);
  const out = await app.evaluate(async (a) => {
    const fine = await a.hexagons.show("Place", "Building", 10);
    const rels = (await a.query("MATCH ()-[r:IN_CELL]->(:H3Cell) RETURN count(r) AS n")).envelope
      .rows[0].n;
    const coarse = await a.hexagons.show("Place", "Building", 8);
    return {
      fine: fine.length,
      places: fine.reduce((n, c) => n + c.a, 0),
      buildings: fine.reduce((n, c) => n + c.b, 0),
      rels,
      coarse: coarse.length,
      coarsePlaces: coarse.reduce((n, c) => n + c.a, 0),
    };
  });
  // Every place and every building is in exactly one cell.
  expect(out.places).toBe(10);
  expect(out.buildings).toBe(10);
  expect(out.rels).toBe(20);
  expect(out.fine).toBeGreaterThan(1);
  // A coarser lattice holds the same features in fewer cells.
  expect(out.coarse).toBeLessThan(out.fine);
  expect(out.coarsePlaces).toBe(10);
  await expect(page.locator("#hex-info")).toContainText(/cells at res 8: height is Place/);
});

test("a recipe as one click: bands, joins and the score, each run listed", async ({ page }) => {
  await page.goto("/?store=fixtures");
  await ready(page);
  const app = await handleOf(page);
  const score = await app.evaluate(async (a) => {
    const at = (await a.query("MATCH (c:Connector) RETURN c.loc.longitude AS lon, c.loc.latitude AS lat LIMIT 1"))
      .envelope.rows[0];
    return a.build.walkshed([Number(at.lon), Number(at.lat)], [10, 15]);
  });
  expect(score.length).toBeGreaterThan(0);
  for (const row of score) expect([600, 900]).toContain(row.band);
  const state = await app.evaluate(async (a) => ({
    bands: (await a.query("MATCH (i:Isochrone) RETURN count(i) AS n")).envelope.rows[0].n,
    joined: (await a.query("MATCH ()-[r:IN_WALKSHED]->(:Isochrone) RETURN count(r) AS n")).envelope
      .rows[0].n,
    runs: (
      await a.query(
        "MATCH (r:GeoImportRun) WHERE r.tool IN ['geo-route', 'geo-enrich'] RETURN count(r) AS n",
      )
    ).envelope.rows[0].n,
  }));
  expect(state.bands).toBe(2);
  expect(state.joined).toBe(score.reduce((n, r) => n + Number(r.n), 0));
  const lines = await page.locator("#recipe-log li").allTextContents();
  expect(lines[0]).toMatch(/^geo-route: /);
  expect(lines.some((l) => l.startsWith("geo-enrich: "))).toBe(true);
  expect(lines[lines.length - 1]).toMatch(/^score: /);
  // Each run that wrote left its record in the store.
  expect(state.runs).toBeGreaterThanOrEqual(lines.filter((l) => /^geo-(route|enrich): merged/.test(l)).length);
});
