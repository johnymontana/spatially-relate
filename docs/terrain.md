# Route encounters and terrain analysis

Use these operations to answer three separate questions. Where does a
route meet a feature? Which observations describe that encounter? What
does a sampled field say about the terrain? Each operation is read-only.
None creates a junction, routing edge or stored observation.

[Native line and crossing requests](native-geometry.md) · [Native terrain requests](native-terrain.md) ·
[Typed encounters](../browser/crossings.d.ts) · [Typed raster API](../browser/raster.d.ts) ·
[Worker](../examples/terrain/worker.ts) · [Rust example](../crates/relate-geo-raster/examples/terrain.rs) ·
[Fixtures](../fixtures/terrain) · [ADR 0041](adr/ADR/0041.md) · [ADR 0042](adr/ADR/0042.md)

## Locate repeated encounters

Pass keyed [convention](conventions.md) WKT to an open store. Each input
uses one explicit frame, either `"WGS84"` for longitude and latitude in
degrees, or the key of a local frame in metres. In an application, project
`n.key AS id, n.geom AS geom, coalesce(n.frame, "WGS84") AS frame` from
each side of a graph query. Skip non-line road features. To run these
examples, copy the [fixtures](../fixtures) into your static directory.

```js
import { openSpatial, interiorMetres } from "@johnymontana/spatially-relate";

const store = await openSpatial();
const read = async name => (await fetch("/fixtures/terrain/" + name + ".json")).json();
const request = await read("overlay");
const rows = store.overlay(request);
const forest = rows.filter(r => r.target === "forest");
console.table(forest.filter(r => r.kind === "inside")); // [10,30), [40,80)
console.log(interiorMetres(rows)); // 60, even with the second woodland

for (const page of store.overlayWindows(request, 2)) {
  console.log(page.segments, page.complete, page.rows);
}
```

Input `routes` are lines or multilines. A target can also be a polygon or
multipolygon, including holes. `toleranceM` is required and nonnegative.
It applies to duplicate contacts at a shared vertex. It does not buffer
the polygon or merge nearby revisits. A spatial index selects candidate
targets per route segment. Each split interval is classified at its
interior. `inside` intervals count toward coverage. `boundary` intervals
are reported separately and suppress duplicate endpoint touches. A
single point has zero length and one of four kinds.

| Kind | Interpretation |
| --- | --- |
| `entry` / `exit` | Transition into or out of polygon interior |
| `crossing` | Incident route and target line directions alternate around a contact |
| `touch` | Tangency or an isolated contact at an endpoint |

The result is ordered by input route, zero-based part and station. Station
zero is the first vertex **of that part**. Fractions divide by `lengthM` of
that same part. `segment` and `endSegment` index the original coordinates,
including duplicates. A numbered `occurrence` identifies each row within
a route, part and target. `clip: true` adds WKT at convention precision.
For classification totals use `interiorMetres` with rows from one part.
Keep individual rows when attaching provenance. A window advances at
most the requested number of source segments and retains unfinished
contacts until the end of a part. Iteration can return an empty page.
Breaking out of the loop releases the cursor.

For WGS 84, each segment length comes from the ellipsoid. Intersections
use straight segments in source coordinates and map the chord fraction
onto that length. Densify long geographic segments before comparing
with geodesic interpolation. Split an antimeridian crossing first. The
kernel rejects apparent longitude jumps of 180° or more. The native and
WASM fixtures check the WGS 84 equatorial midpoint within 0.00001 m.

## Assess crossing evidence

Map each source interval into the same route part's metres first. For
example, a road segment's 0.25–0.50 interval on a forward 20 m piece
starting at station 30 becomes [35,40). A reversed piece becomes [40,45).
Apply only the interval appropriate to this visit.
[segmentAssertions](../examples/terrain/review.mjs) reads travel-oriented
[Overture intervals](../extensions/overture-to-graph/README.md#directed-road-intervals)
and [selected OSM tags](../extensions/osm-to-graph/README.md#selected-way-tags).
It maps a whole directed arc to route stations once. Avoid reversing an
already oriented `local` range again. The example skips rules with
conditions beyond travel direction. Use the source's
versioned dataset key as `vertex.authority` when supplying authoritative
connector or shared-node IDs. Leave the field absent for geometric
candidates, ambiguous matches and inferred identities.

```js
const encounter = rows.find(r => r.target === "river" && r.kind === "crossing");
const { assertions } = await read("crossing");
const evidence = store.assessCrossing({
  pair: [encounter.route, encounter.target], occurrence: encounter.occurrence,
  atM: encounter.startM, lengthM: encounter.lengthM, toleranceM: 0.1,
  assertions,
});
console.log(evidence.topology, evidence.vertical, evidence.structures);
// unknown, secondAbove, ["unknown", { known: "bridge" }]
```

The assessor sorts the pair by ID. `firstAbove` always refers to the
lexically first ID in the returned pair. `structures` follows that order.
A bridge tag alone proves neither connectivity nor measured clearance.
A missing connector leaves topology unknown. Matching authoritative
vertex IDs in the same namespace support `connected`. Distinct IDs in that
namespace support `separate`. Relative levels compare only within one
`level.system`. Surveyed surface elevations use matching known datums
and `toleranceM` in metres. Unknown values, disagreements and unmapped
structures remain visible through the three findings, `warnings`, raw
`assertions` and `applied` assertion IDs.

Intervals include the start and exclude the end, except at the final
route endpoint. Equal bounds represent a point observation. `windowM`
bounds the span around the event with these assertions. `reverse: true`
assesses the original encounter and reflects its distances and source
bounds about the part length. The occurrence and vertical interpretation
stay fixed. Recompute at a different station from the original inputs.

Here is one application-owned materialization after review. Assume the
two endpoints already exist. Key each fact by revision and visit and keep
the assertions for later review. Do not substitute a routing edge.

```js
const key = JSON.stringify(["r1", encounter.route, encounter.part,
  encounter.target, encounter.occurrence]);
await store.query(`
  MATCH (a:Road {key: $road}), (b:Water {key: $water})
  MERGE (a)-[r:CROSSES_WATER {key: $key}]->(b)
  SET r.atM = $station, r.evidence = $evidence`, {
  road: encounter.route, water: encounter.target, key,
  station: encounter.startM, evidence: JSON.stringify(evidence),
});
```

For batches, [review.mjs](../examples/terrain/review.mjs) shows how to
send distinct reviewed water encounters or visibility windows to
[managed assertion reconciliation](recipes/derived-evidence.md).
Only publish a complete, reviewed partition. Keep graph revisions in the
scope and the part and visit indices in each fact's occurrence key.

## Sample a grid

Importing the vector package alone needs no raster code. The
`@johnymontana/spatially-relate/raster` entry point loads its own small
WASM module. Supply `{ rasterWasm }` as a third argument for an explicit
URL or bytes. The raster module needs neither a graph nor a Relate engine.

```js
const { openRaster, surfaceFromHeight } = await import("@johnymontana/spatially-relate/raster");
const fixture = await read("raster");
const ground = await openRaster(fixture.band, { data: Float32Array.from(fixture.data) });
const points = { frame: "yard", points: [[0, 0], [1.5, 0.5]], method: "bilinear" };
const samples = await ground.points(points);
console.log(samples.values); // 0, 2.5 metres
const heights = await openRaster({ ...fixture.band, layer: "objects", kind: "height" },
  { data: new Uint8Array(25).fill(8) });
console.log(surfaceFromHeight(samples, await heights.points(points)).values); // 8, 10.5
```

A band declares frame, source, layer, vertical datum (or `"unknown"`),
units, kind, width, height and pixel convention. Its affine transform
`[a,b,c,d,e,f]` maps column i and row j to `(a*i+b*j+c, d*i+e*j+f)`.
For `pixel: "center"`, integer indices refer to sample centres. With
`"corner"`, add half a pixel to each index to find the centre. Rows are
stored consecutively starting at row zero. For a north-up grid, e is
usually negative. Axis lengths appear as `resolution` in frame units
(degrees for WGS 84). Requested station spacing is always in metres.

Raw `noData`, nonfinite samples and zeroes in the optional `valid` byte
mask are missing. Physical values equal `raw * scale + offset`, with
defaults 1 and 0. No unit conversion is implicit. Categorical grids
require integer codes, identity scaling and nearest sampling. Nearest
is the default, with ties going to the higher index. The footprint
includes the lower half-pixel edge and excludes the upper edge in index
space. Bilinear interpolation clamps at edge centres within the footprint.
Any missing neighbour with nonzero weight makes the result missing.

`points` returns one entry per position, in request order, in typed
arrays. `x`, `y` and `values` are Float64 arrays, and `valid` and
`quality` are byte arrays. A sample without a value is NaN in `values`
with 0 in `valid`. `quality` gives the reason: 1 for a position outside
the grid and 2 for a cell without data. A valid sample is never NaN and
has quality 0, so an elevation of zero stays a value. Each array owns
its buffer and can be transferred from a worker.

These columns leave the WASM module as typed arrays. No sample is
written as text and parsed again, which keeps large batches cheap. With
Node 22.24.0 and a release build, 100,000 nearest samples of a cached
1440 × 721 grid took 65 ms. Passing the same result as text took 135 ms.
The rest is mostly the request, whose positions are still JSON. `zones`
and `visibility` return short summaries as before.

Use `surfaceFromHeight` only with co-registered ground and height samples.
It checks dimensions, affine transform, pixel convention, frame, units,
known datum, positions and interpolation method. Align layers upstream
when they differ. Keep bare earth, object height and surface elevations
distinct. The kernel neither guesses a CRS nor applies a datum shift.

### Use a global grid

A WGS 84 grid whose columns run along parallels (`b` and `d` are zero)
can use either longitude convention. Its corner longitudes lie between
−540° and 540° and its columns span at most 360°. Sampling moves each
position by whole turns of longitude onto the grid, so `[-170, 10]`
reads a 0–360° grid at 190°. `points` also accepts longitudes up to
360°. Results return positions as the caller wrote them.

```js
const model = await openRaster({
  source: "model", layer: "tas", kind: "continuous", frame: "WGS84",
  datum: "unknown", units: "K", pixel: "center",
  affine: [0.25, 0, 0, 0, -0.25, 90], width: 1440, height: 721,
}, { data: field }); // 1440 × 721 values in row order
const seam = await model.points({ frame: "WGS84", method: "bilinear",
  points: [[-0.1, 51.5], [359.9, 51.5], [180, -90]] });
console.log(seam.valid); // 1, 1, 1: both seam positions blend columns 1439 and 0
```

A grid is a full circle when its columns span 360° to within a hundredth
of a cell. This allows for a step read from single-precision metadata up
to 160,000 columns. On a wider grid such a step can miss by more, and the
grid is refused or treated as regional. Pass `360 / width` instead. The
last column of a full circle neighbours its first. Nearest and bilinear sampling continue
across that seam, and a tile read there requests the last and the first
tile of the row, never a window beyond the grid. This includes a −180°
to 180° global grid, whose bilinear samples near ±180° used to clamp at
the edge columns. A grid that stops short of the full circle never
wraps. Bilinear sampling clamps at its edge columns and a position in
the gap is outside. A span above 360° is refused, so drop a repeated
closing column first.

Rows can reach the poles. A position on a pole belongs to the row that
meets it, as does one in a sliver that rounding leaves between that row
and the pole. A grid with a row of samples on a pole is accepted,
although half of each of those cells would pass the pole. The cells end
at the pole and `validAreaM2` counts them as polar caps. Row centres beyond a
pole are refused. A rotated or skewed WGS 84 grid, or one stored with
latitude along its rows, has no seam along a meridian here. It must stay
within ±180° and ±90° and never wraps.

Profile lines and zone polygons use −180° to 180° whatever the grid
uses, and a line or ring that crosses the antimeridian is split there
first. [ADR 0077](adr/ADR/0077.md) records these rules. Cells of such a
grid shrink towards the poles, so [weight zones by area](#weight-cells-by-area)
for a mean over a wide range of latitudes.

### Work with tiles

Instead of an in-memory array, supply a `readWindow` function returning
`{ data, valid? }` synchronously or asynchronously for the requested
`{ x, y, width, height, signal }` in integer grid indices. Each call
requests one clipped tile. The [local COG reader](../examples/terrain/ramp-reader.mjs)
demonstrates decoding the [included GeoTIFF](../fixtures/terrain/ramp.tif)
without a dependency. It handles the fixture's precise layout only.
A production reader can call an application-owned local or remote decoder.
Pass the signal through and enforce transport byte limits in that reader.

| Per-call option | Default | What it bounds |
| --- | ---: | --- |
| `tileSize` | 128 | Tile edge in pixels, 1 to 2048 |
| `cacheTiles` | 8 | Decoded tiles retained by the LRU cache, 1 to 256 |
| `maxBytes` | 67,108,864 | Cumulative decoded tile reads at eight bytes per sample, including rereads |
| `maxCells` | 1,000,000 | Point or profile samples, zone candidate centres, or rays plus traversed terrain cells. A [series](#follow-points-and-zones-along-an-axis) counts every slice |

The kernel checks the byte budget before requesting a tile. `usage`
reports reads, decoded bytes, peak cache bytes and work units. The
reported cache excludes transport, JS arrays, per-zone statistics,
request and result buffers. JS calls use a fresh cache. Native limits
and usage persist for one `Raster` instance. A failed read, exhausted
cell or byte budget, or cancellation rejects the call. Use a worker
and an `AbortSignal` to cancel reads and yield during long cached loops.

Zones are taken one at a time, each tile by tile. A zone therefore reads
each of its tiles once at most, however wide it is and whatever
`cacheTiles` holds. Each zone uses its cached tiles first. Zone order
and the tiles left in the cache affect `usage.reads` for the whole
request. A later zone must read an evicted tile again if it needs it.
Processing cells in tile order can change which tiles survive, so even
a request that used to fit a tight `maxBytes` can now exceed it. Group
neighbouring zones together to improve reuse, or raise `cacheTiles` or
`maxBytes` within the caller's limits.

On a 0.25° grid of 1440 × 721 centres, a zone from the equator to 80°N
spans 36 tiles at `tileSize: 128` and makes 36 reads.
A zone over the whole grid only needs a `maxCells` of 1,038,961, since
both ends of its ring, at −180° and 180°, are candidates.
The native command refuses a `maxCells` or `maxBytes` above the default.
See [what fits on a global grid and how to go past it](native-terrain.md#check-what-fits-on-a-global-grid).

The cells of one zone are held in memory until it is summarised, reported
as `bufferBytes`. They take 28 bytes per included cell on the grid, or 44
with [area weights](#weight-cells-by-area). The list of cells, 16 of those
bytes, grows by doubling and can reserve up to twice its length. Sorting
it briefly takes about 16 bytes more per cell, which `bufferBytes` leaves
out.

Listing and sorting the cells take CPU time even for cells with missing
values. The [measurements in #347](https://github.com/johnymontana/spatially-relate/pull/347)
put the extra cost at about 0.1 µs per included cell on a busy four-core
Linux machine (native release build, equal weights, best of three).
Large zones whose tiles already fit in the cache can run more slowly,
especially with small tiles or mostly missing values.

### Stack slices along time and level

A band can hold a stack of grids with one shared transform. Declare up
to four `axes`, slowest first. Each has a unique `name`, `units` and one
coordinate per slice in `values`, strictly increasing or decreasing. The
pixels hold one grid after the other, with the last axis varying
fastest, the order a (time, level, latitude, longitude) array has.
Scale, offset, units and `noData` apply to every slice.

```js
const warming = await openRaster({
  source: "model", layer: "ta", kind: "continuous", frame: "WGS84",
  datum: "unknown", units: "K", pixel: "corner",
  affine: [90, 0, -180, 0, -90, 90], width: 4, height: 2,
  axes: [
    { name: "time", values: [0, 365, 730], units: "days since 2000-01-01", calendar: "noleap" },
    { name: "level", values: [1000, 500], units: "hPa" },
  ],
}, { data: Float64Array.from({ length: 48 }, (_, i) =>
  280 + Math.floor(i / 16) - 20 * (Math.floor(i / 8) % 2)) }); // 1 K a year, 20 K colder at 500 hPa
const aloft = await warming.points({ frame: "WGS84", points: [[10, 40]],
  select: { time: { index: 2 }, level: { value: 600, match: "nearest" } } });
console.log(aloft.values[0], aloft.selection[1]); // 262, { axis: "level", index: 1, value: 500 }
```

`points`, `profile`, `zones`, `horizon` and `visibility` read one slice. Name it in
`select`, with one selector per axis. An axis of a single slice may be
left out. Omitting any other axis is an error.

| Selector | Slice |
| --- | --- |
| `{ index }` | By zero-based index |
| `{ value }` | The coordinate must be on the axis exactly |
| `{ value, match: "nearest" }` | The closest coordinate, a tie going to the higher index |

An index or value beyond the ends of the axis is refused, also with
`nearest`. The result's `selection` gives the index and coordinate read.

Coordinates are numbers in the units you declare. `units` and `calendar`
are carried into the result as text. The kernel does no date arithmetic,
so convert a date with the calendar of the source first. Number
categories such as scenarios yourself and use the unit `"1"`.

A [tile reader](#work-with-tiles) for a stack also receives `index`, an
array with the slice along each axis in the order of `axes`. Each tile
belongs to one slice and the cache holds tiles of any slices within
`cacheTiles`. A band without axes calls the reader as before.

### Follow points and zones along an axis

`pointSeries` and `zoneSeries` evaluate a run of slices in one call.
`along` names the axis. All of its slices are read unless you add
`range: [low, high]`, a closed interval of coordinates, or
`indices: [first, last]`, both included. A range may pass the ends of
the axis, so check `coordinates` for what was read. It is refused when
it contains no slice. Other axes still need a selector.

```js
const level = { value: 1000 };
const series = await warming.pointSeries({ frame: "WGS84", points: [[10, 40], [100, -40]],
  select: { level }, along: { axis: "time", range: [0, 730] },
  reduce: { statistics: ["mean", "trend"] } });
const slices = series.coordinates.length;
console.log(series.values.subarray(slices, 2 * slices)); // second point: 280, 281, 282
console.log(series.reduced.mean[1], series.reduced.trend[1] * 365); // 281, 1 K a year
const east = "POLYGON((0 -80,90 -80,179 -80,179 80,90 80,0 80,0 -80))";
const means = await warming.zoneSeries({ frame: "WGS84", weights: "area",
  zones: [{ id: "east", geometries: [east] }], select: { level }, along: { axis: "time" } });
console.log(means.mean, means.coverage); // one of each per year
```

Columns are typed arrays. Point or zone `i` and slice `s` are at
`i * coordinates.length + s`, so one series is a contiguous `subarray`.

| Result | Per point or zone and slice | Per slice | Per point or zone |
| --- | --- | --- | --- |
| `pointSeries` | `values`, `quality` | `coverage`, the share of points with a value | `x`, `y` |
| `zoneSeries` | `valid`, `coverage`, `validAreaM2`, `mean`, `min`, `max` | | `zones`: `id`, `included`, `outside` and, with area weights, `includedAreaM2` |

Each slice has the value of the same single-slice request, a zone's
`mean` to within rounding. `weights` and `minCoverage` work
[as in `zones`](#weight-cells-by-area), per slice. For a median,
percentiles, a standard deviation or a class histogram, call `zones` with
one slice selected. A class grid has a point series only.

`reduce` adds `reduced`, with a column for each of the `statistics`
`mean`, `min`, `max`, `sum` and `trend`. It can also
[count slices past a threshold](#count-slices-above-or-below-a-threshold).
Every slice counts alike, whatever its spacing. `trend` is the least
squares slope per unit of the axis coordinate, per day for `days since`.
Missing values enter as follows.

- A slice without a value is left out. `count` says how many had one.
- A result needs `minCount` valid slices, by default all of them. With
  fewer it is NaN. A trend needs two in any case.
- `sum` adds the valid slices and does not fill gaps. With a lower
  `minCount` it is a partial total.
- A zone is **averaged over space first**. The reduction runs over the
  slice means in `mean`, and a slice without data or below `minCoverage`
  is missing. `min` is thus the lowest slice mean, not the lowest cell.

Averaging each cell over time first gives the same mean, sum and trend
when no data are missing. With gaps it does not. Cells with values
`[0, 4, 8]` and `[–, –, 6]` have slice means 0, 4 and 7, so the zone mean
is 3.67. The cell means are 4 and 6, which average to 5. Set
`minCoverage` to drop slices with too few cells. To average over time
first, reduce a `pointSeries` at the cell centres and weigh the results
yourself. Extremes differ between the two orders without any gap.

A point series costs one unit of `maxCells` per point and slice. A zone
series costs its candidate centres once, then each included cell on the
grid per slice, and at least one unit per zone and slice. The call is
refused before the first read when the slices do not fit. Within a slice
tiles are visited one after the other, so each is read once with any
cache size, or again only for bilinear samples between two tiles.
`maxBytes` covers the tiles of all slices: at the default, eight slices
of a 1440 × 721 grid. Raise both limits for a long series, or
[split it for the native command](native-terrain.md#go-past-the-ceiling),
which cannot raise them. Slices are visited in turn, so a reader whose
source chunks span several slices should keep decoded chunks between
calls. A zone series also holds its
cells in memory, reported as `bufferBytes`. Pass `series: false` to
`pointSeries` with a reduction to return no value per slice, which a trend
map needs to stay small.

[ADR 0082](adr/ADR/0082.md) records these choices.

### Count slices above or below a threshold

Put up to 16 `thresholds` in `reduce`, with or without `statistics`, to
count slices such as days above 35 °C. Each is an object with one key,
`greaterThan`, `atLeast`, `lessThan` or `atMost`, and a number in the
band's units after scale and offset.

```js
const hot = await openRaster({
  source: "model", layer: "tasmax", kind: "continuous", frame: "yard",
  datum: "unknown", units: "degC", pixel: "center",
  affine: [1, 0, 0, 0, 1, 0], width: 2, height: 1,
  axes: [{ name: "time", values: [0, 1, 2], units: "days since 2000-07-01" }],
}, { data: Float64Array.of(36, 30, 36, 32, 38, 34) }); // west, east, once a day
const reduce = { thresholds: [{ greaterThan: 35 }] };
const cells = await hot.pointSeries({ frame: "yard", points: [[0, 0], [1, 0]],
  along: { axis: "time" }, reduce });
console.log(cells.reduced.thresholds[0].passed, cells.reduced.count); // 3, 0 of 3, 3 days
const both = await hot.zoneSeries({ frame: "yard", along: { axis: "time" }, reduce,
  zones: [{ id: "both", geometries: ["POLYGON((-1 -1,2 -1,2 1,-1 1,-1 -1))"] }] });
console.log(both.mean, both.reduced.thresholds[0].passed); // 33, 34, 36 and 1 day
```

`reduced.thresholds` repeats each threshold in the order of the request
and adds `passed`, one number per point or zone. It is out of
`reduced.count`, the valid slices, so the fraction is `passed / count`. A
missing slice neither passes nor fails. With fewer than `minCount` valid
slices `passed` is NaN, or `null` in native JSON.

For a point, the sample in each slice is compared. For a zone it is the
slice's `mean`, the only statistic a threshold takes. **The count is not
the share of the zone's area above the threshold.** In the example the
west half is above 35 °C every day, so half of the area always is. The
mean of the zone is above 35 °C on one day. For days per cell, count a
`pointSeries` at the cell centres, and average those counts with the cell
areas as weights for the mean days over the area. To count days on which
any cell is above 35 °C, count the slices of `zoneSeries` whose `max` is above it.

Values are compared as 64-bit floats without a tolerance, and a value
equal to the threshold passes `atLeast` and `atMost` only. Rounding can
put a value just beside the decimal you have in mind. A raw 3 with a
`scale` of 0.1 decodes to slightly more than 0.3, a `Float32Array` holds
308.15 as slightly less, and the mean of equal cells can miss their value
by a few last digits. Where that matters, put the threshold between two
values the data can take, such as 0.35.

### Profile and signed offsets

```js
const profile = await ground.profile({
  frame: "yard", line: [[0, 2], [4, 2]], stepM: 1,
  offsetsM: [-1, 0, 1], method: "bilinear",
}, { tileSize: 2, cacheTiles: 4, maxBytes: 200 });
console.log(profile.validMetres, profile.coverage); // [4, 4, 4], 1
```

Supply either `stepM` (including both endpoints) or strictly increasing
`stationsM`. The default offset is zero. Positive offsets lie to the left
of travel in a right-handed x/y frame, using local east/north for WGS 84.
The horizontal tangent bisects incoming and outgoing unit directions.
Repeated coordinates are skipped. A 180° reversal leaves nonzero offsets
unresolved. Supply `tangents` per station to override the local direction.
Reversal exchanges sides at the reflected station.

Output columns are in station order, with offsets in caller order at
each station. `stationM`, `offsetM`, `x`, `y` and `values` are transferable
Float64 arrays. Invalid values are NaN. `valid` and `quality` are byte
arrays. Quality 0 is valid, 1 outside, 2 no-data, 3 ambiguous tangent.
`coverage` counts valid samples over all requested samples. `validMetres`
sums adjacent supported intervals independently for each offset. The
[worker](../examples/terrain/worker.ts) fits a transverse slope only where
both shoulders and the centre have valid elevations.

## Summarize actual footprints

```js
const { zones } = await heights.zones(fixture.zones);
const roof = zones.find(z => z.id === "roof");
if (roof.values) {
  const [, p90] = roof.values.percentiles.find(([p]) => p === 90);
  await store.query(`
    MATCH (b:Building {key: $building})
    MERGE (m:Measurement {key: $key})
    SET m.p90M = $p90, m.coverage = $coverage, m.layer = $layer
    MERGE (b)-[:HAS_MEASUREMENT {key: $key}]->(m)`, {
    building: roof.id, key: JSON.stringify(["r1", roof.id, heights.band.layer]),
    p90, coverage: roof.coverage, layer: heights.band.layer,
  });
}
```

A zone's `geometries` are polygon or multipolygon WKT strings. A pixel
counts once if its centre is strictly inside any member and outside the
interiors of all optional `exclude` polygons. This handles holes and
dissolves overlap across group members. Use an outer survey buffer as
a separate zone and exclude the building footprint to sample a ground
ring. A centre exactly on a ring boundary is outside that polygon.
The antimeridian and the poles are edges of the chart, not of a zone.
On a WGS 84 grid, a centre on the ±180° meridian counts when the edges
of a zone split there cover it from both sides. A centre on a pole
counts where an edge of the zone runs along that pole. The ends of such
an edge remain boundary, also where two polygons of a zone meet end to
end. The rule is the same for a centre on the meridian or a pole that the
grid has no column or row for. It counts once, as out of bounds.
A zone in −180° to 180° also finds the columns of a 0–360° grid,
including a zone that straddles Greenwich.
Excluded centres leave the denominator. No-data and out-of-bounds
centres remain in `included`. `validAreaM2` sums whole valid cell areas,
using ellipsoidal areas for WGS 84. Statistics weight each centre equally
unless the request [weights cells by area](#weight-cells-by-area).

Empty and subpixel zones with no included centres have zero coverage.
Missing data or coverage below `minCoverage` yields `values: null` with
the counts retained. Exact percentiles sort valid values and interpolate
linearly at index `p / 100 * (n - 1)`. Class grids return a histogram of
original integer codes. Storage is bounded by the
[cells of one zone](#work-with-tiles), the cache, inputs and summaries.
For 1,000 zones covering 256,000 centres, the
[measurement script](../examples/terrain/measure.mjs) reached a median
peak process RSS of 93,496 KiB over five runs on Linux with Node 22.24.0
and a release WASM build.
Decoded peak cache was 32,768 bytes and the largest zone's `bufferBytes`
was 7,168.
Process RSS depends on the runtime and build.

### Weight cells by area

On a longitude and latitude grid a cell near a pole covers far less
ground than one at the equator. Equal weights then pull a mean towards
high latitudes. Set `weights: "area"` to weigh each included centre by
the area of its cell. The default, `"equal"`, returns exactly the fields
and values described above.

```js
const north = "POLYGON((-180 0,-90 0,0 0,90 0,180 0,180 80,90 80,0 80,-90 80,-180 80,-180 0))";
const { zones: [zone] } = await model.zones({ frame: "WGS84", weights: "area",
  zones: [{ id: "north", geometries: [north] }] });
const { mean, integralM2 } = zone.values;
console.log(mean === integralM2 / zone.validAreaM2, zone.coverage); // true, 1
```

The weight is the area that `validAreaM2` sums. In WGS 84 it is the exact
area on the ellipsoid between the cell's two parallels and two meridians,
ending at a pole. It holds for cells of any size, including the single
360° column of a zonal mean, and for a grid stored with latitude along
its rows. All cells add up to the ellipsoid. A rotated or skewed
WGS 84 grid uses the geodesic polygon through a cell's
four corners instead, so keep its cells to a few degrees. In a local
frame every cell has the same area. Inclusion still tests the centre, so
a cell counts whole or not at all. Valid cells without any area yield
`values: null`.

| Field | With `weights: "area"` |
| --- | --- |
| `weights` | `"area"`. Absent from a default result |
| `includedAreaM2` | Area of all included cells, with or without data and beyond the grid |
| `coverage` | `validAreaM2 / includedAreaM2`. `minCoverage` applies to this share |
| `included`, `valid`, `outside` | Counts of centres, as before |
| `values.min`, `values.max` | Unchanged |
| `values.integralM2` | Sum of value × cell area, in the band's units × m² |
| `values.mean` | `integralM2 / validAreaM2` |
| `values.std` | Square root of the weighted mean of squared differences from `mean` |
| `values.median`, `values.percentiles` | Weighted percentiles, by the rule below |
| `values.areaM2` | Class grids only: valid area per code, beside the `histogram` counts |

Weighted percentiles sort the valid samples by value, then by weight.
The first sample is at position 0. Each next one lies further by the
mean of its weight and the previous sample's. The percentile `p` is
interpolated linearly at `p / 100` of the last position. Values 10, 20
and 30 with weights 1, 1 and 2 lie at 0, 1 and 2.5, so the median is at
1.25 and equals 20 + 10 × 0.25 / 1.5 = 21.67. With equal weights the
positions are the indices of the unweighted rule. Area weights in a
local frame therefore return the unweighted mean, median and
percentiles to within rounding, and add `std` and `integralM2`.

`std` divides by the total weight, with no sample correction. The
result has no sum of plain values. For a grid of densities, such as
millimetres of rain, `integralM2` is the total. Each sample keeps its
area, which adds 16 bytes per cell to a zone's `bufferBytes`. [ADR 0078](adr/ADR/0078.md)
records these choices.

## Trace directional visibility

```js
const flat = await openRaster(fixture.band, { data: new Float32Array(25) });
const sight = await flat.visibility(fixture.sight);
console.table(sight.windows); // blocked, outOfView, visible
await store.close();
```

Provide a ground grid in a local metre frame with a known vertical datum.
Deck and target positions are `[x,y,absolute elevation]`. Eye height is
relative to the deck. Heading is clockwise from +y in degrees. The full
horizontal field of view and horizontal range filter candidates.
`toleranceM` trims both ray endpoints and sets vertical clearance tolerance.
Each intersected terrain cell is treated as a constant-height surface.
Indexed obstacle footprints have absolute base and top heights. A target
cannot block itself through its ID or a prism's `owner`.

A clear in-cone ray gives `visible` in the supplied model. `partialModel`
indicates incomplete obstacle coverage. A coarse grid may hide small
obstacles or overstate a ridge. Report `resolutionM` and
`completeObstacles` with any sighting. A definite blocker wins over
missing data on the same ray. Otherwise a terrain gap or uncertain
obstacle gives `unknown`. Across target sample points the order is
visible, unknown, blocked, out of view.

Consecutive identical observations form closed windows over **sampled**
stations only. A caller break, a gap above `maxGapM`, a heading change
of at least 90° or a page boundary starts a new window. `occurrence` is
the first observer index. Each target sample costs one ray, including
out-of-view points. When the next station exceeds `maxRays`, the result
contains completed stations, `complete: false`, `nextStation` and
`incompleteM`. Resume with `offset: nextStation` and enough rays for at
least one station. Treat a page as provisional until the entire requested
range succeeds. An accepted window can be keyed by route revision,
target and occurrence and attached as a `VisibilityWindow` to both a
route and its target, including the model version and tested resolution.

## Measure the terrain horizon

Use the [five-column ridge](../examples/terrain/native/horizon.json) as
`request`. The deck is 100.5 m above the datum and the eye sits 1.5 m
above it. At a distance of two metres the ridge reaches 104 m. Continuing
that line to four metres gives 106 m, six metres above the target ground.

```js
const grid = await openRaster(request.band, { data: Float32Array.from(request.data) });
const result = await grid.horizon(request.input);
console.table(result.rows.map(r => [r.minimumHeightM, r.marginM, r.state]));
// [6, -1, "blocked"], [6, 0, "visible"], [6, 1, "visible"]
```

Supply a local ground grid in metres, a matching frame and a known
vertical datum. Each observer has an absolute `deck` triple and relative
`eyeHeightM`. Targets are absolute XYZ triples. Order them around a
station for a horizon profile. `azimuthDeg` runs clockwise from grid +Y.
The maximum apparent slope along each ray gives `horizonDeg` and its
first limiting sample gives `crest`. Combine `band.layer`, `crest.kind`
and `crest.point` to locate the blocker. The target surface can itself
set the horizon.

The ray samples bilinear ground at even intervals through the exact target.
An interval spans at most `stepM` metres and at most half a grid spacing
on either pixel axis. Narrow peaks can fall between samples. Each apparent
elevation subtracts `curvatureCoefficient * distanceM² / (2 * 6378137)`.
The default coefficient is zero. Use 1 for unrefracted curvature. For a
sensitivity check, `canopyM` adds uniform height at distances greater than
or equal to `clearingM`, including the target. Both default to zero.

`minimumHeightM` is the required height above target ground. `marginM`
is the requested height above ground minus that threshold. Zero counts
as a grazing clearance. `minClearanceM` is the smallest vertical gap between
the ray and any interior sample. Evaluate margins against terrain and
position uncertainty before relying on a sighting. A buried eye gives
`blockedEye`. Coincident positions and missing terrain return `unknown`
with no threshold. A clear ray also returns `unknown` with `partialModel`
and the sampled threshold unless you declare `completeObstacles: true`
for the model in question. Use `visibility` for explicit building prisms.

Supply `maxRays` large enough for at least one observer. Resume an
incomplete result at `offset: result.nextStation` with the original input.
Pair each absolute `observerIndex` with `targetIndex`. A reader failure
or exhausted cell budget fails the page without moving its cursor.

## Run the same operations natively

The Rust APIs are `relate_geo::overlay::{Overlay, coverage}`,
`relate_geo::crossing::Crossing` and `relate_geo_raster::Raster`. Deserialize
the same JSON requests or construct typed arguments. Call `Overlay::run`
or `cursor()?.advance(limit)`, `Crossing::assess` and the async raster
methods `points`, `profile`, `zones`, `point_series`, `zone_series`,
`horizon` and `visibility`. Use
`Raster::from_array` for row-major data, or implement `Reader` for custom
windows. Native missing samples use `Option`. Check `Band::compatible`
before combining grids, or call `sample::surface_from_height` to validate and
add a pair of observation sets. Native and browser plane tests use metre
coordinates and a 1e-9 numeric tolerance for interpolated samples.

```sh
cargo run -p relate-geo-raster --example terrain
cargo test -p relate-geo --test encounters
cargo test -p relate-geo-raster
cd browser
npm test
```
