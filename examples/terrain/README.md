# Route encounters and terrain analysis

[Instructions, API, conventions and worked graph examples](../../docs/terrain.md)
use the same [synthetic fixtures](../../fixtures/terrain) in JavaScript and Rust.

* With `geo-analyze` installed, use the [native JSON requests](native/)
  following [the CLI guide](../../docs/native-terrain.md). After building
  the browser package, run `node examples/terrain/native/compare.mjs` from
  the checkout root to verify all five operations against browser WASM.
* Run `cargo run -p relate-geo-raster --example terrain` at the repository root
  for the native example.
* In a Vite project with the [browser package](../../browser) installed, copy
  [worker.ts](worker.ts) beside your entry point and add the code below. The
  worker generates its own grid and caps decoded reads at 200 bytes.
* After building the browser package, run `node examples/terrain/measure.mjs`
  from the repository root for the many-zone working-set measurement.
* [ramp-reader.mjs](ramp-reader.mjs) demonstrates a local GeoTIFF tile reader
  for the small included [COG](../../fixtures/terrain/ramp.tif). See the
  [browser tests](../../browser/test/raster.test.js) for its use.

```js
const worker = new Worker(new URL("./worker.ts", import.meta.url), { type: "module" });
worker.onmessage = ({ data }) => {
  console.log(data); // 4 sampled metres, 100% coverage and five slopes of 2
  worker.terminate();
};
worker.onerror = () => worker.terminate();
```

## Prepare a verified corridor

[tiles.mjs](tiles.mjs) stitches a bounded set of offline terrain tiles for
the existing raster API. After building the browser package, run
`node browser/test/terrain-tiles.test.js` at the root. The test generates
three original fictional 4 × 4 tiles of the plane *z = x + 2y*, revision
v1 at epoch 2025 in local frame yard. Only two intersect the route
envelope plus one interpolation cell on each edge.

```js
const part = await terrainTiles(manifest, {
  bbox: [1, 1.5, 6, 1.5], resolution: 1, read, cache,
  maxTransfer: 96, maxDecoded: 160
});
const dem = await openRaster(part.band, part.pixels, { rasterWasm });
const result = await dem.profile({
  frame: "yard", line: [[1, 1.5], [6, 1.5]], stepM: 0.5, method: "bilinear"
}, { tileSize: 2, cacheTiles: 2, maxBytes: 2048 });
const rows = part.samples(result);
```

Import `terrainTiles` from this example and `openRaster` from the
browser raster entry point. Supply a trusted manifest and a dedicated
`Map` for the selection. See the [fixture builder](../../browser/test/terrain-tiles.test.js)
for the descriptor. Each tile repeats the source, revision, metric frame,
epoch, vertical datum, units (m), surface kind, resolution and square
side. Tile keys are zero-based `column,row`, with negative indices allowed.
The first pixel centre is at `[column, row] × side × resolution`.
Rows advance north. Convert external grids to this alignment offline,
checking surface type and horizontal and vertical references first.
Quantize each height to the nearest decimetre within signed 16-bit
range, allowing 0.05 m quantization error. Store little-endian Int16
followed by a validity byte (0 or 1) per pixel. A valid zero is retained.

The callback `read(id, exactBytes)` returns a bounded Uint8Array or
`null` for a missing tile. Enforce the cap before allocation. This
example has no HTTP, paging, provider quotas or persistent cache.
It rechecks SHA-256 on every read, including cache hits. Cache entries
outside the new selection are evicted. Keep attribution and verify
offline and redistribution rights before preparing provider data.

The test transfers 96 bytes, retains 96 encoded bytes and uses a
160-byte grid (Float32 + mask). Eleven samples agree with a single grid
within 0.000001 m on this integer plane. A second profile transfers
zero bytes. Limit each selection to 64 tiles of side ≤512, 16 MiB
encoded in total, 4 MiB transfer and 8 MiB decoded by default (hard
caps 16 and 32 MiB). Budget another encoded tile for verification,
the raster engine's separate query budget, inputs and outputs and
runtime overhead. These are payload limits, not process RSS measurements.

A missing tile or zero mask gives a null elevation with a quality
code. Inspect `missing` and `valid`. An unknown datum or incompatible
neighbour stops preparation. Neither condition is evidence of a clear
sightline. Rebuild the selection with a verified common reference.
