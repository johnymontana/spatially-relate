import { test } from "node:test";
import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { openZarr } from "../zarr.js";

// Opt in, like the Rust network tests. Ordinary runs never leave the machine.
const skip = process.env.SPATIALLY_RELATE_NETWORK_TESTS ? false : "set SPATIALLY_RELATE_NETWORK_TESTS=1";

// Surface altitude of the CMIP6 model GFDL-ESM4: one Blosc chunk (lz4, byte shuffle) of 180 x 288
// float32, and two coordinate arrays in the same codec. The expected values were read from the same
// objects by zarr-python 3.5.0: zarr.open_group(...)["orog"][...], with the digest of its "<f4" bytes.
const STORE = "https://storage.googleapis.com/cmip6/CMIP6/CMIP/NOAA-GFDL/GFDL-ESM4/historical/r1i1p1f1/fx/orog/gr1/v20190726";
const DIGEST = "a09f93a2c580053def4aee665fd9cf37c52e9133063eb5f19928886f41b9e1c1";

test("a public CMIP6 store reads as zarr-python reads it", { skip }, async () => {
  const store = await openZarr(STORE, { array: "orog", version: 2, signal: AbortSignal.timeout(60_000) });
  const { band, pixels } = store.slab();
  assert.deepEqual([store.chunkShape, band.width, band.height, band.units], [[180, 288], 288, 180, "m"]);
  assert.deepEqual(band.affine, [1.25, 0, 0.625, 0, 1, -89.5]);
  const { data } = await pixels.readWindow({ x: 0, y: 0, width: 288, height: 180 });
  const values = Float32Array.from(data);
  assert.equal(values[125 * 288 + 62], Math.fround(5324.394));
  assert.equal(createHash("sha256").update(new Uint8Array(values.buffer)).digest("hex"), DIGEST);
  assert.equal(store.usage.missingChunks, 0);
});
