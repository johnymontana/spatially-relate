import { existsSync, readFileSync } from "node:fs";
import { test, expect } from "@playwright/test";

const path = new URL("../public/stores/pdx/manifest.json", import.meta.url);

interface Portland {
  currentStore: string;
  resultCount: number;
  runTourStep: (id: string, step: number) => Promise<{
    rows: Record<string, unknown>[];
    error: string | null;
  } | null>;
}

test("Portland walk shows actual bands and switches geometry by building key", { tag: "@generated" }, async ({ page }) => {
  test.skip(!existsSync(path), "build_data.sh pdx supplies the large example");
  test.setTimeout(240_000);
  const { walkshed } = JSON.parse(readFileSync(path, "utf8"));
  expect(walkshed.footprints).toBe(walkshed.stored);
  await page.goto("/?store=pdx");
  await page.waitForFunction(() => (window as unknown as { __app: Portland }).__app?.currentStore === "pdx",
    null, { timeout: 90_000 });
  const app = await page.evaluateHandle(() => (window as unknown as { __app: Portland }).__app);
  const step = (i: number) => app.evaluate((a, n) => a.runTourStep("pdx-walkshed", n), i);
  const bands = await step(0);
  expect(bands?.error).toBeNull();
  const values = bands!.rows.filter(r => r.origin === walkshed.originKey);
  expect(values.map(r => r.seconds)).toEqual([600, 900]);
  expect(values[1].reachedBy).toBe(Number(values[0].assignedHere) + Number(values[1].assignedHere));
  const panel = page.locator("#tour-steps li.active .walk-audit");
  await expect(panel.locator("td span")).toHaveCount(4);
  const coffee = await step(2);
  expect(coffee?.error).toBeNull();
  expect(coffee!.rows[0].origin).toBe(walkshed.originKey);
  const result = await step(3);
  expect(result?.error).toBeNull();
  await expect(panel).toContainText(walkshed.footprints + " footprints");
  expect(await app.evaluate(a => a.resultCount)).toBe(walkshed.differences.length);
  const diff = walkshed.differences.find((d: { hypotheticalDoor: number[] | null }) => d.hypotheticalDoor);
  if (diff) {
    await panel.locator("select").first().selectOption(diff.key);
    await panel.locator("select").last().selectOption("point");
    expect(await app.evaluate(a => a.resultCount)).toBe(1);
    await expect(panel).toContainText("No entrance is recorded");
    await panel.locator("button").click();
    await expect(panel).toContainText("unverified", { timeout: 90_000 });
  }
});

test("Portland counts distinguish a partial graph, a full pack and a sampled source", { tag: "@generated" }, async ({ page }) => {
  test.skip(!existsSync(path), "build_data.sh pdx supplies the large example");
  test.setTimeout(360_000);
  const pack = JSON.parse(readFileSync(path, "utf8"));
  await page.goto("/?store=pdx");
  await page.waitForFunction(() => window.__app?.currentStore === "pdx", null, { timeout: 90_000 });
  const scope = page.locator(".query-scope");
  await page.locator("#console-input").fill("MATCH (n) RETURN count(n) AS total");
  await page.locator("#console-run").click();
  await expect(scope).toContainText("Partial pack");
  await page.locator("#pack-info").click();
  const summary = page.locator("#pack-summary");
  await expect(summary).toContainText("decoded input");
  await page.locator("#load-all").click();
  await expect(summary).toContainText("Pack counts verified", { timeout: 240_000 });
  for (const count of [pack.nodes, pack.relationships]) {
    const total = count.toLocaleString("en-US");
    await expect(summary).toContainText(total + "/" + total);
  }
  if (pack.timetable.state === "partial") await expect(summary).toContainText("Sampled timetable");
  await page.keyboard.press("Escape");
  // Results keep their own scope until they are rerun.
  await expect(scope).toContainText("Partial pack");
  await page.locator("#console-run").click();
  await expect(scope).toContainText("Pack counts verified");
});
