# Read-only line and crossing operations

With [geo-analyze](../extensions/geo-analyze/README.md) installed, run the
following from the repository root. The examples use synthetic inputs.
The Relate host accepts the usual database argument. These operations
consume only the request and leave both the graph and run history unchanged.
The [MCP adapter](../mcp/README.md) takes the same `operation` and a JSON object in `request`.

```sh
relate run geo-analyze -d demo --operation substring --request @examples/geometry/substring.json --json
relate run geo-analyze -d demo --operation project --request @examples/geometry/project.json --json
relate run geo-analyze -d demo --operation overlay --request @fixtures/terrain/overlay.json --json
relate run geo-analyze -d demo --operation assess-crossing --request @fixtures/terrain/crossing.json --json
```

The result under `details.result` has the same shape as the matching
[browser line operation](../browser/routes.d.ts) or
[crossing operation](../browser/crossings.d.ts). Each row below describes
the JSON object passed inline or in a file.

| Operation | Request | Browser call | Result |
| --- | --- | --- | --- |
| `corridor` | `{line, radiusM}` | `store.corridor(line, radiusM)` | Dissolved MultiPolygon with frame and round joins and caps |
| `substring` | `{line, start, end, unit?}` | `store.substring(line, start, end, unit)` | Ordered cut parts and original edge spans. Units default to `"m"`, or use `"fraction"` |
| `project` | `{line, points, radiusM}` | `store.project(line, points, radiusM)` | One ranked candidate list per point and a status of `unique`, `ambiguous` or `unmatched` |
| `overlay` | `{routes, targets, toleranceM, clip?}` | `store.overlay(input)` | Encounters in route, part and station order |
| `overlay-windows` | `{input, segments?}` | `[...store.overlayWindows(input, segments)]` | Array of windows with `segments`, `complete` and `rows` |
| `interior-metres` | `{rows}` | `interiorMetres(rows)` | Metres covered by the union of polygon interiors on one route part |
| `assess-crossing` | `{pair, occurrence, atM, lengthM, toleranceM, assertions, reverse?}` | `store.assessCrossing(input)` | Independent topology, vertical order and structures, with evidence and warnings |

## Cut and project along the same road

Each `line` names a frame and a GeoJSON LineString or MultiLineString.
`WGS84` means longitude and latitude in degrees. Any other nonempty key
identifies one local metre frame. Heights do not contribute to distance.
If present, `segmentIds` and `levels` follow all original edges in order,
including duplicates. Use `null` for missing values.

The [cut example](../examples/geometry/substring.json) takes the middle
500 m of a 1 km road. Its two spans point back to edges 0 and 2. The
duplicate vertex on edge 1 adds no length. Reverse the start and end to
reverse the cut. A gap between components adds no length or connecting edge.
The [projection example](../examples/geometry/project.json) locates two
visits to the same point. Adding `"level": 2` to the second query selects
the deck. Offset is positive to the left when facing increasing distance.
See [frame and accuracy limits](linear-routing.md#frames-distance-and-accuracy).

## Use the corridor as a bounded import

The [geographic example](../examples/geometry/corridor.json) buffers a
route by 100 m. With `jq` and `overture-to-graph` installed, this offline
example keeps the wall and excludes the lift inside the bounding box.
Only the final command writes to the store. Global imports require a
WGS84 polygon. Keep geographic buffers within 50 km of the first vertex.

```sh
polygon=$(relate run geo-analyze -d demo --operation corridor \
  --request @examples/geometry/corridor.json --json | jq -c '.details.result')
relate run overture-to-graph fixtures/overture/regional/base -d demo \
  --theme base --type infrastructure --polygon "$polygon" --json
```

## Review encounters

```sh
input=$(jq -c '{input: ., segments: 1}' fixtures/terrain/overlay.json)
pages=$(relate run geo-analyze -d demo --operation overlay-windows --request "$input" --json)
coverage=$(printf '%s\n' "$pages" | jq -c '{rows: [.details.result[].rows[]]}')
relate run geo-analyze -d demo --operation interior-metres --request "$coverage" --json
```

The input uses keyed WKT features (`id`, `frame`, `geom`) in one frame.
The segment limit defaults to 1,024 and accepts positive 32-bit integers.
One cursor carries open encounters across windows, which can therefore
have empty rows. Native commands collect the windows into one response.
For large jobs split the input by whole routes to stay within the response
limit. Use one route part per coverage calculation. The hole divides the
forest into [10,30) and [40,80), yielding 60 m even with a second overlapping
woodland. A boundary overlap or point contact contributes zero.

Keep `route`, `part`, `target` and `occurrence` together for each visit.
To assess a visit set `pair` to the route and target IDs, copy `occurrence`
and `lengthM`, and use `startM` as `atM`. Map each assertion into the
same part's station range. The [bridge example](../fixtures/terrain/crossing.json)
supports a deck above the water and leaves connectivity unknown. Only a
shared authoritative vertex can establish a connection. See
[crossing evidence and scope](terrain.md#assess-crossing-evidence).

For metric buffers, grouped union, clipping, difference and guarded simplification, see [geometry derivatives](derivatives.md).
