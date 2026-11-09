# spatially-relate

Spatial extensions for [Relate](https://github.com/relatedb/relate), built entirely on the
shipped extension mechanism (the `command` stratum, `relate run <name>`, MCP over stdio, five
tools). No engine changes. See
[`relate-spatial-t3-implementation-plan.md`](relate-spatial-t3-implementation-plan.md) for the
plan and [`relate-spatial-extension-research.md`](relate-spatial-extension-research.md) for the
background research.

**What this is:** a spatial *graph builder*. It imports everyday GIS formats, computes
spatial relationships out of process, and materialises them as graph relationships, so your
Cypher traversals never compute geometry at query time.

**What this is not:** query-time spatial functions. The engine gives you `point()`,
`point.distance`, `point.withinBBox` and `POINT INDEX`; everything else here is precomputed
at import/enrich time. (The research document's §7 lists the engine additions that would
change that.)

## Packages

| Package | Status | What it does |
| --- | --- | --- |
| `geo-import` | shipped | GeoJSON, CSV (WKT or lon/lat), Shapefile, FlatGeobuf, GeoParquet, GeoPackage, GPX → labelled nodes with `loc` POINT, WKT `geom`, `bbox`, geodesic measures, optional H3 cells |
| `geo-enrich` | shipped | DE-9IM predicates, `dwithin`, `knn`, `h3`, `delaunay`, `voronoi` → relationships between labelled sets |
| `osm-to-graph` | shipped (M2) | OSM PBF → routable simplified street graph + POIs + turn restrictions |
| `gtfs-to-graph` | shipped (M2) | GTFS feed → stops/routes/trips/`NEXT_STOP`/`TRANSFER`/`WALK` |
| `overture-to-graph` | shipped (M2, local files) | Overture transportation/places/buildings/divisions from local GeoParquet |
| `geo-route` | shipped (M3) | pairs, isochrones, snap, matrix, nearest-facility (Dijkstra/A*) written back as graph |
| `geo-export` | shipped (M3) | labels/relationships → GeoJSON or CSV (WKT) |
| `geo-enrich-py` | deferred | GEOS/PROJ-grade enrichment via Shapely (see docs/geo-enrich-py.md) |

## Quickstart

```console
$ cargo build --release -p geo-import -p geo-enrich
$ mkdir -p dist/geo-import dist/geo-enrich
$ cp extensions/geo-import/package/extension.json target/release/geo-import dist/geo-import/
$ cp extensions/geo-enrich/package/extension.json target/release/geo-enrich dist/geo-enrich/
$ relate extension install geo-import --from ./dist/geo-import
$ relate extension install geo-enrich --from ./dist/geo-enrich

$ relate run geo-import fixtures/downtown-buildings.geojson --label Building -d ./my-store
imported 4 features into :Building from fixtures/downtown-buildings.geojson
  MATCH (n:`Building`) RETURN n.geomType AS type, count(*) AS c ORDER BY c DESC
  …

$ relate run geo-enrich --from Building --predicate touches --props sharedBoundaryM -d ./my-store
wrote 3 :TOUCHES relationships (:Building → :Building)
```

Then query with plain Cypher — the topology is already materialised:

```cypher
MATCH (a:Building)-[:TOUCHES]-(b:Building)-[:WITHIN]->(z:Zoning {zone: 'CX'})
RETURN a.key, count(b)
```

## The convention

Every geometry-bearing node carries `loc` (POINT, SRID 4326), `geom` (WKT, 7-decimal
coordinates), `geomType`, `bbox` (`[minLon, minLat, maxLon, maxLat]`), `srid`, and geodesic
`lengthM`/`areaM2`/`perimeterM` where the geometry type makes sense. Geometry is always
reprojected to WGS 84 on import. See [docs/conventions.md](docs/conventions.md) — it is the
contract to write your own Cypher against.

## Large imports

Every package is idempotent (`MERGE` on a stable `key`) and windowed (`--bbox`, `--limit`,
`--offset`). A run that would exceed the session's 128 MiB stream cap stops at a feature
boundary, writes a `(:GeoImportRun)` node with `nextOffset`, and its summary prints the
continuation command. Re-running completes the import.

## Repository layout

```
crates/relate-geo        geometry kernel (no MCP, no I/O): convention encoder, geodesic
                         measures, DE-9IM predicates, R-tree, CRS, simplify, H3, budget, wire
crates/relate-geo-io     format readers/writers (GeoJSON, CSV; Shapefile/FlatGeobuf/
                         GeoParquet/GeoPackage/GPX land in M2)
crates/relate-geo-child  the session layer over relate-wire: budgeted windowed writes,
                         adaptive paged reads, statement templates, identifier quoting
extensions/geo-import    the two shipped packages (manifest in package/extension.json)
extensions/geo-enrich
fixtures/                small hand-authored fixtures
tests/e2e/               drives the real relate binary (set RELATE_BIN)
docs/                    spike findings, the convention, recipes
```

## Development

```console
$ cargo test --workspace                 # unit + contract tests
$ cargo build -p geo-import -p geo-enrich
$ cargo test -p e2e                      # end-to-end against a real relate binary
                                         # (RELATE_BIN env var, else the default checkout path)
```

`relate-wire` is pinned by git rev (upstream publishes no tags yet); a protocol bump upstream
is a deliberate release of every package here.
