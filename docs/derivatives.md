# Make a field extract without changing the graph

Use `geo-analyze` for a read-only result, even with an empty store. Build
the native tool and browser package from the same checkout. These methods
are newer than the 0.4.0 release. Inputs are small synthetic examples.

```sh
relate run geo-analyze -d demo --operation clip --request @examples/geometry/clip.json --json
```

A browser worker can pass the same JSON object to the open store.
The synchronous method returns the contents of `details.result` directly.
MCP accepts the same operation and inline request through `geo-analyze`.

```js
const request = {
  features: [{id:"road", frame:"Lab", geom:"LINESTRING(-2 5,12 5)"}],
  masks: [{id:"field", frame:"Lab",
    geom:"POLYGON((0 0,10 0,10 10,0 10,0 0),(4 4,4 6,6 6,6 4,4 4))"}]
};
const road = store.deriveGeometry("clip", request).results[0];
console.table(road.parts.map(({id, geom, startM, endM}) => ({id, geom, startM, endM})));
```

| Parent | Part ID | Original stations | Retained geometry |
|---|---|---|---|
| road | `["road",0]` | 2–6 m | `LINESTRING(0 5,4 5)` |
| road | `["road",1]` | 8–12 m | `LINESTRING(6 5,10 5)` |

The first two metres precede the field. The road exits through a hole and
returns after two metres. Each retained piece measures 4 m. The original
14 m line remains available to the router.

## Choose an operation

Each linked file is a complete `--request`. Change `--operation` and the
filename together. Every feature has a unique string `id`, `frame` and 2D
WKT `geom`. Use the exact same frame throughout the request.

### [Buffer](../examples/geometry/buffer.json)

Set `radiusM` to a nonzero distance up to 1,000 m in magnitude. Positive
buffers take points, lines or polygons, including multipart inputs. Round
joins and caps use a 0.05 radian angular step. The point circle's chord
error before rounding is at most `radius × (1 − cos(0.025))`. A 2 m site
radius produces about 12.56 m². A 100 m Portland test differs by less than
0.05 m from a dense azimuthal equidistant reference. This measured tolerance applies
only to that test.

Negative values inset polygons and expand their holes. A 10 m square with
a 2 m setback retains 36 m². A 6 m setback returns no parts and
`emptyReason: "collapsed"`. Narrow necks can separate two components.
A buffer constructs geometry around the entire input. Use a representative
point join to search by anchor location or a walkshed to account for
street connectivity and barriers.

### [Union](../examples/geometry/union.json)

Set `group` on every polygon or multipolygon. The result ID is the group
key. Contributors are sorted by ID before union, including coincident
duplicates and nested parcels. Overlap counts once. The area group has
120 m² on the mainland plus a 1 m² island. The reserve has 96 m² including
the effect of its hole. Keep all members of a group together when batching.

### [Clip](../examples/geometry/clip.json)

Pass polygonal `masks`. The union of masks includes the boundary. A point
on it survives. A line retains positive-length inside and boundary spans
in source direction. Each carries `sourcePart`, `startM` and `endM` measured
from the beginning of that input part. A line merely touching a corner
does not produce a point. Parcels retain area only. A disjoint or
lower-dimensional intersection returns `outside-or-lower-dimensional`.
A viewport import selects whole candidates. Clipping actually cuts
geometry. For routing, retain a surrounding network and its connections
or report incomplete coverage at artificial endpoints.

### [Difference](../examples/geometry/difference.json)

Subtract the union of polygon masks from each polygon separately. The
example removes 20 m², leaving a hole and 80 m². Two masks overlap by
4 m². A shared edge alone changes no area. A narrow strip splits into
two pieces. Total removal returns `removed`. Land inside a mask's hole
is retained. This is useful for footprint partitioning in
[#49](https://github.com/johnymontana/spatially-relate/issues/49). It does
not decide which storey or contributor owns a three-dimensional overlap.

### [Simplify](../examples/geometry/simplify.json)

Use `toleranceM` from 0 to 1,000 for display lines or polygons. The guarded
Douglas–Peucker pass preserves ordered endpoints. The check compares
every original vertex to its own reduced path or ring in the working
plane. It retains the original when a ring disappears, validity fails,
an endpoint changes, displacement exceeds tolerance or no safe reduction
is found. The polygon simplifier rejects area change above 5% before final
coordinate rounding. Touching or overlapping input polygons stay unchanged.
Use `preserveShared: true` to keep all inputs intact when an external
coverage or intermediate network junctions must align. Independent
simplification cannot enforce full network or coverage topology.

| Feature at 0.1 m tolerance | Vertices | WKT bytes | Maximum vertex displacement |
|---|---|---|---|
| road | 5 → 2 | 41 → 19 | 0.05 m |
| next | 3 → 2 | 26 → 19 | 0.04 m |
| parcel with a hole | 13 → 10 | 75 → 56 | 0.02 m |

Keep the original geometry for routing and predicates. The derivative is
a separate value intended for rendering.

## Read the result and limits

- `results` contains one row per input or group, including empty rows.
  `contributors` lists source IDs. `maskIds` records every supplied mask,
  including disjoint ones. Keep the request and release with the result.
  Part IDs encode the parent and zero-based ordinal as a JSON string.
  Polygon components sort by WKT. An edited input can change ordinals.
- Local frames use metres and millimetre rounding. `WGS84` uses longitude,
  latitude and seven decimal places. Coordinates round before operations
  and after construction. Measures on returned geometry use the frame's
  planar or ellipsoidal units. Original line stations use the source
  index, so tiny differences from rounded output lengths are possible.
- Use WGS 84 within ±70° latitude, away from the antimeridian and within
  5 km of the first vertex of the lexically first feature. Buffers and
  simplification use a local metric approximation. Polygon overlays use
  straight edges in input coordinates. Reproject larger areas externally.
  Local coordinate magnitudes are limited to 10,000,000 m.
- The compact request is capped at 512 KiB, 128 feature and mask records
  combined and 4,096 vertices. A line clip allows 250,000 vertex pairs per
  feature against the dissolved mask. Results allow 1,024 parts, 16,384
  vertices and 768 KiB. IDs, group and frame names allow 128 bytes each.
  Invalid or empty geometry, mixed frames and oversized results reject
  the entire request. No partial group is published.

Run `python examples/geometry/check.py` with the installed CLI, Shapely
2.1+ and pyproj. The [independent checks](../examples/geometry/check.py)
compare GEOS operations, the projected reference, retained identities and
the untouched source graph. See [ADR 0053](adr/ADR/0053.md).
