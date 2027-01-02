# relate-geo-web

**Contributor interface.** For applications, start with
[`@johnymontana/spatially-relate`](../../browser/README.md) and its
[versioned guide](https://johnymontana.github.io/spatially-relate/javascript.html).
The generated low-level bindings expose Rust lifetimes and serialization
details. The examples below are for maintainers who manage these directly.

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

The [browser package](../../browser/) exposes this low-level API at
`@johnymontana/spatially-relate/bridge`. Use `openSpatial` from the package root to
manage database lifetimes and install an ontology automatically. The
example below owns its database handle, enables the ontology preview
and reads `bytes` from a selected GeoJSON file.

```js
import initRelate, { RelateDb } from "@relate/relate-wasm";
import init, {
  inspect, importFile, inspectFiles, importFiles, geoPackageLayers,
  inspectGtfsFiles, importGtfsFiles, importOvertureFiles, importOverture,
  inspectUrl, importUrl, importOvertureUrl, exportStore, exportReport,
  enrich, route, describe,
} from "@johnymontana/spatially-relate/bridge";

await Promise.all([initRelate(), init()]);
const db = new RelateDb(false, "ontology"); // Call db.free() when finished.
const bytes = new Uint8Array(await file.arrayBuffer());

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

// The street network of a few blocks from the transportation theme
// (junctions, and one SEGMENT per direction of travel), and the
// divisions the blocks lie in with their PART_OF hierarchy:
const streets = JSON.parse(await importOverture(
  db, "transportation", "latest", "-122.685,45.515,-122.675,45.522", undefined, undefined,
));
const divisions = JSON.parse(await importOverture(
  db, "divisions", "latest", "-122.685,45.515,-122.675,45.522", undefined, undefined,
));

// Or import a GeoParquet / GeoJSON URL the same way:
const fromUrl = JSON.parse(await importUrl(db, "https://example.com/places.parquet",
  JSON.stringify({ bbox: "-122.70,45.50,-122.64,45.54" })));

// Read it back out.
const geojson = exportStore(db, JSON.stringify({ label: "Feature", format: "geojson" }));
const csv = exportStore(db, JSON.stringify({ label: "Feature", format: "csv" }));
```

- `inspect(format, bytes, sidecars?, name, optsJson?) → string` — the
  report as JSON. For the seven feature formats this is `geo-inspect`'s
  report (declared schema plus a scan of the first features); for OSM PBF
  and GTFS it is the reader's headline numbers.
- `importFile(db, format, bytes, sidecars?, name, optsJson?) → string` —
  the run summary as JSON. A failed run still stores its `GeoImportRun`
  (status `failed`) before throwing.
- `exportStore(db, optsJson) → string` — the document text: a GeoJSON
  FeatureCollection (`"geojson"`), newline-delimited GeoJSON
  (`"geojsonl"`), or CSV with a WKT `geom` column (`"csv"`).
- `exportReport(db, optsJson) → string` returns the export summary as JSON
  with the document text in its `out` property, including warnings and skips.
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
  `router.free()` when done. A junction path's `properties.explored` is the search
  behind it: every junction it expanded, in order, as flat `[lon, lat, …]`
  (`exploredCount` of `networkJunctions`). The router also answers what
  if: `router.close(lon, lat)` takes the street nearest a point out of the
  network in memory (both directions), `router.reopen()` puts every one
  back, and both return the closures with the junctions that lost their
  way to the main network (`cutOff`, `cutOffAt`). A network in a local
  frame takes and returns positions in the frame's metres, and names the
  frame in `describe()`.
  Supply `"snap-mode":"edge"` to include partial arcs in paths. Use
  `"prorate-custom":true` only with proportional custom weights.
  Isochrones still begin at junctions. The [typed browser API](../../docs/linear-routing.md)
  wraps `lineOperation`, `waypointsJson`, `alternativesJson` and
  `matchTrackJson` with coordinate, progress and cancellation handling.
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
`geoparquet`, `geopackage` (or `gpkg`), `gpx`, `osm` or `gtfs`.
`sidecars` is an array of `[name, Uint8Array]` pairs — a shapefile's
`.shx`/`.dbf`/`.prj`; the other formats take none. `name` is how the
upload is named in messages and the run record.

### GeoPackage layers

`JSON.parse(geoPackageLayers(bytes))` lists the feature tables and their
suggested labels without scanning any features. Pass a table's name as
`layer` when inspecting or importing. Omit it to read the first feature
table. For example, with the [two-layer fixture](../../fixtures/adversarial/sites.gpkg),
the projected layer stores the same five points as the first layer.

```js
const opts = JSON.stringify({ layer: "sites_utm", label: "Site" });
const sites = JSON.parse(importFile(db, "gpkg", bytes, undefined, "sites.gpkg", opts));
```

Bundled SQLite opens the upload read-only in memory. The reader copies
the file once into SQLite and pages through the selected table. Upload a
standalone database image. A file in write-ahead logging mode needs a
checkpoint and a switch to DELETE journal mode first.

### Upload a directory

Use an array of `[relativePath, Uint8Array]` pairs. Preserve each
`File.webkitRelativePath` when selecting a directory, since two parts of
an Overture extract can share a filename.

```js
const files = await Promise.all(Array.from(input.files, async file => [
  file.webkitRelativePath || file.name,
  new Uint8Array(await file.arrayBuffer()),
]));

// Read one theme of an uploaded release or a local extract.
const graph = JSON.parse(importOvertureFiles(db, files, JSON.stringify({
  theme: "transportation", subtypes: "road", "segment-nodes": true,
})));
```

- `inspectFiles(files, name, optsJson?)` and `importFiles(db, files, name, optsJson?)`
  use the same seven feature formats as individual uploads. Files run
  in sorted path order and share a single window, summary and run record.
  Use `name` to label the dataset or supply a glob such as `district/*.fgb`
  to select one format. Keep shapefile sidecars next to their `.shp`.
- `inspectGtfsFiles(files)` and `importGtfsFiles(db, files, name, optsJson?)`
  accept the unzipped `.txt` tables of one feed. The service date,
  timetable and walking options have the same meaning as for a zip.
- `importOvertureFiles(db, files, optsJson)` accepts the
  `overture-to-graph` flags. Provide `theme`, optionally `PATH_OR_URL`
  as the label or glob, and omit `release`. A local extract can run
  without a bounding box. Use `type=segment/` and `type=connector/`
  directories, or set `segments` and `connectors` to their uploaded
  paths. For divisions use `type=division/` and `type=division_area/`
  folders, or provide one type alone. Either a flat file or a directory
  of parts works for places and buildings. See the [fixtures](../../fixtures/overture/README.md)
  for example layouts and expected graph counts.

## Remote imports

`importOverture(db, theme, release, bbox, polygon, optsJson)` and
`importUrl(db, url, optsJson)` read remote GeoParquet over HTTP range
requests through the browser's `fetch` API (ADR 0014): the footers of the
part files first, then only the column chunks of the row groups the area
leaves — the same two-phase read the CLI's `overture-to-graph --release`
runs over its own HTTP stack. The summary's `details.reader` carries the
cost: `requests`, `bytesFetched`, `footerRequests`/`footerBytes`, the row
groups read against total.

- `theme` is `places`, `buildings`, `transportation` or `divisions`.
  `release` is a release id (`2026-11-18.0`) or `latest`; the part files
  are listed against the public bucket's REST interface.
- `bbox` is `minLon,minLat,maxLon,maxLat`; `polygon` is a GeoJSON
  Polygon/MultiPolygon geometry whose bounding box stands in for the
  read and the window, the polygon itself for the exact test (the
  features it drops are counted in the summary's `outsidePolygon`
  detail). One of the two is required: a remote read without an area is
  refused with one sentence, the same rule as the CLI's Overture recipe
  (`--release needs --bbox`). (`importUrl` takes `allow-full-remote` in
  its `optsJson`, as `geo-import` does; `importOverture` has no such
  flag.)
- `await importParcels(db, optsJson)` runs `parcel-to-graph` over a published
  release (ADR 0113). `optsJson` holds its flags: `release`, and `area`,
  `bbox` or `polygon`, or `list-areas`. The importer reads from a `Supply` of
  bytes already fetched, the bridge fetches what it misses, and nothing is
  written before everything has arrived and passed the importer's checks. It
  refuses a selection over 192 MiB. The server must allow cross-origin `GET`
  with `Range` and `If-Range`, and expose `ETag` and `Content-Range`.
- `await inspectUrl(url, optsJson?)` runs `geo-inspect` without a store.
  Include `bbox` to limit the scan. `await importUrl(db, url, optsJson?)`
  accepts the `geo-import` flags, including `types`, `srid`, `props` and
  `allow-full-remote`. Both can read one HTTP(S) GeoParquet object or
  a public `s3://` GeoParquet object or prefix. For HTTP(S) GeoJSON,
  CSV, FlatGeobuf, GeoPackage and GPX, the browser downloads the whole
  document before applying the bounding box. Upload shapefiles with
  their sidecars instead.
- `await importOvertureUrl(db, optsJson)` accepts the same `theme` and
  `bbox` as a release import. Set `PATH_OR_URL` to a public GeoParquet
  object or an S3 release prefix. For a pair of network files supply
  `segments` and `connectors` URLs together. For a polygon clip on an
  Overture release use `importOverture` above.
- The browser omits credentials. A cross-origin host must allow the
  page's origin via CORS. For GeoParquet it must also honour HTTP
  `Range` and expose `Content-Range`. The public Overture bucket does.
  Other S3 buckets use the global endpoint and must permit redirects.
  Use public URLs without tokens. The source and command arguments
  appear in the run record.

### Example remote inspection

```js
const extent = { bbox: "-123,45,-122,46" };
const report = JSON.parse(await inspectUrl(url, JSON.stringify(extent)));
const result = JSON.parse(await importUrl(db, url, JSON.stringify({
  ...extent, label: "Site", key: "code", props: ["name"],
})));
```

### `transportation` and `divisions`

`places` and `buildings` are one pass over one directory of a release.
The other two themes are several passes over two:

- `transportation` writes the street network of `docs/conventions.md`:
  connectors as `(:Connector:Junction)` nodes, and one `SEGMENT`
  relationship per direction of travel for every stretch of a segment
  between two connectors, with `lengthM`, the per-mode flags and the
  rest of the arc contract. `optsJson` takes the CLI's `subtypes`,
  `segment-nodes`, and `max-rows`/`offset` (in segments; the summary's
  `nextOffset` is where the next window starts).
- `divisions` writes `(:Division)` nodes — the polygon of each
  division's area, or its label point — and `PART_OF` up the hierarchy,
  with stubs for the ancestors the area does not hold. `optsJson` takes
  `simplify-m`, `max-vertices` and `raw-props`. A box a few blocks wide
  still lies in a county, a state and a country, and their polygons are
  stored whole unless `simplify-m` (or `max-vertices`) says otherwise
  (for downtown Portland the largest is 4.9 MB of WKT); a geometry over
  6 MiB of WKT is skipped by name, as on the CLI.

`fetch` is async and a pass over a GeoParquet file is not, so each
directory is fetched before the pass that reads it: the segments for the
box; then — once the package's first pass over them has named the
connectors the run needs — the connectors for the box those segments lie
in, which is wider than the box drawn (an arc must find both its ends).
The passes themselves are `overture-to-graph`'s own functions, called in
the order its CLI entry point calls them (`theme::transportation::
{begin, scan, load_connectors, write}`, `theme::divisions::run_inputs`),
reading through the package's `theme::Input` — so the junction table, the
cut of a segment at its connectors, the arcs, the choice of a division's
area and the hierarchy are one implementation, and a browser import
writes the rows the CLI writes (`src/overture.rs` has the test that
compares them statement for statement).

**The bound.** Every byte range a read asks for is held in the tab until
the run ends, so these two themes plan their read before they fetch it:
an area whose row groups come to more than **192 MiB** (compressed, for
the columns the theme reads, both directories together) is refused in
one sentence, before any of them is requested, and nothing is written.
The summary's `plannedReadBytes` detail is what a run planned. Measured
on release `2026-11-18.0`, a release build in Node against an in-memory
store (the time is mostly the network's):

| theme | area | planned | written | time |
| --- | --- | --- | --- | --- |
| `transportation` | a few blocks of downtown Portland (0.8 × 0.8 km) | 15 MB | 1,626 junctions, 4,976 arcs | 11 s |
| `transportation` | a district (4.7 × 4.4 km) | 24 MB | 21,652 junctions, 63,507 arcs | 19 s |
| `transportation` | a city (15.6 × 16.7 km) | 67 MB | 93,650 junctions, 259,343 arcs | 44 s |
| `transportation` | a conurbation (47 × 44 km) | 170 MB | 428,108 junctions, 1,149,226 arcs | 138 s |
| `transportation` | a metropolitan area (78 × 67 km) | 229 MB | refused | |
| `divisions` | the same few blocks | 65 MB | 11 divisions, 7 `PART_OF` | 4 s |
| `divisions` | the city | 65 MB | 155 divisions, 136 `PART_OF` | |

Density moves the first rows (a few blocks of Tokyo plan 54 MB of
streets), and a few blocks' divisions planned 58 to 102 MB in the nine
cities tried: that read is the row groups holding the country's and the
state's polygons, whatever the size of the box — which is why the bound
is not lower.

Footers are not part of the bound, and are most of what a small import
fetches: to find the part files a box touches, every part file's footer
is read — 128 of about 2.2 MB each for the segments (280 MB), 32 for the
connectors (18 MB), 9 for the divisions (4 MB) — a few at a time, and
dropped unless the box touches the file. The CLI's `--release` read
fetches the same footers. An area that is refused has therefore already
cost its footers, unless it is so large that the first part files pass
the bound by themselves.

`optsJson` is a JSON object of the corresponding CLI package's flags,
kebab-case keys, each optional (`importFile` on a feature format takes
`geo-import`'s: `{"label": "Building", "key": "id", "bbox": "-123,45,-122,46", "limit": 500}`;
OSM takes `osm-to-graph`'s: `{"network": "drive", "pois": true}`; GTFS
takes `gtfs-to-graph`'s: `{"date": "20260112", "time-expanded": true}`).
`exportStore` takes `geo-export`'s (`label` or `rel-type`, `where`,
`bbox`, `limit`, `props`, `no-props`, `rels-as-lines`, `format`);
`out` can name the output format by extension. The document stays in
memory, so `overwrite` has no effect.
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

# Build the bridge in pkg/. The publishable npm package lives in browser/.
cd crates/relate-geo-web
wasm-pack build --target web

# End-to-end tests cover GeoJSON, OSM PBF, GTFS feeds, GeoPackage and
# all four local Overture themes against an in-memory @relate/relate-wasm store,
# read actual graph counts, and round-trip GeoJSON/CSV exports.
# Remote imports cover Overture places, transportation and divisions for a
# small bbox from the real bucket — some 400 MB of footers and row
# groups, so allow a few minutes. A loopback HTTP server tests URL imports.
npm ci
wasm-pack test --node

# The zstd codec compiles C for wasm32 through zstd-sys's shim; on macOS
# that needs an llvm-ar to archive the objects (Apple's ar mangles them):
# AR=/opt/homebrew/opt/llvm/bin/llvm-ar wasm-pack test --node
# (cc-rs's flag style wants a wrapper that calls `llvm-ar rcs` — see ADR 0014).
```
