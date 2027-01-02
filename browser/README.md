# @johnymontana/spatially-relate

Run ten [spatial Relate commands](https://github.com/johnymontana/spatially-relate/tree/main/extensions)
in a browser. Each store owns its graph and ontology. A page can hold several
in memory or keep named databases in the origin private file system (OPFS).
The npm package contains JavaScript, TypeScript declarations and the compiled
spatial WebAssembly module. Its only runtime dependency is
[`@relate/relate-wasm` 1.7.0](https://www.npmjs.com/package/@relate/relate-wasm).

[Read the JavaScript developer guide and try the live queries](https://johnymontana.github.io/spatially-relate/javascript.html).

**Install from npm**

The `/local` and `/analysis` entry points, OSM XML import and extended
routing options require 0.5.0 or later. See the [changelog](CHANGELOG.md)
for upgrade notes.

```sh
npm install --save-exact @johnymontana/spatially-relate@1.0.0
```

The [Vite worker quick start](https://github.com/johnymontana/spatially-relate/tree/main/examples/worker-quickstart)
includes a lockfile, four places, explicit URLs for both core WASM assets
and offline installation instructions. Run `npm ci` and `npm run dev`.
At `/field/`, expect **Pioneer Courthouse**. Raster work loads a separate,
optional WASM module.

The [native command and MCP guide](https://github.com/johnymontana/spatially-relate/blob/main/docs/regional-workflows.md)
maps `geo-analyze` to typed store and raster methods. Use `store.plan`,
`limits`, `signal` and `onProgress` for import controls. Native launch flags
stay outside `store.run`. The four read-only `geo-route` request modes also accept
a JSON string in `request`. For interactive routing, keep a router open
to reuse its network.

[Spatial predicate guide](https://johnymontana.github.io/spatially-relate/predicates.html) · current builds
support `predicate: "coveredBy"` with the source inside or on the boundary.
Check the coordinate and distance limits before running a join.

## Import and query

Run this ES module in a browser. It creates a database, imports a CSV, indexes
each site in an H3 cell and reads the result through Cypher. All data stays
in this tab.

```js
import { openSpatial } from "@johnymontana/spatially-relate";

const graph = await openSpatial();
try {
  const sites = new File([
    "name,lon,lat\nPioneer Square,-122.6775,45.5189\nLibrary,-122.6830,45.5191\n"
  ], "sites.csv");
  await graph.run("geo-import", { label: "Site", key: "name" }, sites);
  await graph.run("geo-enrich", { from: "Site", predicate: "h3", res: 9 });
  const { rows } = await graph.query(
    "MATCH (s:Site)-[:IN_CELL]->(c:H3Cell) WHERE c.res = $res RETURN s.name, c.key",
    { res: 9 }
  );
  console.table(rows);
  console.log(await graph.getOntology());
} finally {
  await graph.close();
}
```

For large inputs, run the module in a dedicated worker. Local decoding,
routing and Cypher execution use synchronous CPU time within the worker.

## Commands

Call `await graph.run(command, flags, input)`. The CLI's `--from-limit 10`
becomes `{ "from-limit": 10 }`. Repeatable flags take arrays of strings,
booleans take `true` or `false`. TypeScript offers completion for each
command. Query the shipped manifest definitions at runtime with
`commands` and `commandSpec("geo-import").flags`.

| Command and flag reference | Browser input | Result |
| --- | --- | --- |
| [geo-inspect](https://github.com/johnymontana/spatially-relate/tree/main/extensions/geo-inspect) | File, files or URL | Feature schema, extent, sample and warnings. PBF and GTFS uploads return headline counts. |
| [geo-import](https://github.com/johnymontana/spatially-relate/tree/main/extensions/geo-import) | GeoJSON, CSV, Shapefile, FlatGeobuf, GeoParquet, GeoPackage or GPX | Features with stable keys, points, WKT, bounds and measures. Supports WGS 84 and named local frames. |
| [overture-to-graph](https://github.com/johnymontana/spatially-relate/tree/main/extensions/overture-to-graph) | Local extract, URL or public release | Places, buildings and parts, Base layers, transportation and divisions. Select fields, provenance and directed intervals. Set `audit-limit` to review omitted Transportation pieces and unsupported turns. |
| [parcel-to-graph](https://github.com/johnymontana/spatially-relate/tree/main/extensions/parcel-to-graph) | Published release, by `release` with `area`, `bbox` or a polygon | Land parcels with their address, use, value and area codes. Set `list-areas` to find an area's code. |
| [osm-to-graph](https://github.com/johnymontana/spatially-relate/tree/main/extensions/osm-to-graph) | One `.osm.pbf` file or a current-state OSM 0.6 XML extract up to 8 MiB | Junctions and directed arcs, optional POIs, selected way tags and turn restrictions. Use `turns: true` for supported via-node rules on ordered paths. |
| [gtfs-to-graph](https://github.com/johnymontana/spatially-relate/tree/main/extensions/gtfs-to-graph) | Zip or array of unzipped feed tables | Service-day network, optional time-expanded timetable and walking links. |
| [geo-enrich](https://github.com/johnymontana/spatially-relate/tree/main/extensions/geo-enrich) | Stored layers | Spatial joins, proximity, nearest neighbors, H3, Delaunay or Voronoi. Review cross-source matches or replace a complete derived partition. |
| [geo-route](https://github.com/johnymontana/spatially-relate/tree/main/extensions/geo-route) | Stored network, plus CSV file or text for `pairs` | `pairs`, `isochrone`, `snap`, `matrix`, `nearest-facility` or `transit`. Read-only `waypoints`, `alternatives`, `match-track` and [`access`](https://github.com/johnymontana/spatially-relate/blob/main/docs/recipes/entrances.md) accept inline JSON in `request` and return `details.result`. Only pairs, isochrone and transit support GeoJSON object output. |
| [geo-export](https://github.com/johnymontana/spatially-relate/tree/main/extensions/geo-export) | Stored features or relationships | GeoJSON, GeoJSON Lines or CSV with WKT as a string in `out`. |
| [geo-describe](https://github.com/johnymontana/spatially-relate/tree/main/extensions/geo-describe) | Current database | Layer counts, extents, relationships, field coverage and run history in `details`. |

The [graph convention](https://github.com/johnymontana/spatially-relate/blob/main/docs/conventions.md)
and Rust pipelines are shared with the native extensions. Results are already
decoded, including when `json` is omitted. Except for inspection, each result
includes a summary with engine counts, `phases`, `status`, `warnings`,
`skipped`, `recorded` and `details`. A recorded command adds a `GeoImportRun`.
Run IDs, timestamps, host version and source paths can differ across hosts.
The fixture comparison checks keys, geometry, properties and directed edges
with a relative or absolute tolerance of 1e-8 for numeric measurements.

### Files and windows

- Use a `File` from a file picker or `{ name, bytes, format? }`. Bytes can
  be a `Uint8Array`, `ArrayBuffer` or `Blob`. A string input represents a
  remote URL, except for route pairs where it is CSV text.
- For a flat collection pass `Array.from(picker.files)`. The reader sorts
  paths and shares one window across the collection. Keep shapefile
  `.dbf`, `.shx` and `.prj` sidecars beside the `.shp`. Preserve
  `webkitRelativePath` or use relative names for directory imports.
- Use `await graph.layers(file)` to list GeoPackage feature tables and
  suggested labels. Select a table with `{ layer: "sites", label: "Site" }`.
  SQLite reads a copy in memory. Checkpoint a WAL database and switch it
  to DELETE journal mode before uploading.
- A `limit` reduces writes. The selected files still need to fit in memory.
  For `status === "window"` use `nextOffset` with `offset`, `from-cursor`
  for enrichment or `origins-cursor` for multi-origin routing. Keep the
  input, filters and sort order fixed. Commits are per batch. A failed
  command can leave earlier batches in the graph.

```js
await graph.run("geo-import", { label: "Building" }, buildingsFile);
await graph.run("geo-import", { label: "Zone" }, { files, name: "zones/*.fgb" });
const join = { from: "Building", to: "Zone", predicate: "within" };
const preview = await graph.run("geo-enrich", { ...join, "dry-run": true });
if (preview.details.pairs > 0) await graph.run("geo-enrich", join);
const { out } = await graph.run("geo-export", { label: "Building", format: "geojson" });
const download = new Blob([out], { type: "application/geo+json" });
```

`out` on export supplies a suggested filename for format detection. Your
application controls downloads, file saving and overwrite prompts. No
command accesses a native path.

For WGS 84 joins, `bbox: "179,-1,-179,1"` searches source locations on
both sides of the antimeridian. With `predicate: "dwithin"` and
`geometry: true`, distances between shapes use a common local projection
in metres. Check the [extent and latitude limits](https://github.com/johnymontana/spatially-relate/tree/main/extensions/geo-enrich#distance).
GeoJSON export cuts narrow crossing lines and polygons into multipart
features. Use CSV for the original WKT.

### Public data and routing

```js
await graph.run("overture-to-graph", {
  theme: "transportation", release: "latest", bbox: "-122.685,45.515,-122.675,45.522"
});
const { out } = await graph.run("geo-route", {
  mode: "isochrone", origin: "-122.678,45.521", weight: "time",
  profile: "walk", bands: ["300", "600"], "no-write": true
});
console.log(out.features);
```

For a release, pass a bounding box in west,south,east,north order or pass
`{ polygon: geometry }` as the third argument for an exact GeoJSON Polygon
or MultiPolygon clip. For an uploaded extract, omit `release` and supply
files. Preserve `type=segment/` and `type=connector/` directories for
transportation, or select uploaded paths through `segments` and `connectors`.
Division inputs use `type=division/` and `type=division_area/`.

`parcel-to-graph` reads land parcels from a release of this project's
[parcel files](https://github.com/johnymontana/spatially-relate/blob/main/docs/parcels.md),
which covers Wisconsin. Find an area's code, weigh the import, then run it:

```js
const found = await graph.run("parcel-to-graph", {
  release: "latest", "list-areas": true, "area-name": "madison"
});
console.log(found.details.areas);
const box = { release: "latest", bbox: "-89.390,43.070,-89.378,43.078", field: ["address", "use", "value"] };
const plan = await graph.plan("parcel-to-graph", box);
console.log(plan.transferBytes);
const parcels = await graph.run("parcel-to-graph", box, undefined, { plan });
console.log(parcels.details.sources);
```

Show the credits in `details.sources` with the data. A release can also be
selected by `area`, such as `["us/place/5548000"]`, or by `{ polygon }` as the
third argument. The files hold up to 20,480 parcels per piece, so a small box
can still fetch several megabytes. Over 192 MiB the import is refused. The
command reads releases only: pass your own parcel file to `geo-import`.

See the [tested source and geometry matrix](https://github.com/johnymontana/spatially-relate/blob/main/docs/source-matrix.md) for sidecars, projected layers and conversions.

Remote reads use credential-free fetch. **Use public URLs without tokens.**
The source and arguments can appear in stored run records. Cross-origin
servers must allow CORS. HTTP(S) GeoParquet objects and public `s3://`
objects or prefixes require range requests and an exposed `Content-Range`.
HTTP(S) GeoJSON, CSV, FlatGeobuf, GeoPackage and GPX download in full.
Remote inspection requires `bbox`. Generic remote import also accepts
`"allow-full-remote": true`. The multi-pass Overture reader limits selected
compressed ranges to 192 MiB for transportation and divisions. Decoded
objects, file metadata and the graph use additional memory. Fetch OSM or
GTFS separately and pass the resulting bytes with a filename.

For a route with geometry, read `result.out?.features` directly. A
`geo-export` result carries text. Use `JSON.parse(result.out)` for a single
GeoJSON collection, parse each nonempty line for GeoJSON Lines, or use a
CSV reader for WKT rows.

For interactive work, `const router = await graph.router({ profile: "walk" })`
loads a snapshot of the current network. Its `path`, `isochrone`, `close`
(temporarily close a street), `reopen` and `describe` methods return JSON
strings, as does `closures()`. Parse each once or use
`decodedRouter(router)` for those six calls. `waypoints` returns
an object synchronously. Await `alternatives` and `matchTrack` to get
objects. Inspect failed legs, stopping reasons and gaps. Call
`router.free()` after pending searches finish. Reload after network
changes. Finally `await graph.close()` to release the store.
[Routing contracts and examples](https://johnymontana.github.io/spatially-relate/javascript-routing.html#router)
The [low-level bridge](https://github.com/johnymontana/spatially-relate/tree/main/crates/relate-geo-web)
is available as `@johnymontana/spatially-relate/bridge`.

## Regional workflows

The [roadside example](https://github.com/johnymontana/spatially-relate/tree/main/examples/roadside)
runs a production Vite worker with local fixtures. Use planning to budget
a read and `featurePage` to transfer geometry and attributes once per key.

```js
import { RangeCache, transferList } from "@johnymontana/spatially-relate";

// In a worker with an open graph and a local GeoParquet File
const limits = {maxTransferBytes: 8000000, maxFeatures: 10000};
const flags = {theme: "buildings"};
const plan = await graph.plan("overture-to-graph", flags, file, {limits});
const job = new AbortController();
const result = await graph.run("overture-to-graph", flags, file, {
  plan, limits, signal: job.signal, onProgress: event => postMessage({event})
});
if (result.status !== "complete") throw Error(result.message);
let after;
do {
  const page = await graph.featurePage({label: "Building", properties: ["height"], after});
  after = page.next;
  postMessage({page}, transferList(page));
} while (after);
```

For remote Parquet pass the same `cache: new RangeCache()` instance on each
retry. Use `job.abort()` to interrupt the operation. A committed batch survives
cancellation. Read [budget definitions and continuation rules](https://github.com/johnymontana/spatially-relate/blob/main/docs/browser-imports.md)
before resuming. File and range byte counts cannot predict peak memory.

- [Choose fields, inspect coverage and join parts](https://github.com/johnymontana/spatially-relate/blob/main/docs/recipes/regional-imports.md).
- [Cut lines, build corridors and use exact segment positions, waypoints, alternatives and track matching](https://github.com/johnymontana/spatially-relate/blob/main/docs/linear-routing.md).
- [Review matches and refresh derived facts with graph.reconcile](https://github.com/johnymontana/spatially-relate/blob/main/docs/recipes/derived-evidence.md).
- [Trace crossings, sample elevations and assess visibility](https://github.com/johnymontana/spatially-relate/blob/main/docs/terrain.md).
  Import the optional `/raster` entry point and `/raster.wasm` only for raster operations.
- [Sample a gridded array from a Zarr store](https://github.com/johnymontana/spatially-relate/blob/main/docs/zarr-grids.md).

## Independent databases and persistence

```js
// In a dedicated module worker on HTTPS or localhost
const [city, scratch] = await Promise.all([
  openSpatial({ uri: "opfs://city" }),
  openSpatial()
]);
try {
  await city.run("osm-to-graph", { network: "drive" }, streetFile);
  console.log((await scratch.query("MATCH (n) RETURN count(n) AS n")).rows);
} finally {
  await Promise.all([city.close(), scratch.close()]);
}
const reader = await openSpatial({ uri: "opfs://city", readOnly: true });
console.log((await reader.run("geo-describe")).details);
await reader.close();
```

Give each persistent database one owner. Browser storage quotas and eviction
policies apply. Each handle queues commands and queries in order. `close()`
waits for accepted operations and releases owned resources. You may supply
`{ db }` to borrow an initialized `RelateDb` opened with preview `"ontology"`.
The caller retains ownership. Avoid concurrent use of the raw `graph.db`
while its queue is active. `query(cypher, params)` accepts JSON-compatible
parameters and returns the engine envelope. Keep large numeric IDs as strings
to avoid JavaScript integer precision loss.

Serve both WASM assets with `application/wasm`. For Vite module workers use
`worker: { format: "es" }`. If dependency optimization relocates the assets,
exclude `@johnymontana/spatially-relate` and `@relate/relate-wasm` from `optimizeDeps`.
Alternatively pass `spatialWasm` and `relateWasm` URLs on the first open.
Vite can import these from `@johnymontana/spatially-relate/spatial.wasm?url` and
`@relate/relate-wasm/relate_bg.wasm?url`.

## Ontology preview

New stores enable Relate's ontology preview. The empty `workspace` starts
with the spatial vocabulary. After a recorded write it describes the actual
labels, property types and directed relationship endpoints. Known fields
carry descriptions, units and conventions. No constraints are applied.

```js
import { ontologyProfiles, spatialOntology, storeOntology } from "@johnymontana/spatially-relate/ontology";

console.log(ontologyProfiles, spatialOntology("warehouse").relationships.LANE);
const proposed = storeOntology(graph.db);  // inspect without installing
const current = await graph.getOntology(); // stored, canonical Relate document
await graph.refreshOntology({ exact: true }); // after direct Cypher edits
```

`spatialOntology(profile)` includes templates for the ten commands,
`fixtures`, `warehouse`, `borders`, `pdx`, `h3-fusion`, `districts`,
`conflation`, `one-way-out`, `trace`, `pdx-raw`, `workspace` and `all`.
Choose an initial template with `openSpatial({ profile: "fixtures" })`.

Discovery scans up to 10,000 entities in full. Above that, automatic discovery
samples 16 records per label and relationship type. Rare fields or endpoint
pairs may be absent. Inspect `extensions.custom.discovery` or request an exact
scan. Relate stores one document per database. Automatic refresh preserves
custom documents without the package ownership marker. Use `ontology: false`
to skip automatic installation and refresh. A successful import with an
`ontologyWarning` has committed its data. Retry metadata discovery separately.

## Offline archives and local builds

For a local archive, install with
`npm install ./johnymontana-spatially-relate-1.0.0.tgz`. Keep the pinned
engine and bundler dependencies in the target machine's npm cache.
See the [offline install checklist](https://johnymontana.github.io/spatially-relate/javascript-setup.html#offline-install).

## Geometry without a store

Run `npm run release:check` in `browser/` for a tested tarball and the
per-build `sizes.json` report.
Use the full entry point for commands, files, GeoParquet, graph queries and
persistence. Use `/local` for small collections of already decoded geometry.
It loads no database, raster module, network reader or map service.

```ts
import { openLocal, fromWkt } from "@johnymontana/spatially-relate/local";

const geo = await openLocal();
const frame = "yard";
const parent = { id: "hall", geometry: fromWkt("POLYGON((0 0,20 0,20 20,0 20,0 0))") };
const route = {
  id: "road", geometry: { type: "LineString", coordinates: [[-5, -2], [25, -2], [-5, -2]] }
} as const;
const visits = geo.proximity({ frame, route, targets: [parent], radiusM: 2, toleranceM: 1e-7 });
const footprint = geo.partition({ frame, parent, includeGeometry: true, parts: [
  { id: "wing", frame, priority: 2, geom: "POLYGON((0 0,10 0,10 20,0 20,0 0))" }
] });
for (const face of footprint.faces) {
  for (const [exterior, ...holes] of face.geometry.coordinates) console.log(face.owner, exterior, holes);
}
```

Copy the [dedicated worker](https://github.com/johnymontana/spatially-relate/blob/main/browser/example/local.worker.ts)
next to your Vite entry point and send a job. The first initialization in
a worker selects the asset. For a portable worker supply a blob URL, bytes
or a compiled WebAssembly.Module as `localWasm`. The raw asset is exported
as `@johnymontana/spatially-relate/local.wasm`. Revoke caller-owned blob
URLs after the worker has finished.

```ts
const worker = new Worker(new URL("./local.worker.ts", import.meta.url), { type: "module" });
worker.onmessage = ({ data }) => {
  console.log(data);
  worker.terminate();
};
worker.postMessage({});
```

- `geo.join({ left, right, radiusM })` takes two GeoJSON FeatureCollections
  with unique string Feature IDs on each side. It returns all qualifying
  `{ from, to, distanceM }` pairs in key order. Geometry is Point, LineString,
  MultiLineString, Polygon or MultiPolygon. Only XY is measured. The default
  frame is WGS84 in longitude, latitude order. Pass a shared metric `frame`
  for planar XY. Supply the same rounded coordinates as the graph for parity.
  Tests compare the full geometry distance kernel within 0.00001 m. Cost is
  proportional to the Cartesian product and the geometry work per pair.
- `proximity` and `partition` accept `{ id, geometry }` in a named local
  metre frame. Set `frame` on the query or on the route or parent. You can
  mix these rows with existing `{ id, frame, geom }` WKT rows. Frames must
  agree. Parts also need `priority`. The synchronous `toWkt(geometry)` and
  `fromWkt(wkt)` exports from `/local` convert the five shapes listed for
  `join` without opening a store or starting WASM. They write and read
  nonempty XY WKT. Keep rings closed. No reprojection takes place.
- A `proximity` visit is a closed interval at distance at most the radius, including
  endpoint contact, tangencies and zero-distance interiors. This measures
  proximity independently of visibility. The route is an ordered LineString
  or MultiLineString. Stations accumulate across components without gap
  length. Components, per-target occurrences and source edge indices are
  zero-based. Fractions run from 0 to 1 along each directed edge. Reversal
  maps [a,b] to [length-b,length-a]. Thresholds use 54 bisection steps with
  double precision. Gaps up to `toleranceM` (default 0) merge within a
  component. Exact distance ties favor the smaller route XY then target XY.
- `partition` clips polygonal parts to one polygonal parent, preserving holes.
  Higher signed integer priority wins, then smaller ID. A face may have
  several disconnected pieces. Set `includeGeometry: true` to add a
  `MultiPolygon` in `face.geometry` with each shell followed by its holes.
  The arrays use the same precision as `face.geom` and count toward `maxBytes`.
  The WKT, square metres, owner, other claims and a flag for tied top
  priority remain available by default. Unclaimed faces belong
  to the parent. Global overlap counts multiply claimed area once. Per-part
  overlap counts intersections with earlier claims. Zero-area contacts are
  orphans. Keep provenance and heights keyed by ID in the caller. Recompute
  only a changed parent. Invalid topology fails without a repair pass.
- Each synchronous call accepts `maxVertices` (100,000 per input side and
  per subdivision step), `maxCandidates` (100,000 pairs, face tests or
  edge, wall or interior checks) and `maxBytes` (8 MiB serialized output). Hard
  ceilings are 1,000,000 vertices, 2,000,000 candidates, 32 MiB output and
  8 MiB input. Errors return no partial result. Check a supplied AbortSignal
  before work and terminate the dedicated worker to interrupt WASM.
  Native Rust callers use `relate_geo_local::query(operation, &json)` with
  a top-level `frame`, `left` and `right` arrays of `{id, frame, geom}` WKT
  records plus the same limit and distance fields. Put one route or parent
  on the left and targets or prioritized parts on the right.

The release check installs the tarball into a clean Vite project. It measures
time to the first pair in fresh workers with URL assets on loopback, including
startup and data preparation. Timings depend on the host and browser caches.
The local worker must emit only its own WASM, below 600,000 gzip bytes and
one quarter of the full spatial raw size. The report lists the separate
engine, spatial and local sizes and savings before portable base64 encoding.

### Repeated placement checks

The same subpath exports `exclusionIndex(features, { frame, tileSizeM: 50 })`.
Supply validated closed metric Polygon or MultiPolygon coordinates with
holes, or directed LineStrings with explicit `leftM` and `rightM`. Each
segment has a flat-ended strip. Supply reviewed polygons for shaped joins
or end caps. Include a unique string `id`, `frame`, `source`, `kind`,
numeric `priority` and optional `level` and closed `height: [min, max]`.

Call `index.query([{ frame, start: [0, 1], end: [2, 1], radiusM: 0.1 }])`
for a swept disc. Omit the end for a disc, or both end and radius for a point.
Boundary contact blocks. Comparable vertical evidence can prove separation.
Unknown or conflicting evidence blocks with an ambiguity flag. The highest
priority then smallest ID wins. Pass `{ debug: true }` as the second argument
for visited cells. Transfer the returned `blocked.buffer` for compact flags.
Both building and querying accept an AbortSignal.

Query cost scales with covered cells, their references and the vertices
tested after deduplication. Inspect `cells`, `estimatedBytes`, `tests` and
`peakBytes`. The accounting includes index entries, batch results, candidate
sets and retained debug keys and excludes caller data and runtime overhead.
Defaults are 32 MiB, 100,000 cells and 1,000,000 vertex tests per batch.
The 8 km straight synthetic road in the Node tests spans 161 columns and
two rows at 50 m with 3 m left and 2 m right widths. The index estimate
is 57,340 bytes. A batch of 2,000 touching discs uses 10,000 vertex tests
and peaks at an estimated 569,596 bytes without debug keys. Split
long diagonal strips at tile boundaries to avoid indexing their whole
bounding box. On budget refusal split the batch or build smaller regional
indexes with a halo for widths and query radii, retaining stable IDs. Treat
a refused check as unresolved.

### Checking a projected footprint

Use [`/footprints`](https://github.com/johnymontana/spatially-relate/blob/main/terrain/FOOTPRINTS.md)
for all contacts along a projected path with a radius, including uncertainty, drift
and a separate source buffer. The standalone module works in a worker without
initialising the WASM bridge. Always check coverage before interpreting an empty result.

### Intersecting bearings

The `/bearings` entry point in the source tree runs without a store,
WASM or a projection library. Supply observations in one named planar
metre frame. Both angles are degrees clockwise from true north.
`convergenceDeg` is the true azimuth of grid north at each station.
For a surveyed local frame use its fixed +y azimuth. For projected maps
use the convergence at each observer. The grid direction equals
`trueDeg - convergenceDeg`. Verify the straight-ray approximation on
geodesic controls over the working area before using it farther afield.

```js
import { intersect, fan } from "@johnymontana/spatially-relate/bearings";

const a = { frame: "yard", origin: [10, 20], trueDeg: 2, convergenceDeg: 2 };
const b = { frame: "yard", origin: [2, 31], trueDeg: 92, convergenceDeg: 2 };
const crossing = intersect(a, b);  // forward at [10, 31], ranges [11, 8] m
const outline = fan(a, 20, 0.5);  // closed counterclockwise triangle
```

- `forward(a, rangeM)` travels a nonnegative distance along the grid
  direction. At that station `lateralError(rangeM, errorDeg)` gives the
  width to **one** side, equal to distance times tangent of the half-angle
  in degrees. The half-angle must be at least zero and below 90°.
  `fan` requires positive width and places the right and left vertices
  on a line perpendicular to the centre direction.
- `intersect` returns the smaller crossing angle and a point only for
  positive ranges on both rays. `parallel` and `opposite` include
  collinear rays (absolute sine below 1e-12). `backward` includes
  intersections at an origin. Each of these has null point and ranges.
- `fit([{ ...a, weight: 1 }, { ...b, weight: 1 }, ...])` minimises weighted
  squared perpendicular distances for at least two observations. Supply
  positive finite weights. Returns a point with along-ray ranges and signed
  residuals in input order (metres, positive to the right), or null for a
  singular, numerically unstable or non-forward solution. Inspect residuals,
  angle, frame extent and observation quality before accepting a location.

## Development

Use Node.js 22 (the CI version), stable Rust 1.99+, Clang/LLVM, `wasm-pack` and the
`wasm32-unknown-unknown` Rust target. From the repository root run

```sh
npm ci --prefix browser
npm test --prefix browser
npm ci --prefix web
npm run test:browser --prefix browser
(cd browser && npm pack)
python3 -m http.server 8000 --bind 127.0.0.1
```

Open [the local example](http://127.0.0.1:8000/browser/example/) and switch
between databases to compare the same four buildings before and after a join.
The browser test compiles a TypeScript consumer against the tarball, bundles
a worker and runs nine commands in Chrome. Set `CHROME_BIN` to use a
specific Chromium executable. `npm pack` rebuilds the package and writes
the tarball in `browser/`. It does not publish it.

## Versioned releases

To run the release check locally after the two locked installs above, use
`npm run release:check --prefix browser`. The check builds and tests the
package and then installs the exact archive into a fresh TypeScript/Vite
project. The output under `dist/browser-v<version>/` includes the tarball,
SHA256SUMS, runtime requirements and sizes.json. To compare with a previous
report, run `node scripts/artifact.mjs <version> /path/to/previous/sizes.json`
inside `browser/` after building. The report counts bytes for packaged
JavaScript, Relate, the spatial bridge, local geometry and raster modules
separately, using gzip and Brotli quality 6. It also records time to the
first join result in fresh full and local workers.
Measure peak memory on your own data and devices.

The [Browser package dry run](https://github.com/johnymontana/spatially-relate/actions/workflows/browser-release.yml)
tests the exact package version without publishing. To release, review the
[changelog](CHANGELOG.md) and follow the [maintainer instructions](https://github.com/johnymontana/spatially-relate/blob/main/docs/npm-releases.md).
Merging the prepared release PR triggers publication to npm and GitHub after
CI passes.

When available, download the archive and SHA256SUMS from the same release.
Read compatibility.md and verify the archive before installation.

```sh
sha256sum -c SHA256SUMS
npm install --save-exact ./johnymontana-spatially-relate-1.0.0.tgz @relate/relate-wasm@1.7.0
```

Keep the archive available at that relative path and commit the lockfile.
Serve each WASM asset as `application/wasm` from the application origin.
For offline use, cache the app, its workers and their WASM assets as a set.
For an upgrade, test the new archive and
runtime pair against a copy of the store. To roll back, restore the previous
archive, lockfile and compatible store snapshot, run `npm ci`, rebuild and
invalidate the app's old service-worker caches.

### Read-only geometry and track matching

[deriveGeometry](https://github.com/johnymontana/spatially-relate/blob/main/docs/derivatives.md) returns read-only geometry results.

`router.matchTrack` accepts per-part
`timesS`, `accuracyM` and level hints. See the
[time and accuracy example](https://github.com/johnymontana/spatially-relate/blob/main/docs/linear-routing.md#time-accuracy-and-levels)
for gap reasons and the limits of the uncalibrated score.

### Planning and checking a raster

The raster subpath exports three synchronous metadata helpers. They do no I/O.
Use a named metre frame or WGS84 longitude/latitude degrees. Supply the projection
yourself. Affines use [a,b,c,d,e,f] for X = a·column + b·row + c and
Y = d·column + e·row + f. A north-up grid normally has negative e.

```js
const corridor = store.corridor(line, 50)
const plan = planWindows(band, corridor, {blockWidth:256, blockHeight:256})
const transfer = plan.windows.reduce((n, w) => n + inventory.get(w.id).bytes, 0)
if (plan.atlas) {
  const crop = cropGrid(band, plan.atlas, savedCrop)
  const report = registration(crop, {frame:line.frame, controls})
  console.log(transfer, crop.width * crop.height * 4, report)
}
```

Use valid closed polygon rings. Even contact with a hole rim or block corner counts.
IDs are zero-based "row,col" in row-major order. Join these to your compressed
ranges and validators. The rectangular RGBA atlas estimate includes unused cells.
The planner checks only overlapping block envelopes and rejects more than
2 million units of vertex work or 65,536 windows by default.
Omit savedCrop to derive a transform, or supply it for exact validation.
Each control has an id, observed [column,row] in zero-based crop centre indices
and an independent reference [X,Y]. No rounding precedes the half-open outer
edge test at -0.5 and size minus 0.5. Missing or outside observations are excluded
from RMS and maxima. Signed residuals are observed minus reference in pixels
(du,dv) and frame units (dx,dy). Limit 10,000 controls. Account separately for
survey uncertainty, roof overhangs and your acceptance threshold.

A north-up WGS84 grid can use 0–360° longitudes. `planWindows` repeats a
polygon written in −180..180 one turn either way, so it also finds blocks
beyond the grid's seam. The atlas then spans the columns between them.
`registration` measures column residuals the shorter way round. A window
cannot wrap, so `cropGrid` rejects one that would continue past the last
column. Crop each side separately.

Zone statistics count every included centre once. On a longitude and
latitude grid, pass `weights: "area"` to `zones` to weigh each centre by
the ellipsoidal area of its cell. Coverage, mean, median and percentiles
then follow area, and the result adds `includedAreaM2`, `std` and
`integralM2`, or `areaM2` per code of a class grid. See
[weight cells by area](https://github.com/johnymontana/spatially-relate/blob/main/docs/terrain.md#weight-cells-by-area).

A band can stack grids along `axes` such as time and pressure level.
Pass `select` to read one slice by index or coordinate. `pointSeries`
and `zoneSeries` read a run of slices in one call and return typed
columns with a value, or a zone's mean, minimum, maximum and coverage,
per slice. With `reduce` they add the mean, minimum, maximum, sum or
least squares trend over the run and the number of valid slices, and
count the slices past a threshold, such as days above 35 °C. A tile
reader receives the slice as `index`. See
[stack slices](https://github.com/johnymontana/spatially-relate/blob/main/docs/terrain.md#stack-slices-along-time-and-level).

`points` and `profile` return typed arrays that own their buffers, so a
worker can transfer them. A missing number is NaN. `quality` tells a
position outside the grid (1) from a cell without data (2). See
[sample a grid](https://github.com/johnymontana/spatially-relate/blob/main/docs/terrain.md#sample-a-grid).

The [terrain worker](https://github.com/johnymontana/spatially-relate/blob/main/examples/terrain/worker.ts) samples across two synthetic
Terrarium tiles. Supply unmodified row-major RGB or RGBA bytes, never filtered,
gamma-corrected or premultiplied. Red × 256 + green + blue / 256 − 32768 gives
metres. Nonopaque pixels, noData heights and missing tiles (return null) are
masked. Keep unknown datums in separate sources. Web Mercator tile rows increase
southward with uniform projected spacing and latitude-dependent ground spacing.
The reader limits its output and one tile to 16 MiB by default. Raster usage
counts decoded sample windows. Bound transport, queueing, cache and retries in
your read function and honor its signal. For real [Mapzen terrain](https://registry.opendata.aws/terrain-tiles/)
check source rights and carry required attribution separately.

Visibility rows include the absolute zero-based observerIndex even after resuming
at nextStation. Pair it with target for identity. Strictly increasing finite
stationM values also round-trip exactly across the JSON boundary.

Use [`horizon`](https://github.com/johnymontana/spatially-relate/blob/main/docs/terrain.md#measure-the-terrain-horizon)
for a bilinear terrain profile in projected metres. Each ray gives a limiting
crest, minimum visible height above ground and signed clearance. An otherwise
clear ray through a partial obstacle model reports `unknown`.

### Sampling a Zarr array

The `/zarr` entry point opens one array of a Zarr store over HTTP and returns
the band and tile reader for `openRaster`. It loads no WASM and adds no dependency.

```js
import { openZarr } from "@johnymontana/spatially-relate/zarr"
const store = await openZarr("https://data.example/monthly.zarr", { array: "tas" })
const { band, pixels } = store.slab({ select: { time: 6 } })
const raster = await openRaster(band, pixels)
```

The array needs evenly spaced longitude and latitude coordinates. Arrays in
`zstd`, `blosc`, `gzip`, `zlib` or no compression open without options. The first
two load a small JavaScript decoder (4 kB and 6 kB with gzip) when a store first
needs it, so Vite needs `worker: { format: "es" }` for a worker that imports `/zarr`. Any other codec is refused by name unless you supply a decoder in `codecs`. Use `verify` to check each object before it is decoded
and `resolve` to map store keys to addresses. The
[guide](https://github.com/johnymontana/spatially-relate/blob/main/docs/zarr-grids.md) lists the supported formats, missing-value rules and limits.

### Reviewing directed routes offline

Import the pure functions from `@johnymontana/spatially-relate/analysis`.
The [typed review example](https://github.com/johnymontana/spatially-relate/blob/main/browser/example/review.ts) runs in Node 24 and in the
packed browser worker. These functions never open a store.

- Use `measureAxis(horizontal, driven)` for one connected component at a time.
  Supply cumulative metres at every vertex starting at zero. Duplicates
  must repeat on both axes. Interior boundaries belong to the outgoing
  nonempty edge and the finish to the last nonempty edge. Map projection
  edge and edgeFraction with at(), both overlay ends with interval(), and
  convert driven stations with stations() before raster.profile or substring.
  For [0,30,60] and [0,50,80], 15–45 maps to 25–65. Reverse both arrays by
  subtracting reversed values from their respective totals.
- Call `projectionVisits(line, at, store.project(line,[{at}],radius)[0].candidates)`
  in local metres. Supply a level in the projection request when known.
  Endpoint minima use incident edges at the same level, with 1e-7 m default
  tolerance. Adjacent ties favor the earlier edge. The default `mode: "all"`
  keeps interior projections even on consecutive edges of a smooth bend.
  For interactive picking, pass `{ mode: "pick", preferredM }` as the fourth
  argument. This keeps local residual minima across consecutive edges in
  the same component and level whose headings differ by less than 90°.
  Equal minima favor the earliest station. Nonadjacent returns remain.
  The active result minimizes residual or, if supplied, distance to
  `preferredM` among the remaining visits. Sorting
  costs O(k log k) plus scanning incident zero-length edges. Raw hits are unchanged.
- `resolveObservations` accepts visit-local metres. Convert fractions first,
  mirror [a,b] to [L-b,L-a] on reversal and preserve observation IDs. Fields
  are partitioned at all endpoints. Pieces include their start and only
  the last includes its end. Higher numeric priority wins among supported
  observations. Map to undefined for unsupported, false for explicit negative.
  Equal-priority disagreement remains a conflict unless resolve selects an ID.
  Raw observations and provenance survive. Fallback never increases coveredM.
  On Node 24 in the development Linux container, 10,000 disjoint one-metre
  observations took about 91 ms in one run. Overlapping evidence increases
  output in proportion to the active alternatives at each boundary.
- `analyzeProfile` uses metre heights and increasing stations within a part,
  or the zero-offset column of a raster profile. Grade is rise/run. Smoothing
  averages the two interpolated heights half a smoothing distance either
  side, clipped to contiguous valid samples. Direction +1 means ascent.
  Compare supportedM with bridgedM. Unknown metres count intervals touching
  invalid samples. Part gaps contribute neither. Heading changes are degrees
  clockwise, with the strongest turn retained in each apex neighbourhood.
- `diverseRoutes` ranks higher scores first with ID tie breaks. Each span
  supplies the full physical link length and two normalized fractions.
  Metres are unioned by key and level, independent of direction. Optional share
  removes common locked metres from both intersection and shorter denominator.
  Zero optional length counts as full overlap. Minimum unique distance is
  measured against the union of selections. The three ID lists give counts
  via length. Limits are 512 routes and 100,000 spans.
- `directedItinerary` works on a versioned table of already permitted roads.
  Each source, occurrence and level identifies one full link from fraction
  0 to 1. Supply forward and backward whole-link costs only where permitted.
  Use explicit level-separated junction IDs. A stop with just start is an
  anchor. Adding end locks that directed interval. Exclusions remove both
  directions and take precedence. Use reverseItinerary to reverse the request
  under the same permissions. With one route and no length bounds (the
  default), Dijkstra's algorithm settles each junction at most once per
  connector. Ties go to the shorter route, then to the lexicographically
  smaller sequence of encoded link keys and fractions. Requesting alternatives
  or setting a length bound enumerates simple connectors in cost order.
  Either search can revisit a link on another leg. Both require the route
  to reach the finish. The default budget covers 50,000 queued states across all
  legs. Improving a queued junction in place costs no extra state. Hard
  caps are 4,096 arcs per path and two million accumulated path entries.
  Use a worker for cancellation during synchronous search. This table
  does not model turn-state restrictions.

#### Comparing revisions

Page candidate matches first. For each page, use store.project to inspect
competing station hits, then sample only reviewed pairs in local metres.

```js
for (const page of candidatePages) {
  const {runs} = correspondLines(survey, page, {
    stepM: 2, radiusM: 5, maxJumpM: 6, maxRuns: 100, maxWork: 200000, signal
  })
  for (const run of runs) showForReview(run)
}
```

A run spans consecutive samples with strictly monotone target stations.
The work bound counts samples times target vertices. Gaps and large station
jumps split runs. Sampling can miss shorter changes. A competing projection
farther than maxJumpM along the target within ambiguityM of the best residual
marks ambiguity. Review parallel targets together. Keep incompatible levels
and unresolved alternatives out of reconcile.

For a located overlay encounter retain the original store.assessCrossing
result. Supply its source station, source key, visit and frame to
`transferCrossing`, with reviewed source and target station pairs, target
visits and signed lateral residuals. Only within matches have intervals.
Signed overshoot is in target metres. Unknown uncertainty stays unknown.
Keep structure-only evidence for misses and ambiguous visits. No topology,
water height or clearance follows from this calculation.

`planEdits` compares two immutable local revisions in metres. Use old source
fractions, a reference visit and explicit visit or physical scope. For reviewed
splits provide accepted maps with directed source and target fraction pairs.
A visit edit needs a contiguous unambiguous sequence. Limit targets to reviewed
visit IDs to disambiguate. Physical scope retains repeated overlaps. Provide
locks for required unchanged attributes and keepDirection for one-way edits.

By default the drift check samples each piece at its endpoints and regular
intervals based on `stepM` (10 m by default). Set `includeVertices: true` to
also check each bend on either revision inside the mapped span. Coincident
samples within a piece count once against `maxSamples` (100,000 across all
edits). Each piece lists `driftM` in increasing old source fraction order.
By default source fractions vary linearly with distance along a visit. For
a different calibration, supply `vertexFractions` on the visit, one per
`xy` point. They must start and end at the visit's `fractions` and advance
in that direction, repeating only at consecutive identical points. The
planner interpolates each edge using those fractions even for partial edits.

Review the displacement samples, source coverage and all conflicts before
rebuilding. Sampling is bounded evidence, never automatic permission to write.
