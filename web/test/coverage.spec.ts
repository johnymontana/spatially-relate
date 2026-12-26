import { readFileSync } from "node:fs";
import { expect, test, type Page } from "@playwright/test";

const root = new URL("../public/stores/fixtures/", import.meta.url);
const fixture = JSON.parse(readFileSync(new URL("manifest.json", root), "utf8"));

/** Exercise lazy loading in CI without downloading any city data. */
async function setup(page: Page) {
  const pack = { ...fixture, bytes: 2_000_000, store: "pdx", revision: "original" };
  await page.context().route("**/stores/pdx/**", route => {
    const file = new URL(route.request().url()).pathname.split("/").pop()!;
    if (file === "manifest.json") return route.fulfill({ json: pack });
    return route.fulfill({ body: readFileSync(new URL(file, root)) });
  });
  await page.goto("/?store=pdx");
  await ready(page);
  return pack;
}

const ready = (page: Page) => page.waitForFunction(() => window.__app?.currentStore === "pdx");
const query = async (page: Page, label = "") => {
  await page.locator("#console-input").fill("MATCH (n" + label + ") RETURN count(n) AS total");
  await page.locator("#console-run").click();
};

test("reopens partial graphs and invalidates an equally sized replacement", async ({ page }) => {
  const pack = await setup(page);
  await query(page, ":Zone");
  await expect(page.locator(".query-scope")).toContainText("Partial pack · 4/10");
  await page.reload();
  await ready(page);
  await expect(page.locator("#pack-info")).toContainText("4/10");
  pack.revision = "replaced";
  await page.reload();
  await ready(page);
  await expect(page.locator("#pack-info")).toContainText("3/10");
  await page.locator("#pack-info").click();
  await expect(page.locator("#pack-summary")).toContainText("replaced");
  await page.locator("#load-all").click();
  await expect(page.locator("#pack-summary")).toContainText("Pack counts verified · 10/10 parts · 50/50 nodes · 32/32 relationships");
});

test("failed and truncated parts show errors, then retry without duplicating rows", async ({ page }) => {
  await setup(page);
  const context = page.context();
  const url = "**/stores/pdx/n-Zone.jsonl*";
  await context.route(url, route => route.abort("internetdisconnected"), { times: 1 });
  await query(page, ":Zone");
  const result = page.locator("#console-results");
  await expect(result).toContainText("Could not load n:Zone");
  await expect(result.locator("table")).toHaveCount(0);
  await page.locator("#pack-info").click();
  await expect(page.locator("#pack-summary tr").filter({ hasText: "n:Zone" })).toContainText("Failed");
  await page.keyboard.press("Escape");
  await page.reload();
  await ready(page);
  await page.locator("#pack-info").click();
  await expect(page.locator("#pack-summary tr").filter({ hasText: "n:Zone" })).toContainText("Failed");
  await page.keyboard.press("Escape");
  const row = readFileSync(new URL("n-Zone.jsonl", root), "utf8").split("\n")[0];
  await context.route(url, route => route.fulfill({ body: row }), { times: 1 });
  await query(page, ":Zone");
  await expect(result).toContainText("read 1, stored 1");
  await query(page, ":Zone");
  await expect(result.locator("td")).toHaveText("2");
  await expect(result).toContainText("Partial pack");
});

test("switching stores during a fetch discards its progress and results", async ({ page }) => {
  await setup(page);
  let resume!: () => void;
  const paused = new Promise<void>(resolve => { resume = resolve; });
  await page.context().route("**/stores/pdx/n-Zone.jsonl*", async route => {
    await paused;
    await route.abort();
  });
  const request = page.context().waitForEvent("request", r => r.url().includes("/pdx/n-Zone"));
  await query(page, ":Zone");
  await request;
  await page.locator("#store-select").selectOption("fixtures");
  await page.waitForFunction(() => window.__app?.currentStore === "fixtures");
  resume();
  await query(page);
  await expect(page.locator(".query-scope")).toContainText("Pack counts verified · 10/10");
  await expect(page.locator("#console-results td")).toHaveText("50");
  await expect(page.locator("#status")).not.toContainText("Zone");
});
