# Route encounters and terrain analysis

[Instructions, API, conventions and worked graph examples](../../docs/terrain.md)
use the same [synthetic fixtures](../../fixtures/terrain) in JavaScript and Rust.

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
