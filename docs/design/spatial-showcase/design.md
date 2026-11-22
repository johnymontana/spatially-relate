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

### D5 — Git holds scripts and small data only; datasets are reproducible builds

The repo commits the dataset build tooling and the tiny fixture-derived artifacts; the six
real stores are **not** committed. A documented build (`examples/` build scripts) regenerates
stores and replay scripts from the public sources (Overture bucket, TriMet GTFS, Multnomah
County parcels). Freshness is reproducibility, not committed artifacts.

### D6 — Replay scripts are generated by a Python dumper over relate-db

A tool under `examples/` opens a built directory store with `relate-db` (`read_only=True`)
and emits the dataset's MERGE/CREATE script in stable key order. No new Rust surface, and
the tool itself dogfoods the Python package the notebooks showcase.

### D7 — App shape: guided tours on top of a full explorer

Each dataset gets a narrative tour (prose + prebuilt queries + a map that reacts to query
results); underneath is the explorer: dataset switcher, map, free Cypher console, run
records. The tours are what make it a showcase rather than a demo tool.

### D8 — Notebooks are Quarto `.qmd`

Quarto over plain `.ipynb`/marimo: renders to HTML for the showcase site as well as
staying runnable in Jupyter/VS Code, at the cost of the Quarto toolchain as a dependency.

### D9 — Cadastral dataset is Portland/Multnomah County parcels

Same PDX geography as the flagship, so cross-dataset stories (parcels × walk-sheds ×
transit) are possible. Source is the Portland open parcel shapefiles (portlandmaps.com /
Metro RLIS open data).

### D10 — The showcase site is one Quarto website

The deployed site is a Quarto website project: the `.qmd` notebooks render to HTML pages
inside it, and the Vite map app is built and copied in as static assets. One site, one
deploy — not two artifacts cross-linking.

### D11 — Hosting is GitHub Pages

A GitHub Actions workflow in this repo deploys the built site to GitHub Pages at the
default `<user>.github.io/spatially-relate/` URL.

### D12 — Sizing: the downtown-bbox rule

Every dataset is windowed to roughly the README's downtown Portland bbox
(`-122.70,45.50,-122.64,45.54` or close): one TriMet service day for downtown-serving
routes, parcels windowed to the same bbox, Overture reads bbox'd. Target ≤ ~50k nodes per
store and replay in a few seconds — browser-tab- and notebook-kernel-friendly. Per-dataset
windows live in the build scripts, not in committed prose.

### D13 — Test bar: four layers

1. **Playwright smoke** — headless browser: replay scripts load into relate-wasm, one tour
   query per dataset returns expected counts (mirrors `web/`'s suite).
2. **Hermetic replay validation** — unit tests over the replay scripts (parse, stable-key
   MERGEs, fixture-store counts), no browser, no network.
3. **Notebook execution in CI** — Quarto executes the `.qmd` notebooks in CI. Implication
   of D5 (stores uncommitted): CI must build the datasets first, which needs network pulls
   (Overture, TriMet GTFS, Multnomah parcels) — see open question 1 on how CI splits.
4. **Deploy-preview check** — CI builds the full static site bundle and verifies it loads.

### D14 — CI splits PR / deploy

PR CI runs the cheap, hermetic layers: replay validation, Playwright smoke (fixture-based),
and the site build. The deploy workflow rebuilds the datasets from their network sources,
executes the notebooks, builds the site, and deploys; a scheduled job re-runs the same to
catch data-source drift. PRs stay fast; every deploy is proven end-to-end.

### D15 — Store granularity: one combined PDX store, plus fixtures and H3

Three stores total:

1. **`pdx`** — 15-minute city + multimodal transit + admin containment + cadastral
   parcels, co-located so cross-domain traversal is one Cypher query (a parcel, its
   walk-shed, the stop inside it, the county it sits in). This is the knowledge-graph
   story; Cypher cannot join across connections, so co-location is the point.
2. **`h3-fusion`** — the schema-free comparison story on its own lattice store.
3. **`fixtures`** — the committed tiny stores for fast offline demos and tests.

### D16 — `examples/` layout

```
examples/
  README.md      landing page: what this shows, how to run it
  app/           the Vite + MapLibre showcase app (explorer + tours)
  site/          the Quarto website project (notebooks render into it)
  notebooks/     the .qmd notebooks
  tools/         dataset build scripts + the Python replay dumper
  data/          gitignored: built stores and generated replay scripts
```

## Open questions

*(none — the design is settled pending the human's call)*

## Content outline (guides the decomposition, not a contract)

**Tours (app):** one per store theme — the 15-minute walk-shed, transit in one graph,
hexagon fusion, containment traversal, parcels — plus a cross-domain tour on `pdx`
(a parcel × its walk-shed × the stop inside it × its county).

**Notebooks (site):** 01 first queries on the convention (`relate-db` basics);
02 GeoPandas/Shapely round-trip; 03 lonboard/deck.gl interactive maps; 04
folium/ipyleaflet + contextily basemaps; 05 H3 + networkx/osmnx analytics; 06
DuckDB/GeoParquet interchange; 07 cross-domain knowledge-graph queries on `pdx`;
08 rebuild a dataset yourself (the CLI loop the build scripts automate).
