# geo-analyze

Run geometry, crossing, terrain and column queries through an installed
Relate command. The command is read-only. A successful request and a failed
one both leave the graph and its run history unchanged. Only `feature-page`
reads data from the store. The other operations take their inputs entirely
from the request, so an empty store works.

```sh
relate run geo-analyze -d demo --operation substring \
  --request @examples/geometry/substring.json --json
relate run geo-analyze -d demo --operation profile \
  --request @examples/terrain/native/profile.json --json
```

The first command cuts the middle 500 m of a 1 km line. Inspect
`details.result.parts` for its geometry and original segment references.
The second samples a synthetic grid. Each of the three lateral offsets has
four metres of valid coverage. The underlying functions also power the
[browser package](../../browser/README.md).

| Operation | Request and examples |
| --- | --- |
| `buffer`, `union`, `clip`, `difference`, `simplify` | [Keyed WKT features, metric parameters and polygon masks](../../docs/derivatives.md) |
| `corridor`, `substring`, `project` | [A line with a coordinate frame, distances and optional segment identifiers](../../docs/native-geometry.md) |
| `overlay`, `overlay-windows`, `interior-metres`, `assess-crossing` | [Repeated events, overlaps and grade-separation evidence](../../docs/native-geometry.md#review-encounters) |
| `points`, `profile`, `zones`, `point-series`, `zone-series`, `visibility`, `horizon`, `surface-from-height` | [Pixel grids, masks, spatial references and analysis parameters](../../docs/native-terrain.md) |
| `feature-page` | [Page a stored label or the distinct targets of a directed join](#reading-a-feature-page) |

Pass `--request` as a JSON object encoded in one argument or `@path` to
a regular UTF-8 file up to 32 MiB. For larger requests use the file form
to avoid operating system argument limits. Shell history can retain
inline values. Only the outer argument can name a file. Use `--json` for
a single run summary with `recorded: false`, `details.operation` and
`details.result`. The result limit is 768 KiB. Reduce the requested page,
split the analysis, or use a smaller grid if it is exceeded. The command
never truncates a result to fit.

The [local MCP adapter](../../mcp/README.md) accepts a JSON object in
`arguments.request`. For street network queries use the read-only
[geo-route modes](../../docs/native-routing.md).

## Reading a feature page

Build a small graph from the roadside fixtures and join the two sections to
nearby buildings. Use a new store for a reproducible example.

```sh
db=roadside
relate run geo-import examples/roadside/public/sections.geojson \
  --label Section --key section -d "$db"
relate run overture-to-graph examples/roadside/public/buildings.parquet \
  --theme buildings -d "$db"
relate run geo-enrich --from Section --to Building --predicate dwithin \
  --distance-m 100 --geometry --props distanceM -d "$db"
relate run geo-analyze --operation feature-page -d "$db" --json \
  --request '{"label":"Building","properties":["height"],"join":{"from":"Section","type":"NEAR"},"limit":1}'
```

Expect the first key `long` and a non-null `next`. Supply it as `after` on
the next request to read `shared`. The cursor is exclusive and ordered by
the unique string key. Omit `join` to include unlinked features. Use a
stable store for the duration of the scan. Pages default to 256 targets,
with limits of 2,048 targets, 64 scalar properties, one million positions
and 65,536 associations. The result byte limit also applies.

The response uses the [browser page layout](../../docs/browser-imports.md)
with JSON arrays. `coordinates` interleaves x and y. Zero-based
`ringOffsets`, `partOffsets` and `featureOffsets` count positions, rings
and parts respectively, with a final end offset at each level. Types
1–6 denote Point, LineString, Polygon, MultiPoint, MultiLineString and
MultiPolygon. `frame` identifies WGS84 or one local frame. Units are
`degrees` or `m`. Each attribute supplies `values` and `valid`. Numeric
columns fill missing slots with zero and clear the validity bit. Large
integers outside JavaScript's safe range are decimal strings.

Each `sources[i]` is a source key. Its `targets[i]` is an index into the
page's unique `keys`. Missing `distanceM[i]` is JSON null and browser
NaN. A building shared by both sections has two associations and one
geometry. Only the worker needs `transferList` to move typed array buffers.
