import { existsSync } from "node:fs";
import { test, expect, type Page } from "@playwright/test";

async function noOverflow(page: Page) {
  expect(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth &&
    document.body.scrollWidth <= innerWidth && document.body.scrollHeight <= innerHeight + 1)).toBeTruthy();
}

for (const width of [360, 390, 768, 1440]) {
  test.describe("Map at " + width, () => {
    test.use({ viewport: { width, height: 812 }, hasTouch: true, reducedMotion: "reduce" });
    test("finish a tour, toggle a layer, inspect a result and rotate", async ({page}, info) => {
      const compact = width < 981;
      const errors: string[] = [];
      page.on("pageerror", error => errors.push(error.message));
      await page.goto("/?tour=fixtures-intro&step=1");
      await expect(page.locator("#status")).toContainText("step 1 of 4", {timeout: 45000});
      await noOverflow(page);
      if (compact) {
        await expect(page.locator("#map")).toHaveCSS("width", width + "px");
        const size = page.locator("#sheet-size");
        await size.tap();
        await size.tap();
        await expect(page.locator("#tour-view")).toBeHidden();
        await size.tap();
      }
      for (const n of [2, 3, 4]) {
        await page.locator("#tour-steps li button").nth(n - 1).tap();
        await expect(page.locator("#status")).toContainText("step " + n + " of 4");
      }
      const layers = page.getByRole("tab", {name: "Layers"});
      await layers.tap();
      const buildings = page.locator('#layer-list .layer:has-text("Building") input[type=checkbox]').first();
      const checked = await buildings.isChecked();
      await buildings.tap();
      await expect(buildings).toBeChecked({checked: !checked});
      if (compact) {
        await layers.press("ArrowRight");
        await expect(page.getByRole("tab", {name: "Query"})).toBeFocused();
      }
      const editor = page.getByLabel("Cypher query");
      await editor.fill("MATCH (b:Building) RETURN b, b.geom AS geometry");
      if (compact) {
        await page.setViewportSize({width, height: 428});
        await expect(editor).toBeInViewport({ratio: 0.9});
      }
      await editor.press("Control+Enter");
      const row = page.locator("#console-results tr[data-ref]").first();
      await expect(row).toBeVisible();
      if (compact) await page.setViewportSize({width, height: 812});
      await row.press("Enter");
      await expect(page.locator("#inspector table")).toContainText("key");
      await expect(page.locator("#inspector-close")).toBeFocused();
      await expect(page.locator("#selection-clear")).toContainText("1 selected");
      await noOverflow(page);
      await info.attach("selected", {body: await page.screenshot(), contentType: "image/png"});
      const camera = () => page.evaluate(() => (window as any).__app.map.getCenter().toArray());
      const before = await camera();
      await page.setViewportSize({width: 844, height: 390});
      await expect(page.locator("#selection-clear")).toContainText("1 selected");
      await expect(page.locator("#inspector table")).toContainText("key");
      await noOverflow(page);
      const after = await camera();
      after.forEach((c: number, i: number) => expect(c).toBeCloseTo(before[i], 4));
      await page.keyboard.press("Escape");
      if (compact) await expect(row).toBeFocused();
      await page.locator("#recenter").tap();
      expect(errors).toEqual([]);
    });
  });
}

test("a rotation fits before the visual viewport reports its new height", async ({page}) => {
  // The page hears of the new height one frame after the layout changes. Hold
  // that event back, so the check does not depend on landing inside the frame.
  await page.addInitScript(() => visualViewport!.addEventListener("resize", e => e.stopImmediatePropagation()));
  await page.setViewportSize({width: 360, height: 812});
  await page.goto("/?tour=fixtures-intro&step=1");
  await expect(page.locator("#status")).toContainText("step 1 of 4", {timeout: 45000});
  await page.setViewportSize({width: 844, height: 390});
  expect(await page.evaluate(() => document.body.style.getPropertyValue("--visible-height"))).toBe("812px");
  await noOverflow(page);
});

for (const [tour, label] of [["warehouse", "Room"], ["pdx-walkshed", "Building"]]) {
  test("compact query on " + tour, {tag: tour === "warehouse" ? [] : ["@generated"]}, async ({page}, info) => {
    test.skip(tour !== "warehouse" && !existsSync(new URL("../public/stores/pdx/manifest.json", import.meta.url)));
    await page.setViewportSize({width: 390, height: 844});
    await page.goto("/?tour=" + tour);
    await expect(page.locator("#status")).toContainText("step 1 of", {timeout: 90000});
    await page.getByRole("tab", {name: "Query"}).click();
    await page.locator("#console-input").fill("MATCH (a:" + label + ") RETURN a, a.geom AS full LIMIT 110");
    await page.locator("#console-run").click();
    const rows = page.locator("#console-results tr[data-ref]");
    await expect(rows.last()).toBeVisible({timeout: 30000});
    await rows.last().click();
    await expect(page.locator("#inspector table")).toContainText("key");
    await noOverflow(page);
    await info.attach(tour, {body: await page.screenshot(), contentType: "image/png"});
  });
}
