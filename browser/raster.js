// Optional entry point. No Relate graph, bridge or network client is needed.
import init, { checkBand, rasterQuery } from "./generated/relate_geo_raster.js";

let ready;
function checkArray(data, valid, count) {
  if (!ArrayBuffer.isView(data) || data.length !== count ||
      (valid != null && (!(valid instanceof Uint8Array) || valid.length !== count))) {
    throw new RangeError("Expected one numeric value and optional mask byte per pixel");
  }
}

function readTile(pixels, stride, x, y, width, height) {
  const { data, valid } = pixels;
  const tile = new Float64Array(width * height);
  for (let row = 0, j = 0; row < height; row++) {
    let i = (row + y) * stride + x;
    for (let col = 0; col < width; col++, i++, j++) {
      tile[j] = valid && !valid[i] ? NaN : data[i];
    }
  }
  return tile;
}

function columns(result) {
  for (const key of ["stationM", "offsetM", "x", "y", "values"]) {
    result[key] = Float64Array.from(result[key], value => value ?? NaN);
  }
  result.valid = Uint8Array.from(result.valid);
  result.quality = Uint8Array.from(result.quality);
}

export async function openRaster(spec, pixels, { rasterWasm } = {}) {
  ready ??= init({ module_or_path: rasterWasm }).catch(error => {
    ready = undefined;
    throw error;
  });
  await ready;
  const band = JSON.parse(checkBand(JSON.stringify(spec)));
  Object.freeze(band.affine);
  Object.freeze(band);
  const remote = typeof pixels.readWindow === "function";
  if (!remote) checkArray(pixels.data, pixels.valid, band.width * band.height);

  async function run(operation, input, { signal, ...limits } = {}) {
    signal?.throwIfAborted();
    const offset = input.offset ?? 0;
    let checkpoint = performance.now();
    const read = async (x, y, width, height) => {
      signal?.throwIfAborted();
      if (x === undefined) {
        // Return to the worker event loop even on a fully cached grid.
        if (signal && performance.now() - checkpoint >= 8) {
          await new Promise(resolve => setTimeout(resolve, 0));
          signal.throwIfAborted();
          checkpoint = performance.now();
        }
        return;
      }
      if (!remote) return readTile(pixels, band.width, x, y, width, height);
      const tile = await pixels.readWindow({ x, y, width, height, signal });
      signal?.throwIfAborted();
      checkArray(tile.data, tile.valid, width * height);
      return readTile(tile, width, 0, 0, width, height);
    };

    try {
      const text = await rasterQuery(JSON.stringify(band), JSON.stringify(limits),
        operation, JSON.stringify(input), read);
      signal?.throwIfAborted();
      const { result, ...meta } = JSON.parse(text);
      if (operation === "points" || operation === "profile") columns(result);
      if (operation === "visibility") result.offset = offset;
      return { band, ...meta, ...(operation === "zones" ? { zones: result } : result) };
    } catch (error) {
      signal?.throwIfAborted();
      throw error;
    }
  }

  return {
    band,
    points: (input, options) => run("points", input, options),
    profile: (input, options) => run("profile", input, options),
    zones: (input, options) => run("zones", input, options),
    visibility: (input, options) => run("visibility", input, options),
  };
}

/** Compute physical surface samples from co-registered ground and object height.
 * The valid mask is their intersection. */
export function surfaceFromHeight(ground, height) {
  if (ground.band.kind !== "ground" || height.band.kind !== "height") {
    throw new Error("Expected ground and height observations");
  }
  checkBand(JSON.stringify(ground.band), JSON.stringify(height.band));
  if (ground.method !== height.method || ground.values.length !== height.values.length ||
      ground.x.some((v, i) => !Object.is(v, height.x[i]) || !Object.is(ground.y[i], height.y[i]))) {
    throw new Error("Use the same sampling method and positions");
  }
  const valid = ground.valid.map((v, i) => v && height.valid[i]);
  const values = ground.values.map((v, i) => valid[i] ? v + height.values[i] : NaN);
  return { values, valid, units: ground.band.units, datum: ground.band.datum,
    sources: [ground.band, height.band] };
}
export { cropGrid, registration, planWindows, terrariumReader } from "./grid.js";
