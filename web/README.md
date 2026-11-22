# web/ — spatial web import

A Vite + TypeScript + MapLibre GL app that runs the spatially-relate
pipelines in the browser. Dragging a local file onto the map imports it
through the `relate-geo-web` wasm bridge (`crates/relate-geo-web`) into a
Relate store that lives in a dedicated worker with `opfs://` persistence
(`@relate/relate-wasm`, `RelateDb.open("opfs://spatial-web-import")`), so
a reload keeps everything imported.

## Run it

```sh
npm ci
npm run dev      # http://localhost:5199
```

or build and serve the production bundle:

```sh
npm ci && npm run build
npm run preview  # http://localhost:5199
```

`predev`/`prebuild` (`scripts/ensure-bridge.mjs`) copy the bridge's
wasm-bindgen package into `src/gen/`, building it with
`wasm-pack build --target web` in `../crates/relate-geo-web` when it is
missing — so the first run needs Rust and wasm-pack (see the repository
AGENTS.md).

## What it does

- **Import** — drop a file anywhere on the map (or click the dropzone):
  `.geojson`, `.csv` (WKT), `.shp` with its `.shx`/`.dbf`/`.prj`
  sidecars from the same drop, `.fgb`, `.parquet`, `.gpx`, `.pbf` (OSM)
  and `.zip` (GTFS) — the eight byte-readable input kinds. The run
  summary (the stored `GeoImportRun` record) shows in the panel.
- **Remote import** — pull public data over `fetch` without downloading
  whole files: Overture `places` or `buildings` (any release, `latest`
  included) for a drawn area, or any `https://` GeoParquet/GeoJSON URL.
  Parquet is read with HTTP range requests — footers first, then only
  the row groups intersecting the area.
- **Map** — imported features render as one GeoJSON layer, re-read from
  the store through the bridge's `exportStore` (fill / line / circle by
  geometry kind), including after a reload.
- **Graph view** — the store's nodes and relationships on an NVL canvas
  (`@neo4j-nvl/base` + `@neo4j-nvl/interaction-handlers`), over the map
  (the **Graph view** toolbar button toggles it). Clicking a node opens
  the same inspector as a map click; leaving the view destroys the NVL
  instance and its interaction handlers.
- **Basemap** — a PMTiles vector basemap under the features, over the
  `pmtiles://` protocol (built with `@protomaps/basemaps`, light flavor,
  with the English label layers). The Layers panel points it at another
  archive: a `pmtiles://` (or plain `https://`) URL, or a local
  `.pmtiles` file. An unreachable archive falls back to the blank
  background — the status line reports it and the app keeps working.
- **Console** — run any Cypher against the store; results render as a
  table with the engine's write stats underneath.
- **Export** — buttons download the store as GeoJSON (one merged
  FeatureCollection) or CSV (one file per label), produced by the
  bridge's `exportStore`.

## Picking the import area

A remote import needs an area (a bbox or a polygon). Pick it one of
three ways; the current one is painted in yellow on the map and named in
the panel:

- **Draw bbox** — drag a rectangle on the map.
- **Draw polygon** — click vertices on the map; a click near the first
  vertex closes the ring.
- **Find a place** — search a place name (Nominatim); the map flies to
  it and its bounding box becomes the area.

Esc cancels a draw in progress; **Clear area** drops the picked one.
With an area set, **Import Overture** runs the `overture-to-graph`
pipeline for the chosen theme and release; **Import URL** passes the
area's bbox as geo-import's `--bbox`. A remote read without a bbox is
refused — the CLI's own rule, surfaced as the status line ("a remote
read needs --bbox").

The base map starts from the pinned Protomaps v4 OpenStreetMap archive
on Source Cooperative (`DEFAULT_BASEMAP_URL` in `src/map.ts`), with
glyphs from `https://cdn.protomaps.com/fonts/pbf/…` — both send
`access-control-allow-origin: *` and answer range requests (the
`build.protomaps.com` daily archives do not, so the browser cannot read
them). It falls back to a blank background when the archive is
unreachable — no tile server is needed for the rest of the app, which
works fully offline.

## One store, one tab

The OPFS store's sync access handles are exclusive, so only one tab of
the app can hold the store at a time. Ownership is coordinated with the
Web Locks API (`src/store.ts`): the owning tab holds the
`spatial-web-import-store` lock for as long as it uses the store. A
second tab that finds the lock held does not touch the store — it shows
a "store held by another tab" overlay with a **take over** button.
Taking over asks the owner over a BroadcastChannel to release the store
(the owner terminates its worker — its OPFS handles go with it — and
answers), then steals the lock (`steal: true`, so a hung owner cannot
block it after a 2 s wait). The previous owner shows "store lost" in
its status bar; reload it to use the app there again.

## Browser checks (headless e2e)

```sh
npm run test:smoke
```

drives the app in a real browser (Playwright, using the installed Google
Chrome; if Chrome is absent, `npx playwright install chromium` and drop
`channel: "chrome"` from `playwright.config.ts`). From a clean checkout,
`npm ci` is enough — the `predev` hook builds the wasm bridge, using
`scripts/wasm-ar.sh` as the archiver on macOS (ADR 0014). The suite
(`test/`):

- **smoke** — imports `../fixtures/downtown-buildings.geojson`, asserts
  the run summary reports `complete` and the map layer holds the four
  features, runs `MATCH (n:Feature) RETURN count(n)` in the console, then
  reloads the page and asserts the nodes and the layer are still there —
  the OPFS persistence check.
- **convention** — the same import, then a Cypher query asserting each
  `:Feature` carries the full node shape of `docs/conventions.md` (`key`,
  `loc`, `geom`, `geomType`, `bbox`).
- **overture** — imports Overture `theme=places` for a one-block bbox
  (the real public bucket over range requests) and asserts `:Place`
  nodes exist in the store.
- **export** — clicks Download GeoJSON and parses the downloaded
  FeatureCollection.

- **export** — clicks Download GeoJSON and parses the downloaded
  FeatureCollection.
- **shell** — the status bar's viewport readout follows a pan; the layer
  list toggles an imported label on and off.
- **basemap** — the style carries the pinned `pmtiles://` source on
  load, at least one tile request to the default archive succeeds and no
  console error names its origin, and an unreachable basemap URL falls
  back to the blank background with the failure in the status line.
- **graph view** — after the fixture import, the graph view renders the
  store's nodes (the 4 `:Feature` nodes plus the run record) and
  leaving it destroys the NVL instance.
- **store lock** — a second tab shows the held-by-another-tab overlay;
  its take-over makes the second tab ready while the first reports it
  lost the store.

The page exposes a small `window.__app` handle (`featureCount`,
`lastSummary`, `query`, `setArea`, the `map`, `graphNodeCount`,
`graphNodeLabels`) for the assertions.
