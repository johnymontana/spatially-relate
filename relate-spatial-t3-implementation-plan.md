# Implementation plan: a Relate spatial extension on the shipped extension mechanism

> **Amendment, 2026-11-21.** This plan was written against relate v0.16.1. The repository now
> targets relate v1.2.0 and the 0.2 convention; `relate-spatial-remediation-plan.md` and
> `docs/conventions.md` supersede this document where they differ. In particular:
>
> - **§3.3 (the session byte budget) no longer applies.** Since relate v1.2.0 a `per-batch`
>   session has no whole-run stream cap (ADR-0598). Packages keep no byte budget; the session
>   stops cleanly when the store runs out of capacity, and windows are a user's choice, not a
>   necessity.
> - **Run records and summaries** are one record with the host's own counters (see
>   "Runs, windows and capacity" in the convention).
> - **The network packages** follow the network contract in the convention (one `SEGMENT`
>   per direction of travel with per-mode access), not §6.3–§6.6 as written here.


*Companion to [relate-spatial-extension-research.md](relate-spatial-extension-research.md).
That document asks what is possible; this one plans what to build using only what Relate
v0.16.1 ships today: the `command` stratum, `relate run <name>`, MCP over stdio, five tools.
No engine change is assumed anywhere in this plan.*

Verified against the checkout at `/Users/lyonwj/github/relatedb/relate`
(commit `b59d2114`, 2026-11-07, workspace version 0.16.1, MCP revision `2025-06-18`).

## Contents

1. [What the mechanism gives us, and the hard limits](#1-what-the-mechanism-gives-us-and-the-hard-limits)
2. [Goals and non-goals](#2-goals-and-non-goals)
3. [Binding design decisions](#3-binding-design-decisions)
4. [Repository layout](#4-repository-layout)
5. [The shared library: `relate-geo`](#5-the-shared-library-relate-geo)
6. [The packages](#6-the-packages)
7. [Cross-cutting engineering](#7-cross-cutting-engineering)
8. [Phases, milestones and exit criteria](#8-phases-milestones-and-exit-criteria)
9. [Risks specific to this approach](#9-risks-specific-to-this-approach)
10. [What this delivers, and what stays deferred](#10-what-this-delivers-and-what-stays-deferred)
11. [Decisions taken](#11-decisions-taken)

---

## 1. What the mechanism gives us, and the hard limits

A package is a directory holding `extension.json` and one executable. The host spawns the
executable, writes one JSON line of resolved flag values, then serves five MCP tools to it.
Everything below follows from `docs/api/extensions/spec.md` and `extensions/relate-wire`.

| Fact | Value | Consequence for a spatial package |
| --- | --- | --- |
| Tools | `write_cypher`, `read_cypher`, `update_schema`, `batch_cypher`, `report_output` | All geometry work happens in the child; the store only ever sees Cypher |
| Statement and response-line cap | 8 MiB | Read-backs must be paged; no "give me every geometry" query |
| Rows per `write_cypher` | 1000 | `McpChild::write_rows` already chunks to this |
| Statements per `batch_cypher` | 4096 | Rarely binding |
| **Session stream cap** | **128 MiB of child-to-host bytes per run** | The dominant constraint. A row carrying a 300-byte WKT plus keys is about 500 bytes, so one run writes roughly 250,000 such features. Big imports must be windowed across runs |
| Handshake deadline | 10 s to the first request | Open files lazily after `initialize`; heavy parsing after the handshake is unbounded |
| Commit policies | `per-batch` (each call commits) or `whole-import` (one transaction) | `whole-import` serialises the whole redo as one WAL record and hits the store's 64 MiB payload cap at scale; default to `per-batch` and make every write idempotent |
| `read_cypher` | Plan-classified reads only; rows in the wire JSON form | Points come back as `{srid, crs, longitude, latitude[, height]}` or `{srid, crs, x, y[, z]}` |
| `update_schema` | DDL only | Create range, point, full-text and vector indexes and constraints before the first write |
| Child environment | Inherits the user's working directory; never sees the store path or `-d` | Input and output file paths are manifest flags or the positional, resolved against the CWD |
| Manifest flags | `string`, `integer`, `boolean`, `repeatable`; at most one positional; `database`/`db` forbidden as flag names | Flag tables below follow this grammar exactly |
| Availability | CLI only (`relate run`); not WASM, not the Python/Node/Swift embeddings | The output of a run is an ordinary store that every surface can then open |
| Distribution | `--from DIR` (local), `--github OWNER/REPO@TAG` (commit-pinned, asset `<name>-<version>-<os>-<arch>.tar.gz` holding exactly `extension.json` + the executable), `--url`, first-party signed channel | Rust static binaries fit the tarball rule; a Python package with dependencies does not |
| Rust kit | `relate-wire` (`serve`, `McpChild::{call, write_rows, update_schema, report_output}`), pure std + serde_json, not on crates.io | Depend on it by git tag pin |
| Platforms | macOS and Linux, amd64 and arm64 | No Windows build legs |

What the child **cannot** do: add a type, function, aggregate, cast, index, operator or
clause; evaluate anything at query time; stream rows into a running query; run inside the
browser or an embedding. What it **can** do: read any format, compute anything, and write a
graph whose shape makes later Cypher cheap.

## 2. Goals and non-goals

**Goals**

1. Import the everyday GIS formats (GeoJSON, CSV with WKT or lat/lon, Shapefile, FlatGeobuf,
   GeoParquet, GeoPackage, GPX) into labelled nodes with a queryable `POINT` and the full
   geometry alongside.
2. Materialise spatial relationships as graph relationships: DE-9IM predicates, radius and
   k-nearest-neighbour graphs, administrative containment, H3 cell membership, Delaunay and
   Voronoi adjacency.
3. Build routable networks from OSM, Overture and GTFS, with turn restrictions and lengths.
4. Run the network analytics the engine cannot run (weighted shortest paths, isochrones,
   nearest-facility, distance matrices) out of process and write the answers back as graph
   structure.
5. Export subgraphs, paths and layers back to GeoJSON, GeoParquet, FlatGeobuf and CSV.
6. Ship as Rust static binaries that install with `relate extension install --github`, with
   an optional Python variant for GEOS/PROJ-grade geoprocessing.
7. Store geometry in a convention that migrates mechanically to a native `GEOMETRY` type
   if the engine ever gains one.

**Non-goals**

- Query-time spatial functions, predicates or aggregates. Users get `point.distance`,
  `point.withinBBox` and the `POINT INDEX`, plus whatever this toolchain precomputed.
- A spatial index inside the engine. The R-tree lives in the child for the duration of a run.
- Running in the browser or from embeddings. The outputs do; the tools do not.
- Reproducing GDAL's long tail. The Python variant covers it for users who have GDAL.

## 3. Binding design decisions

### 3.1 The geometry-as-properties convention

Every geometry-bearing node (and, for segments, relationship) carries the same property set.
This is the contract every package writes and every package reads.

| Property | Type | Meaning |
| --- | --- | --- |
| `loc` | `POINT` (SRID 4326) | Representative point: the point itself, the centroid of a polygon (interior point when the centroid falls outside), the midpoint of a line. This is what `POINT INDEX`, `point.distance` and `point.withinBBox` operate on |
| `geom` | `STRING` | The full geometry as WKT in lon/lat order. Coordinates rounded to 7 decimals (about 1 cm) |
| `geomType` | `STRING` | `Point`, `LineString`, `Polygon`, `MultiPolygon`, … |
| `bbox` | `LIST<FLOAT>` | `[minLon, minLat, maxLon, maxLat]`. Lets Cypher pre-filter without parsing WKT: `WHERE n.bbox[0] <= $maxLon AND n.bbox[2] >= $minLon …` |
| `srid` | `INTEGER` | Always 4326 for stored geometry; the importer reprojects on the way in and records the source CRS in `sourceSrid` |
| `lengthM`, `areaM2`, `perimeterM` | `FLOAT` | Geodesic measures computed at import, present where the geometry type makes sense |
| `h3r<res>` | `STRING` | Optional H3 cell of `loc` at the requested resolution(s) |

Rules: geometry is always reprojected to WGS 84 on import so that `point.distance` returns
metres; the original CRS is kept as metadata, never as the stored coordinates. A property
string is bounded by the 8 MiB statement cap and, in practice, by the per-row budget, so
`--simplify-m` and `--max-vertices` are available on every importer, and a geometry over
the row budget is refused with a message naming the feature, never silently truncated.

Why WKT and not GeoJSON (decided 2026-11-07): WKT is a third the size, which matters under
the per-run byte cap, every host language parses it, and the research document's proposed
`geo.fromWkt(n.geom)` is a one-statement migration if the engine grows a geometry type.
There is one encoding, so no package has to detect which it is reading; `geo-export` is
the way to get GeoJSON for a web map.

### 3.2 Relationship vocabulary

Defaults, all overridable with a `--type` flag:

| Relationship | Written by | Properties |
| --- | --- | --- |
| `TOUCHES`, `INTERSECTS`, `OVERLAPS`, `CROSSES`, `WITHIN`, `CONTAINS`, `COVERS`, `EQUALS` | `geo-enrich` predicates | `overlapAreaM2`, `overlapFraction`, `sharedBoundaryM` where computable |
| `NEAR` | `geo-enrich` radius and kNN | `distanceM`, `rank` (kNN) |
| `ADJACENT` | Delaunay, Voronoi, H3 lattice | `distanceM` |
| `IN_CELL`, `PARENT` | H3 | `res` |
| `PART_OF` | containment hierarchies | `level` |
| `SEGMENT` | road importers (Overture, OSM) | `lengthM`, `highway`/`class`, `maxspeedKph`, `oneway`, `geom`, `bbox`, source id |
| `NO_TURN`, `ONLY_TURN` | OSM turn restrictions | `via` |
| `NEXT_STOP`, `TRANSFER`, `WALK` | GTFS | `departsS`, `arrivesS`, `distanceM` |
| `NEAREST_NODE`, `NETWORK_DISTANCE`, `ROUTE_STEP` | `geo-route` | `distanceM`, `costS`, `seq` |

### 3.3 Idempotent, windowed, resumable runs

Because the session cap is 128 MiB and `per-batch` commits as it goes, every package:

- `MERGE`s on a stable key (`key` property; a source id such as the Overture GERS id, the
  OSM id, a GeoJSON `id`, or a SHA-256 of the canonical WKT plus a chosen property set when
  the source has none) and creates the matching range index via `update_schema` first.
- Accepts a **window**: `--bbox minLon,minLat,maxLon,maxLat`, `--limit N`, `--offset N`,
  and for tiled sources `--tile z/x/y`. A run that would exceed its budget stops cleanly at a
  feature boundary, writes a `(:GeoImportRun {tool, source, window, nextOffset, finishedAt})`
  node, and tells the user the next command in the summary. Re-running completes the import.
- Measures its own budget from the handshake (`maxStreamBytes`) rather than hard-coding it,
  and keeps a running count so the refusal arrives before the host's.

### 3.4 Language and dependency policy

- **Rust** for every shipped package: one static binary per platform satisfies the tarball
  rule, `relate-wire` is the reference client, and the pure-Rust geo stack (`geo`, `wkt`,
  `geojson`, `rstar`, `h3o`, `proj4rs`, `geographiclib-rs`, `flatgeobuf`, `shapefile`,
  `osmpbf`, `parquet`) covers the plan. GeoPackage reads use `rusqlite` with the bundled
  SQLite (C, but statically linked; acceptable in a native-only child).
- **Python** for one optional package, `geo-enrich-py`, which wraps Shapely, GeoPandas and
  pyproj for GEOS and PROJ parity (`MakeValid`, snap rounding, datum grids). It installs
  with `--from` only, from a directory whose executable is a launcher script that creates or
  reuses a venv next to the package, because the release tarball may hold only the manifest
  and one executable.
- `relate-wire` is pinned by git tag in `Cargo.toml`
  (`relate-wire = { git = "https://github.com/relatedb/relate", tag = "v0.16.1" }`), and
  the manifest's `protocol` stays `2025-06-18`. A protocol bump upstream is a deliberate
  release of every package here.

### 3.5 Distribution

Development installs with `relate extension install <name> --from ./dist/<name>`. Releases
are GitHub releases on this repository, one tag per package
(`<name>-v<X.Y.Z>`), with the four platform tarballs named exactly
`<name>-<version>-<os>-<arch>.tar.gz` so `relate extension install <name> --github
johnymontana/spatially-relate@<name>-v<X.Y.Z>` resolves them through the pin tier. The
first-party signed channel is an upstream conversation for later, not a dependency.

## 4. Repository layout

```
spatially-relate/
  Cargo.toml                      workspace: crates/* and extensions/*
  crates/
    relate-geo/                   the shared library (no MCP, no I/O formats)
    relate-geo-io/                format readers and writers (feature-gated per format)
    relate-geo-child/             thin layer over relate-wire: budget tracking, paging reads,
                                  statement templates, run-record node, summary helpers
  extensions/
    geo-import/        package/extension.json + src/
    geo-enrich/
    osm-to-graph/
    overture-to-graph/
    gtfs-to-graph/
    geo-route/
    geo-export/
    geo-enrich-py/     extension.json + geo-enrich-py (launcher) + enrich.py + requirements.txt
  fixtures/                       small open datasets with licences recorded
  tests/e2e/                      drives the real `relate` binary (see §7.3)
  docs/
    conventions.md                §3.1 and §3.2 as the user-facing contract
    recipes/                      one runnable walkthrough per package
  .github/workflows/
    ci.yml                        fmt, clippy, unit, e2e against a pinned relate release
    release.yml                   manual dispatch per package: build 4 legs, pack, tag, release
```

## 5. The shared library: `relate-geo`

Pure Rust, no MCP, no file formats. Everything that a package computes lives here so the
packages stay thin and the library is reusable if an in-engine family ever appears.

| Module | Contents | Crates |
| --- | --- | --- |
| `model` | `Feature { key, geometry: geo::Geometry<f64>, props: Map }`, `StoredGeometry` encoder producing the §3.1 property set from a geometry, representative-point rules | `geo`, `wkt`, `geojson` |
| `measure` | Geodesic length, area, perimeter (Karney), haversine fast path, azimuth | `geographiclib-rs`, `geo` |
| `predicate` | DE-9IM named predicates with bbox short-circuit; overlap area and shared boundary length | `geo` (`Relate`, `BooleanOps`) |
| `index` | `RTree<Entry { bbox, idx }>` bulk load, bbox query, kNN iterator, radius query in metres using a geodesic bbox expansion | `rstar` |
| `crs` | EPSG lookup to proj4 strings, `to_wgs84(geometry, source_epsg)`, UTM zone picker, `.prj` WKT1 to EPSG heuristic | `proj4rs`, `crs-definitions` |
| `simplify` | Douglas-Peucker and Visvalingam with metre tolerances, vertex caps | `geo` |
| `grid` | H3 cell, ring, parent/children, polygon fill | `h3o` |
| `mesh` | Delaunay triangulation, Voronoi cells, Gabriel and relative-neighbourhood filters | `spade` |
| `network` | Graph builder from `(node, SEGMENT)` rows, Dijkstra and A* with the point heuristic, bounded Dijkstra for isochrones, contraction hierarchies, nearest-node snapping | `petgraph`, `fast_paths` |
| `hull` | Convex and concave hull for isochrone bands | `geo` |
| `budget` | Byte accounting against a stream cap, row-size estimator, window planner | std |
| `wire` | Decode Relate's wire JSON point forms to `geo::Point`, encode `point({...})` parameter maps | `serde_json` |

`relate-geo-io` adds readers implementing one trait:

```rust
pub trait FeatureSource {
    fn schema(&mut self) -> io::Result<Schema>;           // property names and types, CRS
    fn bbox_hint(&self) -> Option<Rect>;
    fn read(&mut self, window: &Window) -> Box<dyn Iterator<Item = io::Result<Feature>> + '_>;
}
```

Readers: GeoJSON (streaming, `geojson` + a feature-at-a-time reader), CSV (WKT column or
lon/lat columns, header sniffing), Shapefile (`shapefile`, `.prj` via `crs`), FlatGeobuf
(`flatgeobuf`, bbox-filtered, HTTP range reads for URLs), GeoParquet (`parquet` + WKB via
`wkb`, honouring the `geo` metadata and the bbox covering column for row-group skipping),
GeoPackage (`rusqlite` bundled; GPKG binary header + WKB), GPX (`gpx`; tracks become
LineStrings and per-point `Fix` features). Writers: GeoJSON, GeoParquet (WKB + `geo`
metadata + bbox column), FlatGeobuf, CSV with WKT.

`relate-geo-child` wraps `relate-wire`:

- `Session::start(name, version)` reads the envelope and handshake, captures `caps` and
  `capacity`, and starts the byte counter.
- `Session::ensure_schema(&[Ddl])` issues `update_schema` for range indexes and constraints.
- `Session::write(statement, rows)` wraps `write_rows` with the budget check and the
  windowed-stop behaviour of §3.3.
- `Session::read_paged(statement, page)` issues `read_cypher` pages keyed on `id(n)`
  (`WHERE id(n) > $after ORDER BY id(n) LIMIT $n`) and verifies each response fits the
  8 MiB line cap by sizing pages adaptively (halve on a cap refusal, never fail the run).
- `Session::record_run(...)` writes the `GeoImportRun` node and composes the summary's
  "next command" line.
- `labels::ident(s)` validates and backtick-quotes a user-supplied label or relationship type
  so no flag value is ever spliced into Cypher unquoted; property values always travel as
  parameters.

## 6. The packages

Each package below lists its manifest flags, graph model, statement set, algorithm, budget
strategy and acceptance test. All manifests share `kind: command`, `protocol: 2025-06-18`,
`requires-fresh-store: false`, `commit: per-batch`, `hidden: false`.

### 6.1 `geo-import`

Purpose: any supported file to labelled nodes in the §3.1 convention.

Flags: positional `FILE`; `--label` (string, default `Feature`); `--layer` (string, for
GPKG and multi-layer sources); `--key` (string, property to use as the merge key, default
the source feature id); `--srid` (integer, overrides the
source CRS); `--wkt-column`, `--lon-column`, `--lat-column` (CSV); `--simplify-m`
(integer metres, default 0); `--max-vertices` (integer, default 50000); `--h3` (repeatable
resolutions); `--bbox` (string); `--limit`, `--offset` (integers); `--point-index`
(boolean, default true); `--props` (repeatable allow-list of property names).

Graph: `(:<Label> {key, loc, geom, geomType, bbox, srid, sourceSrid, …props})`, plus
`(:GeoLayer {name, source, crs, count})-[:HAS_FEATURE]->` only when `--layer-node` is set
(off by default to save budget).

Statements:

```cypher
CREATE INDEX <label>_key IF NOT EXISTS FOR (n:<Label>) ON (n.key);
CREATE POINT INDEX <label>_loc IF NOT EXISTS FOR (n:<Label>) ON (n.loc);

UNWIND $rows AS row
MERGE (n:<Label> {key: row.key})
SET n += row.props,
    n.loc = point({longitude: row.lon, latitude: row.lat}),
    n.geom = row.geom, n.geomType = row.geomType, n.bbox = row.bbox,
    n.srid = 4326, n.sourceSrid = row.sourceSrid
```

Algorithm: open the source after the handshake; reproject; simplify if asked; encode the
property set; stream rows through `Session::write`; stop at the window or the budget;
record the run; summary with counts and three starter queries (`point.withinBBox` over the
file's extent, nearest-k to the centroid, a `geomType` histogram).

Acceptance: 50 k Portland building footprints from GeoJSON, Shapefile and GeoParquet produce
identical node counts, identical `bbox` values to 7 decimals, and the starters return rows.

### 6.2 `geo-enrich`

Purpose: compute spatial relationships between two labelled sets already in the store and
write them as relationships. The graph-native package.

Flags: `--from` (string label, required), `--to` (string label, default `--from`),
`--predicate` (`intersects`|`touches`|`within`|`contains`|`overlaps`|`crosses`|`covers`|
`equals`|`dwithin`|`knn`|`delaunay`|`voronoi`|`h3`), `--type` (relationship type, default
per §3.2), `--distance-m` (integer, for `dwithin`), `--k` (integer, for `knn`), `--res`
(integer, for `h3`), `--props` (repeatable: `overlapAreaM2`, `overlapFraction`,
`sharedBoundaryM`, `distanceM`), `--directed` (boolean), `--from-where`, `--to-where`
(strings, extra `WHERE` fragments applied to the paged reads, validated as read-only by the
host), `--dry-run` (boolean: count pairs, write nothing).

Algorithm:

1. `read_paged` the `--to` set: `key`, `geom`, `bbox` (and `loc` for point-only sets, which
   skips the WKT parse). Parse WKT once, bulk-load the R-tree.
2. `read_paged` the `--from` set the same way, but stream it: for each feature, bbox query
   the tree, run the exact predicate, compute requested measures, emit a row.
3. Write with:

```cypher
UNWIND $rows AS row
MATCH (a:<From> {key: row.a}) MATCH (b:<To> {key: row.b})
MERGE (a)-[r:<TYPE>]->(b)
SET r += row.props
```

   For `knn` and `dwithin` on point sets the candidate search is the tree's kNN and radius
   iterators with geodesic distances; for `h3` the rows create or merge `(:H3Cell {key: cell,
   res})` nodes and `IN_CELL` edges, plus `ADJACENT` edges between cells once per cell; for
   `delaunay`/`voronoi` the mesh module produces the adjacency and `ADJACENT` edges with
   `distanceM`.
4. Record the run; summary with pair counts and a starter such as the flood-zone query from
   the research document.

Budget: the output is relationship rows of about 100 bytes, so a run writes on the order
of a million relationships. Reads do not count against the stream cap beyond the request
text, but each response page must fit 8 MiB; the adaptive pager handles it.

Memory: the whole `--to` set is in child memory. Document the expectation (a few million
simple polygons is fine; national parcel layers need `--to-where` or a `--bbox` window).

Acceptance: counties `TOUCHES` counties for a state produces the GerryChain dual graph
(compare edge count to the published adjacency), parcels `WITHIN` zoning polygons, stations
`knn 5`, and a `dwithin 500` POI graph; each verified against Shapely results on the same
fixtures in the test suite.

### 6.3 `osm-to-graph`

Purpose: OSM PBF to a routable, OSMnx-style simplified street graph plus optional POIs and
boundaries.

Flags: positional `FILE`; `--bbox`; `--network` (`drive`|`walk`|`bike`|`all`, default
`drive`); `--simplify` (boolean, default true: collapse degree-2 nodes, keep geometry);
`--pois` (boolean: amenity/shop/tourism points as `(:Place)`); `--boundaries` (boolean:
`admin_level` relations as `(:Boundary)` polygons with `PART_OF` by level); `--turn-restrictions`
(boolean, default true); `--tags` (repeatable tag keys to keep as properties);
`--max-ways` (integer window).

Graph: `(:Junction {key: osmNodeId, loc})-[:SEGMENT {key, lengthM, highway, maxspeedKph,
oneway, name, geom, bbox}]->(:Junction)`; one-way streets are one edge, two-way streets two
edges with a shared `wayId`; `(:Junction)-[:NO_TURN {via}]->(:Junction)` pairs derived from
restriction relations by rewriting them onto segment pairs; `(:Place {key, loc, name,
amenity…})-[:ON_SEGMENT {distanceM}]->` snapped to the nearest segment when `--pois`.

Algorithm: two passes over the PBF (ways first to find referenced nodes, then nodes), filter
by network profile, build the way graph, simplify, measure geodesic lengths, emit junctions,
then segments, then restrictions, then POIs. Each phase is its own statement with a range
index created up front.

Budget: a metro extract has hundreds of thousands of segments with geometry, so the window
planner matters here. Strategy: write junctions without geometry first (small rows), then
segments ordered by way id with `--max-ways` auto-sized from the remaining budget; the run
record stores the last way id and the summary prints the continuation command.

Acceptance: a Portland extract routes end to end with `geo-route` and the segment count is
within 2 % of OSMnx on the same bbox and profile; a restriction fixture produces the
expected `NO_TURN` pairs.

### 6.4 `overture-to-graph`

Purpose: Overture Maps transportation, places, buildings and divisions themes from local or
remote GeoParquet.

Flags: positional `PATH_OR_URL` (a theme directory, a file, or an `s3://` prefix);
`--theme` (`transportation`|`places`|`buildings`|`divisions`); `--bbox` (required for
remote reads); `--release` (string, for the public bucket layout); `--connect-places`
(boolean: `ON_SEGMENT` snapping); `--max-rows`.

Graph: transportation maps directly: `(:Connector {key: gersId, loc})` and
`(:Segment {key: gersId, class, subtype, geom, bbox, lengthM})` as nodes with
`(:Connector)-[:ENDPOINT {at}]->(:Segment)`, **and** the derived routable form
`(:Connector)-[:SEGMENT {key, lengthM, …}]->(:Connector)` split at every interior connector
with the linearly-referenced `speed_limits`, `access_restrictions` and `road_flags` resolved
per split piece. Places become `(:Place)` with categories as `(:Category)` nodes;
divisions become `(:Division)` with `PART_OF` from the Overture hierarchy; buildings become
`(:Building)` polygons.

Algorithm: `parquet` row-group iteration with bbox skipping via the `bbox` struct column,
WKB decoding through `wkb`, linear referencing with `geo`'s `LineInterpolatePoint`.
Remote reads use `object_store` with anonymous S3 and range requests.

Acceptance: the Overture sample for a city bbox produces a connected routable graph whose
largest component covers over 95 % of segments, and GERS ids round-trip through
`geo-export`.

### 6.5 `gtfs-to-graph`

Purpose: a GTFS feed to a time-dependent transit graph joined to a street graph.

Flags: positional `FEED_ZIP_OR_DIR`; `--date` (string, service day to expand);
`--transfer-m` (integer, default 200: build `TRANSFER` edges between stops within that
distance); `--walk-to` (string label of street junctions, default `Junction`; builds `WALK`
edges to the nearest junction when present); `--time-expanded` (boolean: also emit
`(:StopTime)` nodes for exact departures).

Graph: `(:Stop {key, loc, name})`, `(:Route {key, shortName, type})`, `(:Trip {key})`,
`(:Stop)-[:NEXT_STOP {tripKey, departsS, arrivesS, seq}]->(:Stop)`,
`(:Stop)-[:TRANSFER {distanceM}]->(:Stop)`, `(:Stop)-[:WALK {distanceM}]->(:Junction)`,
shapes as `geom` on `(:Trip)` or a `(:Shape)` node.

Algorithm: `zip` + `csv`; calendar expansion for `--date`; stop_times sorted per trip to
build `NEXT_STOP`; the `TRANSFER` radius graph from the R-tree; `WALK` edges from a paged
read of junction `loc`s snapped with the tree.

Acceptance: TriMet feed for one service day produces a graph on which a Cypher
variable-length `NEXT_STOP|TRANSFER` match reaches a known destination from a known origin.

### 6.6 `geo-route`

Purpose: the weighted routing the engine does not have, run out of process and written back
as graph structure. This is how a T3 package gives users isochrones and network distances
without a query-time function.

Flags: `--edge-type` (string, default `SEGMENT`); `--node-label` (string, default
`Junction`); `--weight` (string, property name, default `lengthM`); `--speed-kph` (integer
default for time costs when `maxspeedKph` is absent); `--mode` (`pairs`|`isochrone`|`snap`|
`matrix`|`nearest-facility`); `--pairs` (string: a CSV file of `fromKey,toKey` or
`fromLon,fromLat,toLon,toLat`); `--origin` (string key or `lon,lat`); `--bands`
(repeatable integer seconds or metres); `--snap-label` (string label of POIs to snap);
`--facility-label`; `--write` (boolean, default true; otherwise results go to `--out` as
GeoJSON); `--out` (string path).

Graph written:

- `pairs`: `(:Route {key, fromKey, toKey, costS, distanceM, geom, bbox})` plus
  `(:Route)-[:ROUTE_STEP {seq}]->(:Junction)` when `--steps` is set, so the path is both a
  renderable line and a traversable sequence.
- `isochrone`: `(:Isochrone {key, originKey, band, geom, bbox})` as the concave hull of
  reached junctions, plus `(:Junction)-[:REACHABLE {costS}]->(:Isochrone)` optionally.
- `snap`: `(:Place)-[:NEAREST_NODE {distanceM}]->(:Junction)` so later Cypher traversals
  can start a path at a POI.
- `matrix`: `(:Place)-[:NETWORK_DISTANCE {distanceM, costS}]->(:Place)` for the requested
  pairs (never all pairs by default; `--k` nearest by network distance is the bounded form).
- `nearest-facility`: `(:Place)-[:NEAREST_FACILITY {distanceM, costS}]->(:Facility)` by
  multi-source Dijkstra.

Algorithm: paged reads of junction `loc`s and of `SEGMENT` edges (`id(a), id(b), key,
weight`), a `petgraph` or `fast_paths` graph (CH when more than a few hundred queries are
requested), A* with the haversine heuristic for single pairs, path geometry stitched from
segment `geom` strings (the research document's `geo.pathGeometry`, here precomputed).

Budget: reads dominate; the edge table for a metro area is a few hundred MiB of JSON across
pages, which the 8 MiB line cap pages through without touching the session cap. Writes
are small.

Acceptance: pair costs match OSRM within 3 % on 100 random Portland pairs; isochrone bands
are nested and monotone.

### 6.7 `geo-export`

Purpose: a labelled set, a relationship set or a route back to a file.

Flags: `--label` or `--rel-type` (strings), `--where` (string read-only fragment),
`--format` (`geojson`|`geoparquet`|`flatgeobuf`|`csv`), `--out` (string path, required),
`--props` (repeatable), `--rels-as-lines` (boolean: a relationship without its own `geom`
exports as a two-point line between endpoint `loc`s), `--bbox`.

Algorithm: paged reads, parse `geom` or use `loc`, stream to the writer. Writes no graph,
so the session cap is irrelevant; the run still ends with `report_output`.

Acceptance: import, export and re-import of the building fixture is a fixed point.

### 6.8 `geo-enrich-py` (optional)

The same flag table as `geo-enrich`, executed with Shapely 2 and pyproj, plus
`--predicate make-valid` (repairs geometries in place by rewriting `geom`) and
`--reproject EPSG:n` for accurate planar measures. The launcher creates a venv beside the
package on first run, so the package is self-contained but `--from`-only. It exists to give
GEOS-grade answers where `geo` is weaker (validity repair, noding, precision), and to let
Python-first users extend the toolchain in the language they know.

## 7. Cross-cutting engineering

### 7.1 Statement templates and safety

All Cypher lives in `relate-geo-child::statements` as functions taking validated
identifiers. Identifier validation accepts `[A-Za-z_][A-Za-z0-9_]*` and backtick-quotes the
result; anything else is refused with the flag name. User `--where` fragments are passed
through verbatim but only ever into `read_cypher`, which the host plan-classifies, so a
fragment that writes is refused by the host, never executed.

### 7.2 Testing

| Layer | What | How |
| --- | --- | --- |
| Unit | `relate-geo` predicates, measures, encoders, pager arithmetic, budget planner | `cargo test`; golden values generated once with Shapely and committed |
| Reader | each `FeatureSource` on tiny fixtures of every format | `cargo test` in `relate-geo-io` |
| Child contract | each binary against an in-process fake host that speaks the five tools and records calls | `relate-wire`'s `McpChild::new(reader, writer)` with a scripted responder |
| Mount | `relate extension check ./dist/<name>` for every package | CI step |
| End to end | install with `--from` into a temporary `XDG_CONFIG_HOME`, `relate run <name> -d <tmp>/store …`, assert with `relate query --database <tmp>/store --format json` | `tests/e2e`, against a pinned `relate` release downloaded in CI and against a checkout build on demand |
| Property | import → enrich → export round trips; windowed import in two runs equals one run | e2e |

### 7.3 CI and release

`ci.yml`: fmt, clippy with `-D warnings`, unit and reader tests on Linux and macOS, build
all binaries, run `extension check`, run e2e against the pinned release. `release.yml`:
manual dispatch with a `package` input, four build legs (macOS and Linux, amd64 and arm64),
tarballs holding exactly `extension.json` and the executable, a tag `<name>-v<X.Y.Z>`,
a GitHub release, and a smoke install with `--github` on a runner. The darwin legs are
unsigned at first; Gatekeeper quarantine does not apply to a binary the CLI spawns from a
tarball it unpacked, but this is verified in milestone 0.

### 7.4 Documentation

`docs/conventions.md` is the contract users write their own Cypher against. Each package
has a README generated from its manifest plus a recipe in `docs/recipes/` that is also an
e2e test, mirroring the upstream cookbook discipline: prose, the exact `relate run` lines,
the starter queries and their recorded results.

### 7.5 Versioning

Semantic versions per package, the workspace crates versioned together. A manifest
`protocol` change, a `relate-wire` tag bump or a change to the §3.1 convention is a major
version. The run-record node carries the package version so a store knows what wrote it.

## 8. Phases, milestones and exit criteria

**M0, spike (one week).** Prove the assumptions the design leans on, in a throwaway
extension built from `relate extension init spike --lang rust`:

- `point({longitude: row.lon, latitude: row.lat})` from `UNWIND $rows` rows; a
  `LIST<FLOAT>` `bbox`; a map property if any package wants one; a 1 MiB WKT string.
- `read_cypher` paging by `id(n)` is stable within a run; measure rows per second for
  `write_cypher` with 1000-row chunks and the bytes per row the budget planner must assume.
- Confirm the 128 MiB cap is the child-to-host total and watch where a run that crosses it
  fails; confirm `whole-import` behaviour at 50 MiB of rows to document why `per-batch` is
  the default.
- Build against `relate-wire` by git tag from outside the checkout; `extension check`,
  `install --from`, `run`, and a `--github` install of a hand-made release tarball on macOS
  arm64 and Linux amd64.

Exit: a one-page findings note in `docs/spike.md` and corrected numbers in this plan.

**M1, foundations and the first two packages (three to four weeks).** `relate-geo`
(model, measure, predicate, index, crs, simplify, grid, budget, wire), `relate-geo-io`
(GeoJSON, CSV, Shapefile, GeoParquet), `relate-geo-child`, `geo-import`, `geo-enrich`
(predicates, dwithin, knn, h3), e2e harness, CI.

Exit: the buildings-and-zoning recipe runs end to end from `relate extension install
--from`; the county `TOUCHES` dual graph matches the reference; windowed import across two
runs equals a single run.

**M2, networks (three to four weeks).** `relate-geo::network`, `osm-to-graph`,
`gtfs-to-graph`, `overture-to-graph` (transportation and places first), FlatGeobuf and
GeoPackage readers, `geo-enrich` delaunay and voronoi.

Exit: Portland drive network imported in two windowed runs, TriMet joined by `WALK` edges,
a multimodal variable-length Cypher match returns a plausible trip, Overture bbox pull from
the public bucket works.

**M3, analytics and export (two to three weeks).** `geo-route` (pairs, snap, isochrone,
nearest-facility, matrix with `--k`), `geo-export` (all four formats), `geo-enrich-py`.

Exit: OSRM comparison within tolerance; isochrone polygons render in a MapLibre page fed
by `geo-export`; the Python variant repairs an invalid-geometry fixture that the Rust
package refuses.

**M4, release (one to two weeks).** `release.yml`, first tagged releases for every Rust
package, `--github` install documented, recipes published, a feedback issue template
asking users which query-time operations they reached for and could not run. That list is
the evidence base for the engine work the research document describes.

Rough total: eleven to fourteen weeks for one engineer who knows Rust and GIS; the
phases after M1 parallelise across two people cleanly along package boundaries.

## 9. Risks specific to this approach

| Risk | Mitigation |
| --- | --- |
| The 128 MiB session cap makes large imports feel awkward | Windowing is built into every importer from day one with an automatic continuation command; the summary always says how far it got. Compact rows: 7-decimal coordinates, optional `--simplify-m`, allow-listed properties |
| Geometry strings are opaque to Cypher | `loc`, `bbox`, `geomType` and the measures carry the queryable part; all relationship-shaped questions are precomputed by `geo-enrich`; recipes show the pattern |
| Child memory for the R-tree side of `geo-enrich` | Document limits; `--to-where` and `--bbox` partition; a `--to-tiles` option that runs the join tile by tile is a stretch item |
| `read_cypher` paging by `id(n)` relies on an engine detail | Spike verifies it; fallback is paging by the `key` range index with `ORDER BY key` |
| Upstream protocol or wire changes | `protocol` and the `relate-wire` tag are pinned; CI runs against the pinned release and a nightly job against upstream main to see breakage early |
| Pure-Rust geometry robustness gaps versus GEOS | `geo-enrich-py` as the documented escape hatch; validity checks at import with a count of refused features |
| Unsigned macOS binaries | Verified in M0; if quarantine bites, add signing and notarisation to the darwin legs (the upstream workflow shows the steps) |
| Users expect query-time `ST_*` | Say so plainly in the README: this toolchain builds spatial graphs; it does not add spatial functions to Cypher |

## 10. What this delivers, and what stays deferred

Delivered with no engine change: file import for the common formats with projection to
WGS 84, materialised topology (`TOUCHES`, `WITHIN`, `INTERSECTS`, …), proximity graphs
(`NEAR`, kNN, Delaunay, Voronoi, H3), routable street and transit graphs from OSM, Overture
and GTFS, out-of-process weighted routing, isochrones, snapping and network distances
written back as graph, export to GeoJSON, GeoParquet, FlatGeobuf and CSV, and a geometry
convention that migrates to a native type later.

Deferred, because the mechanism cannot host them: `geo.*` functions and predicates at query
time, spatial aggregates, a `GEOMETRY` value, an R-tree inside the engine, spatial joins in
the planner, `CALL geo.read(...)` table functions, GeoJSON output mode, and availability in
WASM and the embeddings. These are §7 of the research document; the M4 feedback list is
meant to prioritise them.

## 11. Decisions taken

Confirmed with the project owner on 2026-11-07. Each one is now a constraint on the plan,
not an assumption.

| Decision | Choice | Why |
| --- | --- | --- |
| Repository | A standalone Cargo workspace in this directory, depending on `relate-wire` by git tag | Own release cadence and `--github` installs without upstream review; a protocol bump upstream becomes a deliberate re-release here. Upstreaming a stable package into the signed first-party channel stays open as a later conversation |
| Geometry string | WKT only; no `--geom-format` flag | A third the bytes of GeoJSON under the 128 MiB cap, one encoding for every reader, one-statement migration to a native type. `geo-export` produces GeoJSON when a web map needs it |
| Fixtures | Portland and Seattle | Shares a world with the upstream `nearby-places` cookbook; open data is plentiful (Portland buildings and zoning, Metro RLIS, TriMet GTFS, OSM and Overture extracts) |
| Python package | `geo-enrich-py` built in M3 | A documented escape hatch for GEOS and PROJ grade operations the pure-Rust stack handles weakly, and the template for Python-first users; `--from` install only |
| Package names | `geo-import`, `geo-enrich`, `osm-to-graph`, `overture-to-graph`, `gtfs-to-graph`, `geo-route`, `geo-export` | Importers follow the upstream `*-to-graph` convention; everything else takes the `geo-` prefix |
| M1 scope | `geo-import` and `geo-enrich` first | Exercises the convention, the R-tree, paging and windowing on the simplest inputs and ships the graph-native move (materialised topology) in the first release |

Next action: the M0 spike in §8.
