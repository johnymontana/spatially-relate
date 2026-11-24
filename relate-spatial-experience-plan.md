# Spatial experience plan: the workbench, the atlas and the lab

Status: **Proposed**, 2026-11-23. Follows `spatial-web-import` (merged), `web-gis-upgrade` and
`spatial-showcase` (both unmerged). Nothing here is built yet.

## Decisions taken (2026-11-23)

The owner settled the open decisions of §13 before implementation began. Where a section
below still describes the earlier recommendation, this list wins.

1. **Base.** Both feature branches were merged to `main` first; work happens on
   `feature/spatial-experience`, committed per verified unit, not pushed.
2. **One app, on GitHub Pages, no backend.** The Workbench and the Atlas are one app in
   `web/` with two entry points (stories and workbench). `examples/app/` folds into it. The
   import bridge loads on demand. Curated stores are still built by the CLI in the deploy
   job and shipped as static replay scripts.
3. **The agent runs on an in-browser model.** No external model API and no API key: the
   model's weights are fetched once and inference runs in the tab. §9.1's Claude-hosted
   design does not apply. A small local model is weaker at free-form Cypher than a hosted
   one, so the tool surface leans on typed tools over raw Cypher.
4. **Local coordinate frames are allowed** for indoor data. This is a convention change and
   needs its ADR and a version decision before the robotics milestone merges.
5. **Python helper** stays in-repo under `examples/py/` (the default; not raised).
6. **Scope.** Milestones in order, as far as they go, reporting as each lands.

## Progress

State of the branch `feature/spatial-experience` on 2026-11-23. Every "done" row has tests
that pass locally; the list after the table says what is not built.

| Milestone | State |
| --- | --- |
| M0 bridge: `enrich`, `route`, `describe` in wasm, and an in-memory `Router` | Done (ADR 0015). Spike 1 passed |
| M0 one app: `examples/app` folded into `web/`, static, served from a sub-path | Done. The production build was served from a GitHub-Pages-style sub-path by a plain static server and exercised: 50 MB in all, no file over 13 MB |
| M0 store packs: curated stores load part by part | Done (ADR 0016). Spike 4: the script format could not ship `pdx` at all (150 MB, unanchored matches). The pack is 23 MB, opens in ~9 s, reopens in ~4 s |
| M0 render path: MapLibre 6 with an interleaved deck.gl overlay | Done. Spike 3: the overlay renders on the globe projection (checked without world-scale data) |
| M1 the graph on the map: A1 relationship layers, A2 expand from the inspector, A4 flow maps, B3 the morph, layer styling with legends, E1 extrusion, E3 globe | Done. The morph is a deck.gl graph in map space laid out with d3-force, not NVL (spike 2 not needed) |
| M2 the Build tab: C1 live reach, C2 the search played back, routes, enrich with a dry run | Done. The router lives in the store worker (a band query takes tens of ms), not a separate compute worker |
| M3 the Time tab: D1 the service day, D2 the space-time cube | Done |
| M4 tours direct the view (camera, layers, styling, a highlight, a tool); deep links and embed mode | Done for the walk-shed, transit, cross-domain and fixtures tours |
| M5 `examples/py/spatially_relate` (ADR 0017) and notebooks 09 to 12 | Done; their code cells execute against the built stores. The site has since been rendered with Quarto 1.11 with every notebook executed, and each page looked at |
| M6 the Ask tab on an in-browser model | Built (ADR 0018): WebLLM over WebGPU, a typed tool loop, a read-only guard. Run for real in headless Chrome: the 1B model loads and acts but answered the test question wrongly in four runs; the 3B default did not finish downloading here, so its quality is unverified |
| M7 robotics | Local frames are in the convention (0.3) and implemented in the kernel, `geo-import`, `geo-route` and `geo-describe` (ADR 0019), with a warehouse fixture, end-to-end and wasm tests, and notebook 12 on a package-built store. The second series put frames into `geo-enrich`, `geo-export` and `geo-inspect` too, lifted the `--simplify-m` refusal and made `geo-route` catch a longitude and latitude on a framed network where it can. The app draws a framed store as a floor plan (`web/src/frames.ts`): the committed `warehouse` store has a story, live reach and route on its lanes, and its three-robot plan plays in the Time tab |

Built after the table above was first written (2026-11-23, later the same day), each with
browser tests on the committed packs unless it says otherwise:

| Plan item | What exists |
| --- | --- |
| B1 shared selection | One selection by label and key: a lasso on the map, shift-click, a result row; the map rings it, the result table marks it, the graph view opens on it |
| B2 geo-pinned graph | The graph view grows from the selection (or from the map in view) and opens pinned to the map, with a switch to topology alone. It no longer shows the store's first 1,500 nodes |
| B4 the legend is a graph | The Layers tab opens on the schema drawn as a graph; a click shows or hides a layer |
| B5 containment as nesting | An icicle over a hierarchy held inside one label (`PART_OF`); hover outlines, click selects |
| B6 lineage | The run records as a pipeline; a run shows only the layers it names; a story on the fixtures store walks it |
| A5 dual graph | A relationship layer coloured by a numeric property is weighted by it, as an arc or a line; used for rooms (warehouse) and countries (borders) |
| C3 route explainer | The junctions a route's search expanded, drawn under the path with their count. Alternatives side by side and the `ROUTE_STEP` strip are not built |
| C4 predicate preview | `geo-enrich --dry-run` names the first 300 pairs it found; the Build tab draws them before anything is written |
| C5 hexagon fusion | Two labels counted per H3 cell, cells as tall as one and coloured by the other, with resolution stepping. The legend is a sentence, not a bivariate swatch |
| C7 what-if closure | Close the street nearest a click in the network in memory; reach and route recompute; cut-off junctions are marked. Nothing is written |
| D3 the breathing isochrone | Reach by transit from a stop at the clock's time, by an earliest-arrival scan in the tab, with a bar per hour of the day. It is computed live, not precomputed with `geo-route --mode transit`, and there are no small multiples |
| D2 the earliest-arrival path in the cube | A journey's legs drawn as a path that climbs; reached stops sit at the time they are reached |
| F1 search that draws | A name search (a scan, not a full-text or vector index); hits sized by how well they match; one click selects them all for the graph view |
| Recipes as buttons | One: the walk-shed recipe on the open store, each run listed as it lands |
| Share | Camera, layers, styling and the console's query in the URL hash; a query that writes is not run |
| Scroll-driven stories, gallery | A story's prose scrolls and drives the view; each story card has a picture (`npm run gallery`) |
| Stories | New: Borders (Natural Earth, a committed 0.3 MB pack), A robot's building (the warehouse), How this store was built. The hexagon story is on the hexagon tool; the Portland transit story gained the reach and the journey |
| M7 the app's view of a frame | A store in a local frame is drawn as a floor plan; `geo-enrich`, `geo-export` and `geo-inspect` know frames (ADR 0019) |
| M5 the Lab | Notebooks 01 to 08 rewritten on the helper; `GraphMap` (an anywidget with a selection traitlet); new notebooks 13 routing lab, 14 Arrow and DuckDB, 15 geo-semantic search, 16 moving things, 18 an agent with a map, 19 the benchmark; marimo versions of 13 and 15; a kernel-free page that runs Cypher on the fixtures pack; a gallery page. All execute, and the whole site renders with Quarto 1.11 (`quarto render examples/site --execute`); each page's outputs were looked at in a browser and seven faults fixed (figures cut off at the column, watermarked basemaps, a widget that failed beside pydeck, a page too heavy for Quarto to write) |
| §9.2 MCP recipe, §9.3 benchmark | `docs/recipes/mcp-agent.md`; `examples/bench` (66 questions, ground truth, a scorer, five arms). The three model arms have **not been run**: there was no API key (ADR 0020) |

Added on 2026-11-23/24, after the table above:

| Plan item | What exists |
| --- | --- |
| Overture in the tab, all four themes | `importOverture` reads `transportation` and `divisions` as well, running `overture-to-graph`'s own passes over fetched byte ranges. Run in a real browser tab against the bucket: a few blocks' street network in about 20 s (after about 300 MB of file footers), which the Build tab then routes on; a divisions chain in about 9 s. An area planning more than 192 MiB of row groups is refused |
| D3 small multiples | One miniature map per hour under the reach's bars, on one extent |
| §7.2 real-data stories | One way out (Paradise, California: OpenStreetMap through `osm-to-graph`, CAL FIRE hazard zones), Where the trace really went (a public OSM GPS trace, Berkeley), Drawing districts (Multnomah County's census tracts, two plans), Same place, two names (Overture places against OpenStreetMap points). Each has a store build, a story, a recorded recipe and a browser test; their packs are built, not committed |
| Rasters and a GNN | Notebook 17 (Copernicus GLO-30 onto the streets, checked against USGS 10 m, slope-aware routing) and notebook 20 (the streets' line graph in PyTorch Geometric against a graph-blind baseline and a no-learning neighbour vote) |
| Live page | Observable JS cells, with a small map of the result |
| Gallery thumbnails | One per notebook, taken from the rendered site by `examples/tools/site_thumbs.mjs` |
| CI | `ci.yml` has run green on GitHub, the browser suite and the site build included |

Not built, from the sections below:

- **M1:** A7 origin-destination bundles and B7 the embedding plane (both stretch).
- **M2:** C3's alternatives side by side and the `ROUTE_STEP` strip; C6 (stretch); the
  bivariate legend of C5; the query workspace (completion, saved queries, parameters bound
  to the map); the Build panel generated from the package manifests; more than one recipe
  button; a store export the app can load as a story; the store picker with a capacity
  meter.
- **M3:** D4 the release diff (stretch).
- **M4:** the two interactive tools §7.2 mentions: painting districts and a match-review
  mode. The stories are complete without them; `docs/recipes/redistricting.md` and
  `docs/recipes/conflation.md` say what each would need. "Open in Workbench" and "open in
  notebook" links on a step.
- **M5:** a notebook on the robot's memory; `uv run` dependency headers. Notebook 15's
  embedding is a lexical stand-in and notebook 16's trajectory is synthetic. Spike 6
  (Pyodide) not run.
- **M6:** F2 agent attention; exporting a conversation as a tour; `show`, `fly_to`,
  `geocode`, `isochrone` and `enrich` as tools of the in-browser agent. **The benchmark's
  three model arms have not been run**: no API key was available.
- **M7:** exploration on a lattice. A georeferenced frame is placed on the basemap and
  tested, but no curated store shows one.
- **Known defects, not fixed:**
  - In a store built with `gtfs-to-graph --max-trips` (the `pdx` store) the `WAIT` chain
    has gaps: 47,113 relationships where an unbroken chain would have 57,889. A Cypher
    traversal over `WAIT` misses connections; `geo-route --mode transit` and the app's
    transit reach are not affected.
  - `geo-route --out` on a framed network writes GeoJSON in the frame's metres without
    saying so in the file.
  - `overture-to-graph --theme transportation --release … --bbox <a box with no segments>`
    errors instead of reporting zero segments (read from the code, not run).
  - `geo-import` reads a GPX track as one line: its fixes are not importable as points
    without rewriting them as waypoints.
  - `osm-to-graph` has no label flag and no points-only mode, and reads only tagged nodes
    as places.
- **Untested:** `site.yml` (the deploy: it now installs GDAL, CPU torch and more, and
  builds every store, two of which download a 631 MB and a 244 MB OpenStreetMap extract)
  has never run. The h3-fusion pack is not built here, so its story's new directives were
  only checked for syntax.

This plan expands the three places a person meets a spatially-relate store outside the CLI:

| Working name | Path | Job | Today |
| --- | --- | --- | --- |
| **Workbench** | `web/` | Bring your own data: import, build a graph from it, analyse, export | Import + one-colour map + console; toolbar, PMTiles basemap, inspector and an NVL overlay sit unmerged on `feature/web-gis-upgrade` |
| **Atlas** | `examples/app/` | Curated stores and guided stories | Store switcher, six text tours, console, blank basemap; unmerged on `feature/spatial-showcase` |
| **Lab** | `examples/notebooks/`, `examples/site/` | Python: `relate-db` with the geospatial and ML stack | Eight Quarto notebooks, mostly on the toy `fixtures` store; unmerged on the same branch |

The aim is to move all three from "it works" to "this is what a spatial graph is for", with
visualization of the graph *as* a spatial object at the centre, and agents and robots treated
as real users of the store.

## 1. What is missing today

Read from the code on `main` and the two feature branches.

1. **The graph is not on the map.** Both apps draw nodes only. No relationship is ever drawn
   unless it is a `SEGMENT` exported as a line. The NVL graph view is a separate force layout
   with no tie to geography and no shared selection with the map.
2. **The browser cannot build a graph.** The wasm bridge exposes `inspect`, `importFile`,
   `importOverture`, `importUrl` and `exportStore`. `geo-enrich` and `geo-route` never
   reached the browser, so the step that turns features into relationships only happens on
   the CLI. In-browser Overture is limited to `places` and `buildings`, so a street network
   in the tab has to come from a dropped `.pbf`.
3. **Rendering is one GeoJSON source in one colour.** The Workbench re-exports the whole
   store through `exportStore` after each import; the Atlas paints `LIMIT 2000` nodes. No
   data-driven styling, no per-label layers in the Atlas, no 3D, no legend.
4. **Tours do not move the map.** A tour step is prose plus one query. Most steps return
   aggregates, so the map stays as it was. There is no camera, no layer choice, no highlight.
5. **Time is stored and never shown.** `StopTime`, `RIDE`, `WAIT`, `departsS`, `REACHABLE.cost`
   and `headwaySeconds` are all in the `pdx` store. Nothing animates.
6. **The notebooks repeat themselves and stay small.** Each one redefines `read_features`;
   most run on `fixtures`; there is no graph widget, no reactive control, no write-back.
7. **Two apps, two copies.** `worker.ts`, the store client, the map setup and the console
   table exist twice with small differences.
8. **No agent or robotics story.** The engine has MCP, vector and full-text search; the
   repo has an agent skill. None of it is shown against spatial data.

## 2. What the expansion should prove

Five claims. Every feature below serves one of them; a feature that serves none is cut.

1. **A relationship is a geometry too.** `IN_WALKSHED`, `NEAREST_NODE`, `TRANSFER`,
   `NEXT_STOP` and `WITHIN` can be drawn, filtered and styled like any layer.
2. **One store, two projections.** The same nodes sit at their coordinates on a map and in
   a topology diagram, with one selection shared between them, and you can watch one turn
   into the other.
3. **The tab is a full client.** Import, enrich, route and query with no server, on data
   pulled by range request from a public bucket, persisted in OPFS.
4. **Space, time and meaning meet in one query.** A point index seek, a timetable
   traversal and a vector search can sit in the same Cypher statement, and the result is
   one picture.
5. **Geometry precomputed into relationships is what agents and robots need.** A language
   model is poor at point-in-polygon and good at following edges. A store that has already
   turned geometry into traversal makes spatial questions a lookup.

## 3. Shape of the work

```
            ┌────────────── shared kit (npm workspace: web/packages/*) ──────────────┐
            │ store-client   worker, OPFS, Web Locks, replay, paged + columnar reads │
            │ map-kit        MapLibre + deck.gl overlay, layer registry, styling     │
            │ graph-kit      NVL view, geo-pinned layout, shared selection           │
            │ tour-kit       step schema, camera, layer and highlight directives     │
            └───────┬───────────────────────┬──────────────────────────┬─────────────┘
                    │                       │                          │
              Workbench (web/)        Atlas (examples/app)     graph-map widget (anywidget)
                    │                       │                          │
                    └── relate-geo-web ─────┘                  Lab notebooks + Quarto site
                        (wasm bridge: import, export,
                         + enrich, route, describe, layer reads)
```

Two rules shape this:

- **One visualization component, three hosts.** The map-and-graph view is built once in
  TypeScript and runs in the Workbench, in the Atlas, and inside notebooks as an anywidget.
  A notebook cell and an Atlas tour step should be able to show the identical view.
- **Store worker and compute worker are separate.** OPFS sync handles are exclusive and
  `@relate/relate-wasm` is single-threaded, so a long route computation in the store worker
  blocks every query. The compute worker holds no database handle: it receives a network
  snapshot once, answers routing calls from memory, and sends results back for the store
  worker to write.

## 4. Foundation (M0)

### 4.1 Land what exists

Merge `feature/web-gis-upgrade`, then `feature/spatial-showcase`. Both are complete,
tested units; building on unmerged branches would compound drift. The showcase design
doc's "Out of scope: extending `web/`" ends with this plan.

### 4.2 Extract the shared kit

An npm workspace under `web/packages/` with the four packages in the diagram. The Atlas
moves to depend on it; `examples/app/src/{worker,client,map,geo}.ts` and their `web/src`
twins collapse into one implementation. The Playwright suites of both apps are the
regression net and must pass unchanged.

### 4.3 Extend the bridge

New `relate-geo-web` exports, each a thin wrapper over the package crate so the hard rules
hold without new work (Cypher stays in `statements.rs`; counts come from the engine; every
run ends in `Session::finish` and stores its run record):

| Export | Wraps | Notes |
| --- | --- | --- |
| `enrich(db, optsJson)` | `geo-enrich` | Its deps (`relate-geo`, `relate-geo-child`, `geo`, `h3o`) are pure Rust |
| `route(db, optsJson)` | `geo-route` | Depends on `relate-geo-io`; build it with the same reduced feature set the bridge already uses |
| `describe(db)` | `geo-describe` | Feeds the schema view and the agent's `get_schema` |
| `readLayer(db, optsJson)` | new read statements in `statements/export.rs` | Returns typed arrays (positions, start indices, a property table), windowed by bbox |
| `loadNetwork(db, optsJson)` | `geo-route`'s loader | Serialises the routing graph for the compute worker |
| `RoutingHandle` (compute worker) | `relate-geo` network module | `isochrone`, `path`, `explore` from memory, no store |

`readLayer` replaces whole-store `exportStore` for rendering. It moves the apps'
convention-reading Cypher (today `OVERVIEW_QUERY` and friends in TypeScript) into the
statements module, which is where the rule says it belongs.

### 4.4 Rendering path

- **deck.gl over MapLibre** (`@deck.gl/maplibre`, interleaved) for anything with many
  marks: arcs, extruded polygons, hexagons, trips. MapLibre keeps the basemap, labels and
  small GeoJSON overlays. deck.gl's documentation says the overlay supports MapLibre's
  globe view; confirm it in the spike.
- **Viewport-windowed reads.** A `POINT INDEX` on `loc` per rendered label, and
  `point.withinBBox` in the read statement, so pan and zoom read what is on screen.
- **Level of detail.** Below a zoom threshold a label renders as H3 cell counts (from
  `IN_CELL` when present, otherwise aggregated in the worker), not as features.
- **Store as tile source (stretch).** A `relate://` MapLibre protocol whose handler asks
  the store worker for a tile's bbox and returns MVT. It would make the embedded database
  its own tile server; it depends on the windowed read being fast enough.

### 4.5 Spikes, each with a pass/fail answer

| Question | Pass means |
| --- | --- |
| Do `geo-enrich` and `geo-route` compile to `wasm32-unknown-unknown` inside the bridge? | `wasm-pack test --node` runs a `within` enrichment and an isochrone on `fixtures` |
| Can NVL hold nodes at supplied coordinates and animate between two position sets? | A 2,000-node network morphs between map and force layout at a usable frame rate |
| Does the deck.gl overlay stay registered on MapLibre globe and at pitch? | Arcs stay attached to their endpoints through a globe-to-street zoom |
| How long does a 50k-node replay take, and what dominates? | A number, and a decision on UNWIND batching versus an upstream snapshot API |
| Are `VECTOR INDEX`, `FULLTEXT INDEX` and `SEARCH` present in the wasm build, and at what size do they stay interactive? | A measured ceiling for embedded places in a tab |
| Does `relate-db` install under Pyodide? | Yes or no; it decides whether "live" notebook pages use Python or Quarto OJS cells |
| Can Overture `transportation` and `divisions` be read in the tab by staging the needed row groups in OPFS scratch files and running the passes over local bytes? | A drawn bbox yields a routable `Junction`/`SEGMENT` network without the CLI |

The last spike decides the Workbench's headline: draw a box anywhere, get a routable graph,
and drag an isochrone around it, with no server involved.

## 5. Visualization catalogue

The core of the plan. Each item lists what it reads from the convention, so none needs a
schema change. **Core** items are in the milestones; **stretch** items are ranked in §11.

### A. The graph on the map

| # | View | Reads | Tier |
| --- | --- | --- | --- |
| A1 | **Relationship layers.** Every relationship type is a toggleable layer. A relationship with its own `geom` draws that; one without draws an arc between its endpoints' `loc`, coloured by type, width from a numeric property | any `()-[r]->()` whose ends carry `loc` | Core |
| A2 | **Expand on the map.** Double-click a feature to fetch its one-hop neighbours and fan them out as arcs; again to go deeper; a breadcrumb undoes it | one-hop read by `key` | Core |
| A3 | **Path results.** A query returning a path draws it as a numbered polyline through node locations, with non-spatial hops shown as labelled stubs | `RETURN p` | Core |
| A4 | **Flow map.** `NEXT_STOP` width by `trips`, colour by `headwaySeconds`; `TRANSFER` as short links; animated direction dashes | transit shapes | Core |
| A5 | **Dual graph.** Polygon adjacency drawn centroid to centroid over a choropleth, link width by `sharedBoundaryM` | `geo-enrich --predicate touches` | Core |
| A6 | **Snap lines.** Thin leaders from each feature to its `NEAREST_NODE` junction, showing how far the network is from the thing | `NEAREST_NODE {distanceM}` | Core |
| A7 | **Origin-destination bundles.** `NETWORK_DISTANCE` matrix cells as bundled arcs, filtered by cost | routing matrix | Stretch |

### B. Linked projections

| # | View | What it does | Tier |
| --- | --- | --- | --- |
| B1 | **Shared selection.** One selection set keyed by `(label, key)`. Lasso on the map highlights in the graph and the result table; a click in the graph flies the map | Core |
| B2 | **Geo-pinned graph.** In the graph view, nodes with `loc` sit at their projected position; nodes without (`Route`, `Trip`, run records, categories) float by force, tied by springs to their spatial neighbours | Core |
| B3 | **Morph.** One slider between geographic layout and force layout. The street grid relaxes into a topology diagram; a transit network becomes its line diagram. This is the signature interaction of the project | Core |
| B4 | **The legend is a graph.** The schema (labels and relationship types with counts, from `describe`) drawn as a small graph that doubles as the layer control: click a relationship type to toggle its arc layer, click a label to style it | Core |
| B5 | **Containment as nesting.** The division hierarchy as a zoomable icicle beside the map; hovering a level outlines it; clicking traverses `WITHIN` | Core |
| B6 | **Lineage.** The store's own `GeoImportRun` records as a pipeline graph: which run wrote which labels, in what order, with what counts. Click a run to show only what it wrote | Core |
| B7 | **Embedding plane.** A 2D projection of place embeddings beside the map, brushed together, so semantic clusters and geographic clusters can be compared | Stretch |

### C. Analysis made visible

| # | View | Reads | Tier |
| --- | --- | --- | --- |
| C1 | **Isochrone under the cursor.** Drag the origin; bands redraw from the compute worker's in-memory network | `RoutingHandle` | Core |
| C2 | **Wavefront.** Animate a threshold over `REACHABLE.cost` so the search expands along the streets as a ripple | `(:Junction)-[:REACHABLE {cost}]->(:Isochrone)` | Core |
| C3 | **Route explainer.** A to B with the explored set shaded, alternatives by profile and weight side by side, and the `ROUTE_STEP` sequence as a strip | `RoutePath`, `ROUTE_STEP` | Core |
| C4 | **Predicate preview.** Before an enrichment runs, sample the from and to sets, draw the candidate pairs the predicate would link, and show the count (`--dry-run`) | `geo-enrich` dry run | Core |
| C5 | **Hexagon fusion.** H3 cells extruded by one dataset and coloured by another; a bivariate legend; resolution stepping | `IN_CELL`, lattice mode | Core |
| C6 | **Index or scan.** Run a bbox query with `PROFILE` and light up the candidates the point index returned against the rows that matched | `PROFILE` plan | Stretch |
| C7 | **What-if closure.** Click a segment to close it; the isochrone and the connected components redraw; neighbourhoods that lose their only exit are flagged | compute worker, no write | Core |

### D. Time

| # | View | Reads | Tier |
| --- | --- | --- | --- |
| D1 | **Service day.** Vehicles moving along `RIDE` chains with a time scrubber and play speed | `StopTime`, `RIDE`, `AT` | Core |
| D2 | **Space-time cube.** The time-expanded graph drawn literally: longitude, latitude, and time as height. `RIDE` edges slant, `WAIT` edges rise vertically, an earliest-arrival answer climbs through it. It explains time-expanded routing better than any diagram and nobody else has it | `StopTime`, `RIDE`, `WAIT`, transit `RoutePath` | Core |
| D3 | **The breathing isochrone.** Transit reachability from one stop at each hour of the day, as an animation and as small multiples | `geo-route --mode transit` precomputed per hour | Core |
| D4 | **Release diff.** Two Overture releases in one store with a swipe and an added/removed/changed layer | needs a release property (ADR, §12) | Stretch |

### E. Scale and 3D

| # | View | Tier |
| --- | --- | --- |
| E1 | Buildings extruded by `height`, coloured by any property or by a count over a relationship (amenities within the walk-shed) | Core |
| E2 | Isochrone bands as stacked translucent prisms, so nested bands read at a pitch | Core |
| E3 | Globe at low zoom with great-circle arcs, for the world-scale stores in §7 | Core |
| E4 | Style presets (dark, light, print) and a poster export to PNG and SVG | Stretch |

### F. Meaning

| # | View | Tier |
| --- | --- | --- |
| F1 | **Search that draws.** A full-text or vector search box whose hits appear on the map with their score as size, and whose follow-up traversal ("and the stops within the same walk-shed") is one click | Core |
| F2 | **Agent attention.** Each agent tool call leaves a footprint: the bbox it read, the nodes it touched, the path it followed. Replayed as camera moves, it is the agent's reasoning as a map | Core (M6) |

## 6. Workbench (`web/`)

Beyond the kit and catalogue:

- **Build panel.** Forms for `enrich` and `route` generated from the package manifests
  (the same flag list the CLI takes), with the predicate preview (C4) before any write and
  the stored run record after. A form field that is not a manifest flag cannot exist, which
  keeps the manifest-equals-envelope rule visible in the UI.
- **Layer panel.** One row per label and per relationship type: visibility, colour by
  property (categorical or sequential, with a generated legend), size, extrusion, filter,
  and a zoom range.
- **Query workspace.** A Cypher editor with schema-aware completion, saved queries,
  parameters bound to the map (`$bbox`, `$selection`, `$cursor`), and a result that renders
  as table, map layer, graph or chart depending on what the columns carry.
- **Overture in the tab, all four themes** if the §4.5 spike passes; otherwise a clear
  message that points at the CLI recipe.
- **Recipes as buttons.** Each recorded recipe in `docs/recipes/` becomes a one-click
  sequence on the user's own area: "15-minute score for this bbox" runs import, enrich,
  route and enrich again, showing each run record as it lands.
- **Share.** View state, layer styling and query in the URL hash. A store export as one
  replay script that the Atlas can load, so anything built in the Workbench can become a
  story.
- **Multiple stores.** A store picker over OPFS names, with size and node counts, and a
  capacity meter that reports status `capacity` the way the CLI does.

## 7. Atlas (`examples/app/`)

### 7.1 Tours that drive the view

The step schema grows from `{title, prose, query}` to:

```ts
interface TourStep {
  title: string;
  prose: string;                 // Markdown
  query: string;
  view?: { center: [number, number]; zoom: number; pitch?: number; bearing?: number };
  layers?: LayerDirective[];     // which catalogue views are on, and how styled
  highlight?: string;            // a query whose rows become the selection
  projection?: "map" | "graph" | "morph" | "cube";
  time?: { at?: number; play?: [number, number] };
  interact?: "drag-origin" | "close-segment" | "expand";
}
```

Tours stay committed data, validated in Node by the existing `tours.validate.mjs`. Layout
becomes scroll-driven: prose scrolls on one side, the view responds on the other. Each step
has "open in Workbench" (same store, same view) and "open in notebook" links. An embed
mode (`?tour=…&embed=1`) lets a single tour sit in a blog post or the docs.

### 7.2 Stories

Existing tours are rebuilt on the new schema. New ones are chosen so that each of the
five unrecorded patterns in `docs/recipes/README.md` gets recorded on real data along the
way, which is a product gain independent of the showcase.

| Story | Claim | Catalogue | Data | Recipe it records |
| --- | --- | --- | --- | --- |
| Fifteen minutes (rebuilt) | 3 | C1, C2, E1, E2 | `pdx` | existing |
| One timetable, one graph (rebuilt) | 4 | A4, D1, D2, D3 | `pdx` | existing |
| Parcel to county in one query (rebuilt) | 1, 2 | A3, B3, B5 | `pdx` | existing |
| Hexagons as a join (rebuilt) | 4 | C5 | `h3-fusion` | existing |
| How this store was built | 2 | B6 | any | new |
| One way out | 1, 5 | C7, A1 | an OSM extract of a fire-prone town plus public hazard polygons | single-egress neighbourhoods; first real-data run of `osm-to-graph` |
| Drawing districts | 1, 2 | A5, B1, B3 | Census TIGER tracts for one county | redistricting dual graph. Interactive: paint districts, contiguity and compactness recomputed by Cypher |
| Same place, two names | 4 | F1, B7, A1 | Overture places against OSM POIs | POI conflation, with a match-review mode |
| Where the trace really went | 1 | A6, C3 | a GPX track | GPS traces against the network |
| Borders | 2 | E3, A5, B3 | Natural Earth countries | none; a small, offline, world-scale opener: the shortest chain of land borders between two countries, on a globe that morphs into a graph |
| The robot's building | 5 | A3, B2, D1 | synthetic warehouse (§10) | none |

### 7.3 Loading

Replay stays the mechanism (design D1) unless upstream gains a snapshot-from-bytes API.
Improvements inside D1: UNWIND-batched statements in `dump_replay.py`, a streamed replay
with per-label progress, and the first screen of each tour drawn from a small precomputed
summary so the map is not empty while the store loads.

## 8. Lab (notebooks and site)

### 8.1 A helper package

A small Python package, `examples/py/spatially_relate/`, used by every notebook:

- `features(conn, cypher) -> GeoDataFrame`, `to_geoarrow(...)`, `to_lonboard_layers(...)`,
  `to_networkx(conn, node_label, edge_type)`, `to_pyg(...)`.
- `GraphMap`: the anywidget wrapping the shared kit, so a cell shows the same linked map
  and graph as the apps, with selection traitlets a later cell can read.
- `run(extension, **flags)`: a wrapper over `relate run … --json` that returns the run
  record, so a notebook can enrich and route without leaving Python.

This is read-side convenience plus a subprocess wrapper; it is not the deferred
`geo-enrich-py` package. It does put convention-reading Cypher in Python, which the hard
rule on where Cypher lives does not yet cover. That needs an ADR (§12).

### 8.2 Notebooks

01 to 08 are rewritten on the helper and moved from `fixtures` to `pdx` where the point is
visual. New ones:

| # | Notebook | Shows |
| --- | --- | --- |
| 09 | The graph on the map | `GraphMap`: relationship layers, shared selection, morph, in a cell |
| 10 | A day of transit | Trips animation and the space-time cube with lonboard/deck.gl |
| 11 | Routing lab | Sliders drive `geo-route --no-write --json`; isochrones and routes redraw (a marimo version is the reactive one) |
| 12 | Network science on streets | Betweenness, community detection and articulation points with networkx or rustworkx, written back as properties and mapped |
| 13 | Rasters meet the graph | Sample elevation or canopy from a cloud-optimised GeoTIFF onto segments, then route with `--weight <property>` for a slope- or shade-aware walk |
| 14 | Arrow all the way | `cursor.to_arrow()` to GeoArrow to lonboard with no GeoPandas, and DuckDB spatial joins against the same shards |
| 15 | Geo-semantic search | Embed place names and categories, `CREATE VECTOR INDEX`, then vector `SEARCH` filtered by walk-shed membership in one statement |
| 16 | An agent with a map | Claude with tools over the store (§9), every tool call drawn |
| 17 | Asking a robot's memory | A scene graph in Relate, queried through a Cypher tool (§10) |
| 18 | A fleet as a timetable | Multi-robot routing on a time-expanded graph (§10) |
| 19 | A graph neural network on a city | Export to PyTorch Geometric, predict a held-out property, map the residuals |
| 20 | Moving things | Trajectories snapped to the network; optional live vehicle positions |

### 8.3 Runtimes and the site

- Quarto stays the site (design D8, D10). Each notebook gets a header with inline
  dependency metadata so `uv run` executes it without setup.
- Reactive notebooks (11, 15, 16) also ship as marimo files.
- **Live pages without a kernel.** Quarto supports Observable JS cells. A page can import
  `@relate/relate-wasm` and the shared kit, replay a small store, and run Cypher as the
  reader edits it. This gives the site executable examples whether or not `relate-db` runs
  under Pyodide.
- A gallery index with a rendered thumbnail per notebook and per tour.

## 9. Agents

The pitch is claim 5: precomputed spatial relationships make geometry a traversal, which
is the operation a language model can direct reliably.

### 9.1 "Ask the map" in the Workbench and Atlas

A side panel where a question becomes a visible sequence of tool calls against the
in-browser store.

| Tool | Does | Writes? |
| --- | --- | --- |
| `get_schema` | `describe` output: labels, relationship types, properties, counts | no |
| `read_cypher` | Runs a read statement; rows capped; geometry-bearing rows also go to the map | no |
| `show` | Turns a catalogue view on with styling (arcs for a relationship type, extrusion by a property) | no |
| `fly_to`, `select` | Camera and selection | no |
| `geocode` | Place name to bbox (the existing Nominatim call) | no |
| `isochrone`, `route` | Compute-worker calls with `no-write` | no |
| `enrich` | Proposes an enrichment; the user sees the predicate preview and confirms | yes, on confirm |

Design points:

- The loop runs in the page because the tools are the tab's own store and map. Use the
  Anthropic TypeScript SDK's tool runner with Zod-typed tools, streaming, adaptive
  thinking, and `claude-opus-5-5` as the default model, configurable. Anthropic's hosted
  agent loop (Managed Agents with custom tools) is the alternative if the owner prefers not
  to own the loop; the tool surface is the same either way.
- The user supplies their own API key; it is held for the session and never stored in the
  repository or the store. Calling an external API from the app is a new network
  capability and needs an ADR.
- `read_cypher` must be read-only by construction. The MCP surface already rejects writes
  in its `read_cypher`; the wasm build needs an equivalent guard (upstream ask, §14), with
  `check_fragment`-style refusal of writing keywords as the interim.
- The schema and tool definitions are a stable prompt prefix, so they cache; only the
  conversation varies.
- Every tool call is shown with its Cypher and its timing, and draws its footprint (F2).
  A finished conversation exports as a tour: the agent's steps become `TourStep`s.

### 9.2 Outside the browser

- **MCP recipe.** `relate serve --mcp` over a built `pdx` store gives any MCP client
  `get_schema`, `read_cypher` and `write_cypher`. Record a recipe using it with the repo's
  `skills/spatially-relate` skill, and state what the skill adds over raw Cypher.
- **Notebook 16.** The same tool surface as Python functions over `relate-db`, with the
  Python SDK's tool runner, and `GraphMap` drawing each call.
- **Places as memory anchors.** A short pattern: `(:Observation {text, embedding, at})
  -[:AT]->(:Place)`, then retrieval that combines vector similarity, recency and network
  distance in one statement. It connects this project to graph-based agent memory without
  taking a dependency on any memory framework.

### 9.3 A small spatial question benchmark

Sixty or so questions over `pdx` with ground truth computed by Cypher (counts within a
walk-shed, nearest by network distance, containment chains, earliest arrival). Three arms:
the model alone, the model with `read_cypher` over a store holding only raw features, and
the model with the enriched store. The number that matters is the gap between the last
two: it measures what `geo-enrich` and `geo-route` buy an agent. It is a notebook and a
results table on the site, and it puts a figure on claim 5.

## 10. Robotics

Three demonstrations, in rising order of ambition. All are simulated; none needs hardware.

### 10.1 A robot's map is already this graph

A synthetic warehouse (generated, so it fits the fixtures rule): floors, rooms, aisles,
doors, docks, shelves, charging points. Imported with `geo-import`; `touches` enrichment
links rooms through doors; a navigation network of waypoints and lanes becomes
`Junction`/`SEGMENT` so `geo-route` works unchanged with a custom profile. The result is a
layered scene graph in the style used in robotics research: building, floor, room, place,
object, each layer linked to the next.

Coordinates: the convention is WGS 84 at seven decimals, which is about a centimetre. The
recommended approach keeps the convention intact by georeferencing the building's local
frame (a `Frame` node with an origin and a heading; local `x`, `y`, `z` kept as extra
properties). Allowing true local Cartesian frames would be a convention change and a
major version; it is recorded as a decision for the owner in §13, not assumed.

### 10.2 Asking the scene graph

Notebook 17 and an Atlas story. A language model is given a Cypher tool over the scene
graph and asked planning questions ("which charger can the robot reach without passing the
cold room", "what is on the shelf nearest dock 3"). Recent work reports the same design:
a scene graph kept in a graph database with a Cypher tool, so the model retrieves the
relevant subgraph instead of reading the whole graph in its prompt (arXiv 2510.16643).
What this project adds is that the database is embedded and in-process, so the same store
could sit on the robot, and that the routing and containment relationships are already
materialised by the shipped packages.

### 10.3 A fleet is a timetable

The time-expanded transit model (`StopTime`, `RIDE`, `WAIT`) is the same structure as a
reservation table for multi-robot path finding: a node per place per time step, an edge
for moving, an edge for waiting. Notebook 18 plans several robots through the warehouse so
that no two occupy a lane at once, writes the plans in the transit shape, and the
existing views draw them: the service-day animation (D1) shows the fleet moving and the
space-time cube (D2) shows why the plans do not collide. Reusing the transit shapes for a
second domain is the strongest evidence that the convention generalises.

### 10.4 Exploration on a lattice (stretch)

An occupancy map as an H3 lattice graph: cells with a state of unknown, free or occupied,
linked to their neighbours by lattice mode. A simulated robot explores frontier cells in
the compute worker, writes observations, and the map shows the unknown area shrinking.
The same structure serves coverage planning and search patterns.

Deferred beyond this plan: lane-level road maps (Lanelet2, OpenDRIVE), ROS bag import,
and live robot telemetry.

## 11. Milestones

Sizes are relative (S about a week of focused work, M two to three, L four or more).
M5 can run in parallel with M1 to M3 once M0 lands.

| | Milestone | Contains | Size | Done when |
| --- | --- | --- | --- | --- |
| M0 | Foundation | §4: merge both branches, shared kit, bridge exports, deck.gl path, spikes | L | Both apps run on the kit with their suites green; `enrich` and `route` pass in `wasm-pack test`; every spike has a written answer |
| M1 | The graph on the map | A1 to A6, B1 to B6, E1, E3, layer panel | L | On `pdx`: a relationship type toggles as arcs; a lasso selects in both views; the morph runs on the street network; Playwright asserts each through `window.__app` |
| M2 | Compute in the tab | Build panel, C1 to C5, C7, compute worker, recipes as buttons, Overture themes if the spike passed | L | From an empty store: draw a bbox, import, enrich, drag an isochrone, all offline after the fetch; run records match the CLI's for the same inputs |
| M3 | Time | D1 to D3, E2 | M | The service day plays; the cube shows an earliest-arrival path; both are tour-addressable |
| M4 | Atlas | Tour schema, scroll layout, rebuilt tours, lineage and Borders stories, embed mode, gallery, loading work | M | Every tour step declares a view; the tour validator checks directives; the site deploys |
| M5 | Lab | Helper package, `GraphMap`, notebooks 01 to 08 rewritten, 09 to 15, live OJS pages | L | Notebooks execute in the deploy workflow; `GraphMap` renders in JupyterLab, VS Code and marimo |
| M6 | Agents | §9: panel, MCP recipe, notebook 16, benchmark, F1, F2 | M | A fixed question set runs end to end in the panel with every call drawn; the benchmark table is published |
| M7 | Robotics | §10.1 to 10.3: generator, story, notebooks 17 and 18 | M | The warehouse store builds offline; the fleet plan plays in D1 and D2 |
| M8 | Recorded patterns | The four real-data stories in §7.2 and their recipes | M | Four new rows marked "Run" in `docs/recipes/README.md` |
| M9 | Stretch | In priority order: `relate://` tiles, A7, B7, D4, C6, 10.4, notebooks 19 and 20, E4 | open | each on its own |

If the work has to stop early, M0 to M3 plus the rebuilt tours in M4 is a coherent release:
the graph visible on the map, built in the tab, with time.

## 12. Rules and records

Nothing above relaxes a hard rule. These need an ADR before the change that depends on
them merges:

| ADR | Why it is needed |
| --- | --- |
| Enrichment and routing in the browser bridge | Reverses a recorded out-of-scope; adds the compute worker and its network snapshot |
| Layer reads in the statements module | New read statements and a typed-array result shape |
| Convention-reading Cypher in the Python helper | The rule on where Cypher lives names only the Rust crate today |
| The app calls an external model API | New network capability; key handling |
| Embedding models fetched in the browser or a notebook | New network capability; model weights are not pure Rust and do not ship in the repo |
| A release property on Overture nodes (for D4) | Adds to what an import writes |
| Local frames for indoor data | Only if the owner prefers Cartesian frames to georeferencing (§10.1) |

Things that stay true and should be tested, not assumed: every in-browser run ends through
`Session::finish` and stores its run record; a summary number comes from the engine's
stats; `--where`-style input in the Build panel goes through `check_fragment`; fixtures
added for robotics are synthetic.

## 13. Risks and open decisions

Risks:

- **Tab memory.** The wasm store uses the JSON codec and lives in memory. Embeddings are
  the first thing to break it: embed places only, a few thousand rows, at a small
  dimension, and measure in the spike before promising F1 in the browser.
- **Single-threaded store.** Mitigated by the compute worker; replay and large imports
  still block queries, so both need progress and cancellation.
- **Third-party hosts.** Basemap archive, glyphs, Nominatim and the Overture bucket are
  outside the project's control. Every story must degrade to a blank background and a
  local store, as the Workbench already does.
- **Kit extraction regressions.** Two apps change at once; the existing Playwright suites
  are the guard and should be extended before the move, not after.
- **Scope.** This is several months of work. The milestone order is chosen so each one
  ships something visible on its own.

Decisions for the owner, with a recommendation each:

1. **Merge both feature branches before starting?** Recommended: yes.
2. **Keep two apps on one kit, or fold the Atlas into the Workbench as a mode?**
   Recommended: two apps. They have different first screens and different audiences, and
   "open in Workbench" gives the handoff.
3. **Agent loop in the page, or Anthropic's hosted loop?** Recommended: in the page, since
   every tool acts on the tab's own state.
4. **Indoor coordinates: georeference, or allow local frames?** Recommended: georeference;
   no convention change.
5. **Python helper inside this repo, or published?** Recommended: in-repo under
   `examples/py/` until its surface settles.

## 14. Asks of Relate upstream

None blocks the plan; each removes a workaround.

- Open a wasm store from snapshot bytes, to replace Cypher replay for preloaded stores.
- A read-only execute on `RelateDb`, for the agent's `read_cypher`.
- A second, read-only handle on an OPFS store, so queries do not wait on writes.
- A Pyodide wheel for `relate-db`.
- Columnar (Arrow) results from the wasm build, to skip JSON for layer reads.

## Sources

- deck.gl with MapLibre, including globe: <https://deck.gl/docs/developer-guide/base-maps/using-with-maplibre>, <https://deck.gl/docs/whats-new>
- MapLibre globe view: <https://maplibre.org/roadmap/maplibre-gl-js/globe-view>
- lonboard releases and Pyodide note: <https://github.com/developmentseed/lonboard/releases>, <https://developmentseed.org/lonboard/latest/ecosystem/pyodide/>
- marimo in WebAssembly: <https://docs.marimo.io/guides/wasm/>
- Scene graphs behind a graph database and a Cypher tool: <https://arxiv.org/html/2510.16643>
- Related scene-graph memory work: <https://arxiv.org/pdf/2604.18271>, <https://arxiv.org/html/2512.00565v1>
- In this repository: `docs/conventions.md`, `docs/recipes/README.md`, `crates/relate-geo-web/README.md`, and on `feature/spatial-showcase`, `docs/design/spatial-showcase/design.md`
