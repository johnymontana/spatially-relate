# A spatial extension for Relate: feasibility research and design study

*Research date: 2026-11-07. Relate at `v0.16.1` (commit `b59d211`), examined from the
checkout at `/Users/lyonwj/github/relatedb/relate`. DuckDB spatial and the graph/GIS
landscape researched from public sources (links in the appendix).*

## Contents

1. [Executive summary](#1-executive-summary)
2. [Relate today: what the engine already has](#2-relate-today-what-the-engine-already-has)
3. [Relate's extension mechanism today, and the tiers it has designed but not built](#3-relates-extension-mechanism-today-and-the-tiers-it-has-designed-but-not-built)
4. [How DuckDB spatial is built](#4-how-duckdb-spatial-is-built)
5. [Gap analysis: DuckDB spatial capability by capability against Relate's extension API](#5-gap-analysis)
6. [Verdict: what a spatial extension can be today](#6-verdict-what-a-spatial-extension-can-be-today)
7. [What Relate needs: the additions that would enable a DuckDB-class spatial extension](#7-what-relate-needs)
8. [Proposed architecture for `relate-spatial`](#8-proposed-architecture-for-relate-spatial)
9. [Graph-native spatial functionality: the part no relational spatial engine offers](#9-graph-native-spatial-functionality)
10. [Everyday GIS workflows: formats, projections, geoprocessing](#10-everyday-gis-workflows)
11. [Risks, constraints and open questions](#11-risks-constraints-and-open-questions)
12. [Recommended roadmap](#12-recommended-roadmap)
13. [Appendix A: Rust ecosystem survey for a WASM-friendly spatial stack](#appendix-a-rust-ecosystem-survey)
14. [Appendix B: sources](#appendix-b-sources)

---

## 1. Executive summary

**The short answer is no, not with the extension mechanism Relate ships today, and yes
with a bounded set of additions that the Relate maintainers have already sketched in their
own design notes.**

Relate's only shipped extension stratum is the *command* extension (`relate run <name>`):
an out-of-process child the CLI spawns over MCP stdio, whose entire power is five tools,
`read_cypher`, `write_cypher`, `batch_cypher`, `update_schema` and `report_output`. It
cannot add a value type, a function, a procedure, an index, an operator, a cast, a file
reader, or a clause to the engine. DuckDB spatial, by contrast, is built almost entirely out
of those things: a `GEOMETRY` type with casts, about 160 scalar, aggregate and table functions with
overloads, table functions for file I/O, an R-tree index type with optimizer rules, a spatial
join operator, format writers, and statically linked GEOS, PROJ and GDAL. Since DuckDB 1.5
(March 2026) the `GEOMETRY` type itself lives in DuckDB core; the extension keeps the rest. Roughly 90% of DuckDB spatial's surface area has no
home in Relate's current extension API.

Three facts make the picture better than that sounds:

1. **Relate already has native spatial foundations in the engine core, not in an extension.**
   Points (WGS-84 and Cartesian, 2D/3D, Neo4j's four SRIDs), `point()`, `point.distance`,
   `point.withinBBox`, `CREATE POINT INDEX` with planner-recognised seeks, PackStream point
   structs over Bolt, points in Arrow as WKB with `geoarrow.wkb` field metadata, and, dormant
   in the value model, a `GeometryValue` enum (LineString, Polygon, Multi*, GeometryCollection)
   that already round-trips through the JSON persistence codec, the wire JSON and WKB in the
   Arrow surface, but which the executor cannot construct, store or evaluate. The workspace
   `Cargo.toml` even declares `geo`, `wkt` and `geojson` as workspace dependencies that no
   crate uses yet. A geometry type is a half-started engine feature, not a foreign body.

2. **The maintainers' own design studies (`docs/design/extension-system-*.md`,
   `plugin-system-*.md`, 2026-09 to 2026-11) recommend exactly the tiers a spatial extension
   needs**: T0 in-tree Rust behind cargo features, a "T0.5" vendored-crate plugin, a T1 C-ABI
   vtable for functions/types/casts, and a T2 WASM tier with a batch-oriented host API. The
   extension manifest's `kind` field is a closed vocabulary already reserving `callables`,
   `starter` and `engine-plugin` strata. So the additions this document asks for are
   additions the project has already said it intends to make; the spatial extension is the
   first serious consumer that would force them to be designed concretely.

3. **A meaningful spatial *product* can be shipped today as a T3 command extension**, as long
   as it is honest about being batch-time rather than query-time: importers for GeoJSON,
   GeoPackage, Shapefile, FlatGeobuf, GeoParquet, OSM PBF, GTFS and Overture that write points
   plus WKT/GeoJSON string properties; an "enricher" that computes spatial relationships
   out-of-process and materialises them as graph relationships (`[:WITHIN]`, `[:TOUCHES]`,
   `[:NEAR {m}]`, `[:ROAD_SEGMENT]`); and exporters to GeoJSON/GeoParquet. This is where
   graph databases genuinely differ from DuckDB, and it needs no engine change.

The recommended path, detailed in §12, is therefore a **three-horizon programme**:

| Horizon | What ships | Engine changes needed |
| --- | --- | --- |
| **H1 (now, weeks)** | `relate run geo-import`, `geo-enrich`, `geo-export`, `osm-to-graph`, `gtfs-to-graph`, `overture-to-graph` as T3 command extensions; a `relate-spatial-lib` Rust crate shared by all of them | none |
| **H2 (engine work, months)** | `GEOMETRY` as a first-class value end to end; a `geo.*`/`st.*` function family (~120 functions) as a T0/T0.5 feature-gated crate `relate-spatial`; aggregates; a real R-tree `POINT`/`GEOMETRY` index with predicate push-down; CRS transforms; `CALL geo.read(...)` row-source procedures with a sandboxed file policy | value model, storage codec, every surface, function registry opening, index kind, planner seek rules, procedure row sources |
| **H3 (the DuckDB-class extension)** | spatial join operator, path geometry and network-distance functions fused with traversal kernels, `SEARCH` over spatial index with `COMBINE`, GeoParquet/GeoArrow export through the Arrow surface, T1/T2 loading for third-party spatial plugins | optimizer/operator extension points, T1/T2 ABI |

Everything in H2 and H3 needs an ADR under Relate's own rules (AGENTS.md §1) before code.
§7 lists the ADRs this work implies, in dependency order.

---

## 2. Relate today: what the engine already has

### 2.1 The engine in one paragraph

Relate is an embedded, in-memory labelled-property-graph engine in Rust: one Cargo workspace
in four groups (`relate/*` engine, `surfaces/*` adapters, `testing/*`, `extensions/*`). The
live graph is RAM-resident (typed CSR adjacency, MVCC versions, interned labels/keys),
durable through a fsync'd WAL plus Parquet, JSON or Markdown-vault snapshot codecs. The
language contract is the openCypher TCK plus a large slice of Cypher 25 (QPP, path
selectors, `SEARCH`, graph types, `CALL {}` subqueries, `LOAD CSV`, vector indexes). The
same engine ships as a CLI, a Python wheel (PyO3 + Arrow IPC), Node (napi), browser WASM,
a Rust crate, a typed C ABI v2 wrapped by Java/Go/Swift clients, and a one-process server
speaking Bolt, HTTP Query API v2 and MCP. The parser is closed by policy (SQLite/DuckDB
precedent); syntax-extending features ship behind the `RELATE_PREVIEW` gate (ADR-0371), while
purely additive function names need no gate at all.

Facts that matter for a spatial design:

- **Whole graph in memory, no spill.** Geometry blobs would live in RAM next to the graph
  (`docs/limitations.md`). A 2 GB shapefile of parcels is a different proposition here than in
  DuckDB, which streams from disk.
- **Single writer, group commit, optimistic conflicts.** Bulk spatial loads should batch via
  `UNWIND $rows` (what the shipped importers and the iOS SNOTEL example do).
- **WASM is a first-class surface** (`wasm32-unknown-unknown`, `opt-level = "z"`, ~7 MB raw /
  ~2 MB gzip per ADR-0100). Any dependency that needs a C toolchain (GEOS, PROJ, GDAL) is a
  non-starter for the browser build and against the project's documented preference for pure
  Rust (see the Cargo.toml comments choosing `miniz_oxide`, `ring`, `saphyr` precisely to avoid
  C builds).
- **Every public surface must carry every value type.** AGENTS.md §2 requires that a type
  which appears in results be documented and handled in Rust, C, CLI, Python, JS, Java, Go,
  Swift, Bolt, HTTP, MCP and WASM, plus the agent skill bundle. A new `GEOMETRY` type is
  therefore a cross-cutting change by construction, not an executor-local one.

### 2.2 The spatial surface that exists

| Capability | Where | Notes |
| --- | --- | --- |
| `POINT` value | `relate-core::Value::Point(PointValue)`; `relate-model::CypherValue::Point` | `srid: i32`, `x`, `y`, optional `z`. Exactly four SRIDs (4326, 4979, 7203, 9157), matching Neo4j (ADR-0167, ADR-0445: `crs` names map onto the same four codes). |
| `point(map)` | `relate-executor/src/spatial/mod.rs` (591 lines) | Neo4j-faithful argument errors, live-verified against `neo4j:2026.09`. Accepts maps, nodes and relationships (ADR-0167). |
| `point.distance(a, b)` | same | Haversine with Neo4j's 6,378,140 m radius for geographic points; Euclidean for Cartesian; 3D aware; null across CRSs. |
| `point.withinBBox(p, lo, hi)` | same | Axis-aligned lat/lon rectangle, not a great-circle region. |
| `CREATE POINT INDEX … FOR (n:L) ON (n.p)` | `graph/declared/point.rs` | **A fixed 1.0-unit grid hash, not an R-tree**, despite the user docs and README describing it as "R-tree point indexes". `cell_of()` buckets by `floor(x / 1.0)`, `cells_in()` enumerates cells, `distance_box()` converts a metre radius into a degree box at the origin's latitude. Correct (postings are a superset, the residual predicate re-checks) but 1° cells are ~111 km on a side, so a city-scale radius query touches one or a few cells containing every point in that degree square. |
| Planner seek recognition | `pattern_walk/candidates/seek.rs` | Recognises exactly two predicate shapes: `point.withinBBox(n.p, lo, hi)` and `point.distance(n.p, origin) < / <= / > / >= bound` (with the call on the left). This is the one existing precedent for **predicate-shape → index seek** that a geometry predicate (`geo.intersects(n.geom, $poly)`) would extend. |
| Function catalogue | `relate-front/src/validate/functions.rs` (`KNOWN_FUNCTIONS`, closed lowercase list) + `relate-executor/src/eval/function/registry.rs` (dispatch rows) + `function_registry/spatial.rs` (`SHOW FUNCTIONS` metadata, category `Spatial`) | Three spatial rows. Adding a function means editing three in-tree tables; there is no runtime registration for functions. |
| Bolt | ADR-0326, ADR-0177 | Points as PackStream `Point2D`/`Point3D` structs, so Neo4j drivers decode them natively. |
| Arrow / Python | `surfaces/relate-arrow/src/geo_encoding.rs`, `record_batch.rs` | 2D `Point` and `Geometry` columns encode to Arrow `Binary` WKB with the `geoarrow.wkb` extension field name; `from_arrow` decodes WKB back. This is a GeoArrow-compatible export path already. |
| C ABI | `relate-ffi/src/value.rs` | Point has a kind in the v2 value walker; `Geometry` is "the one `CypherValue` shape this ABI carries no kind for" (ADR-0502 §5). |
| Wire JSON / HTTP / MCP | `relate-model/src/wire.rs` | Points and geometries render as JSON objects (`geometry_to_wire_json`). |
| Persistence | `relate-model/src/serde_value.rs` (tagged JSON `{"__type":"point",…}`) embedded in Parquet shards and `graph.json` | Point persists; **Geometry is rejected at the storage boundary** (`relate-storage/src/codec/convert.rs::reject_geometry`: "invalid graph property …: unsupported Geometry") because the executor's `Value` has no geometry variant and the bridge would map it to `Null` (ADR-0087). |
| Docs and skill | `docs/guides/geospatial-queries.md`, `docs/reference/functions.md`, skill bundle `references/spatial.md` | All three say the same thing: "the dialect covers points only; richer geometry is host-language work". |
| Example | `examples/ios-snotel` | SwiftUI + MapKit app; computes basin membership in Swift with point-in-polygon at load time "because the Cypher surface is points only", storing basin polygons as GeoJSON strings for the overlay. A live demonstration of the gap. |

### 2.3 The dormant geometry type

`relate-model/src/value.rs` defines:

```rust
pub enum GeometryValue {
    LineString { coordinates: Vec<Coord2D>, srid: i32 },
    Polygon { rings: Vec<Vec<Coord2D>>, srid: i32 },
    MultiPoint { points: Vec<Coord2D>, srid: i32 },
    MultiLineString { lines: Vec<Vec<Coord2D>>, srid: i32 },
    MultiPolygon { polygons: Vec<Vec<Vec<Coord2D>>>, srid: i32 },
    GeometryCollection { geometries: Vec<GeometryValue>, srid: i32 },
}
```

and `CypherValue::Geometry(GeometryValue)`. It dates from the initial commit, is 2D-only, has
JSON persistence encode/decode with depth caps, wire-JSON rendering, WKB encode/decode in the
Arrow surface, Python conversion (to a dict via wire JSON) and an HTTP v2 JSON rendering. It has
no Cypher constructor, no executor `Value` variant, no functions, no index, no Bolt encoding,
no C-ABI kind, and storage refuses it. In other words the *model* layer anticipated a geometry
type and the rest of the engine has not caught up. This is the single most useful fact for
planning: the type's spelling across surfaces is already partly decided.

### 2.4 Things adjacent to spatial that a design can reuse

- **Vector search as the precedent for "new index kind + clause".** `CREATE VECTOR INDEX`,
  the `SEARCH` clause (CIP-224/225) with `COMBINE` reciprocal-rank fusion over vector and
  full-text sources (CIP-278, ADR-0379), candidate materialisation in `exec/candidates.rs`.
  A spatial index source inside `SEARCH … COMBINE` is a natural extension and gives hybrid
  "near me AND semantically similar AND matches text" queries.
- **`LOAD CSV` file policy** (`csv/policy.rs`, ADR-0081, ADR-0108): deny-by-default local file
  access confined to `--load-csv-dir`, canonicalised, identity re-verified at open, 8 MiB
  default / 64 MiB ceiling. A `geo.read(path)` row source should reuse this exact policy
  object rather than invent a second file capability.
- **`--fetch-params`** (ADR-0267): fetch a URL/file as JSON and bind it as a parameter, 64
  MiB / 60 s. Already enough to pass a GeoJSON FeatureCollection into `UNWIND $fc.features`.
- **The Arrow surface** already exports/imports WKB columns with GeoArrow metadata, which is
  one step from GeoParquet (the `geo` key in Parquet file metadata plus bbox columns).
- **Preview gating** (ADR-0371): "only syntax-extending features gate; a purely additive
  function name needs no opt-in". A `geo.*` function family can land ungated; a
  `SEARCH … SPATIAL` source or a new DDL kind would gate.
- **Shortest path machinery** (`relate-executor/src/shortest/`, BFS, bidirectional BFS,
  `ANY SHORTEST`/`SHORTEST k` selectors) is hop-count based. There is no weighted shortest
  path (Dijkstra/A*) in the engine today, which matters for routing (§9).

---

## 3. Relate's extension mechanism today, and the tiers it has designed but not built

### 3.1 What ships: the T3 command extension

The contract (`docs/api/extensions/spec.md`, ADR-0429/0430/0431/0434/0442/0447/0449):

- **Package** = a directory under `$XDG_CONFIG_HOME/relate/extensions/<name>/` holding
  `extension.json` plus one self-contained executable. Discovery walks that directory only
  (never the CWD). The manifest is strict and fail-closed: `kind` (closed vocabulary, only
  `command` today), `name`, `version`, `protocol` (the MCP revision `2025-06-18`), a typed
  `flags` table the host parses argv from, at most one `positional`, `requires-fresh-store`,
  `commit` (`whole-import` | `per-batch`), `hidden`, `executable`.
- **Mount** = `relate run <name> [flags]`. The host opens the store (`-d`), spawns the child
  over std pipes with no shell and no argv, writes one JSON envelope of resolved flag values,
  and then acts as an **MCP server** to the child's **MCP client**: `initialize`,
  `notifications/initialized`, `tools/list`, `tools/call`.
- **Five tools, nothing else**: `write_cypher {statement, parameters}` (rows ride `$rows`),
  `read_cypher` (plan-classified read only), `update_schema` (DDL only), `batch_cypher`
  (one transaction per call), `report_output {text, starters}`.
- **Caps**: 8 MiB per statement and per response line, 1000 rows per write call, 4096
  statements per batch, 128 MiB per session; the handshake publishes them plus the store's
  logical capacity so an importer can size its chunks.
- **Trust tiers**: signed first-party channel (SSHSIG, same root as `relate upgrade`),
  `--github OWNER/REPO@TAG|@SHA` with a per-user commit/SHA256 pin store (ADR-0449), `--url`
  (https only, explicit act), `--from DIR` (local act). `relate extension check <dir>` runs
  the six mount stages without a store.
- **Boundary rule R7** (ADR-0434): a first-party child never links the engine's `Database`
  or any surface crate; only leaf engine crates (today `relate-core` for the temporal
  parser). "The host is not linkable into a child; that direction is the trust shape."
- **Languages**: `relate extension init --lang sh|py|ts|rust` generates inline MCP client
  glue; any MCP-capable language works. The Rust kit is `extensions/relate-wire`
  (`McpChild`, caps, envelope).
- **First-party content**: `fs-to-graph`, `git-to-graph`, `dungeon`, all in `extensions/*`,
  released as per-platform tarballs by `release-extensions.yml`.

What this tier can and cannot do for spatial:

| Can | Cannot |
| --- | --- |
| Read any file format it links a library for and write nodes/relationships/properties in batches | Add a `GEOMETRY` value: geometries must be stored as WKT/GeoJSON/WKB-hex **strings** or coordinate lists |
| Run arbitrary geoprocessing out of process (Rust `geo`, Python Shapely/GeoPandas, JS Turf) over rows it reads back with `read_cypher` | Evaluate anything at **query time**: no functions, predicates, aggregates, casts, procedures, operators |
| Materialise spatial relationships as graph relationships | Build or use a spatial index; push a predicate down |
| Create `POINT INDEX`es via `update_schema` | Extend `SEARCH`, `MATCH`, `LOAD`, or any clause |
| Export: read back and write GeoJSON/GeoParquet/etc. to its own stdout or files | Stream rows **into** a running query (no table functions) |
| Be written in Python with the whole GeoPandas/Shapely/PyProj stack | Run in the browser/WASM build (there is no process to spawn) or inside the Python/Node/Swift embedding (the mount is CLI-only) |

### 3.2 `Database::register_procedure` is not a UDF hook

The public Rust API has `Database::register_procedure(proc)`, which looks like a procedure
extension point. It is not one: `relate_executor::graph::Procedure` is `{name, arg_names,
arg_types, yield_names, rows: Vec<BTreeMap<String, Value>>}`, a table of **static rows**,
the TCK's "registered procedure" fixture mechanism (ADR-0116 §10). There is no callback, no
access to the graph, no streaming. Likewise the only "user-defined" callables are CIP-231
local callables (ADR-0382): `DEFINE FUNCTION/PROCEDURE` inside one query, rewritten into
`CALL {}` subqueries, gated behind `local-callables`. Useful for query-local helpers, not for
a library of geometry operations.

### 3.3 The tiers the maintainers have designed

`docs/design/extension-system-analysis.md` (2026-11-01) and its summary set out five tiers
after surveying DuckDB, SQLite, Postgres, Neo4j, ClickHouse and Redis, and the Rust loading
landscape (`abi_stable` unmaintained, `stabby` niche, crABI unmerged, raw Rust `dylib`
unsafe):

| Tier | Mechanism | Covers | Status |
| --- | --- | --- | --- |
| **T0** | in-tree Rust behind cargo features, compile-time trait registry | storage, engine, Cypher callables, surfaces | the `full`/`agent`/`minimal` bundles exist (ADR-0104); no trait registry for functions/procedures yet |
| **T0.5** | an external crate pulled by path/git, compiled in behind a feature | everything T0 covers, for trusted first/third-party code, zero ABI risk | proposed in the 2026-11-01 refinement; nothing built |
| **T1** | versioned C-ABI vtable (`dlopen`, append-only slots, min-version, signed footer, panic policy, allocator ownership), DuckDB `C_STRUCT` model | scalar/aggregate/table functions, UDTs and casts, replacement scans, config | phase 2 of the phased path; nothing built |
| **T2** | WASM component model (wasmtime), deny-by-default host functions, batch-oriented API with opaque handles | untrusted/agent UDFs, loaders, "geo predicates" are named explicitly as a T2 example | 2026-09-25 study recommended it as *the* mechanism; the shipped T3 took precedence; nothing built |
| **T3** | out-of-process child over stdio | command extensions, surface adapters, CLI verbs | **shipped** |

Two governance points from the same note constrain a spatial design:

- "Keep the **parser closed**. 'Extending Cypher' means procedures, functions and clauses
  gated behind `RELATE_PREVIEW`, never a per-install grammar." So a spatial extension gets
  `geo.*()` functions and `CALL geo.*` procedures, not `ST_` infix operators or new keywords,
  unless the engine itself adopts them behind a gate.
- "Storage/engine hooks: expect Rust-only, exact-version, feature-flagged (the DuckDB C++
  tier), not a stable ABI." So a spatial **index type** and a spatial **join operator** are
  in-tree engine work (T0/T0.5), never third-party plugins. This matches DuckDB exactly:
  its R-tree index and spatial-join rule live in the C++ extension that is version-locked to
  DuckDB, not behind the stable C API.

The manifest's reserved strata say the same from the CLI side: `callables` ("ride `CALL`";
ADR-0442 notes the MCP `tools/call` dispatcher "is already the shape a callable surface
needs"), `starter`, and `engine-plugin` ("the vtable ABI stays the P4b engine-plugin").

### 3.4 Consequence

Relate has, by deliberate choice, shipped the tier that is safest and least coupled first.
DuckDB spatial lives in the tiers Relate has not built. The feasibility question is therefore
not "can the mechanism be stretched" (it cannot: the five tools are the whole contract) but
"how much of T0/T0.5/T1/T2 must exist, in what order, for a spatial extension to be
DuckDB-class", which §7 answers.

---

## 4. How DuckDB spatial is built

DuckDB spatial (`duckdb/duckdb-spatial`, MIT, started April 2023 by Max Gabrielsson at DuckDB
Labs, "modeled after PostGIS") is the reference point for "full-featured spatial extension".
What matters for Relate is less its function list than **which extension-API hooks it
consumes**, because those are the hooks Relate lacks.

### 4.1 Where it plugs into DuckDB

The load sequence in `spatial_extension.cpp` is a checklist of extension points:

| Order | Registration | DuckDB mechanism | Relate equivalent today |
| --- | --- | --- | --- |
| 1 | `GeoTypes::Register` | custom logical types (`POINT_2D/3D/4D`, `LINESTRING_2D/3D`, `POLYGON_2D/3D`, `BOX_2D/2DF`, `WKB_BLOB`) as aliases over native STRUCT/LIST types; `GEOMETRY` itself **moved into DuckDB core in 1.5 (March 2026)** | `POINT` only; `GeometryValue` dormant |
| 2 | settings | `geometry_always_xy` | `RELATE_PREVIEW`, `OpenOptions` |
| 3 | casts | implicit casts typed → `GEOMETRY` (cost 1), `GEOMETRY` → typed, `WKB_BLOB → GEOMETRY`; `GEOMETRY ↔ VARCHAR` (WKT) is a core cast | none (Cypher has no cast syntax) |
| 4 | scalar functions | `FunctionBuilder` with overloads, bind data, `LocalState` (arena allocator, cached PROJ objects), **`filter_prune` statistics callbacks** mapping each predicate to a bbox mode (`INTERSECTS`, `ARG0_COVERS_ARG1`, `ARG1_COVERS_ARG0`, `EQUALS`) for zonemap pruning | closed three-table registry, no bind data, no statistics |
| 5 | aggregates | `ST_Extent_Agg`/`ST_Envelope_Agg` (native, parallel combine), `ST_Union_Agg`, `ST_MemUnion_Agg`, `ST_Intersection_Agg`, coverage aggregates, `ST_AsMVT`; **no `ST_Collect_Agg`** (use `ST_Collect(list(g))`) | aggregates are built-in only |
| 6 | table functions | `ST_Read` (GDAL, sequential), `ST_Read_Meta`, `ST_Drivers`, `ST_ReadOSM` (parallel over PBF blobs), `ST_ReadSHP`, `ST_GeneratePoints`; replacement scans for `.gpkg`, `.fgb`, `.shp`, `.osm.pbf` | `LOAD CSV`, `--fetch-params`, T3 importers |
| 7 | `SpatialJoinOptimizer` | an `OptimizerExtension` rewriting `ANY_JOIN`/`COMPARISON_JOIN` whose predicate is one of 14 bbox-implying predicates into `LogicalSpatialJoin`, flipping `ST_Within ↔ ST_Contains` when sides swap, extracting a constant `ST_DWithin` distance | no join operator beyond the hub join; no optimizer hooks |
| 8 | modules PROJ, GDAL, GEOS, OSM, Shapefile, MVT, WKB | statically linked C/C++ (vcpkg: GEOS 3.14, PROJ 9.7 with the whole `proj.db` compiled in as 51 MB of C and served via SQLite memvfs, GDAL ≥ 3.12 vector drivers only, all I/O via a custom VSI handler over DuckDB's FileSystem so httpfs/S3 just work) | none |
| 9 | `RTreeModule` | `RegisterIndexType` (a persistent, WAL-serialised, buffer-managed index keyed by `ST_Extent_Approx` → `BOX_2DF`), plus an optimizer rule turning `FILTER(ST_pred(col, const))` over a table scan into `RTREE_INDEX_SCAN` with the original filter kept as exact re-check | `POINT INDEX` grid with two hard-coded seek shapes |
| 10 | `RegisterSpatialOperatorExtension` | `OperatorExtension` for the physical `SPATIAL_JOIN` operator (HASH_JOIN-shaped: build a packed Hilbert-ordered flat R-tree over the smaller side, stream-probe the other, exact re-check) | none |

Plus, outside the extension: the core Parquet extension reads and writes GeoParquet
(`"geo"` metadata, WKB, PROJJSON CRS, `GEOPARQUET_VERSION NONE|V1|V2|BOTH`), the core `json`
extension reads/writes GeoJSON (2.0), Arrow export emits `geoarrow.wkb`, and `COPY … (FORMAT
GDAL)` writes any GDAL vector driver.

Three design facts stand out:

1. **DuckDB itself concluded that the geometry *type* belongs in the core engine, not in the
   extension.** 1.5 moved `GEOMETRY` into core: WKB storage, "shredding" of uniform row groups
   into struct/list/double segments (~3x smaller for points), per-row-group bbox/type
   statistics, and CRS as a *type parameter* (`GEOMETRY('OGC:CRS84')`) resolved against a
   system CRS catalog that the extension populates lazily from PROJ (7,000+ EPSG codes). The
   extension kept the functions, libraries, index and join. This is exactly the split §7
   recommends for Relate: value type and persistence in the engine, operations in a
   feature-gated family.
2. **The structural pieces (index type, optimizer rule, join operator) are C++-only and
   version-locked**, never behind DuckDB's stable C API. Relate's design notes reached the same
   conclusion independently ("storage/engine hooks: Rust-only, exact-version, feature-flagged").
3. **GEOS is being replaced piecewise by an in-house core (`sgl`, ~1,000-line header,
   Feb 2025 onward)** for construction, accessors, measures, `ST_Contains`/`ST_Within`
   point-in-polygon, `ST_Distance`/`ST_DWithin`, affine, linear referencing, I/O and Hilbert,
   because GEOS's many small allocations in the hot path were hard to account for. 48 scalars
   and 6 aggregates remain GEOS-backed (overlay, buffer, hulls, `MakeValid`, Voronoi,
   polygonize, coverage ops, the DE-9IM predicates other than intersects/contains/within).
   Relate's pure-Rust path (`geo` + `i_overlay`) is the analogous "native" choice without a
   GEOS fallback.

### 4.2 Catalogue and scale

Verified from the 2.0 generated reference: **136 scalar + 9 aggregate + 6 table + 7 macro =
158 functions** (about 162 on `main`). Families: construction (`ST_Point*`, `ST_MakeLine`,
`ST_MakePolygon`, `ST_MakeEnvelope`, `ST_GeomFromText/WKB/HEXWKB/HEXEWKB/GeoJSON`,
`ST_Collect`, `ST_Multi`, `ST_TileEnvelope`); output (`ST_AsText/WKB/HEXWKB/GeoJSON/SVG`,
`ST_AsMVTGeom`); accessors (`ST_X/Y/Z/M`, `ST_XMin…MMax`, `ST_StartPoint/EndPoint/PointN/
Points`, `ST_ExteriorRing`, `ST_InteriorRingN`, `ST_NumPoints/NumGeometries/
NumInteriorRings`, `ST_GeometryType`, `ST_Dimension`, `ST_HasZ/M`, `ST_ZMFlag`, `ST_IsEmpty/
Closed/Ring/Simple/Valid`, `ST_Dump`, `ST_CollectionExtract`, `ST_Extent`, `ST_Envelope`,
`ST_Boundary`, `ST_CRS/SetCRS`); DE-9IM predicates (`ST_Intersects, Disjoint, Contains,
ContainsProperly, Within, WithinProperly, Covers, CoveredBy, Touches, Crosses, Overlaps,
Equals, DWithin, DWithin_Spheroid, Intersects_Extent/&&`; **no `ST_Relate`**); measurement
(`ST_Area/Length/Perimeter/Distance`, `ST_Distance_Sphere` (haversine, points only),
`_Spheroid` variants via GeographicLib, `ST_Azimuth`, `ST_MaximumInscribedCircle`);
geoprocessing (`ST_Buffer` with cap/join styles, `ST_Intersection/Union/Difference/
SymDifference`, `ST_Simplify[PreserveTopology]`, `ST_ConvexHull/ConcaveHull`, `ST_Centroid`,
`ST_PointOnSurface`, `ST_VoronoiDiagram`, `ST_LineMerge`, `ST_Normalize`, `ST_ReducePrecision`,
`ST_MakeValid`, `ST_Node`, `ST_Polygonize`, `ST_BuildArea`, `ST_ShortestLine`, `ST_ClosestPoint`,
`ST_MinimumRotatedRectangle`, `ST_RemoveRepeatedPoints`, `ST_Reverse`, `ST_FlipCoordinates`,
`ST_Force2D/3DZ/3DM/4D`, `ST_Expand`, coverage functions; **no Delaunay**); linear
referencing (`ST_LineInterpolatePoint[s]`, `ST_LineSubstring`, `ST_LineLocatePoint`,
`ST_InterpolatePoint`, `ST_LocateAlong/Between`); tiling (`ST_Hilbert`, `ST_QuadKey`,
`ST_TileEnvelope`; H3 is a separate community extension with 76 functions; no geohash);
affine macros; `ST_Transform` (8 overloads, any PROJ string, `always_xy`, no network grids).

Scale: roughly 40k lines of hand-written C++ (plus the 51 MB embedded `proj.db`), ~130 SQL
test files, one principal author over three and a half years. Binary: 26–36 MB gzipped per
platform for 2.0; the `wasm_eh` build is 28 MB of `.wasm` (vs Relate's whole engine at ~7 MB
raw) and drops curl and GDAL's network feature.

### 4.3 Performance architecture

Vectorised BLOB execution with per-thread arenas; typed `_2D` columns read directly from
child vectors with no serialisation; bounding-box pre-filtering at three levels (row-group
zonemaps via `filter_prune` and core statistics since 1.5; GDAL spatial-filter push-down from
`ST_Read`; R-tree / spatial-join candidate generation followed by exact re-evaluation). The
R-tree is persistent and buffer-managed, serves only the predicate list with a constant
argument on a table scan, has no kNN, bulk-loads single-threaded in an STR-like pack, and
cannot be unloaded while live. The spatial join (1.3) builds a packed flat R-tree (fanout 32,
Hilbert order) over the materialised build side, probes in parallel, supports INNER/LEFT/
RIGHT/FULL, does not spill yet; the published benchmark is 58M NYC taxi rides × zones going
from 1,800 s (nested loop) to 108 s (piecewise merge, 1.2) to 29 s (`ST_Intersects`) / 4 s
(`ST_DWithin`) with the operator.

### 4.4 CRS

Pre-1.5 the `GEOMETRY` type carried no SRID at all. Since 1.5 CRS is an optional type
parameter with catalog lookup, mismatched-CRS inputs to binary functions are errors,
`ST_SetCRS` relabels, `ST_Transform(g, target)` reads the source from the type. The axis-order
story is a cautionary tale: `_Sphere/_Spheroid` functions and `ST_Transform` historically
treated x as latitude for EPSG:4326; `geometry_always_xy` was introduced as opt-in in 1.5,
became required in 2.0 and will default to true in 2.1. Relate should fix lon/lat (x = lon)
from day one, which its `point()` already does.

### 4.5 Timeline

| When | Milestone |
| --- | --- |
| Apr 2023 | v0.0.1 against DuckDB 0.7.1, 42 functions, "PostGEESE?" launch post; breadth by wrapping GDAL/GEOS/PROJ |
| 2023–mid 2024 | Z/M, `ST_Hilbert`, `ST_ReadOSM`, GeoParquet groundwork; 1.0 (Jun 2024) "100+ ST_ functions, 10 platforms" |
| Sep 2024 (1.1) | GeoParquet read/write in core Parquet; first R-tree index |
| Feb 2025 (1.2) | cached bboxes in the blob; piecewise-merge-join stop-gap; repo restructure introduces `sgl` |
| May 2025 (1.3) | dedicated `SPATIAL_JOIN` operator; native distance/DWithin |
| Sep 2025 (1.4 LTS) | MVT functions, linear referencing, `ST_ReadSHP` |
| Mar 2026 (1.5) | `GEOMETRY` moves into core: WKB storage, shredding, statistics, CRS type parameter |
| Oct 2026 (2.0 LTS) | GeoJSON read/write in core `json`; `always_xy` enforced |

The lesson in the timeline: three years from "wrap libraries behind functions" to "type in
the core, operators in the engine, libraries being replaced". Relate can start from the end
state because it owns its engine.

---

## 5. Gap analysis

Each DuckDB spatial capability, the extension hook it needs, and whether Relate's shipped T3
mechanism or its engine offers that hook. "Engine" means it already exists in Relate's core
(outside any extension); "T3" means a command extension can deliver it (batch-time only).

| DuckDB spatial capability | Hook it consumes | Relate today | Horizon / what is needed |
| --- | --- | --- | --- |
| `GEOMETRY` type, WKB storage, statistics | custom type + storage | **No.** `POINT` only; `GeometryValue` dormant, rejected by storage | H2: §7.1 |
| Typed `POINT_2D`, `BOX_2D`, `LINESTRING_2D` … | type aliases, casts | `POINT` is the native equivalent; no boxes/lines | H2 (as `GEOMETRY` subtypes, no separate types) |
| Implicit casts, `::GEOMETRY` | cast registry | **No** (no Cypher casts) | H2 via `geo.from*`/`geo.as*` functions and POINT promotion |
| ~136 scalar `ST_*` | scalar function registry w/ overloads, bind data | **No**: closed three-table registry; 3 spatial functions | H2: §7.2 (T0/T0.5 family) |
| `filter_prune` bbox statistics | function statistics callback | **No** | H2: seek rules on the index (§7.4); zonemaps have no Relate analogue (no columnar storage scan; whole graph in RAM) |
| 9 aggregates | aggregate registry | **No** | H2: §7.3 |
| `ST_Read` via GDAL (40+ formats) | table function, custom VFS, replacement scan | **T3** (`relate run geo-import`) writes nodes; Python variant gets GDAL via `pyogrio` | H1 now; H2 `CALL geo.read` for pure-Rust formats (§7.5) |
| `ST_ReadOSM`, `ST_ReadSHP` | table function | **T3** importers | H1 (`osm-to-graph`), H2 |
| `ST_GeneratePoints` | table function | `UNWIND range(...)` + `point()` + `rand()` works today | n/a |
| GeoParquet read/write | core Parquet `geo` metadata | **Partial engine**: Arrow surface emits/reads WKB + `geoarrow.wkb`; no file-level `geo` metadata; checkpoint shards are tagged JSON | H1 via T3 export; H2 Arrow/`geoparquet` mode |
| GeoJSON read/write | core `json` | `--fetch-params` + `UNWIND` reads; no writer | H1 T3 export; H2 `geojson` output mode |
| `COPY … (FORMAT GDAL)` | copy function | **T3** export | H1 |
| R-tree index type | `RegisterIndexType` + optimizer rule | **Engine, partial**: `POINT INDEX` is a 1° grid with two seek shapes, nodes only | H2: §7.4 |
| Spatial join operator | `OptimizerExtension` + `OperatorExtension` | **No** (cartesian + residual) | H3: §7.8; H1 `geo-enrich` materialises the join once as relationships |
| `ST_Transform` / CRS catalog | PROJ, CRS type parameter | **No** (four SRIDs) | H2: §7.6 pure-Rust subset |
| Spheroid measures | GeographicLib | haversine on `point.distance` only | H2 via `geographiclib-rs` |
| MVT / tiles | functions | **No** | H1 export (PMTiles); H3 functions |
| H3 (community ext.) | separate extension | **No** | H2 via `h3o`; H1 `geo-enrich --h3` |
| httpfs/S3 remote files | DuckDB FileSystem | `--fetch-params` URL (64 MiB) and `LOAD CSV` URLs; T3 children can use any HTTP client | H1; H2 shares the fetch path |
| Extension distribution (`INSTALL spatial`) | signed core/community repos | **Engine**: `relate extension install` with signed first-party channel, GitHub pins, `--url`, `--from` | H1 reuses as is |
| WASM build of the extension | DuckDB-Wasm extension loading | **No T3 in WASM** (no processes) | H2's pure-Rust family compiles into the WASM engine |
| Embedded use from Python/Node/Swift | in-process extension | **T3 is CLI-only** | H2 (in-process family) |

Rough tally: of 24 capability rows, Relate's shipped extension mechanism covers 7 at batch
time (all the import/export rows and distribution), the engine already covers 3 partially
(points, grid index, Arrow WKB), and 14 have no path at all without engine additions. The 14
are precisely the query-time rows: type, functions, aggregates, casts, index, join, CRS.

---

## 6. Verdict: what a spatial extension can be today

**As a T3 command extension, today, with zero engine changes**, a "Relate spatial" package can:

- import GeoJSON, CSV+WKT, GeoPackage, Shapefile, FlatGeobuf, GeoParquet, OSM PBF, GTFS,
  Overture and GPX into nodes and relationships, storing a `POINT` (centroid or vertex) that
  the native `point.*` functions and `POINT INDEX` can use, plus the full geometry as a WKT
  string (or GeoJSON) property for the host language;
- compute any geoprocessing result out of process (Rust `geo`, or Python Shapely/GeoPandas/
  PyProj for GEOS/PROJ-grade results) and write it back as properties (areas, lengths,
  buffers as WKT, reprojected coordinates, H3 cells);
- **materialise spatial relationships as graph relationships** (`TOUCHES`, `WITHIN`,
  `INTERSECTS`, `NEAR {m}`, `IN_CELL`, routable `SEGMENT`s with lengths), which is the
  graph-native move and the one DuckDB has no equivalent for;
- export subgraphs and paths as GeoJSON, GeoParquet, FlatGeobuf or PMTiles;
- ship through the existing signed channel, GitHub-pinned releases or `--url`/`--from`.

It cannot evaluate a single spatial predicate, measure, transform or construction at query
time, cannot build or use a spatial index beyond the point grid, cannot join two geometry
sets at query time, is unavailable in the browser build and from the Python/Node/Swift
embeddings, and must store geometries as strings. So it is not "on par with DuckDB spatial";
it is a different and complementary thing: a **spatial graph builder** rather than a spatial
query engine.

**For parity with DuckDB spatial**, Relate needs the engine additions in §7, most of which the
project has already designed in principle (T0/T0.5 family, function registry opening, the
reserved `callables`/`engine-plugin` strata) and one of which (the geometry type) it already
started in the value model. DuckDB's own 1.5 decision to move `GEOMETRY` into its core, keeping
only functions, libraries, index and join in the extension, is the strongest external evidence
that this split is right: the value type is engine work, the operations are a plugin. With the
`GEOMETRY` keystone, the function-family registry, a real R-tree with predicate seeks and the
`geo.read*` row sources, Relate reaches roughly the DuckDB 1.1–1.2 feature level, in pure
Rust, in a ~10 MB WASM-capable engine. The spatial join operator and routing procedures (H3)
take it to DuckDB 1.3+ and then past it, because the graph side (path geometry, network
distance, hybrid `SEARCH`, materialised topology) is territory DuckDB cannot enter.

---

## 7. What Relate needs

This section lists the additions to Relate's value model, engine, extension API and surfaces
that would let a spatial extension reach DuckDB-spatial scope. They are ordered by
dependency: each later item assumes the earlier ones. Each is sized against the repo's own
conventions (ADR first, docs in `docs/api/<surface>/`, examples as tests, skill bundle
updates, every CI bundle lane green).

### 7.1 A first-class `GEOMETRY` value, end to end (the keystone)

Without a geometry value nothing else is possible except string round-tripping. The work:

| Layer | Change | Notes |
| --- | --- | --- |
| `relate-core::Value` | add `Geometry(Arc<GeometryValue>)` (shared payload like `String`/`List`, ADR-0170, so cloning rows is cheap) | Generalise `GeometryValue` to carry Z/M, an arbitrary `srid: i32` (geometry needs EPSG codes beyond Neo4j's four), and a precomputed bounding box. Consider WKB-backed storage (`Arc<[u8]>` + cached bbox) as DuckDB does, so predicates can short-circuit on bbox without decoding. |
| `relate-model::CypherValue` | already has `Geometry`; align the enum and make `Point` a geometry subtype semantically while keeping the Neo4j `POINT` type distinct for compatibility | Neo4j drivers understand `POINT`; they do not understand a geometry. Keep `POINT` exactly as is. |
| Type system | `valueType()` returns `GEOMETRY`; comparison semantics (equality by SRID + coordinates; ordering: incomparable, like cross-CRS points); `toString()` renders WKT; `CypherValue::type_name` | Cypher 25 has no `GEOMETRY` type keyword. Choose a spelling now; `GEOMETRY` is the obvious one and what GQL would likely adopt. |
| Storage | lift `reject_geometry`; persist as the existing tagged JSON (`{"__type":"geometry", "wkb": "<base64>", "srid": …}` or the coordinate form already in `serde_value.rs`); WAL redo payloads (`redo/`), Parquet shards, `graph.json`, the Markdown vault codec | The JSON snapshot writer is fallible (ADR-0087): non-finite coordinates must fail the checkpoint, not emit `null`. Add a `format_version` bump only if the shard schema changes; a new `__type` tag inside the existing tagged-JSON property column does not require one. |
| Bolt | no PackStream struct exists for geometry; choose: (a) a `Map {type, srid, wkt}`; (b) WKT `String`; (c) a GeoJSON-shaped `Map` | Neo4j drivers must still decode results, so (a) or (c). Recommend a map `{"$type": "geometry", "srid": 4326, "wkb": <bytes>}` plus a documented string fallback. Record in an ADR as the ADR-0326 sibling. |
| C ABI v2 | add a `RELATE_VALUE_GEOMETRY` kind to the value walker with accessors for `srid`, WKB bytes, WKT string; params builder accepts WKB/WKT | ADR-0502 is additive-only after first public release; a new kind is additive. Java/Go/Swift/JS clients then map it (Java → JTS optional, Go → `orb`, Swift → `MapKit` shapes, JS → GeoJSON object). |
| Python | `shapely` interop via `__geo_interface__` and WKB bytes (`shapely.from_wkb`); keep the dict form | Python is where GIS users live; `db.execute(...)` returning Shapely geometries directly is the single biggest adoption lever. |
| Arrow / Parquet | already WKB + `geoarrow.wkb`; add `geoarrow.point`/native encodings optionally; add GeoParquet file metadata (`geo` key, `version: "1.1.0"`, per-column `encoding`, `crs` as PROJJSON, `bbox`, `covering`) to the Parquet snapshot shards **and** to any export | Parquet snapshot shards are a storage format, not an interchange format, but writing GeoParquet-compliant shards costs little and makes a Relate checkpoint readable by DuckDB/GeoPandas for free. |
| Formatter / CLI | table and JSON modes render WKT (truncated past N vertices in table mode), `--mode cypher` renders a constructor call, JSON renders GeoJSON | Pin with `json_pin.rs`-style tests. |
| WASM | `wasm32` has none of the above as a special case; the JSON envelope carries it | Keep `GeometryValue` free of platform-specific code. |
| Skill bundle, docs | `references/spatial.md`, `docs/guides/geospatial-queries.md`, `docs/reference/functions.md`, `docs/api/*/spec.md` for each surface | AGENTS.md §2 makes this mandatory in the same change. |

Decisions an ADR must take: 2D vs XYZ/XYZM support (DuckDB supports all four); `srid`
domain (any `i32`, with 0 = unknown, and the four Neo4j codes mapped); whether `POINT`
auto-promotes to `GEOMETRY` in `geo.*` functions (yes: every `geo.*` function should accept a
`POINT`, since that is what users already store); and whether a geometry can be an index key
beyond bounding boxes (no).

### 7.2 Opening the function registry: a T0/T0.5 function family

Today a function is three hand-maintained tables: `KNOWN_FUNCTIONS` (front), the dispatch
`row(...)` list (executor), and `FunctionMeta` entries (`SHOW FUNCTIONS`). A 120-function
family cannot be bolted on by hand without turning those tables into the maintenance tax the
design notes warn about. The addition:

- A `FunctionFamily` trait (or a `inventory`/`linkme`-free static slice registry; the repo
  avoids proc-macro-heavy deps) that bundles `name`, `category`, `signature metadata`,
  `arity`, `is_aggregate`, `eval: fn(&[Value]) -> Result<Value>`, an optional **batch**
  entry point (`fn(&[&[Value]]) -> Vec<Result<Value>>`) for the columnar `Chunk` interiors
  (ADR-0468), and an optional **seek rule** hook (below).
- `relate-front`'s `is_known_function` consults the registered families, not only the static
  list; `SHOW FUNCTIONS` renders them under a `Spatial` category that already exists.
- The family is a crate `relate/relate-spatial` (or `extensions/relate-spatial` with an
  amended R7, since it *does* link engine leaf crates) compiled behind a cargo feature
  `spatial` in `full`/`agent` and *also* in the WASM build if its dependencies are pure Rust.
  This is the "T0.5 vendored plugin" of the design note: no ABI, rebuild to update.
- The TCK gate: the function family must leave every TCK scenario byte-identical with the
  feature on and off. Since the names are additive and dotted (`geo.*`), that holds by
  construction.

Naming: Relate's dialect is Neo4j-shaped, so dotted namespaces (`point.distance`,
`vector.similarity.cosine`, `db.ontology.*`) are the house style. Recommend `geo.*` for
scalar functions and predicates (`geo.area`, `geo.intersects`), `geo.agg.*` for aggregates
(`geo.agg.union`, `geo.agg.extent`, `geo.agg.collect`), `CALL geo.*` for row sources and
bulk procedures, and `st.*` as **aliases** of the OGC names (`st.intersects` ≡
`geo.intersects`) so PostGIS/DuckDB users can port queries. Aliases are cheap in a registry
and expensive to add later once documentation has settled.

### 7.3 Aggregate functions

The registry already classifies `Aggregating` rows; aggregates run through
`exec`'s grouping machinery with `group_key.rs`. A spatial aggregate needs an accumulator
trait (`init`, `step(&Value)`, `merge`, `finish`) exposed to function families: `geo.agg.extent`
(bbox), `geo.agg.collect` (Multi*/GeometryCollection), `geo.agg.union` (cascaded union),
`geo.agg.centroid`, `geo.agg.convexHull`, `geo.agg.makeLine` (ordered, for trajectories, the
graph-native one in §9.7). DuckDB ships nine aggregates (`ST_Extent_Agg`, `ST_Union_Agg`, `ST_MemUnion_Agg`,
`ST_Intersection_Agg`, three coverage aggregates, `ST_AsMVT`) and notably no `ST_Collect_Agg`
(it uses `ST_Collect(list(g))`); the six above are parity plus the ordered `makeLine`.

### 7.4 A real spatial index and predicate push-down

- Replace the 1° grid in `graph/declared/point.rs` with an R-tree (`rstar` crate: pure Rust,
  bulk load, nearest-neighbour iteration, WASM-clean) keyed by bbox, holding `NodeId`s (and
  relationship ids: Relate's `POINT INDEX` is node-only today; relationships with geometry,
  e.g. road segments, need a relationship index too).
- Let `CREATE POINT INDEX` accept geometry properties (index the bbox) or add
  `CREATE SPATIAL INDEX` (new DDL = preview-gated, ADR-0371). Recommend extending `POINT INDEX`
  semantics silently and adding `SPATIAL INDEX` as the documented name behind the gate until
  graduation.
- Extend `seek.rs`'s recognised shapes from two to the DE-9IM predicate family:
  `geo.intersects(n.g, $q)`, `geo.within`, `geo.contains`, `geo.covers`, `geo.dwithin(n.g, $q,
  r)`, `geo.distance(n.g, $q) < r`, plus the existing point shapes. Each becomes an index
  seek by bbox followed by the exact residual. This is the same pattern DuckDB uses (the
  R-tree index scan optimizer rule rewrites a filter on an `ST_*` predicate with a constant
  argument into an index scan plus residual filter).
- kNN: `ORDER BY geo.distance(n.g, $q) LIMIT k` should become an R-tree nearest-neighbour
  walk (the `rstar::RTree::nearest_neighbor_iter` shape), the equivalent of DuckDB's
  "R-tree kNN" which it does **not** have (DuckDB's R-tree only serves predicate scans). Relate
  can leapfrog here, and the eager-page `LIMIT` rider (ADR-0524) is the precedent for a
  consumer riding a kernel exactly.
- Persistence: the index is rebuilt at open from the catalog pair, as today
  (`rebuild_indexes`). A bulk STR-packed build at open is what makes reopen fast.

### 7.5 Row-source procedures (table functions) and a sandboxed file capability

DuckDB's `ST_Read`, `ST_ReadOSM`, `ST_Read_Meta`, `ST_GeneratePoints` are table functions.
Relate's equivalent is a procedure that **produces rows into the pipeline**:
`CALL geo.read('parcels.gpkg', {layer: 'parcels'}) YIELD geometry, properties`,
`CALL geo.readOsm('city.osm.pbf') YIELD kind, id, tags, geometry, refs`, `CALL geo.generatePoints(bbox, n, seed)`.
The engine already executes built-in procedures with `RowProducer`s; what is missing is (a) a
row producer that streams rather than materialises a `Vec`, with cancellation, and (b) a
file capability. Reuse `CsvPolicy` (ADR-0081/0108) verbatim: deny-by-default, root-confined
by `--load-csv-dir` (rename or alias to `--load-dir`), byte-capped, identity-verified. For URLs
reuse the `fetch-params` feature's `ureq` path with its 64 MiB / 60 s caps. In WASM, the same
procedures accept bytes passed as a parameter (`CALL geo.readBytes($bytes, 'geojson')`),
which the `Bytes` value (ADR-0327) already permits as a statement-scoped parameter.

Writing (`COPY … TO 'x.parquet' (FORMAT GDAL)` in DuckDB) maps to `CALL geo.write(path,
format, {query/rows})` or, better, to the CLI: `relate --mode geojson` and `--mode
geoparquet` output modes for the formatter (the formatter already has `csv/json/jsonl/
markdown/cypher`; a GeoJSON FeatureCollection mode that treats one geometry column as the
feature geometry and the rest as properties is a small, high-value addition, and GeoParquet
rides the Arrow surface).

### 7.6 CRS handling

Relate's `POINT` is hard-wired to four SRIDs with Neo4j's haversine. Geometry needs:

- An SRID on every geometry, 0 allowed; `geo.setSrid`, `geo.srid`.
- `geo.transform(g, 'EPSG:4326', 'EPSG:3857')` through a **pure-Rust** PROJ: `proj4rs`
  (proj4-string subset, no grid shifts) or `geodesy` (Rust-native pipeline, supports many
  operations, no EPSG database by itself). Ship an embedded EPSG → proj4 string table for
  the common few hundred codes (the `crs-definitions` crate provides exactly this). GDAL/PROJ
  C bindings stay out, which is the price of WASM and single-binary; document that datum grid
  shifts (NADCON, NTv2) are not supported.
- Geodesic measurement: `geo.distance` on 4326 should use `geographiclib-rs` (Karney) by
  default for geometry while `point.distance` keeps Neo4j's haversine for compatibility;
  `geo.area`/`geo.length` on geographic geometries via `geo`'s `GeodesicArea`/`GeodesicLength`
  (which wrap `geographiclib-rs`). DuckDB exposes this as `ST_Area_Spheroid`,
  `ST_Length_Spheroid`, `ST_Distance_Spheroid`, `ST_Distance_Sphere`; Relate should pick
  geodesic-by-default for 4326 and offer `geo.distanceSphere` as the fast approximation.

### 7.7 Casts, literals and parameters

DuckDB leans on implicit casts (`'POINT(1 2)'::GEOMETRY`, `GEOMETRY::WKB_BLOB`). Cypher has
no cast syntax, so this is all functions: `geo.fromWkt`, `geo.fromWkb`, `geo.fromGeoJson`,
`geo.fromHexWkb`, `geo.fromH3`/`geo.fromGeohash`, `geo.asWkt`, `geo.asWkb`, `geo.asGeoJson`,
`geo.asEwkt`, plus the planner-visible rule that a `POINT` is accepted wherever a `GEOMETRY`
is. Parameters: a GeoJSON geometry object or a WKB `Bytes` parameter must bind as `GEOMETRY`
over every surface; the simplest universal rule is "a map with `type` ∈ GeoJSON geometry
types and `coordinates` binds as geometry when passed to a `geo.*` function", with explicit
construction otherwise.

### 7.8 A spatial join operator (H3)

`MATCH (a:Parcel), (b:FloodZone) WHERE geo.intersects(a.geom, b.geom)` is a cartesian product
with a residual filter in Relate today (the planner "orders disconnected comma patterns by
seed score"; there is no join operator beyond the LABS-348 hub join). DuckDB added a
dedicated spatial-join operator in 1.3 that builds a packed flat R-tree on the smaller side
and probes with the larger, replacing the 1.2 piecewise-merge stop-gap (its benchmark: 58M
taxi rides × zones from 1,800 s nested loop to 29 s). Relate's
equivalent is a new rung in the match ladder (`exec/match_clause.rs`) or a fold: when two
patterns are joined only by a bbox-reducible `geo.*` predicate, build an `rstar` tree on the
smaller side's geometries and probe. The kernel-composition design note (2026-11-07) is
about exactly this kind of specialised operator with answer-identity proofs, so the discipline
for adding one exists (contract, fail-through to the walker as oracle, shape→rung table,
differential tests).

### 7.9 `SEARCH` integration (H3)

Add a `SPATIAL` source to the `SEARCH` clause so a spatial index participates in `COMBINE`
rank fusion beside vector and full-text sources, with `SCORE AS` = inverse distance. This is
the one place Relate can offer something DuckDB structurally cannot: hybrid retrieval over a
graph (§9.10). It is syntax-extending, so it gates.

### 7.10 The callables and engine-plugin strata (H3, for third parties)

For first-party spatial, T0.5 is sufficient and preferable. For third-party spatial plugins
(a proprietary routing engine, a custom projection), the reserved strata are the path:
`callables` as T2 WASM modules with a batch-of-values host API (the design note's own
numbers: ~24 µs per component call amortised to ~24 ns/row over a 1000-row batch), and
`engine-plugin` as the T1 C vtable, DuckDB-style. The spatial family is the ideal first
consumer to shape that host API because it is "transform-only" (values in, values out),
exactly the class the note says collapses into T2.

### 7.11 ADRs this implies (in order)

1. `GEOMETRY` value and type: representation, SRIDs, dimensions, equality, `toString`.
2. Geometry persistence: tagged JSON tag, WAL redo, codec behaviour, fallible writer rules.
3. Geometry on the wires: Bolt shape, C ABI kind, wire JSON, Arrow/GeoParquet metadata.
4. Function-family registry: trait, build-time registration, `SHOW FUNCTIONS`, TCK invariance,
   the `spatial` cargo feature and bundle placement (`full`, `agent`, WASM; not `minimal`).
5. Spatial index: R-tree replaces the grid; node and relationship keys; DDL spelling; seek
   rules for the predicate family; kNN rider.
6. Row-source procedures and the shared file/URL capability (CsvPolicy generalised).
7. Output modes `geojson`/`geoparquet`.
8. CRS: SRID domain, `geo.transform` backend, geodesic defaults.
9. Spatial join rung (H3), `SEARCH` spatial source (H3), T2 callables host API (H3).

---

## 8. Proposed architecture for `relate-spatial`

### 8.1 Crates

```
relate/
  relate-geo                 pure-Rust geometry kernel shared by engine and extensions:
                             GeometryValue model, WKT/WKB/GeoJSON codecs, bbox, DE-9IM
                             predicates, measurement, overlay, CRS table, H3/geohash
                             (no engine types; depends on geo, geo-traits, wkt, wkb,
                             geojson, i_overlay, rstar, geographiclib-rs, proj4rs, h3o)
  relate-spatial             the T0.5 function/aggregate/procedure family + index + seek
                             rules, behind the `spatial` cargo feature of `relate`
extensions/
  relate-geo-import          T3: geo-import (GeoJSON, GPKG, Shapefile, FlatGeobuf,
                             GeoParquet, CSV+WKT) → nodes with geometry (H2) or WKT (H1)
  relate-osm-to-graph        T3: OSM PBF → nodes/ways/relations, routable road graph
  relate-overture-to-graph   T3: Overture segments/connectors/places/divisions
  relate-gtfs-to-graph       T3: GTFS → stops, trips, timetable edges
  relate-geo-enrich          T3: materialise spatial relationships as graph relationships
  relate-geo-export          T3: subgraph/path → GeoJSON, GeoParquet, PMTiles (via tippecanoe
                             out of process, optional)
```

`relate-geo` is the key split: it lets the H1 command extensions and the H2 engine family
share one geometry implementation, and keeps the engine crate free of I/O crates (GPKG via
SQLite, Shapefile, OSM PBF) that would bloat WASM.

### 8.2 The function catalogue (target ≈ 130 functions, DuckDB parity plus graph extras)

| Family | Functions |
| --- | --- |
| Constructors / I/O | `geo.point(x,y[,z][,srid])`, `geo.makeLine(list)`, `geo.makePolygon(shell[,holes])`, `geo.makeEnvelope`, `geo.collect(list)`, `geo.fromWkt/fromWkb/fromHexWkb/fromGeoJson/fromEwkt/fromGeohash/fromH3/fromQuadKey`, `geo.asWkt/asWkb/asHexWkb/asGeoJson/asEwkt/asSvg` |
| Accessors | `geo.type`, `geo.srid`, `geo.setSrid`, `geo.x/y/z/m`, `geo.xMin/xMax/yMin/yMax`, `geo.envelope`, `geo.bbox`, `geo.numPoints`, `geo.numGeometries`, `geo.geometryN`, `geo.pointN`, `geo.startPoint/endPoint`, `geo.exteriorRing`, `geo.interiorRingN`, `geo.numInteriorRings`, `geo.dimension`, `geo.hasZ/hasM`, `geo.isEmpty/isValid/isSimple/isRing/isClosed`, `geo.dump`, `geo.dumpPoints`, `geo.coordinates` |
| Predicates (DE-9IM) | `geo.intersects, disjoint, contains, containsProperly, within, covers, coveredBy, touches, crosses, overlaps, equals, dwithin, intersectsExtent, relate(a,b[,pattern])` |
| Measurement | `geo.area, length, perimeter, distance, distanceSphere, hausdorffDistance, frechetDistance, azimuth, angle` (geodesic on 4326, planar otherwise; `*Planar` variants) |
| Geoprocessing | `geo.buffer(g, d, {segments, cap, join, side})`, `geo.intersection, union, difference, symDifference, simplify, simplifyPreserveTopology, convexHull, concaveHull, centroid, pointOnSurface, boundary, makeValid, normalize, reducePrecision, reverse, flipCoordinates, force2D/3D, lineMerge, node, polygonize, shortestLine, voronoi, delaunay, minimumRotatedRectangle, maximumInscribedCircle, snap, affine, translate, rotate, scale, transform(g, from, to)` |
| Linear referencing | `geo.lineInterpolatePoint, lineInterpolatePoints, lineSubstring, lineLocatePoint, lineMerge, addMeasure, locateAlong` |
| Grids / hashing | `geo.geohash, h3Cell, h3Boundary, h3Ring, h3Parent/Children, s2Cell, quadKey, hilbert, cellsCovering(g, res)` |
| Aggregates | `geo.agg.extent, collect, union, centroid, convexHull, makeLine(ordered), clusterDbscan (returns cluster id), clusterKMeans` |
| Graph-native (§9) | `geo.pathGeometry(path)`, `geo.pathLength(path)`, `geo.networkDistance(a,b)`, `geo.bearingAlong(path)`, `geo.mapMatch(...)` (procedure), `geo.isochrone(...)` (procedure), `geo.nearestNode(point, label)` (procedure) |
| Procedures | `CALL geo.read, readOsm, readGtfs, readMeta, drivers, generatePoints, write, buildIndex, enrich(pairs/predicate → relationships), transformAll` |

### 8.3 Evaluation shape

Scalar `geo.*` functions take `&[Value]` like today's `bi_point`, but the family should also
implement the batch entry so the columnar clause interiors can call it per `Chunk` and so the
same signature can later be served by a T2 WASM guest (values in, values out, no host state).
Geometries decode lazily: a `GeometryValue` holds WKB bytes plus a bbox, and predicates test
bbox first and decode to `geo::Geometry<f64>` only when needed. DuckDB's in-house `sgl` geometry core (2025) made the same move, with cached bounding
boxes in the blob since 1.2 and per-row-group bbox statistics in core since 1.5.

### 8.4 Index shape

`SpatialIndex { tree: rstar::RTree<Entry{bbox, id}>, dirty, pairs by (label, key) }`
implementing the existing `DrainState` trait so the graph wiring in `graph/declared/mod.rs`
stays the same; `SpatialSeek` grows `Intersects{bbox}`, `Within{bbox}`, `DWithin{origin, r}`,
`Nearest{origin, k}`. Relationship keys require a `RelId` variant. Index rebuild at open uses
`RTree::bulk_load` (STR packing, O(n log n)).

---

## 9. Graph-native spatial functionality

This is the part of the design where Relate should not copy DuckDB, because the value of a
spatial *graph* database is in what happens between geometries, not inside them. The pattern
throughout is: **the geometry library computes a relationship once; the graph stores it as a
relationship; Cypher traverses it forever.** A relational spatial engine recomputes
`ST_Intersects` on every query; a graph can materialise `[:INTERSECTS]` and then ask
questions three hops away from it. (A caution from recent GeoAI work: a 2026 FOSS4G/ISPRS
study found that for simple POI question answering, structured spatial retrieval beat a
GraphRAG that had stored distances as edges, because "distances are cheaper to compute than to
store". The design below therefore materialises *topological and network* relationships,
which are expensive and stable, and computes *metric* relationships on demand through the
index.)

### 9.1 Spatial relationships as graph relationships ("topology graphs")

`CALL geo.enrich({from: 'Parcel', to: 'FloodZone', predicate: 'intersects', type: 'IN_FLOOD_ZONE',
props: ['overlapArea', 'overlapFraction']})` builds a spatial join once and writes the
result as typed relationships with measured properties. Then:

```cypher
MATCH (p:Parcel)-[z:IN_FLOOD_ZONE]->(f:FloodZone)<-[:IN_FLOOD_ZONE]-(neighbour)
WHERE z.overlapFraction > 0.5 AND (p)-[:TOUCHES]-(neighbour)
RETURN p, count(neighbour)
```

Canonical relationship vocabularies worth shipping as defaults: `TOUCHES` (shared border;
the GerryChain dual graph of districting units is exactly this), `WITHIN`/`CONTAINS`
(administrative containment: country → state → county → city, the Nominatim admin-level
hierarchy), `INTERSECTS`, `OVERLAPS`, `NEAR {distanceM}` (bounded kNN or radius),
`CROSSES` (road crosses river → bridge candidates), `COVERS`. This is also the obvious
first implementation of H1 because it needs no engine change: the enricher reads two label
sets through `read_cypher`, builds an `rstar` tree, evaluates predicates with `geo`, and
writes relationships in `UNWIND $rows` batches.

### 9.2 Spatial neighbourhood graphs

Graph construction from point sets: k-nearest-neighbour graphs, radius graphs, Delaunay
triangulations and their subgraphs (Gabriel graph, relative neighbourhood graph, Urquhart),
Voronoi adjacency (`spade` provides Delaunay/Voronoi in pure Rust). These are the inputs to
spatial clustering (DBSCAN as connected components over a radius graph is a one-liner once
`NEAR` edges exist), spatial autocorrelation (Moran's I needs a weights matrix, which is an
adjacency graph), and GNN pipelines. `CALL geo.knnGraph('Station', 'location', 5, 'NEAR')`
and `CALL geo.delaunayGraph(...)` as procedures.

### 9.3 Routable networks from OSM, Overture and GTFS

The importers (H1) are where a graph database earns its place:

- **OSM PBF** (`osmpbf`): ways → `(:Node)` intersections and `[:SEGMENT {lengthM, highway,
  maxspeed, oneway, geometry}]` edges, with OSMnx-style simplification (collapse degree-2
  nodes, keep edge geometry as a LineString), turn-restriction relations as `[:NO_LEFT_TURN]`
  style edges between segment pairs or as a "via" node pattern, and tag hierarchies as nodes.
- **Overture transportation** is already a graph: connectors are nodes, segments are edges
  with linearly-referenced `connectors[{connector_id, at}]`, speed/access/flags scoped by
  linear reference, GERS stable ids. Overture ships as GeoParquet, so this importer reads
  Parquet through the Arrow surface's WKB decoder.
- **GTFS**: stops, routes, trips, stop_times → a time-expanded or time-dependent transit graph
  (`[:NEXT_STOP {departs, arrives}]`), plus `[:TRANSFER]` edges from stop proximity (a radius
  graph, §9.2), plus `[:WALK]` edges to the OSM pedestrian network. Multimodal routing is then
  a single Cypher traversal across three imported layers.
- **Hydrology (NHDPlus)**, **utility networks** (ESRI Utility Network's connected / upstream /
  downstream / isolation traces) and **fibre/power** networks are the same shape: flow
  direction on edges, source and sink nodes, tracing as a directed variable-length match.

### 9.4 Routing: what the engine has and what it needs

Relate's `shortestPath`/`SHORTEST k` is BFS over hop count. A road network needs
**weighted** shortest paths. Options, in order of ambition:

1. **Cost-weighted shortest path** as an engine feature: `MATCH p = SHORTEST 1 (a)-[:SEGMENT*]-(b)
   WEIGHTED BY r.lengthM` is not Cypher 25 syntax (Neo4j does this in GDS/APOC); a procedure
   `CALL geo.shortestPath(a, b, {weight: 'lengthM', type: 'SEGMENT'}) YIELD path, cost` is the
   non-syntax-extending form (Dijkstra; A* with the point heuristic when nodes carry a
   `POINT`, which is what makes it *spatial*: the heuristic is `point.distance`). `petgraph`
   algorithms over the CSR, or a dedicated implementation on the typed adjacency.
2. **Isochrones / service areas**: `CALL geo.isochrone(start, {weight: 'travelS', limits:
   [300, 600, 900]}) YIELD node, cost, band` (bounded Dijkstra, the `pgr_drivingDistance`
   shape), then `geo.agg.concaveHull` over the band to get polygons.
3. **Contraction hierarchies** for repeated many-to-many queries (`fast_paths` is pure Rust,
   serialisable, "for WebAssembly"): precompute once as a procedure, store the overlay as
   shortcut relationships or as an opaque index object in the catalog.
4. **Turn restrictions and time-dependent costs**: edge-based graph transformation at import
   (H1) or a cost callback in the procedure (H2).

### 9.5 Path geometry and network distance

Functions that only make sense in a graph with geometry on it:

- `geo.pathGeometry(p)` → a LineString stitched from the segment geometries along a path
  (orienting each segment, merging shared vertices). Combined with the `geojson` output mode
  this is "route on a map" in one query.
- `geo.pathLength(p)` → geodesic length of that stitched geometry (versus the sum of a
  `lengthM` property, which may not exist).
- `geo.networkDistance(a, b, opts)` versus `point.distance(a.loc, b.loc)`: the ratio of the
  two is the network detour index, a classic spatial-network measure.
- `geo.bearingAlong(p)` / turn-by-turn: successive azimuths along a path.
- Network buffers and **network Voronoi** (assign every segment to its nearest facility by
  network distance; Okabe & Sugihara's SANET), network KDE: all are "weighted multi-source
  BFS then aggregate", natural procedures over the CSR.

### 9.6 Spatial knowledge graphs, gazetteers and geocoding

A gazetteer is a graph: places with geometry, `PART_OF` hierarchies (GeoNames parents, OSM
admin levels, Wikidata P131), alternative names, `NEAR`/`TOUCHES` between peers. Relate's
embedded form, Markdown-vault codec and MCP server make a **local, offline gazetteer for
agents** a compelling product: `CALL geo.geocode('Pike Place Market')` resolved by full-text
search over names then disambiguated by graph context (containment, proximity to the
conversation's other entities), and reverse geocoding through the spatial index plus
`CONTAINS` traversal (point → smallest containing polygon → its ancestors). Geospatial
entity resolution (conflating two POI datasets) is a matching problem over name similarity +
distance + type hierarchy, which the hybrid `SEARCH … COMBINE` (§7.9) expresses directly, and
Overture's GERS ids are the stable identifiers to resolve to.

### 9.7 Trajectories, movement and spatio-temporal graphs

Points with timestamps become `(:Fix)-[:NEXT]->(:Fix)` chains; `geo.agg.makeLine` ordered by
time turns a chain into a trajectory LineString; stay-point detection is a windowed
aggregate; **map matching** (HMM, Newson & Krumm; Valhalla's Meili; FMM) snaps a chain onto
the imported road graph and produces `[:TRAVERSED]` relationships to segments, after which
origin–destination graphs, segment load, and co-location ("which two devices were on the same
segment within 60 s") are plain pattern matches. Epidemiological contact networks and
supply-chain movement graphs are the same model with different labels.

### 9.8 Discrete global grids as graph structure

H3 (`h3o`, pure Rust) and S2 cells are natural **bridge nodes**: `(:Thing)-[:IN_CELL]->(:H3Cell
{res: 9})-[:ADJACENT]->(:H3Cell)`, with `[:PARENT]` edges between resolutions. This gives
cheap approximate proximity without an R-tree (two things are near if they share or neighbour
a cell), uniform-neighbour hex adjacency for diffusion-style algorithms (Uber's reason for
hexagons), aggregation to any resolution by traversal, and compact spatial keys for
partitioning. `geo.h3Cell(point, res)`, `geo.h3Ring(cell, k)`, `geo.cellsCovering(polygon,
res)` as functions; `CALL geo.h3Graph(res)` to materialise the lattice for an extent.

### 9.9 Spatial graph algorithms

Centrality on street networks (betweenness as a proxy for traffic, closeness/straightness as
in Multiple Centrality Assessment, space syntax integration), community detection constrained
by contiguity (redistricting: GerryChain's ReCom over the `TOUCHES` dual graph with
population balance), region growing / spatial clustering over `TOUCHES` with attribute
similarity, minimum spanning trees over `NEAR` graphs (fibre/pipe layout), facility location
(p-median over network distances), and visibility graphs over terrain. None of these need new
engine syntax; they are procedures over the CSR plus geometry-aware costs, and they are the
natural content of a `geo.algo.*` namespace that would be Relate's answer to GDS's
pathfinding family (whose A* already takes latitude/longitude properties with a haversine
heuristic).

### 9.10 Hybrid retrieval for agents

Relate already positions itself for AI agents (MCP surface, skill bundle, safe mode). Spatial
makes the MCP server location-aware: "find coffee shops within 400 m of my hotel that my
colleagues rated, open now, and tell me how to walk there" is one `SEARCH … COMBINE` over
spatial + full-text + vector sources, a traversal over `RATED` edges, a `geo.shortestPath`
and a `geo.pathGeometry` rendered as GeoJSON. The research trend (Spatial-RAG, GeoGraphRAG)
is exactly this: spatial filtering as a sparse retriever fused with dense retrieval over a
graph. It is also where Relate can go first: no relational engine has the traversal half.

### 9.11 Visualisation outputs

A graph query that returns a subgraph should be able to return a **map**: GeoJSON
FeatureCollection output mode (nodes as features with properties, relationships as
LineStrings between endpoint geometries or with their own geometry), and for the browser
playground (`examples/wasm-playground`) a MapLibre layer fed by `db.execute(..., mode='geojson')`.
PMTiles generation for large static layers is an H1 export extension (out of process).

---

## 10. Everyday GIS workflows

What a GIS practitioner expects, mapped to the horizon that delivers it and the Rust crate
that implements it.

### 10.1 Formats in

| Format | How | Horizon | Crate |
| --- | --- | --- | --- |
| GeoJSON (file, URL, inline parameter) | `--fetch-params fc=file.geojson` + `UNWIND $fc.features` today; `CALL geo.read(...)` later | H1 today (string geometry) / H2 (native) | `geojson` |
| CSV with lat/lon or WKT columns | `LOAD CSV` + `point()` today; `geo.fromWkt(row.wkt)` later | H1 / H2 | `csv` (in-engine), `wkt` |
| GeoPackage | `relate run geo-import x.gpkg --layer parcels` | H1 | `rusqlite` (bundled SQLite, C but the extension is native-only anyway) or `geozero`+`sqlx`; H2 in-engine only if a pure-Rust SQLite reader is accepted (`sqlite-reader` crates exist; otherwise GPKG stays H1-only, as DuckDB routes it through GDAL) |
| Shapefile (+ .dbf, .prj) | importer | H1; H2 in-engine feasible (pure Rust) | `shapefile` |
| FlatGeobuf (incl. HTTP range bbox streaming) | importer; in-engine `geo.read` with bbox push-down | H1 / H2 | `flatgeobuf` |
| GeoParquet 1.x / 2.0, Parquet native GEOMETRY | importer via Arrow; in-engine via `relate-arrow` (WKB + `geoarrow.wkb` decode already exists) | H1 / H2 | `parquet`/`arrow` (already deps), `geoarrow` optional |
| OSM PBF / XML | `relate run osm-to-graph` | H1 | `osmpbf` |
| Overture Maps (GeoParquet themes) | `relate run overture-to-graph --theme transportation --bbox …` | H1 | `parquet` + `object_store`/`ureq` for S3 ranges |
| GTFS (zip of CSVs) | `relate run gtfs-to-graph` | H1 | `zip` + `csv` |
| KML/KMZ, GML, GPX | importer; GPX is trajectories (§9.7) | H1 (GPX, KML via `quick-xml`, already a dep); GML low priority | `gpx`, `quick-xml` |
| WKT / WKB / EWKB / hex-WKB / TWKB values | functions | H2 | `wkt`, `wkb` |
| GDAL's long tail (FileGDB, MapInfo, DXF, S-57…) | **not pure-Rust**: an optional `--lang py` H1 importer using `pyogrio`/`fiona` covers it for users who have GDAL installed | H1 (opt-in) | n/a |

### 10.2 Formats out

GeoJSON (formatter mode, H2; H1 via `geo-export`), GeoParquet 2.0 (Arrow surface: WKB column
+ `geo` file metadata + bbox covering; H2), CSV with WKT (today), FlatGeobuf (H1/H3),
PMTiles/MVT for web maps (H1 export via `pmtiles` + a Rust MVT encoder, or tippecanoe out of
process), Shapefile (H1, `shapefile` writes), KML (H1). For `relate serve`, an OGC API
Features façade (`/collections/{label}/items?bbox=…`) over the HTTP surface is a natural H3
item: it turns any labelled geometry set into a standards-compliant feature service.

### 10.3 Projections and CRS

- Store an SRID per geometry (any EPSG code), default 4326, with lon/lat axis order
  everywhere (GeoJSON RFC 7946, GeoArrow, DuckDB and Neptune all fix lon/lat regardless of
  the EPSG axis definition; Relate's `point()` already treats `x`=longitude).
- `geo.transform(g, 'EPSG:4326', 'EPSG:32610')` via `proj4rs` with an embedded
  `crs-definitions` table (EPSG → proj4 string, several thousand codes); `geo.transform(g,
  'EPSG:3857')` assuming the geometry's own SRID as source; `geo.utmZone(point)` and
  `geo.transformToUtm` as the ergonomic 80% case for metric buffers/areas.
- Honest limitations to document: no datum grid shifts, no vertical CRSs, no WKT-CRS
  parsing beyond EPSG lookup (PROJJSON on GeoParquet export is generated from the table).
  These are the costs of pure Rust and the browser build; the H1 Python importer path has
  full PROJ through `pyproj` for users who need it.
- Geodesic by default on 4326 (`geographiclib-rs`, Karney), planar on everything else, with
  `*Sphere` variants for speed and `point.distance` left exactly as Neo4j defines it.

### 10.4 Geoprocessing coverage versus GEOS

With `geo` 0.33 (Apr 2026) the pure-Rust stack covers: DE-9IM `relate` and all named
predicates, boolean overlay (intersection/union/difference/xor via `i_overlay`, robust),
buffer and offset curves, convex hull, concave hull, simplification (RDP, Visvalingam,
topology-preserving), centroid, interior point, line interpolation/locate, Hausdorff and
Fréchet distances, affine transforms, densify, validity checks, orientation, k-means/DBSCAN
style clustering helpers, geodesic/haversine/vincenty/rhumb measures, Delaunay/Voronoi via
`spade`, minimum rotated rectangle. Gaps relative to GEOS worth naming: `MakeValid` (geo has
validation but repair is partial), `MaximumInscribedCircle`, `Polygonize`/`Node` (noding is
weaker), precision reduction/snap rounding, coverage operations (`CoverageUnion`,
`CoverageSimplify`), and GEOS's decades of robustness fixes. DuckDB itself has been moving
operations off GEOS into an in-house library since 1.2 for performance, and keeps GEOS for
the hard ones. Relate's choice is binary: pure Rust (WASM, single binary, Apache-2.0-clean)
and accept the gaps, or link GEOS (LGPL, C, native-only) behind a non-default feature for the
H2 engine family. Recommend pure Rust, with the H1 Python enricher as the documented escape
hatch for Shapely/GEOS-grade operations.

### 10.5 Spatial indexing, joins and performance expectations

In-memory R-tree per `(label, property)`, bbox pre-filter, lazy decode (§8.3), bulk STR build
at open, kNN iteration; a spatial join rung (H3). Because the whole graph is in RAM and
Relate has no vectorised execution across operators (columnar `Chunk`s are clause-internal,
ADR-0468), expect per-row function evaluation costs comparable to PostGIS rather than DuckDB's
vectorised throughput; the batch entry point in the function family and bbox short-circuits
are what close most of the gap for predicates. Measure with the repo's `relate-query-latency`
ratchet (ADR-0245) from day one.

### 10.6 Aggregation and analytics

`geo.agg.extent/collect/union/centroid/convexHull/makeLine`, spatial binning by H3/geohash
(`WITH geo.h3Cell(n.loc, 7) AS cell, count(*)`), spatial clustering (`CALL geo.dbscan`), and
the window-style aggregations GIS users do in pandas (nearest-k statistics) through
`geo.agg.*` over `NEAR` neighbourhoods.

---

## 11. Risks, constraints and open questions

1. **Memory.** The live graph and its indexes are in RAM with no spill. Large polygon layers
   (parcels, building footprints, high-resolution coastlines) will exceed what a laptop
   process should hold long before DuckDB would notice. Mitigations: WKB-compact storage
   with `Arc` sharing, TWKB-style quantisation as an opt-in property codec, keeping bulky
   layers out of the graph as H1 "external layers" referenced by id, and the existing
   logical-size cap giving a typed refusal rather than an OOM.
2. **WASM bundle size.** The engine is ~7 MB raw today with a size pipeline (ADR-0100). `geo` +
   `i_overlay` + `rstar` + `geographiclib-rs` + `proj4rs` + `h3o` add on the order of 1–3 MB
   compressed; `spade`, `flatgeobuf`, `shapefile` more. The `spatial` feature should be
   splittable (`spatial-core` vs `spatial-io`) so the browser build takes the kernel only.
3. **Robustness parity with GEOS.** Overlay and buffer edge cases are where pure-Rust libraries
   still differ from GEOS/JTS. Budget a differential test suite against GEOS (via the Python
   H1 path or a dev-only `geos` dev-dependency) in the style of the repo's Neo4j differential
   suites (`relate-graph-examples`).
4. **CRS semantics versus Neo4j compatibility.** Neo4j's four-SRID point world is simple and
   drivers depend on it. A geometry type with arbitrary SRIDs must leave `POINT` untouched and
   define `POINT → GEOMETRY` promotion carefully (4326 → 4326; 7203 → SRID 0).
5. **Wire compatibility.** Bolt has no geometry struct; Neo4j drivers will see a map or a
   string. The Python and JS native bindings can do better (Shapely, GeoJSON objects). The
   HTTP Query API v2 JSON has a typed-value format with no geometry case; follow its
   conventions for a new type tag.
6. **TCK and dialect discipline.** Everything must be invisible with the feature off, and
   additive function names only with it on; `SEARCH` spatial sources and any DDL spelling gate
   behind `RELATE_PREVIEW`. The closed parser means no `ST_` operators, no `::GEOMETRY` casts,
   no `<->` kNN operator.
7. **Process cost.** Every item in §7 is an ADR plus docs across twelve surfaces plus the skill
   bundle plus feature-gated CI lanes. The project's own notes call the extension ecosystem "a
   permanent CI and versioning tax"; a spatial family is the first large consumer and should be
   the one that pays to build the function-family registry properly rather than hand-editing
   three tables 130 times.
8. **Licensing.** Pure-Rust stack is MIT/Apache/BSD; GEOS is LGPL, `proj` links PROJ (MIT) but
   needs sqlite/tiff; `h3o` BSD-3. Only GEOS poses a policy question, and only if chosen.
9. **Who owns the GIS correctness surface.** Axis order, antimeridian-crossing boxes
   (Memgraph handles them in `withinbbox`; Relate's `withinBBox` does not), polar geometries,
   geodesic polygon area sign conventions, invalid-geometry behaviour (error vs null vs
   repair). Each needs a decision and a pinned test, ideally mirroring PostGIS/DuckDB
   behaviour so ported queries agree.
10. **Open question: should `POINT` *become* a geometry?** Simplest mental model for users,
    hardest for compatibility. The recommendation here is "no, but every geometry function
    accepts a point", revisited when GQL standardises more than the optional `POINT` type.

---

## 12. Recommended roadmap

**H1 — ship value now, learn the shapes (T3, no engine change).** Build `relate-geo` as a
pure-Rust library crate and five command extensions on it: `geo-import` (GeoJSON, GPKG,
Shapefile, FlatGeobuf, GeoParquet, CSV+WKT, GPX), `osm-to-graph`, `overture-to-graph`,
`gtfs-to-graph`, `geo-enrich` (predicate → relationships with measured properties; kNN/radius
graphs; H3 cell graphs; admin containment hierarchies), `geo-export` (GeoJSON, GeoParquet,
FlatGeobuf, PMTiles). Store geometry as WKT strings plus a `POINT` representative (centroid)
so today's `POINT INDEX` and `point.*` functions still work. Add a Python-language variant of
`geo-enrich` using Shapely/GeoPandas for GEOS-grade operations and full PROJ. Document the
pattern in `docs/cookbook/` so it is CI-tested. Outcome: routing-ready road graphs, topology
graphs, gazetteers and multimodal networks in Relate within weeks, and a precise list of the
query-time operations users keep asking for.

**H2 — the engine foundations (T0/T0.5).** In ADR order (§7.11): the `GEOMETRY` value end to
end; the function-family registry and the `spatial` cargo feature; the `geo.*` family with
`st.*` aliases (constructors, I/O, accessors, DE-9IM predicates, measurement, geoprocessing,
linear referencing, grids, aggregates); the R-tree index replacing the grid, with the
predicate seek family and the kNN rider; `CALL geo.read*` row sources on the generalised file
policy; `geojson`/`geoparquet` output modes; CRS transforms. Ship behind `spatial` in `full`
and `agent`, and in the WASM build with `spatial-core`. Re-point the H1 importers at native
geometry (they keep working with strings for older hosts).

**H3 — the DuckDB-class and beyond-DuckDB extension.** Spatial join rung; weighted shortest
path / A* / isochrone / CH procedures with path geometry; `SEARCH` spatial source and
`COMBINE`; OGC API Features over `relate serve`; GeoParquet 2.0 and Parquet native GEOMETRY in
the checkpoint shards; and, if third-party spatial plugins materialise, the `callables` (T2
WASM, batch host API) and `engine-plugin` (T1 vtable) strata with the spatial family as their
first conformance fixture.

A rough sizing for a small team familiar with the codebase: H1 is weeks per extension; the
`GEOMETRY` keystone (§7.1) alone is several weeks because of the twelve-surface rule; the
function family is largely mechanical once the registry exists (the geometry maths comes from
`geo`); the index and seek rules are a few weeks; the join rung and routing procedures are
the open-ended research items, and the kernel-composition discipline the maintainers are
building for traversal kernels is the right frame for them.

---

## Appendix A: Rust ecosystem survey

Pure Rust means it builds for `wasm32-unknown-unknown` without a C toolchain. Versions as
of November 2026.

| Crate | Version | License | Pure Rust / WASM | Role in `relate-geo` |
| --- | --- | --- | --- | --- |
| `geo` / `geo-types` | 0.33.1 | MIT/Apache | yes | geometry algorithms: DE-9IM `relate`, booleans (via `i_overlay`), buffer, hulls, simplify, measures, clustering. Relate's workspace pins `geo = "0.29"` unused; bump. |
| `geo-traits` | 0.3 | MIT/Apache | yes | zero-copy traits so WKB-backed values need not materialise `geo::Geometry` |
| `i_overlay` | 9.1 | MIT/Apache | yes, no_std | robust polygon boolean ops |
| `rstar` | 0.14 | MIT/Apache | yes, no_std+alloc | dynamic R*-tree, bulk load, kNN: the spatial index |
| `geo-index` | 0.1.x | MIT/Apache | yes | packed static R-tree / KD-tree (flatbush-compatible buffer); candidate for a serialised index in checkpoints |
| `wkb` | 0.9 | MIT/Apache | yes | WKB read/write with Z/M; reads EWKB |
| `wkt`, `geojson` | current | MIT/Apache | yes | text codecs (already workspace deps at 0.11 / 0.24) |
| `geozero` | 0.15 | MIT/Apache | format-dependent | streaming format conversion (GeoJSON/WKT/WKB/MVT/FlatGeobuf/GPKG/Shapefile) |
| `geoarrow` family | 0.8 | MIT/Apache | yes | GeoArrow arrays and GeoParquet I/O; optional beside Relate's own WKB Arrow path |
| `flatgeobuf` | 6.0 | BSD-2 | yes | FlatGeobuf read with HTTP bbox streaming |
| `shapefile` | 0.9 | MIT | yes | Shapefile read/write |
| `gpkg` | 0.2 (2022) | MIT/Apache | needs SQLite (C) | stale; prefer `rusqlite` bundled or `geozero` |
| `osmpbf` | 0.3.8 | MIT/Apache | yes | parallel OSM PBF reader |
| `pmtiles` | 0.28 | MIT/Apache | mostly | PMTiles v3 read/write for export |
| `h3o` | 0.9 | BSD-3 | yes (explicit goal) | H3 cells, rings, polyfill |
| `s2` | 0.2 | Apache-2.0 | yes | S2 cells (lines/polygons unimplemented) |
| `geographiclib-rs` | 0.2.7 | MIT | yes | Karney geodesics, polygon area |
| `spade` | 2.15 | MIT/Apache | yes | Delaunay, CDT, Voronoi |
| `petgraph` | 0.8 | MIT/Apache | yes | Dijkstra/A* reference implementations |
| `fast_paths` | 1.0 | MIT/Apache | yes, WASM-friendly serde | contraction hierarchies |
| `proj4rs` | 0.1.10 | MIT | yes (wasm-pack) | proj4-string transforms; no grids beyond NTv2, no 3D |
| `geodesy` | 0.15 | MIT/Apache | yes | Rust-native geodesy pipelines; experimental |
| `crs-definitions` | current | MIT/Apache | yes | EPSG → proj4/WKT strings table (pairs with `proj4rs`) |
| `proj` | 0.31 | MIT/Apache | **no** (PROJ 9.6 C) | authoritative, native-only; H1 Python path instead |
| `geos` | 11.3 | MIT (GEOS LGPL-2.1) | **no** | full SFA; only as an optional native feature if robustness demands it |
| `gdal` | 0.19 | MIT (GDAL MIT) | **no** | format breadth; H1 Python (`pyogrio`) path instead |

Implication: the entire H2 engine family can be pure Rust. The two places C remains hard to
avoid, full PROJ/EPSG coverage and GDAL's format universe, are both well served by the H1
out-of-process Python extension tier that Relate already ships, which is a better fit than
linking either into the engine.

## Appendix B: sources

### Relate (checkout `/Users/lyonwj/github/relatedb/relate`, v0.16.1)

- `README.md`, `AGENTS.md`, `docs/limitations.md`, `docs/engine-architecture.md`
- `docs/api/extensions/{spec,description,authoring,install,quickstart}.md`
- `docs/design/extension-system-{summary,analysis,findings}.md` (2026-11-01),
  `docs/design/plugin-system-{summary,analysis,findings}.md` (2026-09-25),
  `docs/design/kernel-composition-direction.md` (2026-11-07), `docs/design/kernel-coverage-inventory.md`
- ADRs 0081, 0087, 0100, 0104, 0108, 0116, 0167, 0177, 0267, 0326, 0327, 0371, 0378, 0382,
  0429, 0430, 0431, 0434, 0442, 0445, 0447, 0449, 0468, 0473, 0478, 0502, 0519, 0524
- `docs/guides/geospatial-queries.md`, `docs/reference/functions.md`,
  `surfaces/relate-cli/src/skill/bundle/references/spatial.md`, `examples/ios-snotel/README.md`
- Source: `relate/relate-model/src/value.rs` (`PointValue`, `GeometryValue`, `CypherValue`),
  `relate-model/src/{serde_value,wire}.rs`, `relate-core/src/value/mod.rs` (`Value`),
  `relate-core/src/convert.rs`, `relate-storage/src/codec/convert.rs` (`reject_geometry`),
  `relate-executor/src/spatial/mod.rs`, `relate-executor/src/graph/declared/{mod,point}.rs`,
  `relate-executor/src/pattern_walk/candidates/seek.rs`,
  `relate-executor/src/{function_registry.rs,function_registry/spatial.rs,eval/function/registry.rs}`,
  `relate-executor/src/{procedure_registry.rs,procedure_gate.rs,graph/services.rs,graph/mod.rs}`,
  `relate-executor/src/exec/search.rs`, `relate-executor/src/csv/policy.rs`,
  `relate-front/src/validate/functions.rs`, `relate/relate/src/lib.rs` (`register_procedure`),
  `surfaces/relate-arrow/src/{geo_encoding,record_batch,schema}.rs`,
  `surfaces/relate-ffi/src/value.rs`, `surfaces/relate-python/src/convert.rs`,
  `extensions/relate-wire/src/*`, `extensions/relate-git-to-graph/*`, `Cargo.toml` (workspace deps),
  `scripts/build-wasm.sh`, `surfaces/relate-wasm/Cargo.toml`

### DuckDB spatial

- Repository: https://github.com/duckdb/duckdb-spatial (`src/spatial/spatial_extension.cpp`,
  `src/spatial/util/geometry_predicate_stats.hpp`, `src/spatial/modules/{geos,proj,gdal,osm,shapefile}/*.cpp`,
  `src/spatial/index/rtree/{rtree_index,rtree_index_plan_scan,rtree_index_create_physical}.cpp`,
  `src/spatial/operators/{spatial_join_optimizer,spatial_join_physical}.cpp`, `src/sgl/sgl.hpp`, `vcpkg.json`)
- Docs: https://duckdb.org/docs/2.0/core_extensions/spatial/overview.html,
  https://duckdb.org/docs/2.0/core_extensions/spatial/functions.html,
  https://duckdb.org/docs/2.0/core_extensions/spatial/r-tree_indexes.html,
  https://duckdb.org/docs/2.0/core_extensions/spatial/gdal.html,
  https://duckdb.org/docs/2.0/sql/data_types/geometry.html,
  https://duckdb.org/docs/2.0/sql/statements/copy.html, https://duckdb.org/docs/2.0/data/json/loading_json.html
- Posts: https://duckdb.org/2023/04/28/spatial.html, https://duckdb.org/2024/09/09/announcing-duckdb-110.html,
  https://duckdb.org/2025/05/21/announcing-duckdb-130.html, https://duckdb.org/2025/08/08/spatial-joins.html,
  https://duckdb.org/2026/03/09/announcing-duckdb-150.html, https://duckdb.org/2026/10/21/announcing-duckdb-200.html,
  https://duckdb.org/2026/10/26/gems-of-duckdb-200.html
- Slides: https://blobs.duckdb.org/papers/duckdb-spatial-geopython-2024.pdf
- Core GeoParquet: https://raw.githubusercontent.com/duckdb/duckdb/main/extension/parquet/parquet_geometry.cpp
- H3 community extension: https://duckdb.org/community_extensions/extensions/h3.html;
  GeoArrow: https://duckdb.org/community_extensions/extensions/duck_geoarrow;
  geography (unpublished): https://github.com/paleolimbot/duckdb-geography

### Graph databases and spatial

- Neo4j: https://neo4j.com/docs/cypher-manual/current/values-and-types/spatial/,
  https://neo4j.com/docs/cypher-manual/current/indexes/search-performance-indexes/overview/,
  https://neo4j.com/docs/cypher-manual/current/appendix/gql-conformance/
- Neo4j Spatial: https://github.com/neo4j-contrib/spatial, https://neo4j.com/labs/neo4j-spatial/5/api/,
  https://github.com/neo4j-contrib/spatial/releases; spatial-algorithms:
  https://github.com/neo4j-contrib/spatial-algorithms; APOC: https://neo4j.com/docs/apoc/current/overview/apoc.spatial/;
  GDS A*: https://neo4j.com/docs/graph-data-science/current/algorithms/astar/
- Memgraph: https://memgraph.com/docs/fundamentals/data-types, https://memgraph.com/docs/release-notes
- Kuzu archived / LadybugDB: https://oneuptime.com/blog/post/2026-08-12-kuzu-archived-pin-0-11-3-fork-or-migrate/view
- Amazon Neptune spatial (Mar 2026): https://docs.aws.amazon.com/neptune/latest/userguide/access-graph-opencypher-22-spatial-data.html
- ArangoDB geo: https://docs.arango.ai/arangodb/3.11/indexes-and-search/indexing/working-with-indexes/geo-spatial-indexes/
- JanusGraph: https://docs.janusgraph.org/basics/search-predicates/; OrientDB: https://orientdb.dev/docs/3.2.x/indexing/Spatial-Index.html
- GeoSPARQL 1.1: https://www.ogc.org/standard/geosparql/; store comparison: https://arxiv.org/pdf/2102.06139
- SpatiaLite: https://live-archive.osgeo.org/8.0/en/overview/spatialite_overview.html; GeoPackage: https://www.geopackage.org/spec/

### Graph-native use cases

- pgRouting: https://docs.pgrouting.org/latest/en/; OSMnx: https://wiki.openstreetmap.org/wiki/OSMnx;
  routing engines: https://www.pistack.xyz/posts/2026-04-25-graphhopper-vs-osrm-vs-valhalla-self-hosted-routing-engines-guide-2026/
- Overture segments/connectors: https://docs.overturemaps.org/guides/transportation/segments-and-connectors/;
  GERS: https://overturemaps.org/announcements/2025/overture-maps-launches-gers-a-global-standard-for-interoperable-geospatial-ids-to-drive-data-interoperability/
- Valhalla isochrones: https://valhalla.readthedocs.io/en/latest/api/isochrone/api-reference/;
  Meili map matching: https://valhalla.github.io/valhalla/meili/algorithms; FMM: https://people.kth.se/~cyang/bib/fmm.pdf
- Street-network centrality: https://arxiv.org/pdf/physics/0701111; network KDE:
  https://cran.r-project.org/web/packages/spNetwork/vignettes/NKDE.html
- GerryChain ReCom: https://gerrychain.readthedocs.io/en/latest/user/recom/
- Nominatim place hierarchy: https://nominatim.org/2020/11/11/places-and-boundaries.html
- Esri Utility Network tracing: https://developers.arcgis.com/net/utility-network/trace-a-utility-network/;
  hydrology navigation: https://cran.r-project.org/web/packages/hydroloom/vignettes/network_navigation.html
- IndoorGML: https://docs.ogc.org/is/14-005r3/14-005r3.html
- H3: https://eng.uber.com/h3
- Spatial RAG evaluation (2026): https://isprs-archives.copernicus.org/articles/L-4-W1-2026/219/2026/,
  https://talks.osgeo.org/foss4g-2026/talk/VBGM3W/

### Standards

- ISO/IEC 13249-3 (SQL/MM Spatial): https://www.iso.org/standard/60343.html; GeoJSON RFC 7946;
  CRS84 vs EPSG:4326 axis order: https://github.com/OSGeo/gdal/issues/2035
- Parquet native geospatial types: https://parquet.apache.org/blog/2026/02/13/native-geospatial-types-in-apache-parquet/;
  GeoParquet 2.0.0 (5 Nov 2026): https://github.com/opengeospatial/geoparquet/releases;
  Iceberg v3 geometry: https://carto.com/blog/iceberg-v3-geometry-one-year-later/
- GeoArrow 0.2: https://geoarrow.org/format.html, https://geoarrow.org/extension-types.html
- TWKB: https://github.com/TWKB/Specification/blob/master/twkb.md; FlatGeobuf: https://flatgeobuf.org/;
  PMTiles v3: https://github.com/protomaps/PMTiles/blob/main/spec/v3/spec.md

### Rust crates

https://lib.rs/crates/geo, https://lib.rs/crates/geo-traits, https://lib.rs/crates/i_overlay,
https://lib.rs/crates/rstar, https://github.com/georust/geo-index, https://lib.rs/crates/wkb,
https://github.com/georust/geozero, https://github.com/geoarrow/geoarrow-rs, https://lib.rs/crates/flatgeobuf,
https://lib.rs/crates/shapefile, https://lib.rs/crates/gpkg, https://lib.rs/crates/osmpbf, https://lib.rs/crates/pmtiles,
https://github.com/HydroniumLabs/h3o, https://lib.rs/crates/s2, https://lib.rs/crates/geographiclib-rs,
https://github.com/Stoeoef/spade, https://lib.rs/crates/fast_paths, https://docs.rs/proj4rs, https://lib.rs/crates/geodesy,
https://lib.rs/crates/proj, https://lib.rs/crates/geos, https://lib.rs/crates/gdal, https://github.com/geopolars/geopolars
