// Photograph each rendered notebook for the site's gallery:
//
//   quarto render examples/site --execute
//   node examples/tools/site_thumbs.mjs            # every notebook
//   node examples/tools/site_thumbs.mjs 17 20      # only these
//
// Serves the rendered site (examples/site/_site) on a local port, opens each
// notebook page in a real browser (the installed Chrome, as the app's own
// gallery script does: web/scripts/gallery.mjs) and saves a picture of one of
// its outputs as examples/site/thumbs/NN.jpg: 480 by 300, under 40 KB. Those
// files are committed; gallery.qmd shows them.
//
// Which output: the one named for the notebook in PICKS below, else the
// largest figure, map or widget on the page, else its first result table.
// A notebook whose page is not in the rendered site is skipped and keeps
// the picture it had.
//
// Playwright comes from web/node_modules (`npm ci` in web/); nothing else is
// needed.

import { createServer } from "node:http";
import { createRequire } from "node:module";
import { existsSync, mkdirSync, readdirSync, readFileSync, statSync, writeFileSync } from "node:fs";
import { extname, join, normalize, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const here = fileURLToPath(new URL(".", import.meta.url));
const repo = resolve(here, "..", "..");
const site = join(repo, "examples", "site", "_site");
const out = join(repo, "examples", "site", "thumbs");

const WIDTH = 480;
const HEIGHT = 300;
const MAX_BYTES = 40_000;
const SHARPNESS = 2; // device pixels per page pixel when photographing

// Per notebook, where the default (the largest visual output) is not the
// most telling one. `nth` counts the page's visual outputs from 0 in page
// order; `table` takes the nth result table. `fit` is "cover" (fill the
// picture and crop, the default for a figure), "contain" (the whole output,
// with margins) or "actual" (page size, cropped: the default for a table);
// `anchor` says which part a crop keeps (default: the centre; a table's top
// left). `crop` keeps a part of the output before any of that: [left, top,
// right, bottom] as shares of its width and height.
const PICKS = {
  "05": { fit: "contain" }, // the colour bar's ends
  "06": { table: 1 }, // DuckDB's spatial join, not the category counts before it
  "07": { fit: "contain" },
  "12": { fit: "contain" }, // two panels: the plan and the space-time view
  "15": { crop: [0.335, 0, 0.665, 1], fit: "contain" }, // the middle of three panels
  "16": { fit: "contain" }, // two panels
  "17": { fit: "contain" }, // the two walks and their profiles
  "20": { fit: "contain" }, // the two maps of misses
  "21": { fit: "contain" },
  "22": { nth: 0, fit: "contain" }, // the two routes through the fork
  "23": { fit: "contain" },
};

const TYPES = {
  ".html": "text/html; charset=utf-8",
  ".js": "text/javascript",
  ".mjs": "text/javascript",
  ".css": "text/css",
  ".json": "application/json",
  ".png": "image/png",
  ".jpg": "image/jpeg",
  ".svg": "image/svg+xml",
  ".wasm": "application/wasm",
  ".woff": "font/woff",
  ".woff2": "font/woff2",
};

/** A static file server for the rendered site, on a free local port. */
function serve(root) {
  const server = createServer((request, response) => {
    const path = normalize(decodeURIComponent(new URL(request.url, "http://localhost").pathname));
    let file = join(root, path);
    if (!file.startsWith(root)) {
      response.writeHead(403).end();
      return;
    }
    if (existsSync(file) && statSync(file).isDirectory()) file = join(file, "index.html");
    if (!existsSync(file)) {
      response.writeHead(404).end();
      return;
    }
    response.writeHead(200, { "content-type": TYPES[extname(file)] || "application/octet-stream" });
    response.end(readFileSync(file));
  });
  return new Promise((done) => server.listen(0, "127.0.0.1", () => done(server)));
}

if (!existsSync(join(site, "notebooks"))) {
  console.error(`no rendered site at ${site}: run \`quarto render examples/site --execute\` first`);
  process.exit(1);
}
let chromium;
try {
  ({ chromium } = createRequire(join(repo, "web", "package.json"))("@playwright/test"));
} catch {
  console.error("Playwright is not installed: run `npm ci` in web/");
  process.exit(1);
}

const only = process.argv.slice(2);
const pages = readdirSync(join(site, "notebooks"))
  .filter((name) => /^\d\d-.*\.html$/.test(name))
  .sort()
  .filter((name) => only.length === 0 || only.includes(name.slice(0, 2)));
for (const number of only) {
  if (!pages.some((name) => name.startsWith(number))) console.log(`skip ${number}: no rendered page for it`);
}

const server = await serve(site);
const base = `http://127.0.0.1:${server.address().port}`;
mkdirSync(out, { recursive: true });
const browser = await chromium.launch(process.env.CHROME_BIN
  ? { executablePath: process.env.CHROME_BIN } : { channel: "chrome" });
// Twice the page's pixels, so a figure scaled down to 480 stays sharp.
const context = await browser.newContext({ viewport: { width: 1280, height: 1000 }, deviceScaleFactor: SHARPNESS });
const darkroom = await context.newPage(); // a blank page whose canvas does the resizing

/** Mark the page's candidate outputs and describe them. A visual output is
 * a cell output holding an image, a canvas, a frame or a drawing of some
 * size; tables are listed apart. */
function survey() {
  const visual = [];
  const tables = [];
  for (const output of document.querySelectorAll(".cell-output-display, .cell-output")) {
    if (output.closest("[data-thumb]") || output.querySelector("[data-thumb]")) continue;
    const box = output.getBoundingClientRect();
    if (box.width < 200 || box.height < 120) continue;
    const subject = [...output.querySelectorAll("img, canvas, iframe, svg, video")].find((el) => {
      const b = el.getBoundingClientRect();
      return b.width >= 200 && b.height >= 120;
    });
    if (subject) {
      // A frame or a lone image is its own picture; a widget is the whole output.
      const target = subject.tagName === "IMG" || subject.tagName === "IFRAME" ? subject : output;
      target.dataset.thumb = `visual-${visual.length}`;
      const b = target.getBoundingClientRect();
      visual.push({ kind: subject.tagName.toLowerCase(), width: Math.round(b.width), height: Math.round(b.height) });
    } else if (output.querySelector("table")) {
      const table = output.querySelector("table");
      table.dataset.thumb = `table-${tables.length}`;
      const b = table.getBoundingClientRect();
      tables.push({ kind: "table", width: Math.round(b.width), height: Math.round(b.height) });
    }
  }
  return { visual, tables };
}

/** Draw a PNG onto a 480 by 300 canvas and return it as a JPEG, at the
 * highest quality that keeps it under the size limit. */
async function develop(png, { fit, anchor, crop }) {
  return darkroom.evaluate(
    async ({ data, WIDTH, HEIGHT, MAX_BYTES, SHARPNESS, fit, anchor, crop }) => {
      let image = new Image();
      image.src = `data:image/png;base64,${data}`;
      await image.decode();
      if (crop) {
        const part = document.createElement("canvas");
        part.width = Math.round(image.width * (crop[2] - crop[0]));
        part.height = Math.round(image.height * (crop[3] - crop[1]));
        part.getContext("2d").drawImage(image, -image.width * crop[0], -image.height * crop[1]);
        image = part;
      }
      const canvas = document.createElement("canvas");
      canvas.width = WIDTH;
      canvas.height = HEIGHT;
      const pen = canvas.getContext("2d");
      pen.fillStyle = "#ffffff";
      pen.fillRect(0, 0, WIDTH, HEIGHT);
      pen.imageSmoothingQuality = "high";
      const cover = Math.max(WIDTH / image.width, HEIGHT / image.height);
      const contain = Math.min(WIDTH / image.width, HEIGHT / image.height);
      // "actual" is one page pixel to one picture pixel: text stays the
      // size it is on the page, and whatever does not fit is cut off.
      const scale = fit === "actual" ? 1 / SHARPNESS : fit === "contain" ? contain : cover;
      const w = image.width * scale;
      const h = image.height * scale;
      const margin = fit === "actual" ? 10 : 0;
      const x = anchor.includes("left") ? margin : anchor.includes("right") ? WIDTH - w : (WIDTH - w) / 2;
      const y = anchor.includes("top") ? margin : anchor.includes("bottom") ? HEIGHT - h : (HEIGHT - h) / 2;
      pen.drawImage(image, x, y, w, h);
      let quality = 0.82;
      let jpeg = canvas.toDataURL("image/jpeg", quality);
      while (jpeg.length * 0.75 > MAX_BYTES && quality > 0.3) {
        quality -= 0.06;
        jpeg = canvas.toDataURL("image/jpeg", quality);
      }
      return { jpeg: jpeg.split(",")[1], quality: Math.round(quality * 100) };
    },
    { data: png.toString("base64"), WIDTH, HEIGHT, MAX_BYTES, SHARPNESS, fit, anchor, crop: crop || null },
  );
}

let made = 0;
for (const name of pages) {
  const number = name.slice(0, 2);
  const pick = PICKS[number] || {};
  const page = await context.newPage();
  const problems = [];
  page.on("pageerror", (error) => problems.push(String(error.message).split("\n")[0]));
  try {
    await page.goto(`${base}/notebooks/${name}`, { waitUntil: "load", timeout: 120_000 });
    // Maps load their libraries and tiles after the page does.
    await page.waitForLoadState("networkidle", { timeout: 45_000 }).catch(() => {});
    const { visual, tables } = await page.evaluate(survey);
    let chosen;
    if (pick.table !== undefined && tables[pick.table]) chosen = `table-${pick.table}`;
    else if (pick.nth !== undefined && visual[pick.nth]) chosen = `visual-${pick.nth}`;
    else if (visual.length > 0) {
      const largest = visual.reduce((best, v, i) => (v.width * v.height > visual[best].width * visual[best].height ? i : best), 0);
      chosen = `visual-${largest}`;
    } else if (tables.length > 0) chosen = "table-0";
    if (!chosen) {
      console.log(`skip ${number}: the page has no figure and no table`);
      continue;
    }
    const isTable = chosen.startsWith("table");
    const target = page.locator(`[data-thumb="${chosen}"]`);
    // The site stretches a table across the column; packed to its content,
    // more of its columns fit in the picture.
    if (isTable) await target.evaluate((table) => (table.style.width = "auto"));
    await target.scrollIntoViewIfNeeded();
    // A map draws when it scrolls into view: let it settle.
    await page.waitForLoadState("networkidle", { timeout: 20_000 }).catch(() => {});
    await page.waitForTimeout(isTable ? 300 : pick.wait || 2500);
    const png = await target.screenshot({ type: "png" });
    const { jpeg, quality } = await develop(png, {
      fit: pick.fit || (isTable ? "actual" : "cover"),
      anchor: pick.anchor || (isTable ? "top left" : "center"),
      crop: pick.crop,
    });
    const bytes = Buffer.from(jpeg, "base64");
    writeFileSync(join(out, `${number}.jpg`), bytes);
    made += 1;
    const list = visual.map((v, i) => `${i}:${v.kind} ${v.width}x${v.height}`).join(", ") || "none";
    console.log(
      `ok   ${number}  ${chosen}  ${(bytes.length / 1024).toFixed(1)} KB at quality ${quality}` +
        `  (visual outputs: ${list}; tables: ${tables.length})` +
        (problems.length ? `  page errors: ${problems.join(" | ")}` : ""),
    );
  } catch (error) {
    console.log(`skip ${number}: ${String(error.message).split("\n")[0]}`);
  } finally {
    await page.close();
  }
}
await browser.close();
server.close();
console.log(`${made} pictures in examples/site/thumbs/`);
