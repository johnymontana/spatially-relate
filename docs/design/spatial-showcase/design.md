# Design: spatial-showcase

## Destination

**A new top-level `examples/` directory holds (1) a showcase web app that loads prebuilt
spatial knowledge-graph stores into the browser through `@relate/relate-wasm` and lets
visitors explore them on a map and in Cypher, and (2) a collection of executed Python
notebooks using `relate-db` against the same prebuilt stores, from first queries to
integrations with the wider geospatial Python ecosystem — the "art of the possible" for
spatially-relate.**

## Scope

- `examples/` top-level directory: the showcase web app, the notebook collection, the
  dataset build tooling, and the prebuilt stores' artifacts.
- Showcase web app: a **new app** under `examples/` (the existing `web/` stays the minimal
  import demo), with static hosting/deploy wiring in scope.
- Prebuilt datasets (six):
  1. **PDX 15-minute city** — downtown Portland: Overture places + buildings + streets,
     walk-shed isochrones, `IN_WALKSHED` enrichment, per-building amenity scores. The
     flagship.
  2. **PDX multimodal transit** — TriMet GTFS + street network in one store: stops,
     routes, transfers, earliest-arrival.
  3. **H3 multi-dataset fusion** — unrelated Overture themes compared on one hexagon
     lattice.
  4. **Admin containment hierarchy** — Overture divisions: place → neighbourhood → city →
     county → state as pure traversal.
  5. **Tiny fixture stores** — the committed `fixtures/` data (buildings/zoning/POIs) for
     fast offline demos and tests.
  6. **Cadastral parcels** — US state/county property records imported from shapefiles
     (source to be pinned; NAD83-shapefile handling is a 0.2 feature worth showing).
- Notebook integrations (all five): GeoPandas/Shapely core round-trip; lonboard/deck.gl
  interactive maps; folium/ipyleaflet + contextily; H3 + networkx/osmnx graph analytics;
  DuckDB/GeoParquet interchange.

## Out of scope

- Extending or changing the existing `web/` app.
- New extension packages or engine features — this feature only *uses* shipped 0.2
  surfaces (plus `relate-db` and `@relate/relate-wasm` as published).
- In-browser `geo-enrich`/`geo-route` — enriched and routed results reach the browser only
  as precomputed data inside the replay scripts.

## Analysis

What exists today, from reading the repo and the published Relate surfaces:

- **The product to showcase.** Nine shipped extension packages (`geo-import`,
  `geo-enrich`, `geo-inspect`, `geo-describe`, `osm-to-graph`, `gtfs-to-graph`,
  `overture-to-graph`, `geo-route`, `geo-export`) plus the `web/` browser app. The 0.2
  convention (`docs/conventions.md`) is the contract every store follows: `loc`/`geom`/
  `geomType`/`bbox`, WGS 84, WKT, geodesic measures, fixed network/transit/run shapes.
- **Recorded material to draw from.** `docs/recipes/` has seven run recipes with recorded
  output (Overture import, buildings+zoning adjacency, walk-sheds, 15-minute-city scoring,
  admin containment, multimodal TriMet GTFS + streets, H3 fusion, browser import) and five
  more patterns documented but not yet recorded (redistricting dual graph, single-egress
  neighbourhoods, POI conflation, GPS-trace snapping, Overture release diff).
- **The browser surface is narrower than the CLI.** `crates/relate-geo-web` (the wasm
  bridge) covers *inspect, import, export* only — `geo-enrich`, `geo-route` and
  `geo-inspect` never shipped as web features (explicitly out of scope for
  `spatial-web-import`). Enrichment and routing results can therefore only appear in the
  browser as **precomputed data**, not as live computations.
- **`@relate/relate-wasm` 1.2.0 (npm, verified).** `new RelateDb()` (in-memory) and
  `RelateDb.open("opfs://<name>")` (durable, dedicated-worker only, single-segment names).
  `executeScript` replays multi-statement scripts. **There is no API to open a store from
  shipped bytes/snapshot** — a preloaded browser store must be (a) replayed from Cypher
  through `executeScript`, (b) re-imported through the bridge's import pipelines from
  bundled source data (import-only datasets only), or (c) written into OPFS slot files
  directly (undocumented engine internals, fragile). OPFS stores are a `relate/<name>/`
  directory of a catalog + 64 slots.
- **`relate-db` 1.2.0 (PyPI, verified; import name `relate`).** DB-API-style embedded
  engine: `relate.connect(":memory:")`, a **directory store** (WAL + Parquet shards — the
  same on-disk format the CLI uses), a single `.rl` file, and `read_only=True`. Optional
  pandas/arrow extras (`cursor.to_df()`, `cursor.to_arrow()`). So a store built once with
  the CLI extensions can be committed or generated and opened directly from a notebook.
- **Host capacity limit.** The relate host holds the store in memory; a 2.6M-node-region
  timetable hit ~6 GB (README known limits). Preloaded showcase stores must be sized for a
  browser tab and a laptop notebook kernel — tens of thousands of nodes, not millions.
- **Repo conventions for docs/artifacts.** `docs/` holds the convention, ADRs (one file
  per decision, index README), recipes, benchmarks. Design artifacts follow the existing
  `docs/design/<slug>/` pattern established by gbuild.

Sibling in-flight work (from the `spatial-web-import` gbuild store, read-only): that
feature shipped the `web/` app and the bridge; its deferred items (CI wiring for the wasm
build, hosting/deployment, GeoPackage-in-browser, enrich/route in-browser) are known
boundaries this feature should respect or deliberately pick up.

## Decisions

### D1 — Browser preload is Cypher replay, not snapshot injection or re-import

Preloaded browser stores are shipped as generated Cypher scripts (one per dataset) and
replayed through `RelateDb.executeScript` into the OPFS store on first visit. Chosen
because relate-wasm 1.2.0 exposes no snapshot-from-bytes API (verified against the
published package: in-memory, OPFS open, `execute`/`executeScript` only); replay uses only
the public API, is deterministic, and the script itself is a readable artifact. Ruled out:
in-browser re-import from bundled source data (cannot reproduce enrichment/routing results
— the bridge has no enrich/route); direct OPFS slot-file injection (undocumented engine
internals, breaks on any engine format change).

### D2 — The showcase is a new app under `examples/`, with static hosting

`web/` remains the minimal import demo. The showcase gets its own app under `examples/`
and deploy wiring (static hosting) is part of the feature, not deferred.

### D3 — Six datasets, all built by the CLI extensions out-of-band

The six stores listed in Scope are built with the shipped CLI packages, then converted to
browser replay scripts (D1) and shipped as directory stores for the notebooks.

### D4 — Notebook ecosystem breadth: all five proposed integrations

GeoPandas/Shapely, lonboard/deck.gl, folium/ipyleaflet + contextily, H3 + networkx/osmnx,
DuckDB/GeoParquet interchange. The notebooks are the "art of the possible" surface and
breadth is the point.

## Open questions

1. **Build pipeline and what git holds** — are built stores / replay scripts committed,
   generated at site-build time, or both (scripts committed, stores regenerated)? Where
   does dataset rebuild sit (script, CI, nightly)?
2. **Replay-script generation mechanism** — a Python dumper over `relate-db` reading a
   built store, a small Rust dump command in this repo, or something relate already ships?
3. **Showcase app shape** — dataset switcher + map + console + guided narrative "tours"
   (prebuilt queries with prose)? Which static host (GitHub Pages fits the repo)?
4. **Notebook format and honesty** — classic `.ipynb` executed in CI with committed
   outputs, marimo, or Quarto? How are they kept executable as versions move?
5. **Cadastral source** — which county/state parcel dataset (Portland/Multnomah? Oregon
   statewide? other) — pin one, or leave to a plan-time research node?
