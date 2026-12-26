import { test, expect } from "@playwright/test";

test("source credits remain available when the network goes away", async ({page, context}) => {
  await page.goto("/?tour=fixtures-intro&step=1");
  await expect(page.locator("#status")).toContainText("step 1 of 4", { timeout: 45000 });
  await context.setOffline(true);
  await page.locator("#credits summary").focus();
  await page.keyboard.press("Enter");
  const list = page.locator("#credit-list");
  await expect(list).toBeVisible();
  for (const term of ["synthetic inputs", "Building", "WITHIN", "OpenStreetMap", "Protomaps"]) {
    await expect(list).toContainText(term);
  }
});
