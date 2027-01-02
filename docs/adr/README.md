# Architecture decision records

This [Relate Markdown vault](https://relatedb.ai/docs/guides/storage/obsidian-vault/) records why spatially-relate works the way it does. The [architecture overview](../../README.md#architecture) shows how the pieces fit together. The [geometry convention](../conventions.md) defines the graph that users can query.

The notes follow the [freestyle-biathlon format](https://github.com/johnymontana/freestyle-biathlon/tree/main/docs/adr). Each file in [ADR/](ADR/) is a decision. The [ontology](ontology.yaml) defines the properties and typed links between them.

## Review and release

The [0.4 compatibility guide](../../examples/site/compatibility.qmd)
records migration, deprecation and rollback steps. Compare the
[legacy edge replay](../../examples/refresh/migrate_edges.py) and
[offline parity tests](../../tests/parity/README.md) before changing
a stored contract. Each evidence link opens the implementation rationale
and relevant checks. Availability describes the checkout. Check the
release tag before relying on a feature in an installed package.

## Decision index

| ID | Area | Decision | Review | Availability | Links |
| --- | --- | --- | --- | --- | --- |
| [0001](ADR/0001.md) | Session | Every run measures and stops at a session byte budget | superseded | historical | [Source](../../relate-spatial-t3-implementation-plan.md) · [Evidence](ADR/0001.md#evidence) |
| [0002](ADR/0002.md) | Extensions | The reference host is the released relate binary | accepted | implemented | [Source](../../Cargo.toml) · [Evidence](ADR/0002.md#evidence) |
| [0003](ADR/0003.md) | Session | A store-capacity guard replaces the byte budget | accepted | implemented | [Source](../../crates/relate-geo-child/src/session.rs) · [Evidence](ADR/0003.md#evidence) |
| [0004](ADR/0004.md) | Routing | One SEGMENT per traversable direction, with per-mode flags | accepted | implemented | [Source](../../docs/conventions.md) · [Evidence](ADR/0004.md#evidence) |
| [0005](ADR/0005.md) | Routing | Computed routes are RoutePath; Route stays with GTFS | accepted | implemented | [Source](../../docs/conventions.md) · [Evidence](ADR/0005.md#evidence) |
| [0006](ADR/0006.md) | Routing | Overture connectors are :Connector:Junction | accepted | implemented | [Source](../../extensions/overture-to-graph/src/theme/transportation.rs) · [Evidence](ADR/0006.md#evidence) |
| [0007](ADR/0007.md) | Import | ring is allowed for remote reads, behind the remote feature | accepted | implemented | [Source](../../Cargo.toml) · [Evidence](ADR/0007.md#evidence) |
| [0008](ADR/0008.md) | Convention | The convention change ships as 0.2.0, before the first tag | accepted | implemented | [Source](../../Cargo.toml) · [Evidence](ADR/0008.md#evidence) |
| [0009](ADR/0009.md) | Extensions | Raw --where fragments stay, and are validated | accepted | implemented | [Source](../../crates/relate-geo-child/src/ident.rs) · [Evidence](ADR/0009.md#evidence) |
| [0010](ADR/0010.md) | Import | Remote reads use a synchronous HTTP range reader, not object_store | proposed · maintainer review pending | implemented | [Source](../../crates/relate-geo-io/src/remote.rs) · [Evidence](ADR/0010.md#evidence) |
| [0011](ADR/0011.md) | Routing | osm-to-graph --network defaults to all | proposed · maintainer review pending | implemented | [Source](../../extensions/osm-to-graph/src/lib.rs) · [Evidence](ADR/0011.md#evidence) |
| [0012](ADR/0012.md) | Routing | Overture access rules for other vehicle classes are counted, not applied | proposed · maintainer review pending | implemented | [Source](../../extensions/overture-to-graph/src/network.rs) · [Evidence](ADR/0012.md#evidence) |
| [0013](ADR/0013.md) | Import | overture-to-graph has no default vertex cap | proposed · maintainer review pending | implemented | [Source](../../extensions/overture-to-graph/package/extension.json) · [Evidence](ADR/0013.md#evidence) |
| [0014](ADR/0014.md) | Browser | The browser reads remote GeoParquet over fetch, and decodes zstd through zstd-sys's wasm shim | proposed · maintainer review pending | implemented | [Source](../../crates/relate-geo-web/src/remote.rs) · [Evidence](ADR/0014.md#evidence) |
| [0015](ADR/0015.md) | Browser | geo-enrich, geo-route and geo-describe run in the browser bridge | proposed · maintainer review pending | implemented | [Source](../../crates/relate-geo-web/src/lib.rs) · [Evidence](ADR/0015.md#evidence) |
| [0016](ADR/0016.md) | Browser | Curated browser stores ship as packs, loaded part by part | proposed · maintainer review pending | implemented | [Source](../../examples/tools/dump_pack.py) · [Evidence](ADR/0016.md#evidence) |
| [0017](ADR/0017.md) | Examples | A Python helper reads the convention with Cypher of its own | proposed · maintainer review pending | implemented | [Source](../../examples/py/spatially_relate/__init__.py) · [Evidence](ADR/0017.md#evidence) |
| [0018](ADR/0018.md) | Browser | The agent runs on a model inside the browser tab | proposed · maintainer review pending | implemented | [Source](../../web/src/agent.ts) · [Evidence](ADR/0018.md#evidence) |
| [0019](ADR/0019.md) | Convention | Features may live in a local coordinate frame | proposed · maintainer review pending | implemented | [Source](../../docs/conventions.md) · [Evidence](ADR/0019.md#evidence) |
| [0020](ADR/0020.md) | Examples | Examples may call a hosted model with the reader's own key | proposed · maintainer review pending | implemented | [Source](../../examples/bench/harness.py) · [Evidence](ADR/0020.md#evidence) |
| [0021](ADR/0021.md) | Extensions | Ship spatial commands in a standalone Cargo workspace | accepted | implemented | [Source](../../Cargo.toml) · [Evidence](ADR/0021.md#evidence) |
| [0022](ADR/0022.md) | Convention | Pair a representative point with one WKT geometry | accepted | implemented | [Source](../../docs/conventions.md) · [Evidence](ADR/0022.md#evidence) |
| [0023](ADR/0023.md) | Import | Bundle SQLite for native GeoPackage reads | proposed · maintainer review pending | implemented | [Source](../../Cargo.toml) · [Evidence](ADR/0023.md#evidence) |
| [0024](ADR/0024.md) | Import | Keep feature identity stable across retries and windows | proposed · maintainer review pending | implemented | [Source](../../crates/relate-geo/src/model.rs) · [Evidence](ADR/0024.md#evidence) |
| [0025](ADR/0025.md) | Session | Build summaries and run records from the same write counts | proposed · maintainer review pending | implemented | [Source](../../crates/relate-geo-child/src/run.rs) · [Evidence](ADR/0025.md#evidence) |
| [0026](ADR/0026.md) | Enrichment | Preserve the direction of spatial predicates in self-joins | proposed · maintainer review pending | implemented | [Source](../../extensions/geo-enrich/src/lib.rs) · [Evidence](ADR/0026.md#evidence) |
| [0027](ADR/0027.md) | Routing | Measure street routes between snapped junctions | proposed · maintainer review pending | implemented | [Source](../../crates/relate-geo/src/network.rs) · [Evidence](ADR/0027.md#evidence) |
| [0028](ADR/0028.md) | Transit | Aggregate a service day and make the timetable optional | proposed · maintainer review pending | implemented | [Source](../../extensions/gtfs-to-graph/src/lib.rs) · [Evidence](ADR/0028.md#evidence) |
| [0029](ADR/0029.md) | Browser | Serve stories and personal imports from one static app | accepted | implemented | [Source](../../web/vite.config.ts) · [Evidence](ADR/0029.md#evidence) |
| [0030](ADR/0030.md) | Browser | Give one tab ownership of the browser stores | proposed · maintainer review pending | implemented | [Source](../../web/src/store/lock.ts) · [Evidence](ADR/0030.md#evidence) |
| [0031](ADR/0031.md) | Browser | Keep basemap and place search separate from graph data | proposed · maintainer review pending | implemented | [Source](../../web/src/map.ts) · [Evidence](ADR/0031.md#evidence) |
| [0032](ADR/0032.md) | Browser | Limit the data held for multi-pass Overture imports | proposed · maintainer review pending | implemented | [Source](../../crates/relate-geo-web/src/overture.rs) · [Evidence](ADR/0032.md#evidence) |
| [0033](ADR/0033.md) | Browser | Read self-contained GeoPackage uploads with SQLite in WebAssembly | proposed · maintainer review pending | implemented | [Source](../../Cargo.toml) · [Evidence](ADR/0033.md#evidence) |
| [0034](ADR/0034.md) | Browser | Expose the nine shared spatial commands as an npm package | proposed · maintainer review pending | implemented | [Source](../../browser/index.js) · [Evidence](ADR/0034.md#evidence) |
| [0035](ADR/0035.md) | Browser | Describe each spatial store with a managed Relate ontology | proposed · maintainer review pending | implemented | [Source](../../browser/ontology/index.js) · [Evidence](ADR/0035.md#evidence) |
| [0036](ADR/0036.md) | Import | Import selected Overture layers and join building parts by GERS ID | proposed · maintainer review pending | implemented | [Source](../../extensions/overture-to-graph/src/theme/features.rs) · [Evidence](ADR/0036.md#evidence) |
| [0037](ADR/0037.md) | Routing | Preserve source road evidence separately from routing decisions | proposed · maintainer review pending | implemented | [Source](../../extensions/overture-to-graph/src/network.rs) · [Evidence](ADR/0037.md#evidence) |
| [0038](ADR/0038.md) | Extensions | Account for directed features and physical road coverage separately | proposed · maintainer review pending | implemented | [Source](../../extensions/geo-describe/src/lib.rs) · [Evidence](ADR/0038.md#evidence) |
| [0039](ADR/0039.md) | Routing | Measure local and geographic lines by horizontal distance | proposed · maintainer review pending | implemented | [Source](../../crates/relate-geo/src/linear.rs) · [Evidence](ADR/0039.md#evidence) |
| [0040](ADR/0040.md) | Routing | Offer query-local positions on directed roads | proposed · maintainer review pending | implemented | [Source](../../crates/relate-geo/src/network/positions.rs) · [Evidence](ADR/0040.md#evidence) |
| [0041](ADR/0041.md) | Enrichment | Separate route encounters from crossing evidence | proposed · maintainer review pending | implemented | [Source](../../crates/relate-geo/src/overlay.rs) · [Evidence](ADR/0041.md#evidence) |
| [0042](ADR/0042.md) | Browser | Load raster analysis separately and bound tile reads | proposed · maintainer review pending | implemented | [Source](../../crates/relate-geo-raster/src/lib.rs) · [Evidence](ADR/0042.md#evidence) |
| [0043](ADR/0043.md) | Browser | Plan and control reads per browser operation | proposed · maintainer review pending | implemented | [Source](../../browser/execution.js) · [Evidence](ADR/0043.md#evidence) |
| [0044](ADR/0044.md) | Enrichment | Publish derived geographic assertions by complete partition | proposed · maintainer review pending | implemented | [Source](../../extensions/geo-enrich/src/reconcile.rs) · [Evidence](ADR/0044.md#evidence) |
| [0045](ADR/0045.md) | Convention | Ship the expanded graph convention and browser archive as 0.4.0 | proposed · maintainer review pending | implemented | [Source](../../Cargo.toml) · [Evidence](ADR/0045.md#evidence) |
| [0046](ADR/0046.md) | Extensions | Share spatial queries across native commands, MCP and browser workers | proposed · maintainer review pending | implemented | [Source](../../crates/relate-geo/build.rs) · [Evidence](ADR/0046.md#evidence) |
| [0047](ADR/0047.md) | Browser | Publish the tested browser archive to npm and GitHub | proposed · maintainer review pending | implemented | [Source](../../.github/workflows/ci.yml) · [Evidence](ADR/0047.md#evidence) |
| [0048](ADR/0048.md) | Enrichment | Use the stored longitude interval for geographic joins | proposed · maintainer review pending | implemented | [Source](../../docs/conventions.md) · [Evidence](ADR/0048.md#evidence) |
| [0049](ADR/0049.md) | Examples | Load notebook maps on demand with local widget assets | proposed · maintainer review pending | implemented | [Source](../../examples/site/_maps.py) · [Evidence](ADR/0049.md#evidence) |
| [0050](ADR/0050.md) | Enrichment | Expose the exact inverse of covers as coveredBy | proposed · maintainer review pending | implemented | [Source](../../crates/relate-geo/src/predicate.rs) · [Evidence](ADR/0050.md#evidence) |
| [0051](ADR/0051.md) | Extensions | Bound rejection reports independently of import windows | proposed · maintainer review pending | implemented | [Source](../../crates/relate-geo/src/rejections.rs) · [Evidence](ADR/0051.md#evidence) |
| [0052](ADR/0052.md) | Examples | Retain source changes outside the working graph | proposed · maintainer review pending | implemented | [Source](../../examples/py/spatially_relate/history.py) · [Evidence](ADR/0052.md#evidence) |
| [0053](ADR/0053.md) | Geometry | Compute bounded geometry derivatives without changing stored features | proposed · maintainer review pending | implemented | [Source](../../crates/relate-geo/src/derivatives/mod.rs) · [Evidence](ADR/0053.md#evidence) |
| [0054](ADR/0054.md) | Examples | Export a warehouse graph for simulation only | proposed · maintainer review pending | implemented | [Source](../../examples/tools/warehouse_handoff.py) · [Evidence](ADR/0054.md#evidence) |
| [0055](ADR/0055.md) | Routing | Report route assumptions and distinguish declared coverage from observed bounds | proposed · maintainer review pending | implemented | [Source](../../extensions/geo-route/src/diagnostics.rs) · [Evidence](ADR/0055.md#evidence) |
| [0056](ADR/0056.md) | Routing | Enforce stored via-node turns across an ordered journey on request | proposed · maintainer review pending | implemented | [Source](../../crates/relate-geo/src/network/turns.rs) · [Evidence](ADR/0056.md#evidence) |
| [0057](ADR/0057.md) | Routing | Use explicit per-fix evidence to bound track transitions | proposed · maintainer review pending | implemented | [Source](../../crates/relate-geo/src/network/matching.rs) · [Evidence](ADR/0057.md#evidence) |
| [0058](ADR/0058.md) | Routing | Keep surveyed entrance links separate from proximity | proposed · maintainer review pending | implemented | [Source](../../extensions/geo-route/src/access.rs) · [Evidence](ADR/0058.md#evidence) |
| [0059](ADR/0059.md) | Routing | Join bounded entrance walks to a service day with private timetable updates | proposed · maintainer review pending | implemented | [Source](../../extensions/geo-route/src/access/service.rs) · [Evidence](ADR/0059.md#evidence) |
| [0060](ADR/0060.md) | Interoperability | Publish immutable GeoParquet snapshots with a directed relationship table | proposed · maintainer review pending | implemented | [Source](../../examples/py/spatially_relate/exchange.py) · [Evidence](ADR/0060.md#evidence) |
| [0061](ADR/0061.md) | Interoperability | Verify municipal collection pages before publishing a GeoJSON snapshot | proposed · maintainer review pending | implemented | [Source](../../examples/py/spatially_relate/collections.py) · [Evidence](ADR/0061.md#evidence) |
| [0062](ADR/0062.md) | Interoperability | Stage bounded source revisions and review regional invalidations | proposed · maintainer review pending | implemented | [Source](../../examples/py/spatially_relate/updates.py) · [Evidence](ADR/0062.md#evidence) |
| [0063](ADR/0063.md) | Interoperability | Keep field sample provenance and gaps through offline preparation | proposed · maintainer review pending | implemented | [Source](../../examples/py/spatially_relate/observations.py) · [Evidence](ADR/0063.md#evidence) |
| [0064](ADR/0064.md) | Browser | Provision a separate local-only field viewer under a versioned service worker | proposed · maintainer review pending | implemented | [Source](../../examples/field/app/sw.js) · [Evidence](ADR/0064.md#evidence) |
| [0065](ADR/0065.md) | Browser | Activate verified field editions with one writer and a separate observation journal | proposed · maintainer review pending | implemented | [Source](../../examples/field/app/vault.mjs) · [Evidence](ADR/0065.md#evidence) |
| [0066](ADR/0066.md) | Browser | Keep local inspection evidence immutable and reconcile a bounded file outbox | proposed · maintainer review pending | implemented | [Source](../../examples/field/app/evidence.mjs) · [Evidence](ADR/0066.md#evidence) |
| [0067](ADR/0067.md) | Interoperability | Mask private run references and constrain local MCP import grants | proposed · maintainer review pending | implemented | [Source](../../crates/relate-geo-child/src/privacy.rs) · [Evidence](ADR/0067.md#evidence) |
| [0068](ADR/0068.md) | Interoperability | Evaluate one compact training geofence behind a trusted gateway | proposed · maintainer review pending | implemented | [Source](../../examples/field/sensor/rule.c) · [Evidence](ADR/0068.md#evidence) |
| [0069](ADR/0069.md) | Browser | Bound the field inspection graph and optional feature pages | proposed · maintainer review pending | implemented | [Source](../../examples/field/app/app.mjs) · [Evidence](ADR/0069.md#evidence) |
| [0070](ADR/0070.md) | Interoperability | Constrain the native gateway rehearsal to an immutable local projection | proposed · maintainer review pending | implemented | [Source](../../extensions/geo-route/examples/field_gateway.rs) · [Evidence](ADR/0070.md#evidence) |
| [0071](ADR/0071.md) | Browser | Require a known persistence state and explicit assisted training for volatile storage | proposed · maintainer review pending | implemented | [Source](../../examples/field/app/capabilities.mjs) · [Evidence](ADR/0071.md#evidence) |
| [0072](ADR/0072.md) | Interoperability | Carry software notices within the closed host format and record example provenance | proposed · maintainer review pending | implemented | [Source](../../crates/relate-geo-child/src/session.rs) · [Evidence](ADR/0072.md#evidence) |
| [0073](ADR/0073.md) | Import | Import Overture addresses as Address points matched exactly | proposed · maintainer review pending | implemented | [Source](../../extensions/overture-to-graph/src/flatten.rs) · [Evidence](ADR/0073.md#evidence) |
| [0074](ADR/0074.md) | Import | Attach table attributes to stored features by key | proposed · maintainer review pending | implemented | [Source](../../extensions/geo-import/src/lib.rs) · [Evidence](ADR/0074.md#evidence) |
| [0075](ADR/0075.md) | Extensions | Release the ten extensions under one tag with a commit-pinned installer | proposed · maintainer review pending | implemented | [Source](../../.github/workflows/release.yml) · [Evidence](ADR/0075.md#evidence) |
| [0076](ADR/0076.md) | Interoperability | Package the MCP adapter, Python helper and agent skill for their own installers | proposed · maintainer review pending | implemented | [Source](../../mcp/pyproject.toml) · [Evidence](ADR/0076.md#evidence) |
| [0077](ADR/0077.md) | Geometry | Treat raster longitude as periodic and accept global grids | proposed · maintainer review pending | implemented | [Source](../../crates/relate-geo-raster/src/lib.rs) · [Evidence](ADR/0077.md#evidence) |
| [0078](ADR/0078.md) | Geometry | Weight zonal statistics by cell area on request | proposed · maintainer review pending | implemented | [Source](../../crates/relate-geo-raster/src/stats.rs) · [Evidence](ADR/0078.md#evidence) |
| [0080](ADR/0080.md) | Enrichment | Join features at least 180° wide by cutting them where the other side is not | proposed · maintainer review pending | implemented | [Source](../../crates/relate-geo/src/wide.rs) · [Evidence](ADR/0080.md#evidence) |
| [0081](ADR/0081.md) | Browser | Read Zarr grids with a small dependency-free browser module | proposed · maintainer review pending | implemented | [Source](../../browser/zarr.js) · [Evidence](ADR/0081.md#evidence) |
| [0082](ADR/0082.md) | Geometry | Stack raster slices along named axes and reduce over one in the kernel | proposed · maintainer review pending | implemented | [Source](../../crates/relate-geo-raster/src/axes.rs) · [Evidence](ADR/0082.md#evidence) |
| [0083](ADR/0083.md) | Import | Import normalised parcels with an eleventh extension | proposed · maintainer review pending | implemented | [Source](../../extensions/parcel-to-graph/src/lib.rs) · [Evidence](ADR/0083.md#evidence) |
| [0084](ADR/0084.md) | Import | Normalise parcel sources in a Python pipeline outside the extension | proposed · maintainer review pending | implemented | [Source](../../parcels/pipeline/conform.py) · [Evidence](ADR/0084.md#evidence) |
| [0085](ADR/0085.md) | Import | Store land parcels as one label with stacks and separate records | proposed · maintainer review pending | implemented | [Source](../../docs/conventions.md) · [Evidence](ADR/0085.md#evidence) |
| [0086](ADR/0086.md) | Interoperability | Publish parcels by licence class and never a person's name | accepted | planned | [Source](../../docs/parcel-data-policy.md) · [Evidence](ADR/0086.md#evidence) |
| [0087](ADR/0087.md) | Interoperability | Host parcel releases on Cloudflare R2 with a Source Cooperative mirror | accepted | planned | [Source](../../parcels/schema/release.md) · [Evidence](ADR/0087.md#evidence) |
| [0088](ADR/0088.md) | Import | Publish parcel releases from the pipeline, with the pointer last | proposed · maintainer review pending | implemented | [Source](../../parcels/pipeline/release.py) · [Evidence](ADR/0088.md#evidence) |
| [0089](ADR/0089.md) | Browser | Decode Zstandard and Blosc in JavaScript files loaded on demand | proposed · maintainer review pending | implemented | [Source](../../browser/zstd.js) · [Evidence](ADR/0089.md#evidence) |
| [0090](ADR/0090.md) | Import | Withhold sensitive text before writing public parcel files | proposed · maintainer review pending | implemented | [Source](../../parcels/pipeline/conform.py) · [Evidence](ADR/0090.md#evidence) |
| [0091](ADR/0091.md) | Import | Probe the next parcel vintage and share source downloads within a harvest | proposed · maintainer review pending | implemented | [Source](../../parcels/pipeline/fetch.py) · [Evidence](ADR/0091.md#evidence) |
| [0092](ADR/0092.md) | Import | Prepare census boundaries and names one region at a time | proposed · maintainer review pending | implemented | [Source](../../parcels/pipeline/areas.py) · [Evidence](ADR/0092.md#evidence) |
| [0093](ADR/0093.md) | Import | Build county parcel stores by running the installed extensions | proposed · maintainer review pending | implemented | [Source](../../parcels/pipeline/store.py) · [Evidence](ADR/0093.md#evidence) |
| [0094](ADR/0094.md) | Import | Dispatch parcel operations manually and seal harvests before staging | proposed · maintainer review pending | implemented | [Source](../../parcels/operations.py) · [Evidence](ADR/0094.md#evidence) |
| [0095](ADR/0095.md) | Import | Expose parcel release permissions and define removal when no rows remain | proposed · maintainer review pending | implemented | [Source](../../parcels/schema/release.md) · [Evidence](ADR/0095.md#evidence) |
| [0096](ADR/0096.md) | Import | Generate a parcel catalogue locally and rehearse a synthetic city tour | proposed · maintainer review pending | implemented | [Source](../../parcels/catalogue.py) · [Evidence](ADR/0096.md#evidence) |
| [0097](ADR/0097.md) | Import | Limit Wisconsin parcel number exceptions to reviewed county formats | proposed · maintainer review pending | implemented | [Source](../../parcels/schema/parcel.md) · [Evidence](ADR/0097.md#evidence) |
| [0098](ADR/0098.md) | Import | Retain removal aliases for overlapping INSPIRE authority files | proposed · maintainer review pending | implemented | [Source](../../parcels/pipeline/inspire.py) · [Evidence](ADR/0098.md#evidence) |
| [0099](ADR/0099.md) | Import | Reserve New Brunswick release keys for assessment accounts | proposed · maintainer review pending | implemented | [Source](../../parcels/sources/ca/nb/assessment.json) · [Evidence](ADR/0099.md#evidence) |
| [0100](ADR/0100.md) | Import | Keep verified stores across protected batches of one parcel release | proposed · maintainer review pending | implemented | [Source](../../parcels/operations.py) · [Evidence](ADR/0100.md#evidence) |
| [0101](ADR/0101.md) | Browser | Load live Overture tiles and replay the landing page graph | proposed · maintainer review pending | implemented | [Source](../../web/src/landing/ingest.ts) · [Evidence](ADR/0101.md#evidence) |
| [0102](ADR/0102.md) | Import | Resolve public elevation and optical surveys during preparation | proposed · maintainer review pending | implemented | [Source](../../terrain/catalog.py) · [Evidence](ADR/0102.md#evidence) |
| [0103](ADR/0103.md) | Geometry | Prepare bounded metric windows with GDAL and PROJ outside the runtime | proposed · maintainer review pending | implemented | [Source](../../terrain/projected.py) · [Evidence](ADR/0103.md#evidence) |
| [0104](ADR/0104.md) | Geometry | Expose ellipsoidal controls and convergence in the preparation frame | proposed · maintainer review pending | implemented | [Source](../../terrain/frame.py) · [Evidence](ADR/0104.md#evidence) |
| [0105](ADR/0105.md) | Geometry | Measure sampled terrain horizons and prepare resumable height grids | proposed · maintainer review pending | implemented | [Source](../../crates/relate-geo-raster/src/horizon.rs) · [Evidence](ADR/0105.md#evidence) |
| [0106](ADR/0106.md) | Import | Verify bounded ArcGIS revisions and retain native vector evidence | proposed · maintainer review pending | implemented | [Source](../../terrain/vectors.py) · [Evidence](ADR/0106.md#evidence) |
| [0107](ADR/0107.md) | Geometry | Stage versioned regional layers and shared terrain lattices | proposed · maintainer review pending | implemented | [Source](../../terrain/atlas.py) · [Evidence](ADR/0107.md#evidence) |
| [0108](ADR/0108.md) | Geometry | Bound skyline surveys and preserve validity in optical composites | proposed · maintainer review pending | implemented | [Source](../../terrain/skyline.py) · [Evidence](ADR/0108.md#evidence) |
| [0109](ADR/0109.md) | Geometry | Generate registered paper coordinates, contours and masked profiles | proposed · maintainer review pending | implemented | [Source](../../terrain/cartography.py) · [Evidence](ADR/0109.md#evidence) |
| [0110](ADR/0110.md) | Import | Prepare public land, vegetation and atmospheric windows off the runtime path | proposed · maintainer review pending | implemented | [Source](../../terrain/land.py) · [Evidence](ADR/0110.md#evidence) |
| [0111](ADR/0111.md) | Geometry | Measure swept discs against versioned metric layers | proposed · maintainer review pending | implemented | [Source](../../browser/footprints.js) · [Evidence](ADR/0111.md#evidence) |
| [0112](ADR/0112.md) | Import | Keep historical fire reports separate from annual burn severity | proposed · maintainer review pending | implemented | [Source](../../terrain/history.py) · [Evidence](ADR/0112.md#evidence) |
| [0113](ADR/0113.md) | Browser | Import parcels from a release in the browser with the importer's own checks | accepted | implemented | [Source](../../crates/relate-geo-web/src/parcels.rs) · [Evidence](ADR/0113.md#evidence) |
| [0114](ADR/0114.md) | Enrichment | Use the signed geodesic area to choose the enclosed pole | proposed · maintainer review pending | implemented | [Source](../../crates/relate-geo/src/longitude.rs) · [Evidence](ADR/0114.md#evidence) |
| [0115](ADR/0115.md) | Import | Keep New Jersey parcel numbers that end in QFARM or CONDO | proposed · maintainer review pending | implemented | [Source](../../parcels/schema/parcel.md) · [Evidence](ADR/0115.md#evidence) |
| [0116](ADR/0116.md) | Import | Release the presumed parcel sources of Montana and Ohio | proposed · maintainer review pending | implemented | [Source](../../parcels/operations.py) · [Evidence](ADR/0116.md#evidence) |

`status` tracks review. `availability` tracks implementation. An implemented proposal still needs a maintainer decision. Check the linked code and tests for current behavior.

Records 0002–0009 capture the eight [remediation decisions](../../relate-spatial-remediation-plan.md) accepted on 2026-11-21. Records 0021–0032 backfill earlier design choices, so ID order differs from decision date. The original [session budget](ADR/0001.md) is historical. The [capacity guard](ADR/0003.md) replaced it.

## Query the graph

Run these commands from the repository root with the [Relate CLI](https://github.com/relatedb/relate/releases/tag/v1.7.0). Read-only queries open the Markdown files directly. No server or import step is needed.

List the records and read one in full. Keep the inner quotes around the ID to preserve its leading zeros.

```sh
relate query --database docs/adr --snapshot-format markdown --read-only --mode jsonl \
  'MATCH (a:ADR) RETURN a.name, a.title, a.status, a.availability ORDER BY a.name'

relate query --database docs/adr --snapshot-format markdown --read-only --mode jsonl \
  --param 'id="0004"' 'MATCH (a:ADR {name: $id}) RETURN a.title, a.body'
```

Before changing routing, trace which decisions rely on directed street segments. Then find the records that govern a specific file.

```sh
relate query --database docs/adr --snapshot-format markdown --read-only --mode jsonl \
  'MATCH (a:ADR)-[r]->(:ADR {name: "0004"}) RETURN a.name, a.title, type(r) ORDER BY a.name'

relate query --database docs/adr --snapshot-format markdown --read-only --mode jsonl \
  --param 'file="extensions/geo-route/src/lib.rs"' \
  'MATCH (a:ADR) WHERE $file IN a.governs RETURN a.name, a.title ORDER BY a.name'
```

Find implemented proposals awaiting review or follow a replacement back to the original decision.

```sh
relate query --database docs/adr --snapshot-format markdown --read-only --mode jsonl \
  'MATCH (a:ADR {status: "proposed", availability: "implemented"}) RETURN a.name, a.area, a.title ORDER BY a.name'

relate query --database docs/adr --snapshot-format markdown --read-only --mode jsonl \
  'MATCH (a:ADR)-[:SUPERSEDES]->(b:ADR) RETURN a.name, a.title, b.name, b.title'
```

## Add a record

Write an ADR before merging a change to the convention, a hard rule in [AGENTS.md](../../AGENTS.md), a dependency outside pure Rust, a new network or filesystem capability, or a default that changes stored data or route semantics. A fix that restores documented behavior needs no ADR.

1. Read the related decisions and inspect the current code. Close writable vault sessions before editing the Markdown.
2. Use the next four-digit ID above the highest file in [ADR/](ADR/). Keep the filename, quoted `name`, heading and index in sync. Never reuse an ID. Regenerate the index with `python3 tests/check_adr.py --refresh` and review the diff.
3. Create `ADR/NNNN.md` from the template below. Choose an existing area where possible. List the repository paths the decision governs and link the evidence for each one.
4. Add only relevant typed links. Include ordinary relative links to the same records for readers on GitHub. Add a row to the index and run the checks below.

```markdown
---
type: ADR
name: "NNNN"
title: "Short decision title"
status: proposed
area: routing
availability: planned
governs:
  - extensions/geo-route/src/lib.rs
DEPENDS_ON:
  - "[[ADR/0004]]"
---

# ADR NNNN — Short decision title

## Context

What constraint or measurement prompted the choice?

## Decision

What should the project do?

## Reason

Why does it fit? Discuss alternatives where useful.

## Consequences

What changes for users? Which costs and limits follow?

## Evidence

[Routing implementation](../../../extensions/geo-route/src/lib.rs) · [ADR 0004](0004.md)
```

## Review and replace

- `DEPENDS_ON` points to a prerequisite. `REFINES` adds detail to a decision that still applies. `SUPERSEDES` points from a replacement to the earlier decision.
- Begin with `status: proposed`. Only a maintainer can mark a record `accepted` or `rejected`. Record `decided: "YYYY-MM-DD"` and `decided_by: maintainer` with the review. Use `"not recorded"` for an unknown historical date or decider. Omit both fields on proposals.
- Preserve accepted decisions. When a replacement is accepted, mark the older decision `superseded`, retain its original metadata and body, and link to the replacement. For a partial change, identify which parts still apply.
- Set `availability` independently to `planned`, `implemented` or `historical`.

## Verify

Run [the vault checks](../../tests/check_adr.py) with Python 3 and the Relate CLI on your path. They open the graph read-only, check each note against the index and the files it governs, and verify that typed links resolve. To inspect the ontology, run the second command.

```sh
python3 tests/check_adr.py
relate query --database docs/adr --snapshot-format markdown --read-only --mode jsonl 'CALL db.ontology.get()'
```

The [vault configuration](relate.yaml) enables ontology preview. Commit only Markdown, `relate.yaml` and `ontology.yaml` in this vault. Keep generated indexes, locks, logs and local state out of Git.
