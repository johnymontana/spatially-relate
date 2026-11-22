# relate-geo-web

The spatially-relate pipelines compiled to WebAssembly for the browser:
inspect, import and export over uploads held in memory, with every
statement executed through a JS-supplied
[`@relate/relate-wasm`](https://www.npmjs.com/package/@relate/relate-wasm)
`RelateDb` handle (its `execute(query, paramsJson)`). The pipelines are
the packages' own — `geo-import`, `geo-inspect`, `geo-export`,
`osm-to-graph`, `gtfs-to-graph` — so a browser import writes exactly what
the CLI writes: the geometry-as-properties convention of
`docs/conventions.md`, counted from the engine's own envelope stats, with
the `GeoImportRun` record stored at the end of every run.

## JavaScript API

```js
import init, { inspect, importFile, exportStore } from "relate-geo-web";

await init();

// What is in this upload, and what would an import do with it?
const report = JSON.parse(inspect("geojson", bytes, undefined, "buildings.geojson"));

// Import it into the store. `db` is an @relate/relate-wasm RelateDb
// (in-memory or OPFS). The summary is the run record as one JSON object
// (with `starters`, the package's suggested first queries).
const summary = JSON.parse(importFile(db, "geojson", bytes, undefined, "buildings.geojson"));

// Read it back out.
const geojson = exportStore(db, JSON.stringify({ label: "Feature", format: "geojson" }));
const csv = exportStore(db, JSON.stringify({ label: "Feature", format: "csv" }));
```

- `inspect(format, bytes, sidecars?, name, optsJson?) → string` — the
  report as JSON. For the six feature formats this is `geo-inspect`'s
  report (declared schema plus a scan of the first features); for OSM PBF
  and GTFS it is the reader's headline numbers.
- `importFile(db, format, bytes, sidecars?, name, optsJson?) → string` —
  the run summary as JSON. A failed run still stores its `GeoImportRun`
  (status `failed`) before throwing.
- `exportStore(db, optsJson) → string` — the document text: a GeoJSON
  FeatureCollection (`"geojson"`), newline-delimited GeoJSON
  (`"geojsonl"`), or CSV with a WKT `geom` column (`"csv"`).

`format` is one of `geojson`, `csv`, `shapefile`, `flatgeobuf`,
`geoparquet`, `gpx`, `osm`, `gtfs` — the eight local input kinds.
(GeoPackage is a SQLite database and cannot be read from bytes.)
`sidecars` is an array of `[name, Uint8Array]` pairs — a shapefile's
`.shx`/`.dbf`/`.prj`; the other formats take none. `name` is how the
upload is named in messages and the run record.

`optsJson` is a JSON object of the corresponding CLI package's flags,
kebab-case keys, each optional (`importFile` on a feature format takes
`geo-import`'s: `{"label": "Building", "key": "id", "bbox": "-123,45,-122,46", "limit": 500}`;
OSM takes `osm-to-graph`'s: `{"network": "drive", "pois": true}`; GTFS
takes `gtfs-to-graph`'s: `{"date": "20260112", "time-expanded": true}`).
`exportStore` takes `geo-export`'s (`label` or `rel-type`, `where`,
`bbox`, `limit`, `props`, `no-props`, `rels-as-lines`, `format`);
`out`/`overwrite` do not apply — the document is returned, not written.
On wasm32, Parquet's zstd codec is not built (zstd-sys is C): a
zstd-compressed GeoParquet upload fails with the codec's error; snappy,
gzip, lz4 and brotli pages read as usual.

Known wart: the package also re-exports `proj4rs`'s wasm-bindgen API
(`Point`, `Projection`, `transform`, `add_nadgrid`) — upstream compiles
it into every wasm32 build of the crate. Ignore it; it will go away when
upstream gates it.

## Build, package, test

```sh
# From the repository root: the wasm build of the crate.
cargo build --target wasm32-unknown-unknown -p relate-geo-web

# From this directory: the npm package (pkg/).
wasm-pack build --target web

# The end-to-end tests (imports of fixtures/ GeoJSON and OSM PBF and a
# generated GTFS zip against an in-memory @relate/relate-wasm store,
# counts read back from the store, GeoJSON/CSV export round-trip). Needs
# the one npm install first, and runs from this directory:
npm install
wasm-pack test --node
```
