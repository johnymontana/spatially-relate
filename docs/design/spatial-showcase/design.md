# Design: spatial-showcase

## Destination

*(open — to be settled in round 1)*

Proposal on the table: a new top-level `examples/` directory holds (1) a showcase web app
that loads prebuilt spatial knowledge-graph stores into the browser through
`@relate/relate-wasm` and lets visitors explore them on a map and in Cypher, and (2) a
collection of executed Python notebooks using `relate-db` against the same prebuilt stores,
from first queries to integrations with the wider geospatial Python ecosystem.

## Scope

*(open)*

## Out of scope

*(open)*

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

*(none settled yet)*

## Open questions

1. **Destination wording** — confirm or sharpen the one-liner above.
2. **Browser preload mechanism** — Cypher replay via `executeScript` vs in-browser
   re-import vs OPFS slot injection (analysis above; recommendation: replay).
3. **Which datasets** — how many stores, which geographies/themes, sized how.
4. **Notebook tooling and runner** — which geospatial Python integrations to feature;
   Jupyter vs marimo; whether notebooks are executed in CI.
5. **Scope edges** — new app under `examples/` vs extending `web/`; static hosting/deployment
   in or out; prebuilt stores committed vs generated at build time.
