# Roadside buildings in a worker

This Vite application uses only the public npm API. From a checkout with
[the browser build prerequisites](../../browser/README.md#development), run

```sh
cd browser
npm ci
npm pack
cd ../examples/roadside
npm install
npm run build
npm run preview
```

Alternatively place a verified 0.4.0 archive in `browser/` and start at the
`npm install` step. The [package manifest](package.json) points at that exact
filename. For a standalone copy, change its file dependency to your archive
location. Keep the matching Relate 1.7.0 dependency.

The worker imports two 39 m sections and three synthetic polygons. The
long building starts about 78 m from the street, with a representative
point more than 100 m away. Its edge is close to both sections. The second
building has a courtyard and is also shared. The third is a distant control.
The full-geometry join returns two buildings and four associations.
Point-based comparison finds only the shared building.

[worker.js](worker.js) imports both `?url` assets. Vite uses ES module
workers. Serve `.wasm` as `application/wasm`. After the production build all
resources are local. No map tiles, API key or persistent storage are needed.
The worker measures the fixture uploads, checks each status, reads geometry
once per building, closes the store, then transfers the page buffers.
The receiver maps each association's target index to its building key.
[The browser test](../../web/scripts/test-roadside.mjs) disables external
requests and repeats the job with both distance policies.

Regenerate the synthetic Parquet from the repository root with
`python examples/roadside/make_fixture.py` and PyArrow 27.0.0. To substitute
a local extract, put Overture Buildings GeoParquet in `public/buildings.parquet`,
replace the section lines with WGS84 GeoJSON carrying unique `section`
properties and retain the provider's version, licence and required attribution
in your distribution. Revisit the 8 MiB budget, page limit and file download
strategy before using larger inputs. For remote Parquet, give the URL to
`store.plan` and `store.run` with a bounding box so the reader can use ranges.
