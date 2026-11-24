/** The shared selection and the graph view grown from it
 * (`npm run test:smoke`), on the committed fixtures store: a lasso on the
 * map, the result table and the graph view all read and write one set of
 * stored nodes, and the graph view shows that set with its relationships
 * — or, with nothing selected, what the map has in view — never "the
 * first N nodes of the store". */

import { test, expect, type Page } from "@playwright/test";

interface Ref {
  label: string;
  key: string;
}

interface SelApp {
  currentStore: string | null;
  map: {
    getBounds(): { getWest(): number; getEast(): number; getSouth(): number; getNorth(): number };
    querySourceFeatures(source: string): unknown[];
    getSource(id: string): { _data?: unknown; serialize(): { data: GeoJSON.FeatureCollection } };
    project(at: [number, number]): { x: number; y: number };
  };
  layers: () => Array<{ id: string; kind: string; name: string; visible: boolean; count: number }>;
  client: {
    nodeLayer: (label: string) => Promise<{ features: GeoJSON.Feature[] }>;
    rows: (cypher: string, params?: Record<string, unknown>) => Promise<Array<Record<string, unknown>>>;
  };
  selection: () => Ref[];
  select: (refs: Ref[]) => void;
  selectWithin: (ring: number[][]) => number;
  graphNodeCount: number;
  graphRelCount: number;
  graphNodeLabels: string[];
  graphFrom: string | null;
  graphPinned: boolean;
  graphPositions: () => Array<{ id: string; x: number; y: number }>;
  showTab: (name: string) => void;
}

const handleOf = (page: Page) =>
  page.evaluateHandle(() => (window as unknown as { __app: SelApp }).__app);

async function loadApp(page: Page): Promise<void> {
  await page.goto("/?store=fixtures");
  await page.waitForFunction(
    () => (window as unknown as { __app: SelApp }).__app?.currentStore === "fixtures",
    null,
    { timeout: 30_000 },
  );
}

test("a lasso selects what it holds, and the map rings it", async ({ page }) => {
  await loadApp(page);
  const app = await handleOf(page);
  const out = await app.evaluate((a) => {
    const b = a.map.getBounds();
    const [w, e, s, n] = [b.getWest(), b.getEast(), b.getSouth(), b.getNorth()];
    const visible = a
      .layers()
      .filter((l) => l.kind === "node" && l.visible)
      .reduce((sum, l) => sum + l.count, 0);
    // Around the whole view, then around its western half.
    const all = a.selectWithin([[w, s], [e, s], [e, n], [w, n], [w, s]]);
    const mid = (w + e) / 2;
    const half = a.selectWithin([[w, s], [mid, s], [mid, n], [w, n], [w, s]]);
    return { visible, all, half, selected: a.selection().length };
  });
  expect(out.all).toBeGreaterThan(5);
  expect(out.all).toBeLessThanOrEqual(out.visible);
  expect(out.half).toBeGreaterThan(0);
  expect(out.half).toBeLessThan(out.all);
  expect(out.selected).toBe(out.half);
  await expect(page.locator("#selection-clear")).toHaveText(`${out.half} selected ✕`);
  // Clearing empties it everywhere.
  await page.locator("#selection-clear").click();
  expect(await app.evaluate((a) => a.selection().length)).toBe(0);
  await expect(page.locator("#selection-clear")).toBeHidden();
});

test("the graph view grows from the selection, pinned to the map", async ({ page }) => {
  await loadApp(page);
  const app = await handleOf(page);
  // Two buildings far apart east to west, and what they are related to.
  const picked = await app.evaluate(async (a) => {
    const rows = await a.client.rows(
      "MATCH (b:Building)-[r]-() WITH b, count(r) AS degree WHERE degree > 0 " +
        "RETURN b.key AS key, b.loc.longitude AS lon, degree ORDER BY lon",
    );
    const west = rows[0];
    const east = rows[rows.length - 1];
    a.select([
      { label: "Building", key: String(west.key) },
      { label: "Building", key: String(east.key) },
    ]);
    return {
      west: String(west.key),
      east: String(east.key),
      degrees: Number(west.degree) + Number(east.degree),
    };
  });
  await page.locator("#graph-toggle").click();
  await page.waitForFunction(() => (window as unknown as { __app: SelApp }).__app.graphNodeCount > 0);
  const graph = await app.evaluate(async (a, keys) => {
    const ids = await a.client.rows(
      "MATCH (b:Building) WHERE b.key IN $keys RETURN id(b) AS id, b.key AS key",
      { keys: [keys.west, keys.east] },
    );
    const idOf = (key: string) => String(ids.find((r) => r.key === key)!.id);
    const at = (id: string) => a.graphPositions().find((p) => p.id === id)!;
    return {
      from: a.graphFrom,
      pinned: a.graphPinned,
      nodes: a.graphNodeCount,
      rels: a.graphRelCount,
      west: at(idOf(keys.west)),
      east: at(idOf(keys.east)),
    };
  }, picked);
  expect(graph.from).toBe("selection");
  expect(graph.pinned).toBe(true);
  // The two buildings and at least one thing each is related to.
  expect(graph.nodes).toBeGreaterThan(2);
  expect(graph.rels).toBeGreaterThan(0);
  expect(graph.rels).toBeLessThanOrEqual(picked.degrees);
  // Pinned: the western building is left of the eastern one, as on the map.
  expect(graph.west.x).toBeLessThan(graph.east.x);
  await expect(page.locator("#graph-info")).toContainText("the selection and what it is related to");

  // The other layout of the same graph: topology alone.
  await page.locator("#graph-pin").uncheck();
  await page.waitForFunction(
    () => (window as unknown as { __app: SelApp }).__app.graphPinned === false,
  );
  expect(await app.evaluate((a) => a.graphNodeCount)).toBe(graph.nodes);
  await page.locator("#graph-toggle").click();
  expect(await app.evaluate((a) => a.graphNodeCount)).toBe(0);
  await expect(page.locator("#graph-bar")).toBeHidden();
});

test("with nothing selected the graph view shows the map in view", async ({ page }) => {
  await loadApp(page);
  const app = await handleOf(page);
  await page.locator("#graph-toggle").click();
  await page.waitForFunction(() => (window as unknown as { __app: SelApp }).__app.graphNodeCount > 0);
  const graph = await app.evaluate((a) => ({
    from: a.graphFrom,
    nodes: a.graphNodeCount,
    rels: a.graphRelCount,
    labels: [...new Set(a.graphNodeLabels)].sort(),
    visible: a
      .layers()
      .filter((l) => l.kind === "node" && l.visible)
      .map((l) => l.name)
      .sort(),
  }));
  expect(graph.from).toBe("view");
  expect(graph.nodes).toBeGreaterThan(5);
  expect(graph.rels).toBeGreaterThan(0);
  // What is drawn in view is in the graph, and nothing of a hidden layer
  // that has a place of its own.
  expect(graph.labels).toContain("Building");
  expect(graph.visible).toContain("Building");
  expect(graph.labels).not.toContain("Division");
  await expect(page.locator("#graph-info")).toContainText("the map in view");
});

test("a result row that returns a node selects it", async ({ page }) => {
  await loadApp(page);
  const app = await handleOf(page);
  await app.evaluate((a) => a.showTab("query"));
  await page.locator("#console-input").fill("MATCH (b:Building) RETURN b ORDER BY b.key LIMIT 3");
  await page.locator("#console-run").click();
  const rows = page.locator("#console-results tr[data-ref]");
  await expect(rows).toHaveCount(3);
  await rows.nth(1).click();
  const selected = await app.evaluate((a) => a.selection());
  expect(selected).toHaveLength(1);
  expect(selected[0].label).toBe("Building");
  await expect(rows.nth(1)).toHaveClass(/selected/);
  await expect(rows.nth(0)).not.toHaveClass(/selected/);
  // Shift adds another.
  await rows.nth(2).click({ modifiers: ["Shift"] });
  expect(await app.evaluate((a) => a.selection().length)).toBe(2);
});

test("the search box finds names, draws the hits by how well they match, and selects them", async ({
  page,
}) => {
  await loadApp(page);
  const app = await handleOf(page);
  // A name the store really has, and a word out of the middle of it.
  const name = await app.evaluate(
    async (a) =>
      String(
        (
          await a.client.rows(
            "MATCH (p:Place) WHERE p.name CONTAINS ' ' RETURN p.name AS name ORDER BY name LIMIT 1",
          )
        )[0].name,
      ),
  );
  const word = name.split(" ")[1].toLowerCase();
  await page.locator("#find-input").fill(name);
  await page.locator("#find-input").press("Enter");
  await expect(page.locator("#console-results tr[data-ref]").first()).toContainText(name);
  type Hit = { label: string; key: string; name: string; score: number; at: unknown };
  const exact = await app.evaluate(
    (a) => (a as unknown as { hits: () => Hit[] }).hits(),
  );
  // The name itself matches fully.
  expect(exact[0].name).toBe(name);
  expect(exact[0].score).toBe(1);

  await page.locator("#find-input").fill(word);
  await page.locator("#find-input").press("Enter");
  await expect(page.locator("#console-stats")).toContainText(`“${word}”`);
  const hits = await app.evaluate((a) => (a as unknown as { hits: () => Hit[] }).hits());
  expect(hits.length).toBeGreaterThan(0);
  for (const h of hits) expect(h.name.toLowerCase()).toContain(word);
  // Best first, and a partial match is worth less than the whole name.
  expect(hits.map((h) => h.score)).toEqual([...hits.map((h) => h.score)].sort((x, y) => y - x));
  expect(hits[0].score).toBeLessThan(1);
  const drawn = await app.evaluate(
    (a) => (a as unknown as { resultCount: number }).resultCount,
  );
  expect(drawn).toBe(hits.filter((h) => h.at).length);

  // One click selects every hit; the graph view then grows from them.
  await page.locator("#find-select").click();
  expect((await app.evaluate((a) => a.selection())).length).toBe(hits.length);
  await page.locator("#graph-toggle").click();
  await page.waitForFunction(() => (window as unknown as { __app: SelApp }).__app.graphNodeCount > 0);
  expect(await app.evaluate((a) => a.graphFrom)).toBe("selection");
});
