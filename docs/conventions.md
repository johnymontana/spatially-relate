# The geometry-as-properties convention

*This is the contract users write their own Cypher against. Every package in this repository
writes it, reads it, and refuses to guess about it (plan §3.1). Changing it is a major
version of every package.*

## Node properties

Every geometry-bearing node carries:

| Property | Type | Meaning |
| --- | --- | --- |
| `loc` | `POINT` (SRID 4326) | The representative point: the point itself; a line's midpoint by length; a polygon's centroid, or its interior point when the centroid falls outside. `POINT INDEX`, `point.distance` and `point.withinBBox` operate here |
| `geom` | `STRING` | The full geometry as WKT, lon/lat order, coordinates rounded to 7 decimals (~1 cm) |
| `geomType` | `STRING` | `Point`, `LineString`, `Polygon`, `MultiPolygon`, … |
| `bbox` | `LIST<FLOAT>` | `[minLon, minLat, maxLon, maxLat]` — pre-filter in Cypher without parsing WKT |
| `srid` | `INTEGER` | Always `4326`. The source CRS rides as metadata |
| `sourceSrid` | `INTEGER` | The source's EPSG code (absent when the source was already 4326 or undeclared) |
| `lengthM` | `FLOAT` | Geodesic length in metres (lines) |
| `areaM2` | `FLOAT` | Geodesic area in square metres (polygons; holes subtract) |
| `perimeterM` | `FLOAT` | Geodesic perimeter in metres (polygons) |
| `h3r<res>` | `STRING` | H3 cell of `loc` at resolution `<res>`, when requested (`--h3 9`) |

Rules:

- **WGS 84 only.** The importer reprojects on the way in (`proj4rs` + `crs-definitions`;
  no datum grid shifts) and records the source CRS in `sourceSrid`. `point.distance` returns
  metres because everything is 4326.
- **WKT only.** One encoding, a third the size of GeoJSON under the stream cap. Use
  `geo-export` (M3) when a web map needs GeoJSON.
- **No silent truncation.** `--simplify-m` and `--max-vertices` bound geometry size; a
  geometry that still exceeds the row budget is refused with the feature named.

## Relationship vocabulary

| Relationship | Written by | Properties |
| --- | --- | --- |
| `TOUCHES`, `INTERSECTS`, `OVERLAPS`, `CROSSES`, `WITHIN`, `CONTAINS`, `COVERS`, `EQUALS` | `geo-enrich --predicate` | `overlapAreaM2`, `overlapFraction`, `sharedBoundaryM` when requested |
| `NEAR` | `geo-enrich --predicate dwithin/knn` | `distanceM`, `rank` (kNN) |
| `IN_CELL` | `geo-enrich --predicate h3` | `res` |
| `ADJACENT` | H3 lattice; Delaunay/Voronoi (`geo-enrich`) | `distanceM` (mesh modes) |
| `PART_OF` | Overture divisions | — |
| `SEGMENT` | `osm-to-graph`, `overture-to-graph` | `key`, `lengthM`, `highway`/`class`, `maxspeedKph`, `oneway`, `geom`, `bbox`, source id |
| `NO_TURN`, `ONLY_TURN` | `osm-to-graph` turn restrictions | `via`, `kind` |
| `NEXT_STOP`, `TRANSFER`, `WALK` | `gtfs-to-graph` | `tripKey`, `departsS`, `arrivesS`, `seq`, `distanceM` |
| `ENDPOINT` | `overture-to-graph` | `at` (linear reference fraction) |
| `NEAREST_NODE`, `NETWORK_DISTANCE`, `NEAREST_FACILITY`, `ROUTE_STEP`, `REACHABLE` | `geo-route` | `distanceM`, `costS`, `seq`, `rank` |

Undirected self-joins (`--from X` without `--to`, `--directed` off) write one relationship
per unordered pair, from the lexicographically smaller key to the larger, so re-runs merge.

## Keys and idempotency

Every write `MERGE`s on the node's `key`: the source feature id, a named property
(`--key`), or a SHA-256 of the canonical WKT when the source has neither. Re-running any
package is safe and cheap.

## Windows and the byte budget

A session may write at most 128 MiB to the host. Every package measures its own budget from
the handshake, stops at a feature boundary before the host's refusal, writes a
`(:GeoImportRun {tool, source, window, nextOffset, written, finishedAt})` node, and prints
the continuation command in its summary. `--bbox`, `--limit` and `--offset` partition any
import; two windowed runs equal one full run (pinned by the e2e suite).

## Cypher patterns

Bbox pre-filter (no WKT parsing):

```cypher
MATCH (n:Building)
WHERE n.bbox[0] <= $maxLon AND n.bbox[2] >= $minLon
  AND n.bbox[1] <= $maxLat AND n.bbox[3] >= $minLat
RETURN n.key
```

Index-backed radius query (the engine seeks the POINT INDEX on the distance bound):

```cypher
MATCH (n:Building)
WHERE point.distance(n.loc, point({longitude: -122.677, latitude: 45.519})) < 500
RETURN n
```

Materialised topology instead of a query-time spatial join:

```cypher
MATCH (b:Building)-[:WITHIN]->(z:Zoning {zone: 'CX'})
MATCH (b)-[:TOUCHES]-(other)-[:WITHIN]->(z)
RETURN b.key, count(other)
```
