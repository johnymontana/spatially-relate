# Analyze terrain with Relate

With `geo-analyze` installed, run a request from the checkout root. The
[profile example](../examples/terrain/native/profile.json) samples both
shoulders and the centre of a four-metre line at one-metre intervals.

```sh
relate run geo-analyze --operation profile \
  --request @examples/terrain/native/profile.json --json -d ./demo
```

Read `details.result` in the summary. The first three elevations are
`[2,4,6]` and `validMetres` is `[4,4,4]`. The extension writes no graph
data or run record. Pass inline JSON in `--request` or supply `@path` to
a local JSON file. Each request in this table works with the command
above by replacing the operation name and filename. The [MCP adapter](../mcp/README.md)
takes the same `operation` and a JSON object in `request`. Supply the file
contents directly when using MCP.

| Operation and example | Browser equivalent | Result to check |
| --- | --- | --- |
| [points](../examples/terrain/native/points.json) | `points` | Bilinear sampling with scale and offset returns `[3,8,27]`. |
| [profile](../examples/terrain/native/profile.json) | `profile` | Positive offsets are left of travel. Each station retains caller offset order. |
| [zones](../examples/terrain/native/zones.json) | `zones` | Seven of eight roof centres have data. The median is 4. |
| [point-series](../examples/terrain/native/point-series.json) | `pointSeries` | The first point warms by 0.5 K a year. The second has a gap, so its trend is `null`. The first is above 10.5 K in one of three years and at least 10.5 K in two. |
| [zone-series](../examples/terrain/native/zone-series.json) | `zoneSeries` | Slice means `[10.5,11.5,12]`. Coverage falls to 0.5 in the last year. Two of the three means are above 11 K. |
| [visibility](../examples/terrain/native/visibility.json) | `visibility` | A shed blocks the first two views. The model has incomplete obstacle coverage. |
| [horizon](../examples/terrain/native/horizon.json) | `horizon` | The ridge requires a target six metres above ground. |
| [surface-from-height](../examples/terrain/native/surface-from-height.json) | `surfaceFromHeight` | The height mask removes the middle sample, giving `[3,null,39]`. |

For a route crossing multiple assets, [prepare a verified corridor](../examples/terrain/README.md#prepare-a-verified-corridor)
with a one-cell halo and a mask before sampling.

## Supply a grid

The request contains `band`, `data`, optional `valid`, `input` and
optional `limits`. Use the browser [band and query fields](../browser/raster.d.ts)
directly. `data` is a flat array of raw pixels in row order, with
`width * height` entries. A JSON `null`, a raw `noData` value or a zero
in the corresponding `valid` byte mask marks a missing pixel. An elevation
of zero is valid by default. `input` is the query passed to the browser
method, including the coordinate frame. A WGS 84 grid can cover the
globe in either [longitude convention](terrain.md#use-a-global-grid).
A `zones` input takes `"weights": "area"` to
[weight cells by area](terrain.md#weight-cells-by-area).

A band can declare [time, level or other axes](terrain.md#stack-slices-along-time-and-level).
`data` then holds one grid per slice, the last axis varying fastest.
`select` names a slice for the other operations, and `point-series` and
`zone-series` [run along one axis](terrain.md#follow-points-and-zones-along-an-axis).
The 32 MiB request and 768 KiB result suit short stacks. The browser's
tile reader takes longer ones.

```json
{
  "band": {
    "source": "survey", "layer": "terrain", "kind": "ground",
    "frame": "yard", "datum": "D", "units": "m",
    "affine": [1,0,0,0,1,0], "pixel": "center", "width": 2, "height": 1
  },
  "data": [0,null],
  "input": {"frame": "yard", "points": [[0,0],[1,0],[2,0]]}
}
```

The `points` result has `values` of `[0,null,null]` and `quality` of
`[0,2,1]`. Quality codes distinguish valid (0), outside (1), no-data (2)
and ambiguous profile tangents (3). Native JSON uses ordinary arrays and
represents missing values and unresolved positions with `null`. The
browser uses typed arrays and NaN. Both report the normalized `band`,
axis `resolution`, effective `limits` and tile `usage`.

For `surface-from-height`, supply two grids named `ground` and `height`,
each with its own `band`, `data` and optional `valid`. A single `input`
applies the same points or profile to both grids. Their pixel conventions,
dimensions, transforms, frames, units and known vertical datums must match.
The result contains `values`, `valid`, `units`, `datum` and both `sources`.

## Bound work and check completeness

The command takes decoded grids supplied by the caller. For a COG,
decode the area needed upstream and adjust its affine origin. Use the
[browser tile reader](terrain.md#work-with-tiles) for asynchronous window
reads. The command loads the request into memory. Its 32 MiB input and
768 KiB result bounds are separate from the tile cache. Large cross
products of stations and targets or zones and percentiles can be refused
before allocation. Split them into smaller requests.

Set `limits` with the same fields as the browser. The native ceilings per
band are the defaults of 1,000,000 work units (`maxCells`) and 67,108,864
decoded bytes (`maxBytes`). You can lower them but not raise them. See
[what fits on a global grid](#check-what-fits-on-a-global-grid). The
default `tileSize` is 128 and `cacheTiles` is 8. Byte and cell
exhaustion fail the call. For visibility and horizon,
`input.maxRays` can stop before an observer. Check `complete` and resume
with `input.offset` set to `nextStation`. Allow enough rays for every
target point at one station. Check `completeObstacles` separately before
accepting a visible window.

### Check what fits on a global grid

One call can spend 1,000,000 work units on a band. A higher `maxCells` or
`maxBytes` is refused before any work:

```text
native raster limits cannot exceed maxCells 1000000 and maxBytes 67108864
```

| Operation | Work units |
| --- | --- |
| `points` | One per point |
| `profile` | One per station and offset |
| `surface-from-height` | As `points` or `profile`, counted for each of the two bands on its own |
| `zones` | One per candidate centre, which is any centre in the bounding box of a polygon of the zone. Each polygon counts its own, so a centre in two boxes costs two |
| `point-series` | One per point and slice |
| `zone-series` | The candidate centres once, as in `zones`, then one per included cell on the grid and slice, and at least one per zone and slice |
| `visibility` | One per ray, and one per terrain cell a ray crosses |
| `horizon` | One per observer and target pair, then one for each interior sample and the endpoint |

All zones of a request share the budget. For one zone over the whole
globe this gives:

| Grid | Columns × rows | Candidate centres | Included cells | Most slices in one `zone-series` |
| --- | --- | ---: | ---: | ---: |
| 0.25° | 1440 × 721 | 1,038,961 | 1,038,240 | none |
| 0.25° | 1440 × 720 | 1,036,800 | 1,036,800 | none |
| 1° | 360 × 181 | 65,341 | 65,160 | 14 |
| 1° | 360 × 180 | 64,800 | 64,800 | 14 |
| 2.5° | 144 × 73 | 10,585 | 10,512 | 94 |
| 2.5° | 144 × 72 | 10,368 | 10,368 | 95 |

The grids with an odd number of rows have centres on the poles and on the
±180° meridian. Both ends of the zone's ring, at −180° and 180°, are then
candidates, which adds one per row. The others have centres half a step
from both. At 0.25° even `zones` on one slice does not fit. At 1° a
series of 14 slices costs 64,800 × 15 = 972,000 units, and one of 15 is
refused before the first read:

```text
raster cell budget exceeded, a series counts every slice
```

The other bounds can come first. Eight slices of a 1440 × 721 grid fill
the 67,108,864 decoded bytes, and with more than three characters per
number they no longer fit in a 32 MiB request. Values for many points
soon pass the 768 KiB result.

### Go past the ceiling

**Split the work into several requests.** Each request has its own
budget. Cut a zone along a parallel that runs between cell centres. A
centre exactly on the shared edge is on the boundary of both parts and
belongs to neither, so its cell would be lost. On the 1440 × 721 grid,
whose rows lie at multiples of 0.25°, cut at 0.125°.

Cutting along meridians needs more care, because ±180° is an edge too. A
centre there counts only when one zone covers it from both sides. Keep
both sides in the same part, as two polygons in the `geometries` of one
zone, and make both cuts elsewhere, between centres. A western and an
eastern half, or the two halves of a Pacific zone sent as separate zones,
lose every centre on that meridian without an error.

For the cut at 0.125°, put this `input` beside the `band` and `data` in
`north.json`:

```json
{"frame": "WGS84", "weights": "area", "zones": [{"id": "north", "geometries": [
  "POLYGON((-180 0.125,-90 0.125,0 0.125,90 0.125,180 0.125,180 90,90 90,0 90,-90 90,-180 90,-180 0.125))"
]}]}
```

Write `south.json` the same way, from −90° to 0.125°. Then run both and
join the means by area:

```sh
for part in north south; do
  relate run geo-analyze --operation zones --request @$part.json --json -d ./demo > $part.out
done
jq -s 'map(.details.result.zones[0])
  | (map(.values.integralM2) | add) / (map(.validAreaM2) | add)' north.out south.out
```

Both parts need `"weights": "area"` and no `minCoverage`, which would
drop a part with many gaps. Join them as follows.

| Operation | Mean of the whole zone |
| --- | --- |
| `zones` | Sum of `integralM2` over sum of `validAreaM2` |
| `zone-series`, in each slice | Sum of `mean` × `validAreaM2` over sum of `validAreaM2` |

Leave out a part without data, whose `mean` or `values` is `null`. `min`
and `max` join as the lowest and highest of the parts. A median,
percentiles and `std` do not join this way.

To split a long series, send a run of slices in each request, with their
coordinates in `axes`. Values per zone or point and slice, such as `mean`
and `validAreaM2`, are ordered by zone or point first. With more than one,
append them zone by zone: all slices of the first zone from every
request, then those of the second. Append `coordinates` and other columns
with one value per slice as they are. Every request pays for the
candidate centres again.

However you split, work out a trend, a threshold count or another
`reduce` statistic from the joined slice means, since those of the parts
do not combine in general.

**Or call the kernel yourself**, where the caller sets the limits. The
same zone over the whole grid in Node, with the
[browser package](../browser/README.md) installed and `band` and `data` as
in the request:

```js
import { readFileSync } from "node:fs";
import { openRaster } from "@johnymontana/spatially-relate/raster";

const wasm = new URL(import.meta.resolve("@johnymontana/spatially-relate/raster.wasm"));
const model = await openRaster(band, { data: Float64Array.from(data, v => v ?? NaN) },
  { rasterWasm: readFileSync(wasm) });
const world = "POLYGON((-180 -90,-90 -90,0 -90,90 -90,180 -90,180 90,90 90,0 90,-90 90,-180 90,-180 -90))";
const { zones } = await model.zones({ frame: "WGS84", weights: "area",
  zones: [{ id: "world", geometries: [world] }] }, { maxCells: 1_038_961 });
console.log(zones[0].values.mean);
```

In Rust, pass `Limits` to the [raster crate](../crates/relate-geo-raster/src/lib.rs).
The [Rust example](../crates/relate-geo-raster/examples/terrain.rs) shows
how to run the returned future without an async runtime.

```rust
use relate_geo_raster::{Limits, Raster};

let limits = Limits { max_cells: 1_038_961, ..Limits::default() };
let mut raster = Raster::from_array(band, &values, None, limits)?;
let zones = raster.zones(query).await?;
```

Raise `maxBytes` as well for more than eight slices of this grid. The
work, and the memory for the grid and the cells of a zone, then have no
bound but yours.

## Read a large ground raster in windows

The [horizon example](../crates/relate-geo-raster/examples/horizon.rs) reads a
local, uncompressed little-endian Float32 grid in row order. Supply the
same JSON `band`, `input` and optional `limits` as the
[horizon operation](terrain.md#measure-the-terrain-horizon), omitting
`data` and `valid`. Use NaN for gaps. The example accepts one layer
without extra axes. Its output contains one page of rays and cache usage.

```sh
cargo run --locked --release -p relate-geo-raster --example horizon -- ground.f32 request.json
```

To prepare a complete square-cell grid, use the separate
[NumPy reference-plane sweep](../terrain/viewshed.py).
`bake` takes absolute eye elevations and observer cell indices. Reuse the
same directory and inputs after a pause. The manifest pins the input digest
and observer list. Read `run.paths` only after `run.complete` is true.
See [resuming each observer](../terrain/test_viewshed.py) for a small
example. The sweep snaps to cell centres and interpolates a supporting
plane. Compare borderline cells with individual bilinear rays.

## Compare with the browser

See [terrain conventions](terrain.md) for coverage and sight-line
semantics and [native geometry](native-geometry.md) for route encounters.
With the browser package built and the extension installed, run
`node examples/terrain/native/compare.mjs` to compare all eight complete
results, including metadata, against the browser WASM API.
