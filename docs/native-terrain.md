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
decoded bytes (`maxBytes`). The default `tileSize` is 128 and `cacheTiles`
is 8. Byte and cell exhaustion fail the call. For visibility,
`input.maxRays` can stop before an observer. Check `complete` and resume
with `input.offset` set to `nextStation`. Allow enough rays for every
target point at one station. Check `completeObstacles` separately before
accepting a visible window.

See [terrain conventions](terrain.md) for coverage and sight-line
semantics and [native geometry](native-geometry.md) for route encounters.
With the browser package built and the extension installed, run
`node examples/terrain/native/compare.mjs` to compare all seven complete
results, including metadata, against the browser WASM API.
