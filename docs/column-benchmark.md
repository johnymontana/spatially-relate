# Geometry pages and text exports on a repeated join

See the [Chromium worker sweep](../examples/performance/pages/README.md)
and [raw and compressed asset sizes, transfer, rendering and memory](../examples/performance/pages-results.md)
for a browser control with the same street grid. Byte counts and time to a usable
map answer different questions.

The [benchmark](../browser/scripts/benchmark-columns.mjs) builds a small in-memory
WGS 84 street grid using the browser package on Node. Each building sits
between two road sections. A 40 m geometry join associates each polygon
with both sections. Half of the footprints have a courtyard, one in three
heights is null, some heights are zero and all building IDs are decimal
strings above JavaScript's largest safe integer.

Run the following from the repository root with the
[browser build prerequisites](../browser/README.md) installed.

```sh
npm ci --prefix browser
npm run build --prefix browser
node --expose-gc browser/scripts/benchmark-columns.mjs
```

The three optional positional arguments are building count, page limit and
trial count. The defaults `1024 256 5` build 1,024 polygons, read 256 per
page and report medians over five trials. The input is generated locally.
A parity check before timing asserts the ordered associations and distances,
feature keys, height values and masks, frame, rings and every coordinate.

## Measurements

This run used Node v24.22.3 on a shared Linux host, with the v0.4.0 release
build (15,319,765 bytes of optimized vector WebAssembly). The default grid
has 1,024 buildings, 128 sections and 2,048 associations. The table reports
medians across five trials with 256 features per page.

| Receiver representation | Serialized bytes | Time to usable geometry | Owned buffer bytes | Estimated retained bytes |
|---|---:|---:|---:|---:|
| GeoJSON and association rows | 462,424 | 513.75 ms | 0 | 1,111,541 |
| Feature pages | 215,238 | 683.83 ms | 172,080 | 287,591 |

Both paths keep one geometry per building. The text path uses a single
`geo-export` and a Cypher query ordered by target then source. It sends two
strings, one for the GeoJSON and one for the JSON rows. The receiver parses
both. The column path calls `featurePage` until it exhausts the cursor, handing
off each result with transferable buffers. A viewer can use the page's
`targets[i]` as an index into `keys` and the feature offsets, avoiding a second
copy of a building's geometry. Its source section key is `sources[i]`.

In this fixture the numeric `attributes.height.values` column is a Float64Array.
For building index `j`, read `attributes.height.valid[j]` first. A zero in
the values array is a true height of zero when the mask is 1. A mask of 0
marks a missing value, whose numeric slot is also zero.

- The timer includes store reads, export, packaging and `structuredClone` in
  one process, plus JSON parsing on the text path. It stops with all geometry
  and links available to the receiver. It excludes imports, the spatial join,
  the parity check, rendering and worker scheduling. The parity check warms
  up both paths. Trial order alternates.
- Serialized size uses Node's `v8.serialize` on the two strings or the array
  of pages. It counts the full typed array contents. A real transfer moves
  buffer ownership, so these totals do not measure copied bytes.
- Owned bytes are the sum of the receiver's transferable buffer lengths.
  The text path has ordinary JavaScript objects. Retained size estimates
  the footprint of one complete receiver result, measured separately
  from query execution. After each trial the harness keeps eight additional
  results live by parsing the strings again or cloning the pages. It divides
  the change in `heapUsed` after forced collection by eight and adds the
  owned bytes for one result. This reduces noise from temporary query
  allocations. Interning or cached data can still affect estimates.
  Database storage, WASM linear memory and peak usage are outside this
  measure.

In this run the pages used fewer bytes and took more time. Each page has its
own query overhead. CPU contention on the shared host varied considerably
between runs and even changed the timing order. Rerun with typical feature
sizes, joins and page limits before choosing a batch size.

## Send a page from a module worker

For an open store with a completed join, request and transfer one page at a
time. Read `next` before releasing the page. Transferring detaches the sender's
buffers. The receiver owns them even after store closure.

```ts
import { transferList, type FeaturePage } from "@johnymontana/spatially-relate";

let after: string | undefined;
do {
  const page: FeaturePage = await store.featurePage({
    label: "Building", properties: ["height"], after, limit: 128,
    join: { from: "Section", type: "NEAR" }
  });
  after = page.next ?? undefined;
  postMessage(page, transferList(page));
} while (after !== undefined);
await store.close();
```
