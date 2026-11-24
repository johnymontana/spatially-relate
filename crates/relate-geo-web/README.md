# relate-geo-web

The spatially-relate pipelines compiled to WebAssembly for the browser:
inspect, import and export over uploads held in memory, plus enrichment,
routing and description of what the store holds, with every
statement executed through a JS-supplied
[`@relate/relate-wasm`](https://www.npmjs.com/package/@relate/relate-wasm)
`RelateDb` handle (its `execute(query, paramsJson)`). The pipelines are
the packages' own — `geo-import`, `geo-inspect`, `geo-export`,
`osm-to-graph`, `gtfs-to-graph`, `overture-to-graph`, `geo-enrich`,
`geo-route`, `geo-describe` — so a browser import writes exactly what
the CLI writes: the geometry-as-properties convention of
`docs/conventions.md`, counted from the engine's own envelope stats, with
the `GeoImportRun` record stored at the end of every run.

## JavaScript API

```js
import init, {
  inspect, importFile, importOverture, importUrl, exportStore, enrich, route, describe,
} from "relate-geo-web";

await init();

// What is in this upload, and what would an import do with it?
const report = JSON.parse(inspect("geojson", bytes, undefined, "buildings.geojson"));

// Import it into the store. `db` is an @relate/relate-wasm RelateDb
// (in-memory or OPFS). The summary is the run record as one JSON object
// (with `starters`, the package's suggested first queries).
const summary = JSON.parse(importFile(db, "geojson", bytes, undefined, "buildings.geojson"));

// Import the Overture Maps places theme of the newest release, for a
// bbox, straight from the public bucket over HTTP range requests:
const portland = JSON.parse(await importOverture(
  db, "places", "latest", "-122.70,45.50,-122.64,45.54", undefined, undefined,
));

// Or import a GeoParquet / GeoJSON URL the same way:
const fromUrl = JSON.parse(await importUrl(db, "https://example.com/places.parquet",
  JSON.stringify({ bbox: "-122.70,45.50,-122.64,45.54" })));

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
- `enrich(db, optsJson) → string` — `geo-enrich`: spatial relationships
  between two labelled sets, written back as graph relationships. The run
  summary as JSON. `"dry-run": true` counts the pairs and writes nothing.
- `route(db, optsJson, pairsCsv?) → string` — `geo-route` over the stored
  street network or timetable. The run summary as JSON. There is no file
  system, so the two file flags work in memory: `pairsCsv` is the
  `--pairs` CSV text, and the `--out` document comes back as the
  summary's `out` member (a GeoJSON FeatureCollection). `"no-write": true`
  alone asks for it: the run computes, returns the geometry and leaves
  the store untouched, run record included.
- `Router.load(db, optsJson) → Router` — the store's street network read
  once into memory (`geo-route`'s network flags: `profile`, `weight`,
  `edge-type`, `node-label`, `max-snap-m`, `any-component`). Then
  `router.isochrone(lon, lat, Float64Array limits)` returns the bands as
  a GeoJSON FeatureCollection plus every junction reached as flat
  `[lon, lat, cost, …]`, and `router.path(lon, lat, lon, lat)` the
  cheapest path as a GeoJSON Feature. Nothing is written and no run is
  recorded: this is what lets an isochrone follow a dragged origin (a
  band query over 21,000 junctions answers in tens of milliseconds). To
  store a result, call `route` with the same options. Call
  `router.free()` when done. A path's `properties.explored` is the search
  behind it: every junction it expanded, in order, as flat `[lon, lat, …]`
  (`exploredCount` of `networkJunctions`). The router also answers what
  if: `router.close(lon, lat)` takes the street nearest a point out of the
  network in memory (both directions), `router.reopen()` puts every one
  back, and both return the closures with the junctions that lost their
  way to the main network (`cutOff`, `cutOffAt`). A network in a local
  frame takes and returns positions in the frame's metres, and names the
  frame in `describe()`.
- `describe(db, optsJson) → string` — `geo-describe`: labels, geometry
  types and extents, relationship types with their endpoint labels, and
  the recorded runs, in the summary's `details`. Read-only.

```js
// Which buildings sit in which zone? (writes WITHIN relationships)
JSON.parse(enrich(db, JSON.stringify({ from: "Building", to: "Zone", predicate: "within" })));

// A five- and ten-minute walk from a point, as GeoJSON, nothing stored:
const { out } = JSON.parse(route(db, JSON.stringify({
  mode: "isochrone", origin: "-122.678,45.521", weight: "time",
  bands: ["300", "600"], "no-write": true,
})));

// The same, stored: (:Isochrone) nodes plus REACHABLE from each junction.
route(db, JSON.stringify({
  mode: "isochrone", origin: "-122.678,45.521", weight: "time",
  bands: ["300", "600"], reachable: true,
}));
```

`format` is one of `geojson`, `csv`, `shapefile`, `flatgeobuf`,
`geoparquet`, `gpx`, `osm`, `gtfs` — the eight local input kinds.
(GeoPackage is a SQLite database and cannot be read from bytes.)
`sidecars` is an array of `[name, Uint8Array]` pairs — a shapefile's
`.shx`/`.dbf`/`.prj`; the other formats take none. `name` is how the
upload is named in messages and the run record.

## Remote imports

`importOverture(db, theme, release, bbox, polygon, optsJson)` and
`importUrl(db, url, optsJson)` read remote GeoParquet over HTTP range
requests through the browser's `fetch` API (ADR 0014): the footers of the
part files first, then only the column chunks of the row groups the area
leaves — the same two-phase read the CLI's `overture-to-graph --release`
runs over its own HTTP stack. The summary's `details.reader` carries the
cost: `requests`, `bytesFetched`, `footerRequests`/`footerBytes`, the row
groups read against total.

- `theme` is `places` or `buildings`; `divisions` and `transportation`
  need several passes over their files, which a fetch-driven read cannot
  interleave — import them with the CLI. `release` is a release id
  (`2026-11-18.0`) or `latest`; the part files are listed against the
  public bucket's REST interface.
- `bbox` is `minLon,minLat,maxLon,maxLat`; `polygon` is a GeoJSON
  Polygon/MultiPolygon geometry whose bounding box stands in for the
  read and the window, the polygon itself for the exact test (the
  features it drops are counted in the summary's `outsidePolygon`
  detail). One of the two is required: a remote read without an area is
  refused with one sentence, the same rule as the CLI's Overture recipe
  (`--release needs --bbox`), and `optsJson`'s `allow-full-remote`
  lifts it.
- `importUrl` takes a `http(s)://` GeoParquet object (ranged read) or a
  GeoJSON document (fetched whole — there is nothing to range over);
  the pipeline is `geo-import`'s own, flags and all. Any other extension
  is refused. Requests are anonymous: public buckets only, no
  credentials are read.
- The bucket must allow the page's origin (CORS) and expose
  `Content-Range`; the public Overture bucket does.

`optsJson` is a JSON object of the corresponding CLI package's flags,
kebab-case keys, each optional (`importFile` on a feature format takes
`geo-import`'s: `{"label": "Building", "key": "id", "bbox": "-123,45,-122,46", "limit": 500}`;
OSM takes `osm-to-graph`'s: `{"network": "drive", "pois": true}`; GTFS
takes `gtfs-to-graph`'s: `{"date": "20260112", "time-expanded": true}`).
`exportStore` takes `geo-export`'s (`label` or `rel-type`, `where`,
`bbox`, `limit`, `props`, `no-props`, `rels-as-lines`, `format`);
`out`/`overwrite` do not apply — the document is returned, not written.
Overture's part files are zstd-compressed; the zstd codec (C, via
`zstd-sys`) is built for wasm32 through zstd-sys's bundled wasm shim
(ADR 0014), so zstd, snappy, gzip, lz4 and brotli pages all read.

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
# counts read back from the store, GeoJSON/CSV export round-trip, and the
# remote imports: Overture places for a small bbox from the real bucket,
# plus GeoParquet/GeoJSON URLs served by a local test server). Needs the
# one npm install first, and runs from this directory:
npm install
wasm-pack test --node

# The zstd codec compiles C for wasm32 through zstd-sys's shim; on macOS
# that needs an llvm-ar to archive the objects (Apple's ar mangles them):
# AR=/opt/homebrew/opt/llvm/bin/llvm-ar wasm-pack test --node
# (cc-rs's flag style wants a wrapper that calls `llvm-ar rcs` — see ADR 0014).
```
