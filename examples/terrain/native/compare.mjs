// Run from a checkout after building the browser package and installing
// geo-analyze. All requests use the same grids in both hosts.
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { mkdtempSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { openRaster, surfaceFromHeight } from "../../../browser/raster.js";

const assets = {
  rasterWasm: readFileSync(new URL("../../../browser/generated/relate_geo_raster_bg.wasm", import.meta.url)),
};
const open = ({ band, data, valid }) => openRaster(band, {
  data: Float64Array.from(data, value => value ?? NaN),
  valid: valid && Uint8Array.from(valid),
}, assets);

async function browser(operation, request) {
  const { input, limits } = request;
  if (operation === "surface-from-height") {
    const method = input.points ? "points" : "profile";
    const sample = async grid => (await open(grid))[method](input, limits);
    return surfaceFromHeight(await sample(request.ground), await sample(request.height));
  }
  const method = operation.replace(/-(.)/, (_, letter) => letter.toUpperCase());
  return (await open(request))[method](input, limits);
}

// The JSON wire format represents typed arrays as arrays and NaN as null.
const asJSON = result => JSON.parse(JSON.stringify(result, (_, value) =>
  ArrayBuffer.isView(value) ? Array.from(value) : value));

const dir = mkdtempSync(join(tmpdir(), "relate-terrain-"));
try {
  for (const op of ["points", "profile", "zones", "point-series", "zone-series", "visibility", "horizon", "surface-from-height"]) {
    const path = fileURLToPath(new URL(`./${op}.json`, import.meta.url));
    const request = JSON.parse(readFileSync(path, "utf8"));
    const actual = execFileSync(process.env.RELATE_BIN || "relate", [
      "run", "geo-analyze", "--operation", op, "--request", `@${path}`,
      "--json", "-d", join(dir, "store"),
    ], { encoding: "utf8" });
    const summary = JSON.parse(actual);
    assert.equal(summary.recorded, false);
    assert.deepEqual(summary.details.result, asJSON(await browser(op, request)));
    console.log(`${op} matches the browser`);
  }
} finally {
  rmSync(dir, { recursive: true, force: true });
}
