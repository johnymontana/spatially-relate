import { test, expect, type Page } from "@playwright/test";

async function open(page: Page, store: string) {
  await page.locator("#store-select").selectOption(store);
  await page.waitForFunction(id => (window as any).__app.currentStore === id, store);
}

async function run(page: Page, query: string, result: string) {
  await page.locator("#console-input").fill(query);
  await page.locator("#console-run").click();
  await expect(page.locator("#console-results td").first()).toHaveText(result);
}

test("public story links omit edits and a sample reset keeps the OPFS project", async ({page}) => {
  await page.goto("/?tour=fixtures-intro&step=3&extra=private#q=CREATE");
  await expect(page.locator("#status")).toContainText("step 3 of 4", {timeout: 30000});
  await page.locator("#console-input").fill("CREATE (n:Private {key:'local-only'})");
  const url = new URL((await page.locator("#story-link").getAttribute("href"))!);
  expect(url.search).toBe("?store=fixtures&tour=fixtures-intro&step=3");
  expect(url.hash).toBe("");
  await page.goto(url.href);
  await expect(page.locator("#status")).toContainText("step 3 of 4", {timeout: 30000});
  await run(page, "MATCH (n:Private) RETURN count(n)", "0");

  await open(page, "workspace");
  await run(page, "CREATE (p:Project {key:'retained'}) RETURN p.key", "retained");
  await page.locator("#storage").click();
  await expect(page.locator("#storage-description")).toContainText("Project · OPFS");
  await expect(page.locator("#reset-sample")).toBeHidden();
  await page.keyboard.press("Escape");
  await open(page, "fixtures");
  await run(page, "CREATE (n:LocalEdit {key:'sample-only'}) RETURN n.key", "sample-only");
  await page.locator("#storage").click();
  await expect(page.locator("#storage-description")).toContainText("Sample · fixtures");
  page.once("dialog", dlg => dlg.accept());
  await page.locator("#reset-sample").click();
  await expect(page.locator("#console-results td")).toHaveCount(0);
  await expect(page.locator("#status")).toContainText("loaded", {timeout: 30000});
  await run(page, "MATCH (n:LocalEdit) RETURN count(n)", "0");
  await open(page, "workspace");
  await page.reload();
  await expect(page.locator("#console-run")).toBeEnabled({timeout: 30000});
  // A story link opens the curated store even after the visitor switched projects.
  await open(page, "workspace");
  await run(page, "MATCH (p:Project) RETURN p.key", "retained");
});
