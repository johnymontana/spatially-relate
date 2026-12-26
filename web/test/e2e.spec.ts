// The import-flow checks: the convention's node shape for a fixtures/
// GeoJSON import, a remote Overture places import for one block, and an
// export that comes back as a parseable GeoJSON FeatureCollection.
//
// Run with `npm run test:smoke` (see README.md). Each test gets a fresh
// browser context, so the OPFS store starts empty every time.

import { test, expect } from "@playwright/test";
import { readFile } from "node:fs/promises";
import { dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import type { Envelope } from "../src/store/client";

const fixture = resolve(
  dirname(fileURLToPath(import.meta.url)),
  "../../fixtures/downtown-buildings.geojson",
);

/** One block of downtown Portland — the fixtures' own streets. */
const BLOCK = "-122.6780,45.5180,-122.6770,45.5190";

/** The page's debug handle (`window.__app`), through the test's page. */
function app(page: import("@playwright/test").Page) {
  return {
    query: (cypher: string) =>
      page.evaluate(
        (c) =>
          (
            window as unknown as {
              __app: { query: (q: string) => Promise<{ envelope: Envelope }> };
            }
          ).__app
            .query(c)
            .then((r) => r.envelope),
        cypher,
      ),
    setArea: (area: { bbox?: string; polygon?: string; label: string } | null) =>
      page.evaluate(
        (a) =>
          (
            window as unknown as {
              __app: { setArea: (x: unknown) => void };
            }
          ).__app.setArea(a),
        area,
      ),
  };
}

/** Open the app on the visitor's own (empty) store. */
async function waitReady(page: import("@playwright/test").Page) {
  await page.goto("/?store=workspace");
  await expect(page.locator("#status")).toContainText("ready", {
    timeout: 60_000,
  });
}

test("a GeoJSON import writes the convention's node shape", async ({ page }) => {
  await waitReady(page);
  await page.locator("#file-input").setInputFiles(fixture);
  await expect(page.locator("#summary")).toContainText('"complete"', {
    timeout: 120_000,
  });

  // The run wrote 4 :Feature nodes, each with the convention's full set
  // (docs/conventions.md): key, loc, geom, geomType, bbox.
  const counts = await app(page).query(
    "MATCH (n:Feature) RETURN count(n) AS nodes, count(n.key) AS keys, " +
      "count(n.loc) AS locs, count(n.geom) AS geoms, " +
      "count(n.geomType) AS types, count(n.bbox) AS bboxes",
  );
  expect(counts.error).toBeNull();
  const row = counts.rows[0] as Record<string, number>;
  expect(row.nodes).toBe(4);
  expect(row.keys).toBe(4);
  expect(row.locs).toBe(4);
  expect(row.geoms).toBe(4);
  expect(row.types).toBe(4);
  expect(row.bboxes).toBe(4);

  // The shape itself: geomType names the geometry kind, loc is the
  // engine's WGS 84 point, geom a WKT polygon, bbox [w, s, e, n].
  const shape = await app(page).query(
    "MATCH (n:Feature) RETURN n.geomType AS geomType, n.loc AS loc, " +
      "n.geom AS geom, n.bbox AS bbox LIMIT 1",
  );
  expect(shape.error).toBeNull();
  const first = shape.rows[0] as Record<string, unknown>;
  expect(first.geomType).toBe("Polygon");
  // loc: the engine's point shape (wgs-84, SRID 4326).
  const loc = first.loc as { crs: string; srid: number; longitude: number; latitude: number };
  expect(loc.crs).toBe("wgs-84");
  expect(loc.srid).toBe(4326);
  expect(loc.longitude).toBeGreaterThan(-123);
  expect(loc.latitude).toBeGreaterThan(45);
  // geom: WKT, coordinates at 7-decimal precision or coarser.
  expect(String(first.geom)).toMatch(/^POLYGON\s*\(\(/);
  expect(String(first.geom)).not.toMatch(/\.\d{8,}/);
  const bbox =
    typeof first.bbox === "string"
      ? (JSON.parse(first.bbox) as number[])
      : (first.bbox as number[]);
  expect(bbox).toHaveLength(4);
  for (const n of bbox) expect(typeof n).toBe("number");
  const [west, south, east, north] = bbox;
  expect(west).toBeLessThanOrEqual(east);
  expect(south).toBeLessThanOrEqual(north);
  // The bbox intersects the fixture's own block (each node's bbox is its
  // geometry's [west, south, east, north], so an arbitrary feature's
  // extent meets the block's overall extent).
  expect(west).toBeLessThanOrEqual(-122.676);
  expect(east).toBeGreaterThanOrEqual(-122.679);
  expect(south).toBeLessThanOrEqual(45.52);
  expect(north).toBeGreaterThanOrEqual(45.517);
});

// An explicit fetch failure should report the server or CORS error immediately,
// even when a successful multi-pass import can take several minutes.
async function importOverture(page: import("@playwright/test").Page, theme: string) {
  await page.locator("#overture-theme").selectOption(theme);
  await page.locator("#overture-import").click();
  const status = page.locator("#status");
  await expect(status).toContainText(/imported Overture|Overture import failed/, {
    timeout: theme === "places" ? 280_000 : 580_000,
  });
  expect(await status.textContent()).toContain("imported Overture " + theme);
}

test("an Overture places import for one block stores :Place nodes", { tag: "@live" }, async ({ page }) => {
  test.setTimeout(300_000); // the latest-release listing, footers, then the clipped ranges
  await waitReady(page);

  // The import area, as the panel's Draw-bbox path would set it.
  await app(page).setArea({ bbox: BLOCK, label: "test block" });
  await expect(page.locator("#area-label")).toContainText("test block");

  await importOverture(page, "places");
  await expect(page.locator("#summary")).toContainText('"complete"');

  const places = await app(page).query("MATCH (n:Place) RETURN count(n) AS places");
  expect(places.error).toBeNull();
  expect(Number((places.rows[0] as Record<string, unknown>).places)).toBeGreaterThan(0);

  // A :Place carries the convention's point shape (the engine's WGS 84
  // point, `geomType` `Point`).
  const one = await app(page).query(
    "MATCH (n:Place) RETURN n.loc AS loc, n.geomType AS geomType LIMIT 1",
  );
  expect(one.error).toBeNull();
  const place = one.rows[0] as Record<string, unknown>;
  expect(place.geomType).toBe("Point");
  const loc = place.loc as { crs: string; srid: number; longitude: number; latitude: number };
  expect(loc.crs).toBe("wgs-84");
  expect(loc.srid).toBe(4326);
});

test("an Overture transportation import for a few blocks stores a street network the tab can route on", { tag: "@live" }, async ({
  page,
}) => {
  test.setTimeout(600_000); // about 300 MB of footers before the first row
  await waitReady(page);
  await app(page).setArea({ bbox: "-122.685,45.515,-122.675,45.522", label: "a few blocks" });
  await page.locator("#overture-release").selectOption("2026-11-18.0");
  await importOverture(page, "transportation");
  await expect(page.locator("#summary")).toContainText('"complete"');

  // The street-network shape: junctions, and one SEGMENT per direction of
  // travel with its length.
  const net = await app(page).query(
    "MATCH (a:Junction)-[s:SEGMENT]->(b:Junction) " +
      "RETURN count(s) AS arcs, count(DISTINCT a) AS junctions, min(s.lengthM) AS shortest, " +
      "count(s.lengthM) AS withLength",
  );
  expect(net.error).toBeNull();
  const row = net.rows[0] as Record<string, number>;
  expect(row.arcs).toBeGreaterThan(1000);
  expect(row.junctions).toBeGreaterThan(500);
  expect(row.withLength).toBe(row.arcs);
  expect(row.shortest).toBeGreaterThan(0);
  // The summary's counts are the store's.
  const summary = JSON.parse((await page.locator("#summary").textContent()) ?? "{}");
  expect(summary.relationshipsCreated).toBe(row.arcs);

  // And the tab routes on what it just imported: a reach from a junction.
  const reach = await page.evaluate(async () => {
    const a = (window as unknown as {
      __app: {
        query: (c: string) => Promise<{ envelope: { rows: Array<Record<string, number>> } }>;
        client: {
          loadNetwork: (o: Record<string, unknown>) => Promise<{ nodes: number; arcs: number }>;
          isochrone: (lon: number, lat: number, limits: number[]) => Promise<{ reached: number[] }>;
        };
      };
    }).__app;
    const at = (
      await a.query("MATCH (j:Junction) RETURN j.loc.longitude AS lon, j.loc.latitude AS lat LIMIT 1")
    ).envelope.rows[0];
    const network = await a.client.loadNetwork({ profile: "walk", weight: "distance" });
    const found = await a.client.isochrone(at.lon, at.lat, [300]);
    return { junctions: network.nodes, reached: found.reached.length / 3 };
  });
  expect(reach.junctions).toBe(row.junctions);
  expect(reach.reached).toBeGreaterThan(5);
});

test("an Overture divisions import stores the hierarchy the area sits in", { tag: "@live" }, async ({ page }) => {
  test.setTimeout(600_000);
  await waitReady(page);
  await app(page).setArea({ bbox: "-122.685,45.515,-122.675,45.522", label: "a few blocks" });
  await page.locator("#overture-release").selectOption("2026-11-18.0");
  await importOverture(page, "divisions");
  const chain = await app(page).query(
    "MATCH p = (d:Division)-[:PART_OF*]->(top:Division) WHERE NOT (top)-[:PART_OF]->() " +
      "RETURN [n IN nodes(p) | n.name] AS chain, length(p) AS hops ORDER BY hops DESC LIMIT 1",
  );
  expect(chain.error).toBeNull();
  const longest = chain.rows[0] as { chain: string[]; hops: number };
  expect(longest.hops).toBeGreaterThanOrEqual(3);
  expect(longest.chain).toContain("Portland");
  expect(longest.chain[longest.chain.length - 1]).toBe("United States");
  // The country at the top of the chain has its outline.
  const top = await app(page).query(
    "MATCH (d:Division {name: 'United States'}) RETURN d.geom IS NOT NULL AS outlined, d.areaM2 AS area",
  );
  expect((top.rows[0] as Record<string, unknown>).outlined).toBe(true);
  // Simplifying must not have changed what it is: about 9.8 million km².
  expect(Number((top.rows[0] as Record<string, number>).area) / 1e12).toBeGreaterThan(9);
  const summary = JSON.parse((await page.locator("#summary").textContent()) ?? "{}");
  expect(summary.skipped ?? 0).toBe(0);
});

test("export downloads a GeoJSON FeatureCollection that parses", async ({ page }) => {
  await waitReady(page);
  await page.locator("#file-input").setInputFiles(fixture);
  await expect(page.locator("#summary")).toContainText('"complete"', {
    timeout: 120_000,
  });

  const [download] = await Promise.all([
    page.waitForEvent("download"),
    page.locator("#export-geojson").click(),
  ]);
  expect(download.suggestedFilename()).toBe("export.geojson");
  const text = await readFile(await download.path(), "utf8");
  const fc = JSON.parse(text) as {
    type: string;
    features: Array<{ type: string; geometry: unknown; properties: Record<string, unknown> }>;
  };
  expect(fc.type).toBe("FeatureCollection");
  expect(fc.features).toHaveLength(4);
  for (const f of fc.features) {
    expect(f.type).toBe("Feature");
    expect(f.geometry).not.toBeNull();
  }
  const names = fc.features.map((f) => f.properties.name);
  expect(names).toContain("Pioneer Tower");
});

// The shell checks: the status bar's viewport readout follows a pan, and
// the layer panel carries a visibility checkbox per imported label.

/** The page's map, through the `window.__app` debug handle. */
function shellMap(page: import("@playwright/test").Page) {
  return {
    panBy: (dx: number, dy: number) =>
      page.evaluate(
        ([x, y]) =>
          (
            window as unknown as {
              __app: {
                map: {
                  panBy: (xy: [number, number], opts?: unknown) => void;
                };
              };
            }
          ).__app.map.panBy([x, y], { duration: 0 }),
        [dx, dy],
      ),
    // Store features only: the basemap's own rendered features do not count.
    renderedCount: () =>
      page.evaluate(() =>
        (window as unknown as { __app: { renderedCount: () => number } }).__app.renderedCount(),
      ),
  };
}

test("the shell: the status bar follows a pan and the layer list toggles a label", async ({
  page,
}) => {
  await waitReady(page);
  await page.locator("#file-input").setInputFiles(fixture);
  await expect(page.locator("#summary")).toContainText('"complete"', {
    timeout: 120_000,
  });
  await expect
    .poll(() => shellMap(page).renderedCount(), { timeout: 30_000 })
    .toBeGreaterThan(0);

  // One layer per imported geometry label, with a visibility checkbox.
  await page.locator('[data-tab="layers"]').click();
  const layer = page
    .locator("#layer-list .layer-item")
    .filter({ hasText: "Feature" });
  await expect(layer).toHaveCount(1);

  // The checkbox hides that label's features on the map, and shows them
  // again.
  await layer.locator('input[type="checkbox"]').uncheck();
  await expect.poll(() => shellMap(page).renderedCount()).toBe(0);
  await layer.locator('input[type="checkbox"]').check();
  await expect
    .poll(() => shellMap(page).renderedCount())
    .toBeGreaterThan(0);

  // The status bar reads the viewport: its text changes when the map pans.
  const before = await page.locator("#statusbar").innerText();
  await shellMap(page).panBy(120, 60);
  await expect(page.locator("#statusbar")).not.toHaveText(before);
});

// The basemap checks: the pinned pmtiles source ships in the style, and
// the layer panel's basemap control falls back to the blank background
// when its archive cannot be reached.

/** The page's map style, through the `window.__app` debug handle. */
function styleInfo(page: import("@playwright/test").Page) {
  return page.evaluate(() =>
    (
      window as unknown as {
        __app: {
          map: {
            getStyle: () => {
              sources: Record<string, { url?: string }>;
              layers: { id: string }[];
            };
          };
        };
      }
    ).__app.map.getStyle(),
  );
}

test("the basemap: the pmtiles source ships by default and a dead URL falls back to blank", async ({
  page,
}) => {
  await waitReady(page);

  // On load the style carries a vector source over the pmtiles://
  // protocol (the pinned default archive), with the basemap's layers
  // beneath the imported-features layers. No tile needs to load for any
  // of this to hold.
  await expect
    .poll(async () => (await styleInfo(page)).sources["protomaps"]?.url, {
      timeout: 30_000,
    })
    .toMatch(/^pmtiles:\/\//);
  const style = await styleInfo(page);
  const ids = style.layers.map((l) => l.id);
  const basemapLayer = ids.findIndex((id) => id.startsWith("basemap-"));
  expect(basemapLayer).toBeGreaterThanOrEqual(0);
  // Every basemap layer sits beneath the anchor the store's layers follow.
  const lastBasemap = ids.reduce((at, id, i) => (id.startsWith("basemap-") ? i : at), -1);
  expect(ids.indexOf("anchor-store")).toBeGreaterThan(lastBasemap);

  // The layer panel's basemap control: a pmtiles:// URL input and a
  // local .pmtiles file picker.
  await page.locator('[data-tab="layers"]').click();
  await expect(page.locator("#basemap-url")).toBeVisible();
  await expect(page.locator("#basemap-file")).toHaveCount(1);

  // Pointing it at an unreachable archive falls back to the blank
  // background: the status line reports the failure, the basemap source
  // is gone from the style, and the app keeps working.
  await page
    .locator("#basemap-url")
    .fill("https://invalid.invalid/basemap.pmtiles");
  await page.locator("#basemap-url-apply").click();
  await expect(page.locator("#status")).toContainText("basemap failed", {
    timeout: 30_000,
  });
  const fallback = await styleInfo(page);
  expect(fallback.sources["protomaps"]).toBeUndefined();
  for (const layer of fallback.layers) {
    expect(layer.id.startsWith("basemap-")).toBe(false);
  }

  await page.locator("#console-input").fill("MATCH (n) RETURN count(n) AS nodes");
  await page.locator("#console-run").click();
  await expect(page.locator("#console-results")).toContainText("nodes");
});

// The inspector: clicking a rendered feature reads the stored node back
// into the panel; closing it clears the panel and the highlight.

/** The map, through the `window.__app` debug handle — plus the bits the
 * inspector checks: the canvas cursor, a layer's filter and a page point
 * for a lng/lat (project + the container's page offset). */
function inspectorMap(page: import("@playwright/test").Page) {
  return {
    pagePoint: (lngLat: [number, number]) =>
      page.evaluate(
        ([lng, lat]) => {
          const m = (
            window as unknown as {
              __app: {
                map: {
                  project: (ll: [number, number]) => { x: number; y: number };
                  getContainer: () => {
                    getBoundingClientRect: () => DOMRect;
                  };
                };
              };
            }
          ).__app.map;
          const p = m.project([lng, lat]);
          const r = m.getContainer().getBoundingClientRect();
          return { x: r.left + p.x, y: r.top + p.y };
        },
        lngLat,
      ),
    cursor: () =>
      page.evaluate(
        () =>
          (
            window as unknown as {
              __app: {
                map: { getCanvas: () => { style: { cursor: string } } };
              };
            }
          ).__app.map.getCanvas().style.cursor,
      ),
    highlightedCount: () =>
      page.evaluate(
        () =>
          (
            window as unknown as {
              __app: {
                map: {
                  queryRenderedFeatures: (
                    opts: { layers: string[] },
                  ) => unknown[];
                };
              };
            }
          ).__app.map.queryRenderedFeatures({
            layers: ["features-selected-line", "features-selected-circle"],
          }).length,
      ),
  };
}

test("the inspector: a clicked feature shows the stored node and closes clean", async ({
  page,
}) => {
  await waitReady(page);
  await page.locator("#file-input").setInputFiles(fixture);
  await expect(page.locator("#summary")).toContainText('"complete"', {
    timeout: 120_000,
  });
  await expect
    .poll(() => shellMap(page).renderedCount(), { timeout: 30_000 })
    .toBeGreaterThan(0);

  // Pioneer Tower fills the screen's center after the fit; click it.
  const point = await inspectorMap(page).pagePoint([-122.6775, 45.5185]);
  await page.mouse.move(point.x, point.y);

  // Hovering a feature sets a pointer cursor…
  await expect.poll(() => inspectorMap(page).cursor()).toBe("pointer");

  // …and clicking it populates the inspector: the node's label and the
  // full stored node read back through the store on its key.
  await page.mouse.click(point.x, point.y);
  const inspector = page.locator("#inspector");
  await expect(inspector).toContainText(":Feature");
  await expect(inspector).toContainText("Pioneer Tower");
  await expect(inspector).toContainText("floors");
  await expect(inspector).toContainText("42");
  // The stored node, not just the export's properties: the WKT `geom`
  // never rides along in the GeoJSON export.
  await expect(inspector).toContainText("POLYGON");

  // The selection highlights the clicked feature until deselected.
  await expect
    .poll(() => inspectorMap(page).highlightedCount())
    .toBeGreaterThan(0);

  // Closing clears the panel and the highlight.
  await page.locator("#inspector-close").click();
  await expect(inspector).toContainText("click a feature on the map");
  await expect(inspector).not.toContainText("Pioneer Tower");
  await expect.poll(() => inspectorMap(page).highlightedCount()).toBe(0);
});

// The graph view: the store's nodes and relationships on an NVL canvas,
// over the map; a node click opens the same inspector as a map click.

/** The page's graph-view debug handle (`window.__app`), plus the toggle
 * and the overlay's canvas. */
function graph(page: import("@playwright/test").Page) {
  return {
    nodeCount: () =>
      page.evaluate(
        () =>
          (
            window as unknown as {
              __app: { graphNodeCount: number };
            }
          ).__app.graphNodeCount,
      ),
    nodeLabels: () =>
      page.evaluate(
        () =>
          (
            window as unknown as {
              __app: { graphNodeLabels: string[] };
            }
          ).__app.graphNodeLabels,
      ),
  };
}

test("the graph view: the imported nodes render and leaving it destroys the instance", async ({
  page,
}) => {
  await waitReady(page);
  await page.locator("#file-input").setInputFiles(fixture);
  await expect(page.locator("#summary")).toContainText('"complete"', {
    timeout: 120_000,
  });

  // The summary precedes layer loading. Wait for landed() to refresh
  // the map before computing which features are in the viewport.
  await expect(page.locator("#status")).toContainText("imported downtown-buildings.geojson: complete", {
    timeout: 30_000,
  });
  // Opening the graph view with nothing selected renders the nodes the
  // map has in view on an NVL canvas: the 4 :Feature nodes. (The import's
  // run record has no place and no relationship to them, so it is not
  // part of that picture.)
  await page.locator("#graph-toggle").click();
  await expect(page.locator("#graph-view canvas").first()).toBeVisible();
  await expect.poll(() => graph(page).nodeCount()).toBe(4);
  const labels = await graph(page).nodeLabels();
  expect(labels.filter((l) => l === "Feature")).toHaveLength(4);

  // Leaving it destroys the NVL instance and its interaction handlers:
  // the overlay hides and the debug counts reset.
  await page.locator("#graph-toggle").click();
  await expect(page.locator("#graph-view")).toBeHidden();
  await expect(page.locator("#graph-view canvas")).toHaveCount(0);
  await expect.poll(() => graph(page).nodeCount()).toBe(0);
  await expect(graph(page).nodeLabels()).resolves.toEqual([]);
});

// The basemap render check: the default archive is actually read — at
// least one tile request succeeds — and nothing from its origin lands in
// the console as an error.

/** The default archive's origin (DEFAULT_BASEMAP_URL in src/map.ts). */
const BASEMAP_ORIGIN = "https://data.source.coop";

test("the basemap renders: tiles load from the default archive, no console errors from its origin", { tag: "@live" }, async ({
  page,
}) => {
  const tileStatuses: number[] = [];
  page.on("response", (r) => {
    if (r.url().startsWith(`${BASEMAP_ORIGIN}/`)) tileStatuses.push(r.status());
  });
  const consoleErrors: string[] = [];
  page.on("console", (m) => {
    if (m.type() === "error" && m.text().includes(BASEMAP_ORIGIN)) {
      consoleErrors.push(m.text());
    }
  });

  await waitReady(page);
  await expect
    .poll(() => tileStatuses.filter((s) => s === 200 || s === 206).length, {
      timeout: 60_000,
    })
    .toBeGreaterThan(0);
  expect(consoleErrors).toEqual([]);
});

// The multi-tab store lock: one tab owns the OPFS store; a second shows
// the held state, and its take-over makes it the owner while the first
// reports the loss.

test("the store lock: a second tab takes the store over from the first", async ({
  context,
}) => {
  const one = await context.newPage();
  await waitReady(one);

  // The second tab finds the store held and offers the take-over.
  const two = await context.newPage();
  await two.goto("/?store=workspace");
  await expect(two.locator("#store-lock")).toBeVisible();
  await expect(two.locator("#status")).toContainText("held by another tab");

  // Taking over: the second tab becomes ready…
  await two.locator("#store-take-over").click();
  await expect(two.locator("#store-lock")).toBeHidden();
  await expect(two.locator("#status")).toContainText("ready", {
    timeout: 60_000,
  });

  // …and the first reports it lost the store.
  await expect(one.locator("#status")).toContainText("lost", {
    timeout: 30_000,
  });
});
