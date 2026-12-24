/** The schema graph, the store's history and its containment
 * (`npm run test:smoke`), on the committed fixtures store. */

import { readFile } from "node:fs/promises";
import { test, expect, type Page } from "@playwright/test";

interface SchemaApp {
  currentStore: string | null;
  schema: {
    nodes: Array<{ label: string; labels: string[]; count: number }>;
    edges: Array<{ from: string; type: string; to: string; count: number }>;
  };
  runs: Array<{ key: string; tool: string; names: string[]; startedAtMs: number }>;
  soloRun: string | null;
  containment: { label: string; nodes: number; roots: number } | null;
  layers: () => Array<{ id: string; kind: string; name: string; visible: boolean; count: number }>;
  selection: () => Array<{ label: string; key: string }>;
  showTab: (name: string) => void;
}

const handleOf = (page: Page) =>
  page.evaluateHandle(() => (window as unknown as { __app: SchemaApp }).__app);

async function loadApp(page: Page): Promise<void> {
  await page.goto("/?store=fixtures");
  await page.waitForFunction(
    () => (window as unknown as { __app: SchemaApp }).__app?.currentStore === "fixtures",
    null,
    { timeout: 30_000 },
  );
  await page.evaluate(() => (window as unknown as { __app: SchemaApp }).__app.showTab("layers"));
}

test("the schema is drawn as a graph that shows and hides layers", async ({ page }) => {
  await loadApp(page);
  const app = await handleOf(page);
  const schema = await app.evaluate((a) => a.schema);
  // The pack's labels and relationship types, with its counts.
  expect(schema.nodes.map((n) => n.label).sort()).toEqual(
    ["Building", "Connector", "Division", "Place", "Poi", "Zone"].sort(),
  );
  expect(schema.edges.map((e) => `${e.from}-${e.type}-${e.to}:${e.count}`).sort()).toEqual([
    "Building-WITHIN-Zone:6",
    "Connector-SEGMENT-Connector:20",
    "Division-PART_OF-Division:6",
  ]);
  await expect(page.locator("#schema-graph .schema-node")).toHaveCount(6);
  await expect(page.locator("#schema-graph .schema-edge")).toHaveCount(3);

  // WITHIN has no geometry of its own, so its layer starts hidden: the
  // arrow is faint. A click shows it, on the map and in the list.
  const within = page.locator('#schema-graph .schema-edge[data-layer="r:WITHIN"]');
  await expect(within).not.toHaveClass(/\bon\b/);
  // (On its name: the middle of a curved arrow's box is empty space.)
  await within.locator("text").click();
  await expect(page.locator('#schema-graph .schema-edge[data-layer="r:WITHIN"]')).toHaveClass(/\bon\b/);
  const layer = await app.evaluate((a) => a.layers().find((l) => l.id === "r:WITHIN"));
  expect(layer?.visible).toBe(true);
  expect(layer?.count).toBe(6);

  // A label: the Zone layer goes off, and comes back.
  const zone = page.locator('#schema-graph .schema-node[data-layer="n:Zone"]');
  await zone.locator("circle").click();
  expect(await app.evaluate((a) => a.layers().find((l) => l.id === "n:Zone")?.visible)).toBe(false);
  await page.locator('#schema-graph .schema-node[data-layer="n:Zone"] circle').click();
  expect(await app.evaluate((a) => a.layers().find((l) => l.id === "n:Zone")?.visible)).toBe(true);
});

test("the store's run records are its pipeline, and a run shows only what it names", async ({
  page,
}) => {
  await loadApp(page);
  const app = await handleOf(page);
  await page.locator("#lineage-section > summary").click();
  await expect(page.locator("#lineage .lineage-run")).toHaveCount(8);
  const runs = await app.evaluate((a) => a.runs);
  // In the order they ran.
  expect(runs.map((r) => r.startedAtMs)).toEqual([...runs.map((r) => r.startedAtMs)].sort((a, b) => a - b));
  const zoning = runs.find((r) => r.tool === "geo-import" && r.names.includes("Zone"));
  expect(zoning).toBeTruthy();
  const before = await app.evaluate((a) => a.layers().filter((l) => l.visible).map((l) => l.id));

  await page.locator(`#lineage .lineage-run[data-run="${zoning!.key}"]`).click();
  await page.waitForFunction(
    (key) => (window as unknown as { __app: SchemaApp }).__app.soloRun === key,
    zoning!.key,
  );
  expect(await app.evaluate((a) => a.layers().filter((l) => l.visible).map((l) => l.id))).toEqual([
    "n:Zone",
  ]);
  await expect(page.locator(`#lineage .lineage-run[data-run="${zoning!.key}"]`)).toHaveClass(/solo/);

  // Clicking it again puts back what was showing.
  await page.locator(`#lineage .lineage-run[data-run="${zoning!.key}"]`).click();
  await page.waitForFunction(() => (window as unknown as { __app: SchemaApp }).__app.soloRun === null);
  expect(await app.evaluate((a) => a.layers().filter((l) => l.visible).map((l) => l.id))).toEqual(before);
});

test("containment is an icicle: a box per division, a click selects it", async ({ page }) => {
  await loadApp(page);
  const app = await handleOf(page);
  await expect(page.locator("#containment")).toBeVisible();
  await page.locator("#containment > summary").click();
  await expect(page.locator("#icicle .icicle-cell")).toHaveCount(7);
  const found = await app.evaluate((a) => a.containment);
  expect(found).toEqual({ label: "Division", nodes: 7, roots: 1 });
  // The root holds every other division, directly or not.
  const depth = await page.locator("#icicle .icicle-cell").evaluateAll((cells) =>
    cells.map((c) => {
      let d = 0;
      for (let p = c.parentElement; p && p.id !== "icicle"; p = p.parentElement) {
        if (p.classList.contains("icicle-node")) d += 1;
      }
      return d;
    }),
  );
  expect(Math.min(...depth)).toBe(1);
  expect(Math.max(...depth)).toBeGreaterThan(2);
  await page.locator("#icicle .icicle-cell").nth(1).click();
  await page.waitForFunction(
    () => (window as unknown as { __app: SchemaApp }).__app.selection().length === 1,
  );
  expect((await app.evaluate((a) => a.selection()))[0].label).toBe("Division");
  await expect(page.locator("#inspector")).toContainText("Division");
});

test("the layers pane looks right", async ({ page }) => {
  await loadApp(page);
  await page.locator("#containment > summary").click();
  await page.locator("#lineage-section > summary").click();
  await page.waitForTimeout(600);
  await page.locator("#schema-graph").screenshot({ path: "test-results/schema-graph.png" });
  await page.locator("#containment").screenshot({ path: "test-results/icicle.png" });
});

test("the story of how the store was built shows each run's own layers", async ({ page }) => {
  await page.goto("/?tour=lineage&step=1");
  await page.waitForFunction(
    () => (window as unknown as { __app: SchemaApp }).__app?.currentStore === "fixtures",
    null,
    { timeout: 30_000 },
  );
  const app = await handleOf(page);
  type Step = { error: string | null; rows: Array<Record<string, unknown>> } | null;
  const run = (step: number) =>
    app.evaluate(
      (a, n) =>
        (a as unknown as { runTourStep: (id: string, n: number) => Promise<Step> }).runTourStep(
          "lineage",
          n,
        ),
      step,
    );
  const shown = () =>
    app.evaluate((a) =>
      a
        .layers()
        .filter((l) => l.visible)
        .map((l) => l.id)
        .sort(),
    );
  await expect(page.locator("#status")).toContainText("step 1 of 5");
  // The transportation run: junctions and their arcs, and nothing else.
  expect((await run(1))?.rows).toHaveLength(1);
  expect(await shown()).toEqual(["n:Connector", "n:Junction", "r:SEGMENT"]);
  // The zoning import.
  await run(2);
  expect(await shown()).toEqual(["n:Zone"]);
  // The enrichment: what it read and what it wrote.
  await run(3);
  expect(await shown()).toEqual(["n:Building", "n:Zone", "r:WITHIN"]);
  // Leaving the run puts the layers back under the step's own directives.
  await run(4);
  expect(await app.evaluate((a) => a.soloRun)).toBeNull();
  expect(await shown()).toContain("n:Place");
});

test("download the ontology of the active pack", async ({ page }) => {
  await loadApp(page);
  const pending = page.waitForEvent("download");
  await page.locator("#export-ontology").click();
  const download = await pending;
  expect(download.suggestedFilename()).toBe("fixtures.ontology.json");
  const doc = JSON.parse(await readFile(await download.path(), "utf8"));
  expect(doc.id).toBe("spatially-relate-fixtures");
  expect(doc.nodes.Building.properties.loc.type).toBe("POINT");
  expect(doc.relationships.WITHIN.from.node).toBe("Building");
});
