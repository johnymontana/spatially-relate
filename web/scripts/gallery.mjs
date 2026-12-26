// Photograph each story for the gallery: `npm run gallery`.
//
// Opens every tour at its cover step in a real browser (the installed
// Chrome, as the browser tests do) and saves the map as
// public/gallery/<tour id>.jpg, 480 by 300. A tour whose store pack is
// not built here is skipped and keeps the picture it had; only the two
// committed packs (fixtures, warehouse) can be photographed on a fresh
// checkout. Pass tour ids to photograph only those.

import { spawn } from "node:child_process";
import { existsSync, mkdirSync } from "node:fs";
import { join } from "node:path";
import { chromium } from "@playwright/test";

const root = new URL("..", import.meta.url).pathname;
const PORT = 5197;
const only = process.argv.slice(2);

const server = spawn("npx", ["vite", "--port", String(PORT), "--strictPort"], {
  cwd: root,
  stdio: "ignore",
});
const stop = () => server.kill();
process.on("exit", stop);

async function up() {
  for (let i = 0; i < 120; i++) {
    try {
      if ((await fetch(`http://localhost:${PORT}/`)).ok) return;
    } catch {
      // not yet
    }
    await new Promise((r) => setTimeout(r, 500));
  }
  throw new Error("the dev server did not start");
}

await up();
mkdirSync(join(root, "public", "gallery"), { recursive: true });
const browser = await chromium.launch(process.env.CHROME_BIN
  ? { executablePath: process.env.CHROME_BIN } : { channel: "chrome" });
// Half scale: the page lays out at 1280 wide and the picture is 480.
const page = await browser.newPage({
  viewport: { width: 1280, height: 760 },
  deviceScaleFactor: 0.5,
});
await page.goto(`http://localhost:${PORT}/?store=fixtures`);
await page.waitForFunction(() => window.__app?.tours?.length > 0);
const tours = await page.evaluate(() =>
  window.__app.tours.map((t) => ({ id: t.id, store: t.store, cover: t.cover ?? 0, steps: t.steps.length })),
);

let made = 0;
for (const tour of tours) {
  if (only.length > 0 && !only.includes(tour.id)) continue;
  if (!existsSync(join(root, "public", "stores", tour.store, "manifest.json"))) {
    console.log(`skip ${tour.id}: the ${tour.store} pack is not built here`);
    continue;
  }
  await page.goto(`http://localhost:${PORT}/?tour=${tour.id}&step=${tour.cover + 1}&embed=1`);
  try {
    await page.waitForFunction(
      (n) => document.getElementById("status")?.textContent?.includes(`step ${n} of`),
      tour.cover + 1,
      { timeout: 180_000 },
    );
  } catch {
    console.log(`skip ${tour.id}: its cover step did not finish`);
    continue;
  }
  // Tools animate and tiles stream: let the picture settle.
  await page.waitForTimeout(4000);
  const box = await page.locator("#map").boundingBox();
  // A 16:10 window from the middle of the map.
  const width = Math.min(box.width, 960);
  const height = Math.min(box.height, 600);
  await page.screenshot({
    path: join(root, "public", "gallery", `${tour.id}.jpg`),
    type: "jpeg",
    quality: 72,
    clip: {
      x: box.x + (box.width - width) / 2,
      y: box.y + (box.height - height) / 2,
      width,
      height,
    },
  });
  made += 1;
  console.log(`ok   ${tour.id} (step ${tour.cover + 1} of ${tour.steps})`);
}
await browser.close();
stop();
console.log(`${made} pictures in public/gallery/`);
