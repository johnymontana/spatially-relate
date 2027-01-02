// Optional entry point. No Relate graph, bridge or network client is needed.
import init, { checkBand, rasterQuery } from "./generated/relate_geo_raster.js";

let ready;
function checkArray(data, valid, count) {
  if (!ArrayBuffer.isView(data) || data.length !== count ||
      (valid != null && (!(valid instanceof Uint8Array) || valid.length !== count))) {
    throw new RangeError("Expected one numeric value and optional mask byte per pixel");
  }
}

function readTile(pixels, stride, x, y, width, height, start = 0) {
  const { data, valid } = pixels;
  const tile = new Float64Array(width * height);
  for (let row = 0, j = 0; row < height; row++) {
    let i = start + (row + y) * stride + x;
    for (let col = 0; col < width; col++, i++, j++) {
      tile[j] = valid && !valid[i] ? NaN : data[i];
    }
  }
  return tile;
}

export async function openRaster(spec, pixels, { rasterWasm } = {}) {
  ready ??= init({ module_or_path: rasterWasm }).catch(error => {
    ready = undefined;
    throw error;
  });
  await ready;
  // Coordinates may come as a typed array, which JSON would write as an object.
  const axes = spec.axes?.map(axis => ({ ...axis, values: Array.from(axis.values) }));
  const band = JSON.parse(checkBand(JSON.stringify(axes ? { ...spec, axes } : spec)));
  for (const axis of band.axes ?? []) Object.freeze(Object.freeze(axis).values);
  Object.freeze(band.axes);
  Object.freeze(band.affine);
  Object.freeze(band);
  const remote = typeof pixels.readWindow === "function";
  const cells = band.width * band.height;
  const sizes = (band.axes ?? []).map(axis => axis.values.length);
  if (!remote) checkArray(pixels.data, pixels.valid, sizes.reduce((n, size) => n * size, cells));

  async function run(operation, input, { signal, ...limits } = {}) {
    signal?.throwIfAborted();
    const offset = input.offset ?? 0;
    let checkpoint = performance.now();
    const read = async (x, y, width, height, index) => {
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
      if (!remote) {
        const slice = sizes.reduce((at, size, i) => at * size + index[i], 0);
        return readTile(pixels, band.width, x, y, width, height, slice * cells);
      }
      const tile = await pixels.readWindow({ x, y, width, height, signal, ...(index && { index }) });
      signal?.throwIfAborted();
      checkArray(tile.data, tile.valid, width * height);
      return readTile(tile, width, 0, 0, width, height);
    };

    try {
      const reply = await rasterQuery(JSON.stringify(band), JSON.stringify(limits),
        operation, JSON.stringify(input), read);
      signal?.throwIfAborted();
      // Samples arrive as typed columns beside the text of everything else.
      const { text, ...columns } = typeof reply === "string" ? { text: reply } : reply;
      const { result, ...meta } = JSON.parse(text);
      Object.assign(result, columns);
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
    pointSeries: (input, options) => run("pointSeries", input, options),
    zoneSeries: (input, options) => run("zoneSeries", input, options),
    visibility: (input, options) => run("visibility", input, options),
    horizon: (input, options) => run("horizon", input, options),
  };
}

/** Compute physical surface samples from co-registered ground and object height.
 * The valid mask is their intersection. */
export function surfaceFromHeight(ground, height) {
  if (ground.band.kind !== "ground" || height.band.kind !== "height") {
    throw new Error("Expected ground and height observations");
  }
  checkBand(JSON.stringify(ground.band), JSON.stringify(height.band));
  if (JSON.stringify(ground.selection) !== JSON.stringify(height.selection)) {
    throw new Error("Select the same slice of both rasters");
  }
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
