/** Serve the synthetic parcel release with byte ranges, as the public
 * address does. Its parcels lie on open water in Lake Michigan. */
import { createHash } from "node:crypto";
import { existsSync, readFileSync } from "node:fs";
import type { Page } from "@playwright/test";

const base = "https://parcels.spatially-relate.org/";
const release = new URL("../../fixtures/parcels/release/", import.meta.url);

/** Returns the paths read so far, in order. Call it after mockTiles: the last
 * route added answers first. */
export async function mockParcels(page: Page) {
  const log: string[] = [];
  await page.route(base + "**", async (route) => {
    const request = route.request();
    const headers: Record<string, string> = {
      "access-control-allow-origin": "*",
      "access-control-allow-headers": "range, if-range, if-match, if-none-match",
      "access-control-expose-headers": "etag, content-range, content-length",
    };
    if (request.method() === "OPTIONS") return route.fulfill({ status: 204, headers });
    const path = request.url().slice(base.length);
    log.push(path);
    const file = new URL(path, release);
    if (!existsSync(file)) return route.fulfill({ status: 404, headers, body: "none" });
    const bytes = readFileSync(file);
    headers.etag = `"${createHash("md5").update(bytes).digest("hex")}"`;
    const range = (await request.allHeaders()).range?.match(/^bytes=(\d*)-(\d*)$/);
    if (!range) return route.fulfill({ headers, body: bytes });
    const [, a, b] = range;
    const start = a ? Number(a) : Math.max(0, bytes.length - Number(b));
    const end = a ? Math.min(Number(b), bytes.length - 1) : bytes.length - 1;
    headers["content-range"] = `bytes ${start}-${end}/${bytes.length}`;
    return route.fulfill({ status: 206, headers, body: bytes.subarray(start, end + 1) });
  });
  return log;
}
