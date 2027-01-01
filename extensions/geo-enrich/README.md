# geo-enrich

Compute spatial relationships between two labelled sets already in the store and write them
back as graph relationships. After it runs, your Cypher traverses precomputed topology
instead of recomputing geometry ([docs/conventions.md](../../docs/conventions.md)).

```
relate run geo-enrich --from <Label> --predicate <name> [flags] -d <store>
```

## Flags

| Flag | Kind | Default | Meaning |
| --- | --- | --- | --- |
| `--from` | string | required | The driving label |
| `--to` | string | `--from` | The other label. Omitted, the join is a self-join |
| `--predicate` | string | required | `intersects`, `touches`, `within`, `contains`, `overlaps`, `crosses`, `covers`, `coveredBy`, `equals`, `dwithin`, `knn`, `h3`, `delaunay`, `voronoi`, `match`, `facts` |
| `--type` | string | by predicate | Override the relationship type (`TOUCHES`, `NEAR`, `IN_CELL`, `ADJACENT`, …) |
| `--distance-m` | integer | — | Radius in metres for `dwithin` |
| `--k` | integer | `5` | Neighbours for `knn` |
| `--res` | integer | `9` | Resolution for `h3` |
| `--props` | repeatable | — | Measured properties to write: `overlapAreaM2`, `overlapFraction`, `sharedBoundaryM`, `distanceM` |
| `--tolerance-m` | string | `0.05` | Boundary tolerance in metres for `touches` and `sharedBoundaryM`. `0` is exact DE-9IM |
| `--geometry` | boolean | off | `dwithin` measures edge to edge between full geometries instead of between representative points. See [distance limits](#distance) |
| `--directed` | boolean | off | On a symmetric self-join, write both directions instead of one relationship per pair |
| `--from-where`, `--to-where` | string | — | A Cypher predicate over `n` applied to that side's read, for example `"n.floors > 10"`. Predicates only: no `;`, comments or writing keywords |
| `--bbox` | string | — | `minLon,minLat,maxLon,maxLat` (`minX,minY,maxX,maxY` in a local frame's metres): only from-side features whose `loc` is inside. West greater than east wraps in WGS 84 |
| `--from-cursor` | integer | `0` | Start at this from-node (a previous run's `nextOffset`) |
| `--from-limit` | integer | `0` (all) | Process at most this many from-nodes, then print how to continue |
| `--dry-run` | boolean | off | Count what would be written; write and record nothing. `--json` adds `details.samplePairs`: the first 300 pairs found, as `[fromKey, toKey]` (not for `h3`) |
| `--min-score` | string | 0.5 | Minimum eligible match score between 0 and 1 |
| `--match-margin` | string | 0.05 | Maximum score gap for ambiguity |
| `--scope` | string | — | Complete JSON partition descriptor and expected revision |
| `--facts` | string | — | Complete JSON assertion array for `--predicate facts` |
| `--json` | boolean | off | Print the run summary as one JSON object |

Booleans are bare flags. Write `--flag value`, never `--flag=value`; a value that starts
with `-` (a western-hemisphere bbox) is fine after the space.

## Source matches and derived facts

`--predicate match` returns ranked footprint or road proposals in
`details.matches`. It is read-only and leaves both sources independent.
Use `--distance-m` for the search radius (default 5 m). Review the
candidate evidence, including ties and incompatible grades, before
transferring an attribute.

For opt-in replacement, use a supported pair join with `--scope` or
submit reviewed assertions with `--predicate facts --scope … --facts …`.
Use `--dry-run` first and inspect `details.diff`. The publication affects
only the specified owner's complete partition. Ordinary joins stay additive.
See the [CLI and browser examples](../../docs/recipes/derived-evidence.md)
for completeness checks, storage, invalidation and cleanup.

For two local files, [preview a bounded join](../../examples/predicates/README.md)
without opening a project. Topology and full-geometry radius dry runs
report the search method, candidates, refinements and sample truncation
in `details.search`.

## Coverage and contact

`relate run geo-enrich --from Item --to Zone --predicate coveredBy -d ./yard`
writes `(i:Item)-[:COVERED_BY]->(z:Zone)` exactly when `z` covers `i`.
Keep the source filters and window on Item. A gate on the boundary is
covered and touches. It fails within because its interior never enters
the zone. A polygon entirely inside can share a wall and still be within.
Only polygon touches and shared boundary measurements use the 0.05 m
tolerance. Use `--tolerance-m 0` for exact contact.

The [worked predicate matrix](../../examples/site/predicates.qmd)
includes exact IDs, rounding, coordinate order, extent limits and routing.

## Direction

- **Symmetric** predicates (`touches`, `intersects`, `overlaps`, `crosses`, `equals`,
  `dwithin`, `delaunay`, `voronoi`): a self-join writes one relationship per unordered pair,
  from the smaller key to the larger. Match it undirected: `(a)-[:TOUCHES]-(b)`.
- **Asymmetric** predicates (`within`, `contains`, `covers`, `coveredBy`, `knn`): always written in the
  direction that holds. `(a)-[:WITHIN]->(b)` means a is within b, in a self-join too. `knn`
  writes `k` relationships out of every from-node, each with its `rank`.

For a symmetric pair join, filters decide which pairs qualify before key
order decides how to store them. Suppose A and Z are within 100 m. With
`--from-where "n.key = 'Z'" --to-where "n.key = 'A'"` the default result
is still A → Z. Use `--directed` to keep the selected direction Z → A.
A from-side bbox works the same way. If both orientations qualify, the
smaller source key owns the pair even across windows. The denominator
for `overlapFraction` is the area of the stored start geometry.

## Distance

`dwithin` and `knn` use each node's `loc` by default. Candidates come from an index on the
sphere and are ranked by geodesic distance, so the answer is right at any latitude and
across the antimeridian. `--geometry` makes `dwithin` measure between the full geometries
(a parcel's edge to a river, not its centroid to the river's midpoint); it reads `geom` on
both sides.

For two points the full-geometry result is also geodesic. For a line or
polygon, both shapes enter one local equirectangular projection with WGS
84 metre scales at the midpoint latitude. The threshold includes equality.
For example a pin at (−179.9999, 0.0005) is about 22.264 m from the track
at 179.9999° running from latitude 0 to 0.001. It matches at 100 m and
misses at 10 m. This fixture agrees with a geodesic perpendicular within
1 mm. Allow about 1% for local projection distortion in general, plus
the rounding of stored coordinates, when judging borderline results.

For a positive projected distance the combined candidate box must span
at most 2° per axis, lie within ±85° latitude and have endpoint cosine
scales within 0.9% of the midpoint value. Outside these limits a candidate
pair fails with its keys. Subdivide the features, or omit `--geometry` if
representative points answer the question. Intersections have distance zero.

### Antimeridian

The [WKT convention](../../docs/conventions.md#node-properties) takes
the narrow interval across ±180°. `--bbox 179,-1,-179,1` filters source
locations on both sides. The geometry index splits wrapping extents and
tests each pair once.

### Wide and polar features

The DE-9IM predicates accept features 180° wide or more, such as an ocean
basin, Antarctica or a country with distant territories. Draw a region
around a pole closed along ±180° and the pole, as GeoJSON files do, or as a
plain ring around the pole. Prefer the closed form: `geo-import --validate`
rejects a plain ring as ambiguous. A region that covers every longitude may
also close on another meridian, such as 0° in a 0 to 360 grid. The DE-9IM
pairs, `sharedBoundaryM` and `overlapAreaM2` stay the same, but the
representative point moves with the closing meridian, and so do distances
measured from it. Neither the cut nor the pole counts as a boundary, so a
point at 180° or at the pole can be `within`. The stored feature does not
change ([ADR 0080](../../docs/adr/ADR/0080.md)).
Two parts of a wide multipolygon that share an edge along any meridian join as
one region, without that edge. Away from ±180° such a multipolygon is invalid:
`geo-import --validate` skips it, or stops with `--strict`.

```console
$ relate run geo-enrich --from Region --predicate touches --props sharedBoundaryM -d ./store
```

With a wide feature in the pair, `sharedBoundaryM` is measured stretch by
stretch. `overlapAreaM2` follows the edges as drawn, which differs from
`areaM2` where edges are many degrees long.

The command names the key and stops when:

- one edge joins 180° to −180° without following a pole and its `bbox` takes
  it all the way around. An import accepts this. Add vertices along the edge.
  If it should stay at the antimeridian, give both ends the same sign
- a ring goes around the globe more than once, or about halves it
- a hole around a pole lies outside its polygon, or rings cross
  where the shape is cut. Rings that cross elsewhere are not detected
- a geometry collection is at least 180° wide
- `--geometry` distances or `--predicate match` meet a wide feature. Split
  it, or use representative points for distances. The point of a region that
  covers every longitude depends on where its ring closes.

Preview with `--dry-run` first because earlier batches can already be
committed on a failed write run.

## Local frames

Both labels are in one space (`docs/conventions.md`, "Local frames"): WGS 84, or the same
local frame. The package reads which before the join. In a frame everything is measured on
the frame's plane, in its metres: `--distance-m`, `--tolerance-m`, the `knn` ranking, the
mesh, and the `distanceM`, `overlapAreaM2` and `sharedBoundaryM` it writes. The summary
names the frame in `details.frame`.

```console
$ relate run geo-enrich --from Shelf --to Room --predicate within -d ./store
$ relate run geo-enrich --from Shelf --to Charger --predicate dwithin --distance-m 8 \
    --type NEAR_CHARGER --props distanceM -d ./store
```

A join between a framed label and a WGS 84 one, or between two frames, is refused before
anything is read: metres from one origin have no distance to degrees. `--predicate h3` is
refused in a frame, since H3 cells are on the globe.

## Scale and resuming

The `--to` set is held in memory with its index; the from-side streams. A run is one
session of any size: there is no byte budget. To bound a run, use `--from-limit`; the
summary's `continuation` is the full command for the next window, and a windowed sequence
writes exactly what one run would. If the store runs out of capacity the run stops cleanly
with status `capacity` and a `nextOffset`; raise the store's size limit and continue from
there. Writes are `MERGE`s, so repeating any part is safe.

`h3`, `delaunay` and `voronoi` describe the whole set and take no window.

Measured on 19,689 Overture places in downtown Portland: a 100 m `dwithin` self-join wrote
957,033 relationships in 52 s at 412 MB peak (release build, relate 1.2.0).

## Lattice and mesh modes

- `h3` writes `(:H3Cell {key, res})` nodes, `(feature)-[:IN_CELL {res}]->(cell)`
  relationships, and `[:ADJACENT]` relationships (both directions) between cells present in
  the data.
- `delaunay`/`voronoi` triangulate the from-set's `loc` points in a local metric frame and
  write `ADJACENT {distanceM}`. Points with identical coordinates are joined to each other
  at distance 0 rather than dropped.

## Examples

```console
# The county adjacency (dual) graph, with shared border lengths
$ relate run geo-enrich --from County --predicate touches --props sharedBoundaryM -d ./store

# Parcels inside flood zones, with the overlap measured
$ relate run geo-enrich --from Parcel --to FloodZone --predicate within \
    --type IN_FLOOD_ZONE --props overlapAreaM2 --props overlapFraction -d ./store

# Every place's 5 nearest transit stops
$ relate run geo-enrich --from Place --to Stop --predicate knn --k 5 --props distanceM -d ./store

# Parcels within 100 m of a river, edge to edge
$ relate run geo-enrich --from Parcel --to River --predicate dwithin --distance-m 100 \
    --geometry --props distanceM -d ./store

# Size a join before writing it
$ relate run geo-enrich --from Place --predicate dwithin --distance-m 300 --dry-run -d ./store

# The H3 lattice at resolution 9 over all buildings
$ relate run geo-enrich --from Building --predicate h3 --res 9 -d ./store
```

See [isolated network scenarios and GTFS day replacement](../../docs/recipes/scenarios.md) for executable retry and migration checks.
