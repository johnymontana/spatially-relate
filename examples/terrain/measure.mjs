// Run from the repository after npm run build in browser/.
import { readFileSync } from "node:fs";
import { openRaster } from "../../browser/raster.js";

const rasterWasm = readFileSync(new URL("../../browser/generated/relate_geo_raster_bg.wasm", import.meta.url));
const band = {
  source: "analytic plane", kind: "height", layer: "objects", datum: "D",
  frame: "yard", width: 512, height: 512, affine: [1,0,0,0,1,0], pixel: "center", units: "m",
};
const grid = await openRaster(band, {
  readWindow({ x, y, width, height }) {
    return { data: Float32Array.from({ length: width * height },
      (_, i) => x + i % width + 2 * (y + Math.floor(i / width))) };
  },
}, { rasterWasm });

const zones = Array.from({ length: 1_000 }, (_, i) => {
  const x = i % 32 * 16 - 0.5, y = Math.floor(i / 32) * 16 - 0.5;
  return { id: String(i), geometries: [
    `POLYGON((${x} ${y},${x+16} ${y},${x+16} ${y+16},${x} ${y+16},${x} ${y}))`,
  ] };
});
const start = performance.now();
const report = await grid.zones({ frame: "yard", zones, percentiles: [50,90] },
  { tileSize: 32, cacheTiles: 4, maxBytes: 8 << 20 });
const milliseconds = Math.round(performance.now() - start);
console.log({
  node: process.version,
  zones: report.zones.length,
  milliseconds,
  ...report.usage,
  peakSampleBytes: Math.max(...report.zones.map(zone => zone.bufferBytes)),
  processPeakRSSKiB: process.resourceUsage().maxRSS,
});
