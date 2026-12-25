# Build a region and analyse routes

Start with the [offline roadside worker](../examples/roadside/README.md).
It uses a disposable graph to find buildings near two bends and transfers
each building once. For a larger project, pin input releases, build a corridor,
plan the reads, import selected layers and check coverage before routing.
Keep the route and its input versions together so that a geometry edit can
invalidate the right assertions.

Version 0.4.0 uses Relate 1.7.0. The native extensions and browser share Rust
kernels. The browser also provides worker, progress and buffer APIs. Use the
[package guide](../browser/README.md#versioned-releases) to install or build
a pinned artifact. The [decision index](adr/README.md) records design and
review status separately. ADRs 0036–0046 cover these changes.

## Choose an interface

[Install the native commands](../README.md#quick-start) for scripts. For an
agent, launch the [local MCP adapter](../mcp/README.md) with a fixed database.
For an application, use a worker and the [browser package](../browser/README.md).
The following examples use the same data on each host.

| Task | Native command | MCP | Browser |
| --- | --- | --- | --- |
| Plan a regional import | [`--plan` and limits](native-planning.md) | Choose a source alias. Planning is the default. | [`store.plan`](browser-imports.md) |
| Prune and retry remote data | [Release index](native-imports.md) and [optional cache](native-cache.md) | Bind a pinned release at server startup | `release`, `RangeCache` |
| Observe or cancel | [Progress file and stop sentinel](native-imports.md#observe-and-cancel-a-native-operation) | Progress token and cancellation notification | `onProgress`, `AbortSignal` |
| Page a join | [`geo-analyze --operation feature-page`](../extensions/geo-analyze/README.md#reading-a-feature-page) | `geo-analyze` with a label and optional join | `store.featurePage`, `transferList` |
| Cut, project, buffer and review crossings | [`geo-analyze` geometry operations](native-geometry.md) | `geo-analyze` with an operation and request object | Typed store methods and `interiorMetres` |
| Waypoints, alternatives and matching | [`geo-route --mode`](native-routing.md) | `geo-route` with an ordered stop list or track | Router methods or `store.run` |
| Points, cross sections, statistics and visibility | [`geo-analyze` grid operations](native-terrain.md) | `geo-analyze` with supplied pixels and metadata | `openRaster` and `surfaceFromHeight` |

The [native page example](../extensions/geo-analyze/README.md#reading-a-feature-page),
[MCP transcript](../examples/mcp/roadside.jsonl) and [worker](../examples/roadside/worker.js)
all return the buildings `long` and `shared` with four section associations.
The [parity tests](../tests/parity/README.md) compare geometry, masks and units.

## Feature guide

Each entry links to usage, constraints and examples. The issue tracks review
and release progress.

| Request | Entry point | Behaviour |
| --- | --- | --- |
| [#9](https://github.com/johnymontana/spatially-relate/issues/9) | [`overture-to-graph --theme base --type water --type infrastructure`](recipes/regional-imports.md) | The five Base layers are selectable by type. Exact polygon tests preserve source geometry and deterministic window order. |
| [#10](https://github.com/johnymontana/spatially-relate/issues/10) | [`--theme buildings --type building --type building_part`](recipes/regional-imports.md) | Parts link by parent ID. Unresolved parts remain separate until their parent is available. |
| [#11](https://github.com/johnymontana/spatially-relate/issues/11) | [`--field` and `--provenance`](recipes/regional-imports.md) | Nested Parquet projection, a field allowlist and ordered sources retain lineage. Use a fresh store when narrowing sensitive fields. |
| [#12](https://github.com/johnymontana/spatially-relate/issues/12) | [`--theme transportation --intervals`](recipes/regional-imports.md) | Directed evidence is clipped at connector splits and follows travel direction. Routing defaults are unchanged. |
| [#13](https://github.com/johnymontana/spatially-relate/issues/13) | [`osm-to-graph --way-tag`](recipes/regional-imports.md) | Selected road tags survive splits and reversals. Uncertain measurements keep their original values. |
| [#14](https://github.com/johnymontana/spatially-relate/issues/14) | [`geo-describe --field --length-weighted`](recipes/regional-imports.md) | Read-only coverage reports distinguish known, inferred and missing values and avoid counting reverse arcs twice. |
| [#15](https://github.com/johnymontana/spatially-relate/issues/15) | [`store.plan` and `store.run`](browser-imports.md) | Preflight shares the range planner with execution. Upload, network, decoded-byte and submitted-row limits are distinct from heap consumption. |
| [#16](https://github.com/johnymontana/spatially-relate/issues/16) | [`release` with an Overture extent](browser-imports.md) | The pinned STAC index prunes disjoint files before footer reads. Unknown extents survive and failures fall back to bounded listings. |
| [#17](https://github.com/johnymontana/spatially-relate/issues/17) | [`signal`, `onProgress` and `windowSize`](browser-imports.md) | Queued jobs and requests can be cancelled. CPU work yields between windows and errors report confirmed writes. |
| [#18](https://github.com/johnymontana/spatially-relate/issues/18) | [`RangeCache`](browser-imports.md) | Exact ranges can be reused after validating the object. Byte reuse and graph continuation are independent. |
| [#19](https://github.com/johnymontana/spatially-relate/issues/19) | [`store.featurePage` and `transferList`](browser-imports.md) | Paged buffers hold geometry once per target with separate associations and validity masks. The benchmark also checks against GeoJSON. |
| [#20](https://github.com/johnymontana/spatially-relate/issues/20) | [`store.corridor`](linear-routing.md) | Round metre buffers dissolve overlaps. Unsupported geographic extents fail explicitly. |
| [#21](https://github.com/johnymontana/spatially-relate/issues/21) | [`store.substring`](linear-routing.md) | Cuts by distance or fraction preserve component gaps, direction and the original edge measures. |
| [#22](https://github.com/johnymontana/spatially-relate/issues/22) | [`store.project`](linear-routing.md) | A positive offset means left of travel. Repeated visits and ambiguous candidates keep separate measures. |
| [#23](https://github.com/johnymontana/spatially-relate/issues/23) | [`geo-enrich --predicate match`](recipes/derived-evidence.md) | Read-only footprint and line proposals retain component scores, provenance and competing candidates. Attribute transfer requires review. |
| [#24](https://github.com/johnymontana/spatially-relate/issues/24) | [`geo-route --snap-mode edge` or an edge router](linear-routing.md) | Partial directed arcs support exact positions without writing temporary junctions. Custom weight proration is opt-in. |
| [#25](https://github.com/johnymontana/spatially-relate/issues/25) | [`router.waypoints`](linear-routing.md) | Ordered stops produce leg geometries and costs. An unreachable leg identifies the failing pair. |
| [#26](https://github.com/johnymontana/spatially-relate/issues/26) | [`router.alternatives`](linear-routing.md) | Bounded search compares shared metres and retains original costs. It can return fewer routes with a reason. |
| [#27](https://github.com/johnymontana/spatially-relate/issues/27) | [`router.matchTrack`](linear-routing.md) | Offline GPX and GeoJSON matching preserves recording gaps, competing candidates and source indices. |
| [#28](https://github.com/johnymontana/spatially-relate/issues/28) | [`openRaster`, `points` and `profile`](terrain.md) | The optional raster module samples a supplied grid or tile reader. The application controls reprojection and network access. |
| [#29](https://github.com/johnymontana/spatially-relate/issues/29) | [`npm run release:check --prefix browser`](../browser/README.md#versioned-releases) | A dry run installs the exact versioned tarball and reports sizes, integrity and runtime compatibility. Publication is a separate maintainer action. |
| [#30](https://github.com/johnymontana/spatially-relate/issues/30) | [`examples/roadside`](../examples/roadside/README.md) | The Vite worker demonstrates a 100 m geometry join, shared buildings, transfer sizes and cleanup with local fixtures. |
| [#31](https://github.com/johnymontana/spatially-relate/issues/31) | [`SPATIAL_PARITY=1 npm run test:browser --prefix browser`](../tests/parity/README.md) | The native and packed worker replay compares full and resumed graphs using pinned Portland streets and synthetic controls. |
| [#32](https://github.com/johnymontana/spatially-relate/issues/32) | [`store.overlay` and `overlayWindows`](terrain.md) | Crossings and areas keep route occurrence IDs, entry and exit distances, holes and touches. |
| [#33](https://github.com/johnymontana/spatially-relate/issues/33) | [`raster.profile` with `offsetsM`](terrain.md) | Signed cross sections preserve masks and expose invalid tangents. The example derives slopes from valid samples. |
| [#34](https://github.com/johnymontana/spatially-relate/issues/34) | [`raster.zones`](terrain.md) | Polygon and group statistics use pixel centres, validity masks and explicit coverage. Class histograms retain original codes. |
| [#35](https://github.com/johnymontana/spatially-relate/issues/35) | [`raster.visibility`](terrain.md) | Directional windows distinguish occlusion, missing evidence and out-of-view targets in a common local frame and vertical datum. |
| [#36](https://github.com/johnymontana/spatially-relate/issues/36) | [`store.reconcile` or `geo-enrich --scope`](recipes/derived-evidence.md) | Only complete owned partitions can replace assertions. Revision checks, dry runs and dependent invalidation protect independent work. |
| [#37](https://github.com/johnymontana/spatially-relate/issues/37) | [`store.assessCrossing`](terrain.md) | Topology, vertical order and structures are separate findings. A planar crossing alone never creates connectivity. |

## Verification

- [Regional imports](../tests/e2e/tests/regional.rs) and [worker fixtures](../browser/test/regional.test.js)
  exercise the same synthetic layers.
- [Execution](../browser/test/execution.test.js) covers bounded reads, cancellation,
  retry and cache invalidation. [Managed results](../browser/test/managed.test.js)
  covers source matches, replacement and transfer ownership.
- [Route examples](../examples/route-worker.ts) and the [terrain worker](../examples/terrain/worker.ts)
  use the typed package interfaces. [Route tests](../browser/test/routes.test.js),
  [crossings](../browser/test/crossings.test.js) and [raster tests](../browser/test/raster.test.js)
  include ambiguous and missing observations.
- [Offline replay](../tests/parity/README.md) checks ordered geometries, directed
  keys, spatial answers and units across both hosts. [Column measurements](column-benchmark.md)
  show the size and cost of data transfer for a repeatable synthetic workload.
