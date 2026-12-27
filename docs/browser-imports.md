# Plan, cancel and resume a browser import

[Download per-feature rejections](rejections.md) with an optional topology
check. For multi-window imports use `details.execution.rejections` for
the combined page and `details.execution.windows` for per-window counts.


Use the fourth argument for execution controls. It never enters the stored
manifest. The [working example](../examples/roadside/worker.js) uses local
files, and these calls use a release.

```js
import {openSpatial, RangeCache} from "@johnymontana/spatially-relate";

const store = await openSpatial();
const cache = new RangeCache(16 * 1024 * 1024);
const cancel = new AbortController();
const limits = {maxTransferBytes: 32 * 1024 * 1024, maxDecodedBytes: 128 * 1024 * 1024, maxFeatures: 10000};
const options = {limits, cache, signal:cancel.signal, onProgress: e => console.log(e.phase, e.completed, e.unit)};
const flags = {theme:"buildings", release:"2026-12-16.0", bbox:"7.38,43.95,7.40,43.99"};
try {
  const plan = await store.plan("overture-to-graph", flags, undefined, options);
  console.table(plan.files);
  const result = await store.run("overture-to-graph", flags, undefined, {...options, plan});
  console.log(result.status, plan.projectedBytes, result.details.execution.networkBytes);
} catch (error) {
  console.warn(error.name, error.message, error.execution?.committed, error.execution?.resume);
} finally {
  cache.clear();
  await store.close();
}
```

A release can expire. Pin an available one for the entire import. A
`latest` plan resolves the release once and a reused plan supplies that
version. Execution reopens metadata and checks the source, filters, selected
files, exposed strong ETags and schema. A plan reserves no bytes and writes no nodes or run records.
Planning and execution have separate budgets. Subtract the first call's
`networkBytes` if both calls must share one allowance.

| Field | What it measures |
| --- | --- |
| `uploadBytes` | Local file sizes including selected sidecars. Reusing a plan verifies SHA-256 digests. |
| `metadataBytes` | Responses for listings, index and suffix/footer reads. A small object may fit entirely in its suffix. |
| `projectedBytes` | Compressed selected Parquet column lengths, including ranges already in the suffix. |
| `transferBytes` | Planned merged ranges outside the suffix, before optional cache hits. |
| `uncompressedBytes` | Selected uncompressed Parquet page sizes reported by the footer. |
| `rowUpperBound` | Rows in intersecting row groups before exact filtering. Null means unknown. |
| `networkBytes`, `reusedBytes` | HTTP body bytes consumed and validated bytes reused by this operation. |
| `indexes`, `indexBytes` | Candidate and skipped footer counts, fallback reasons, and bytes spent fetching the index. |

A whole remote document has unknown transfer size until fetched. Metadata,
decoded source data, host batches and peak heap usage are different measures.
See `unknown`. No heap guarantee is implied. `maxTransferBytes` bounds local
uploads or remote response bytes. Known chunk lengths are checked before
fetch, and the streaming reader stops at the first chunk over the limit for
unknown lengths. `maxDecodedBytes` checks file bytes, projected uncompressed
pages when known, and accumulated encoded graph row bytes. `maxFeatures`
bounds submitted rows conservatively, including generated arcs and links.
A refused batch never starts. Earlier batches can have committed.

Remote reads first try the public release's `collections.parquet`. The worker
retains at most two parsed indexes. It only follows assets within the expected
AWS release, theme and type prefix. Missing extents and boundary contacts
survive pruning. Split a dateline-spanning query into two boxes and merge
by key. The fallback lists the original prefix under the same limits, with
a ceiling of 32 release listing pages per operation.
Transportation needs actual segment bytes to derive the connector extent.
The 192 MiB combined compressed-range safeguard still applies to transportation
and divisions even with larger caller limits. Planning may download the first
pass. Use `plan.files` to inspect exactly which columns the reader requested.

## Cancellation and retries

Call `cancel.abort()` from a worker message or progress handler. Operations
are serialized per store. A queued abort prevents that job from starting.
Progress uses a per-call ID and monotonically increasing counters within
each phase. Unknown totals have no percentage. Fetch and retry delays
observe the signal. Synchronous decode, graph calls and geometry operations
finish the current call before processing messages. Progress callbacks can
stop the next batch immediately.

For CPU-heavy jobs use `{signal, windowSize: 256}` on geo-import,
overture-to-graph, osm-to-graph or a windowable geo-enrich pair join.
This uses the native cursor, yields the event loop between windows and
can rescan input. Do not combine it with a preflight plan, explicit limit
or managed partition. Each window has a run record. The returned summary
describes the last window. `details.execution.windows` lists all completed
windows and `committed` counts submitted rows and engine mutations across
them. A cancelled call rejects with `AbortError`. Retry from
`error.execution.resume` with the same inputs and pinned release. It points
at the start of the interrupted window. MERGE safely replays that window.

### Choose the right checkpoint

The [interactive CSV exercise](../examples/worker-quickstart#recover-a-partial-csv-import)
uses explicit two-row limits and a fresh plan per offset. With published
0.4.0, accumulate each call’s `details.execution.committed` counters and
inspect each window’s skips and warnings. Never derive a cursor by adding
those counters. Replaying a committed prefix can send the same key twice.
Check the stored features before offering an export.

| Operation | Advance only on a verified window | Hold constant |
|---|---|---|
| geo-import | Copy nextOffset into offset | File digest, feature order, bbox, key and label |
| geo-enrich pair join | Copy nextOffset into from-cursor, with from-limit | Both sets, source ordering, predicate, relationship type and parameters |
| geo-route isochrone | Manually copy nextOffset into origins-cursor, with origins-limit | Network revision, origin selection, profile, weight and bands |

A pair-join dry run creates no edges. A `failed` or `capacity` result can
leave commits. Inspect the run, correct the problem and replay from the
last verified boundary. Check exceptions for `execution.resume` and
`committed`. A cancelled queued operation may have neither. A metadata
warning can require a separate ontology refresh. Do not advance on
unexplained skips, a missing cursor or a cursor that does not increase.

A range cache belongs to its caller. Reuse the same instance for retries.
It always revalidates the suffix and needs a strong exposed ETag, total
length and an exact Content-Range. Signed URLs, credentials, redirected,
private, no-cache and no-store responses are ineligible. Servers need CORS
for Range and, for validated reuse, If-Range and ETag. Ineligible responses
still work without caching. Transient failures get up to three attempts.
An excessive Retry-After fails instead of retrying early. Evict an object
with `cache.evict(url)`, or clear everything with `cache.clear()`. No cache
entry records a database cursor or grants permission to skip a write.

## Transfer a page to a renderer

```js
import {transferList} from "@johnymontana/spatially-relate";
let after;
do {
  const page = await store.featurePage({label:"Building", properties:["height"],
    join:{from:"Section", type:"NEAR"}, limit:128, after});
  after = page.next;
  postMessage(page, transferList(page));
} while (after);
```

Omit `join` to read all features or `properties` for geometry only. Fields
are [typed here](../browser/operations.d.ts). Each page contains unique target
keys in lexical order. Read a stable snapshot without editing the graph between
pages. `targets[i]` indexes a building in this page for `sources[i]` and
`distanceM[i]` (NaN if absent). IDs are strings. Each scalar property
has a byte validity mask and values. Unsafe integer attributes become strings.
Numeric columns use transferable Float64 arrays with zero placeholders.
Null slots have a zero mask. Mixed types and strings use ordinary arrays.

Follow half-open `featureOffsets` into parts, `partOffsets` into rings,
then `ringOffsets` into XY pairs of the Float64 coordinate array. Each
polygon starts with its exterior followed by holes. A line or point has
one ring. Types 1–6 mean Point, LineString, Polygon, MultiPoint,
MultiLineString and MultiPolygon. GeometryCollection is unsupported.
WGS84 uses degrees, local frames use metres. One page holds at most
2,048 features, 64 properties, one million coordinate pairs and 65,536
associations. Reduce the limit for complex geometries. The buffers are
copies independent of WASM and remain valid after close. Transferring
detaches the sender's copies. See the [benchmark and results](column-benchmark.md).

See the [offline source checks and diagnostic table](https://johnymontana.github.io/spatially-relate/javascript-data.html#source-checks) for local alternatives to release reads and reproducible failure cases.

### Validating a windowed operation

With `windowSize`, the top-level summary describes only the final run, including
its run ID, elapsed time and phase counts. Check `details.execution.totals.complete`
before publishing a result. Use totals for whole-operation host counts, skipped
records, warningCount and (for joins) pairs. Inspect `execution.windows` in order
for warning strings and counts by run. An empty final window contributes zero.
Pairs count matches, including matches that already exist in the store.
On failure or cancellation, totals cover returned windows only. Use
`error.execution.committed` for confirmed writes, including in-flight batches,
and resume at `error.execution.resume`. Do not add committed to totals.

### Replacing a worker

The [page helper](../browser/example/modules.ts) compiles versioned engine, bridge
and optional raster URLs on demand. The [worker](../browser/example/modules.worker.ts)
receives structured clones and opens fresh memory and a fresh database each time.
Use a URL per fixed version. Standalone HTML may supply page-owned blob URLs
with application/wasm MIME and retain them until all workers finish. A bundler
must also resolve the worker script and its imports. Check CSP and browser module
cloning support. The helper retries failed loads on the next call, falls back on
DataCloneError and accepts byUrl for environments that fail asynchronously.

```ts
const owner = new RangeCache(8 * 1024 * 1024)
const start = (signal: AbortSignal) => job(urls, {signal, source: publicParquet, port: owner.connect()})
const abort = new AbortController()
const a = start(abort.signal).catch(e => e.name)
const b = start(new AbortController().signal)
abort.abort()
console.log(await a, await b)
owner.evict(publicParquet)
owner.clear()
```

Use one transferred port per trusted worker. Close it when done. Only share
public, unsigned, versioned objects. The owner retains bounded bytes in RAM
until cleared or the page exits. No database, files, cursors or track metadata
are sent through this port. Each operation fetches the suffix, requires an
unchanged strong validator, size, release and exact range, and checks SHA-256
before reuse. Private, no-cache, no-store and redirected reads bypass retention.
Invalidation prevents older pending puts from resurrecting cleared bytes.
A disconnected owner times out to an uncached read. Account for message copies
and hashing. The byte cap covers retained payloads. Inspect networkBytes,
reusedBytes and evictedBytes separately. Logical decode limits still apply.

### Private track preview

```js
const parts = await readTrackParts(file, { format:"gpx", spatialWasm, signal })
const [trimmed] = await readTrackParts(file, {
  format:"gpx", spatialWasm, signal, part:parts[0].part, startM:30, endM:90
})
const result = await router.matchTrack(trimmed, { radiusM:20 })
```

Before opening a store, supply the local bridge bytes or compiled module.
No engine or network is needed. Inputs are UTF-8 GPX tracks followed by routes,
or WGS84 GeoJSON lines in feature order. Use longitude, latitude throughout.
On a collection, feature or geometry, omit `frame` or set it to `"WGS84"`.
Omit `crs` or use a legacy named EPSG:4326 or OGC:CRS84 declaration.
Unknown or conflicting declarations reject the whole preview without
reprojection. Feature properties are ignored. Each returned LineString has per-sample
metre offsets from its own start. A trim is relative to one original part.
Default limits are 8 MiB, 100 tracks or features, 1,000 parts and 100,000 points.
The byte limit bounds the whole-document parsers. Invalid suffixes, exceeded
limits and invalid coordinates anywhere reject the whole request. Cancellation
interrupts streaming. Terminate a dedicated worker for immediate cancellation
during synchronous parsing. Coordinates remain sensitive even without attributes.
