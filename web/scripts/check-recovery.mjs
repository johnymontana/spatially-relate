import assert from "node:assert/strict";
import { expect } from "@playwright/test";
import { checkpoint, expectedRows } from "../../examples/worker-quickstart/checkpoints.js";

const ok = { status: "window", nextOffset: 2, skipped: 0, warnings: [] };
assert.equal(checkpoint(ok, 0), 2);
for (const changes of [{ status: "capacity" }, { status: "failed" }, { status: "dry-run" },
  { skipped: 1 }, { warnings: ["invalid"] }, { ontologyWarning: "retry" }, { nextOffset: 0 }]) {
  assert.throws(() => checkpoint({ ...ok, ...changes }, 0));
}
assert.throws(() => expectedRows(Buffer.from("id,kind,lon,lat\nA,sign,0,0\nA,sign,1,1")), /duplicate/);

export async function checkRecovery(page) {
  const click = id => page.locator("#" + id).click();
  const status = text => expect(page.locator("#state")).toContainText(text, { timeout: 15_000 });
  const download = page.locator("#download");
  const read = () => download.evaluate(async a => (await fetch(a.href)).json());
  const plan = async () => {
    await click("plan");
    await status("Planned. No writes.");
    await expect(page.locator("#events")).toContainText("SHA-256");
  };
  const run = async count => {
    await click("run");
    await status("Verified " + count + " assets after export and reopen.");
    await expect(download).toBeVisible();
    return read();
  };
  await page.locator("summary").click();
  await plan();
  const reference = await run(6);
  assert.deepEqual(reference.features.map(f => f.id), ["A1", "B2", "C3", "D4", "E5", "F6"]);
  await click("close");
  await status("Closed.");
  await plan();
  await click("queue");
  await status("Queued spatial operation cancelled");
  await status("0 rows committed");
  await click("fault");
  await status("Injected failure");
  await status("1 checked windows · 2 rows committed · next offset 2");
  await expect(download).toBeHidden();
  await expect(page.locator("#events")).toContainText("Stored now · 2 assets");
  assert.deepEqual(await run(6), reference);
  await expect(page.locator("#events")).toContainText("committed 2 rows · cumulative 6");
  await click("close");
  await plan();
  await click("run");
  await click("cancel");
  await status(/cancelled|aborted/i);
  await expect(download).toBeHidden();
  assert.deepEqual(await run(6), reference);
  await click("east");
  await status("Plan again");
  await expect(download).toBeHidden();
  await expect(page.locator("#run")).toBeDisabled();
  await plan();
  assert.deepEqual((await run(4)).features.map(f => f.id), ["A1", "C3", "E5", "F6"]);
  await click("close");
  await plan();
  const upload = { name: "picked.csv", mimeType: "text/csv",
    buffer: Buffer.from("id,kind,lon,lat\nL9,pump,-122.67,45.52\nP8,sign,-122.665,45.515") };
  await page.locator("#file").setInputFiles(upload);
  await status("Plan again");
  await expect(page.locator("#run")).toBeDisabled();
  await plan();
  assert.deepEqual((await run(2)).features.map(f => f.properties.kind), ["pump", "sign"]);
  await page.locator("#features").fill("1");
  await plan();
  await click("run");
  await status("maxFeatures");
  await status("0 rows committed");
  await expect(download).toBeHidden();
  await page.locator("#transfer").fill("1");
  await click("plan");
  await status("maxTransferBytes");
  await expect(page.locator("#run")).toBeDisabled();
  await click("close");
  await status("Closed.");
}
