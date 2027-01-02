# web/ — the spatially-relate app

One Vite + TypeScript + MapLibre GL app, static, with no backend: it serves
from GitHub Pages as plain files. It opens Relate stores in the browser
through `@relate/relate-wasm` (in a dedicated worker, persisted in OPFS)
and does two jobs over them:

- **Stories** — curated stores (downtown Portland, the H3 lattice, the tiny
  fixtures) loaded from generated store packs, with guided tours.
- **Your own data** — the *My data* store: drop a file on the map, pull
  Overture for a drawn area, or import a URL, through the `relate-geo-web`
  wasm bridge (`crates/relate-geo-web`) — the CLI packages' own pipelines,
  compiled to WebAssembly.

Every feature works on every store: the layer panel, the inspector, the
graph view, the Cypher console and the exports are the same whether the
store was loaded from a pack or imported.

## Run it

```sh
npm ci
npm run dev      # http://localhost:5199
```

or build and serve the production bundle (relative asset URLs, so it serves
from any sub-path):

```sh
npm ci && npm run build
npm run preview  # http://localhost:5199
```

`predev`/`prebuild` (`scripts/ensure-bridge.mjs`) copy the bridge's
wasm-bindgen package into `src/gen/`, building it with
`wasm-pack build --target web` in `../crates/relate-geo-web` when it is
missing or older than its Rust sources — so the first run needs Rust and
wasm-pack (see the repository AGENTS.md).

`?store=<id>` opens a store directly (`fixtures`, `pdx`, `h3-fusion`,
`workspace`); without it the app reopens the store this browser used last,
or `fixtures` on a first visit. `?tour=<id>&step=<n>` opens a story at a
step, and adding `&embed=1` leaves only the story and the map, for a page
that frames the app.

## Synthetic parcel city

From the repository root, use Relate 1.7.0 on `PATH`, the Rust workspace and a
Python environment with the [pack tools](../examples/tools/requirements.txt).
The builder installs two local binaries in temporary configuration, imports
one place from the [generated parcels](../fixtures/parcels/README.md) and
links neighbouring footprints. It replaces only the generated pack at
`web/public/stores/parcel-city`. Leave the pack out of source control.

```sh
python3 -m pip install -r examples/tools/requirements.txt
cargo build -p parcel-to-graph -p geo-enrich
python3 examples/tools/parcel_city.py --binaries target/debug
cd web
npm ci
VITE_PARCEL_CITY=1 npm run test:tours
VITE_PARCEL_CITY=1 npm run dev
```

Open [the three-step tour](http://localhost:5199/?tour=parcel-city&step=1).
The browser loads 34 synthetic parcels and 84 neighbour links. The query
checks run in the same WebAssembly engine with no map or external services.
The usual build leaves the story out of the registry.

## Documentation landing page

Open `/demo.html` on the dev server or `app/demo.html` under the [docs site](../examples/site/index.qmd).
Search by name or enter coordinates as `latitude, longitude`. Draw a box or polygon, then change
**Layers** or **Processing**. The opening Portland polygon uses the same live
[Overture loader](src/landing/ingest.ts) as every other selection. It reuses
features for the current drawing when you change an operation. Name searches go
to Nominatim. Coordinate entry skips geocoding.

Select up to 2 km per axis within Web Mercator, on one side of the date line.
A nine-tile limit per theme can require smaller areas at high latitudes.
The default is 40 features per layer, adjustable to 200. Compare loaded and
matching counts in **Layers**. Coverage, tile clipping and sampling affect
results. Routes are illustrative. The **Parcels** layer reads this project's
[parcel release](../docs/parcel-catalogue.md), which covers Wisconsin: start at
**Madison, WI**. See [sources and licences](../docs/design/landing-demo/sources.md).

The [worker](src/landing/worker.ts) builds a fresh in-memory Relate WASM graph,
reads back the full result and releases the database. It leaves the explorer’s
persistent stores untouched. The timer measures database work.

### Explore the graph

Switch among **Paper**, **Night** and **Minimal** basemaps. Compare geography
in **Spatial** with connectivity in **Network** or grouped categories in
**By type**. Hover a numbered group to locate its members on the map. Click
it or zoom in to split it. The ring shows category proportions. Thicker links
can represent multiple relationships or emphasise a route. **Expand nodes**
shows individual nodes. Dense views still simplify links. **Results** and
**Show code** always use the full graph for the selected limits.

### Reproduce a selection

Under **Show code**, **Fetch live data** reruns the selection and spatial
operations against the same Overture release. Parcels are always included as
records, with the `parcel-to-graph` command that imports all of them. Choose **Embed records** to
keep the exact inputs if the release becomes unavailable.

- **JavaScript** runs in the docs browser console. For Node.js 22+, download
  the live `spatial-graph.mjs` with its WASM runtime included. Run
  `node spatial-graph.mjs` or use
  `const { db } = await import("./spatial-graph.mjs")` in a module.
  Call `db.free()` when finished. Embedded-data JavaScript uses the docs runtime.
- **Relate CLI** uses Bash or zsh. We recommend Relate 1.7.0 with the
  [spatial extensions](https://github.com/johnymontana/spatially-relate#install-all-eleven-extensions).
  Live scripts also require Node.js 22+ for the tile reader. Run
  `bash spatial-graph.sh` to create a database in a new temporary directory.
  The script prints the path.
- **Cypher** writes the processed graph directly. Use an empty database.
  `MERGE` can update records with matching keys. For Relate 1.7.0, select
  **Download all** and run `relate query -d ./my-graph < spatial-graph.cypher`.
  This import needs no extensions.

For **Neo4j Aura**, open your instance in [Aura Console](https://console.neo4j.io/),
launch **Query** and connect to the target database. Follow the in-app guide
to paste and run the numbered statements in order. Compare **Verify counts**
with the demo, then run **Preview the graph**. The app never requests database
credentials or uploads the graph. Retain the source notices when sharing data.

## How a store loads

The store registry is `src/registry.ts`.

- A **curated** store is a pack at `public/stores/<id>/` (ADR 0016),
  generated by `examples/tools/build_data.sh` (only the three small
  ones, `fixtures/`, `warehouse/` and `borders/`, are committed): a `manifest.json` and one compressed JSON Lines part per node
  label set and per (start label, relationship type, end label). The worker
  loads a part in batches through `execute` into the OPFS database
  `showcase-<id>`.
- **Parts load on demand.** Opening a store loads what `registry.ts` names
  as its first view (a small pack loads whole). After that a part loads
  when something names it: a story step's query, a layer switched on, a
  statement in the console. For example, Portland initially opens six of
  26 parts in the reviewed snapshot.
- Open **Coverage** to see the local counts against the published graph,
  the required layers inferred from the latest query, download state and
  the source selection. The inspector shows the remaining payload and a
  rough memory allowance for two copies of the decoded input. This is a
  planning estimate. Actual memory includes the database, indexes and map.
- Try `MATCH (n) RETURN count(n)`. A broad query sees only local rows.
  The result keeps its scope at execution time. Choose **Load remaining
  parts**, wait for **Pack counts verified** and run it again. The worker
  checks row counts per part and reconciles node and relationship totals.
  This verifies counts only. Even after loading all 157,352 nodes and
  303,800 relationships, Portland's timetable is still sampled.
- After a failed download, reconnect and retry. If the initial view could
  not open, reload the page. OPFS retains committed batches. The worker
  resumes node parts by key and restarts incomplete relationship parts.
  Reopening requires a readable manifest. A changed snapshot replaces
  the curated store, including local edits to it. Keep personal data in
  the separate workspace.
- The **workspace** (`My data`) is the OPFS database `spatial-web-import`.
  It starts empty and holds whatever is imported into it.

The worker enables Relate's ontology preview. **Layers → Download ontology · JSON**
saves the current store's document. Each curated store uses its complete
[profile](../browser/ontology/profiles.js), including unloaded parts. **My data**
discovers the imported labels, properties and relationship endpoints. You can
inspect the document with `CALL db.ontology.get('json')` in the console.

The wasm bridge is loaded the
first time an import, export, enrich, route or describe is asked for; a
visitor who only reads a story never downloads it. The map's layers are read
with plain Cypher in the worker (`src/store/queries.ts` holds every
statement the app itself issues).

## What it does

- **Layers** — one map layer per label whose nodes carry geometry, and one
  per relationship type that can be drawn: a relationship with its own
  `geom` (a street `SEGMENT`) draws that, one without draws the line
  between its endpoints' `loc` points. Each has a colour, a count and a
  visibility checkbox; a layer that starts hidden is read from the store
  the first time it is shown. A layer's `⋯` opens its style: colour by a
  property (five quantile classes for a number, the seven commonest values
  for anything else, with the legend beside it) and, for polygons, height
  by a numeric one, which stands them up in 3D. **Globe** in the top bar
  switches the map to a sphere.
- **Build** — compute over the open store, in the tab. *Reach*: drop an
  origin and drag it, and the reachability bands follow, computed from the
  street network held in memory (the bridge's `Router`); *Play the search*
  replays it spreading along the streets, and *Store these bands* writes
  them through `geo-route` itself, run record included. *Route*: the
  cheapest path between two draggable points. *Relate*: `geo-enrich`
  between two labels, with a dry-run preview that counts before anything
  is written.
- **Time** — a time-expanded timetable (`StopTime`, `RIDE`, `WAIT`) read
  once into one polyline per trip. *The service day* moves every trip as a
  vehicle with a fading trail under a clock you can scrub and play. *The
  space-time cube* draws the same graph with time as height: rides slant
  upward along the streets, a column stands at every stop the window
  touches, and a journey is a path that only climbs.
- **Ask** — a question answered by a language model running in this tab
  (WebLLM over WebGPU; ADR 0018): no key, no server, nothing leaves the
  browser. The model picks one typed tool per turn — read-only Cypher,
  show a layer, move the map, draw a walk-shed, answer — and every step
  is shown with its query and timing. The first use of a model downloads
  one to two gigabytes, cached afterwards.
- **Floor plans** — a store whose features are in a local frame
  (`docs/conventions.md`, "Local frames": metres from the data's own
  origin, not longitude and latitude) is drawn as a plan. The store worker
  places each frame on the map (`src/frames.ts`) and converts at its
  boundary, so the layers, the inspector, the console's results, the
  routing tools and the Time tab all work on it unchanged: a point picked
  on the plan reaches `geo-route` in the frame's metres. A frame with no
  georeference sits on a blank sheet with a metre grid in place of the
  basemap, and the status bar reads `x, y` in metres under the pointer; a
  georeferenced one (`origin` and `bearingDeg` on its `(:Frame)`) is drawn
  where it is, turned to its bearing, over the basemap. The committed
  `warehouse` store is one: rooms, shelves, a navigation graph the Build
  tab routes on, and a three-robot plan the Time tab plays.
- **What if, and the search itself** — the Build tab's router answers
  from the network in memory, so it can be asked what a change would do.
  **Close a street** takes the one nearest a click out of that network
  (both directions; the store is never written): the reach and the route
  are recomputed without it, the closed street is drawn dashed red, and
  every junction that lost its way to the rest of the network is marked.
  A **route** also shows its search: the junctions A* expanded on the
  way, as faint dots under the path, with how many of the network's that
  was. An enrichment's **Preview** (a dry run) draws the first pairs it
  found as dashed lines before anything is written.
- **Reach by transit** — the Time tab answers "where can a rider be,
  leaving this stop at this time, within this long" from the stored
  timetable and its `TRANSFER`s, with an earliest-arrival scan in the tab
  (`src/transit.ts`; a few milliseconds over 58,000 calls). The stops
  reached are coloured by the time they took, the bars are the same
  question asked at each hour of the service day, and moving the clock
  moves the reach. Under the bars the same thing is drawn as **small
  multiples**: one miniature map per hour, all on one extent, so the reach
  at 07:00 and at 23:00 sit side by side; a click on one sets the clock.
  *Journey to…* draws the legs to one stop; in the
  space-time cube the journey is a path that climbs, and each reached
  stop floats at the time it is reached. Nothing is written
  (`geo-route --mode transit` stores a journey as a `RoutePath`).
- **Search that draws** — a box beside the console finds the names in
  the store as you type. Every hit with a place is drawn, larger the
  better it matches (the name itself, a name that starts with it, a word
  that does, a match inside a word); the table lists them all with the
  same score as a bar. A row selects its node, and one click selects
  every hit — after which the graph view shows how they connect. It is a
  scan over `name`, so it needs no index and works in any store; in a
  pack it searches the parts that are loaded and says how many are not.
- **Hexagons** — two labels that share no key, counted on one H3
  lattice (`src/hexagons.ts`): each cell stands as tall as it holds of
  the first label and is coloured by how many it holds of the second.
  The lattice is `geo-enrich --predicate h3`, run (and recorded) the
  first time a label is asked for at a resolution; changing the
  resolution asks the same question of a finer or coarser one.
- **Recipes as buttons** — *Walk-shed from a point* is
  `docs/recipes/walkshed.md` as one click on the open store: bands
  around the point (`geo-route --mode isochrone --reachable`), every
  feature label joined to them (`geo-enrich --predicate within --type
  IN_WALKSHED`), then the score. Each run is listed as it lands, and
  each left its record in the store.
- **Share** — the view in a link (`src/share.ts`): the store in the
  query string, and in the hash the camera, which layers show, how they
  are coloured and stood up, and the console's query. Opening the link
  restores all of it; the query is run only if it reads (a link never
  writes to a store).
- **The schema is the legend** — the Layers tab opens on the store's
  labels and relationship types drawn as a small graph (`src/schema.ts`),
  each with its count: a label is a circle in its layer's colour, a
  relationship type an arrow. Click either to show or hide its layer;
  what is hidden on the map is faint in the graph. A pack's schema comes
  from its manifest, so it is whole before anything is loaded.
- **How the store was built** — its `GeoImportRun` records as a pipeline
  in the order they ran: the package, what it was run on, what it wrote.
  Click a run to see only the layers its record names; click again to put
  back what was showing.
- **Containment as nesting** — a hierarchy the store holds inside one
  label (`(:Division)-[:PART_OF]->(:Division)`) as an icicle: a row per
  level, each box as wide as what it contains. Hovering outlines the
  division on the map; a click selects and opens it.
- **A dual graph** — a relationship layer coloured by a numeric property
  is also weighted by it, as an arc or as a line: `TOUCHES` coloured by
  `sharedBoundaryM` draws polygon adjacency centre to centre, each link as
  heavy as the boundary the two share.
- **One selection, every view** — a selection is a set of stored nodes,
  by label and `key` (`src/selection.ts`). The **Lasso** draws around
  features to select them, shift-click adds or removes one, and a result
  row that returns a node selects it. The map rings what is selected, the
  result table highlights its rows, and the **graph view** opens on it:
  the selected nodes with everything they are related to. With nothing
  selected the graph view shows what the map has in view — the features of
  its visible layers, the relationships among them, and the nodes that
  have no place of their own (a route, a category) hung on the ones that
  do. It never shows "the first N nodes of the store". By default the
  graph is **pinned to the map**: a located node sits where the map draws
  it (spread by one factor so neighbours do not overlap) and the rest
  float on their relationships; unpin it for topology alone.
- **Graph on the map** — the inspector lists a node's relationships by
  direction, type and the label at the other end, each neighbour a click
  away, and fans them out as arcs. **Morph** takes the relationship layers
  shown in the viewport and blends their graph between where its nodes
  are and where a force layout puts them: geography to topology, on one
  slider.
- **A story scrolls** — an open story is all on the page: every step's
  heading, prose and query, the active one lit. Scrolling the prose
  drives the view: the step that reaches the reading line (a third of the
  way down) runs — its camera, layers, styling, query and tool. A click
  on a heading, Previous and Next still work and bring their step into
  view. The story list is a **gallery**: each card carries a picture of
  its story, taken by `npm run gallery` (a real browser opens each tour at
  its `cover` step; a tour whose pack is not built keeps the picture it
  had).
- **Stories** — tours are committed data (`src/tours/`): ordered steps of
  prose and one Cypher query each, whose rows fill the console table. A
  step can also direct the view (`TourStep` in `src/tours.ts`): where the
  camera goes, which layers show and how they are styled, a second query
  whose geometry is drawn in orange above the store's layers, and a tool
  to run — the morph, the service day, the space-time cube, or a live
  walk-shed. Leaving a step closes its tool.
- **Inspector** — click a feature: the full stored node is read back on its
  `key` (the map feature carries only scalars), or a relationship's
  endpoints and properties.
- **Graph view** — the store's nodes and relationships on an NVL canvas
  over the map (`@neo4j-nvl/base`), capped at 1,500 nodes.
- **Console** — any Cypher against the open store, Cmd/Ctrl+Enter to run.
- **Import** — `.geojson`, `.csv` (WKT), `.shp` with its sidecars, `.fgb`,
  `.parquet`, `.gpkg`, `.gpx`, `.pbf` (OSM) and `.zip` (GTFS) by drop or picker.
  For a GeoPackage, select the feature layer and its graph label. Use a
  distinct label per layer to keep identical primary keys separate. The
  browser opens the SQLite file read-only in memory. Checkpoint any
  write-ahead log and switch to DELETE journal mode before uploading.
  For remote data, import Overture `places`, `buildings`, `transportation` (a street network the
  Build tab can route on at once) or `divisions` (the admin hierarchy the
  area sits in) for a drawn bbox or polygon (or a Nominatim
  place search) over HTTP range requests; any `https://` GeoParquet or
  GeoJSON URL. The run summary (the stored `GeoImportRun`) shows under
  *Last run*. A remote read without an area is refused — the CLI's own rule.
- **Export** — the store as GeoJSON (one merged FeatureCollection) or CSV
  (one file per label), through the bridge's `exportStore`.
- **Basemap** — a PMTiles vector basemap (`@protomaps/basemaps`, dark by
  default; the top bar switches flavor) from the pinned Protomaps v4 archive
  on Source Cooperative, or any `pmtiles://` URL or local `.pmtiles` file.
  An unreachable archive falls back to a blank background and the app keeps
  working offline.

## One set of stores, one tab

OPFS sync access handles are exclusive, so one tab holds the stores at a
time, coordinated with the Web Locks API (`src/store/lock.ts`). A second tab
shows a "held by another tab" overlay with a **take over** button: the owner
is asked over a BroadcastChannel to terminate its worker, then the lock is
stolen (a hung owner cannot block it after a 2 s wait). The previous owner
shows "store lost"; reload it to use the app there again.

## Checks

```sh
npm run test:tours   # every tour query against the committed stores, in Node
npm run test:smoke   # the browser suite (Playwright, the installed Chrome)
```

`test:tours` loads the committed packs (`public/stores/fixtures/`,
`public/stores/warehouse/` and `public/stores/borders/`) into in-memory engines with the worker's own
loader, checks every step's view directives (layer ids, tools, views) and
runs every committed tour query: none may error, and the tours of a
committed store must return rows on it.

PRs run every spec with a fresh CLI import of `fixtures` and the published
`conflation`, `districts`, `one-way-out` and `trace` packs. Run
`node scripts/fetch-stories.mjs` from a clean checkout in `web/` to download
those four packs and verify the parts against their manifests. The script leaves
existing builds intact and fails if the target already contains files. The site
workflow also tests fresh builds of the four stories before deployment. Missing
inputs fail either job. To run just
the tests that depend on external services, use
`npm run test:smoke -- --grep @live`. Use `--grep @generated` for the four
large story packs, or `--grep-invert '@live|@generated'` for offline development
with the committed packs.

`test:smoke` drives the app in a real browser (if Chrome is absent,
`npx playwright install chromium` and drop `channel: "chrome"` from
`playwright.config.ts`):

- `test/landing.spec.ts` — the embedded worldwide demo with mouse and
  touch, including a concave polygon, an empty area, measuring distances,
  following a relationship, combining layers, routing, changing the threshold,
  progressive grouping, layout and map switches, live JavaScript replay,
  copying and downloading scripts, and repeated Cypher imports in a fresh database.
- `test/stories.spec.ts` — the fixtures pack loads, the switcher lists
  the registry, one query per tour runs, the console counts, the store
  persists across a reload, a relationship layer loads when switched on,
  the inspector lists and fans out a node's relationships, the morph lays
  out and closes, reach is computed in the tab and stored, and an enrich
  dry run counts before it writes. Hermetic.
- `test/frames.spec.ts` — the warehouse pack opens as a floor plan (no
  basemap, a grid, the readout in metres, the hall 56 m by 36 m on the
  sheet); a query's results and a node's neighbours are placed through
  the frame; reach and route on the lanes take and return map positions
  and a stored band names its frame; the warehouse story runs every step,
  the live reach and the fleet's plan included; leaving the store brings
  the basemap back. Hermetic.
- `test/selection.spec.ts` — a lasso selects what it holds and the map
  rings it; the graph view grows from the selection, pinned to the map
  (west stays west), and from the map in view when nothing is selected; a
  result row selects its node. Hermetic.
- `test/schema.spec.ts` — the schema graph has the pack's labels and
  types and toggles their layers; the run records list in order and one
  run shows only what it names; the icicle draws the division tree and a
  click selects. Hermetic.
- `test/build.spec.ts` — a link restores camera, layers, styling and a
  read-only query, and does not run a query that writes; two labels are
  counted on an H3 lattice at two resolutions; the walk-shed recipe
  writes its bands and joins and lists each run. Hermetic.
- `test/one-way-out.spec.ts`, `test/trace.spec.ts`, `test/districts.spec.ts`,
  `test/conflation.spec.ts` — the four real-data stories, each run step by
  step on its store. Their packs are built (`examples/tools/build_data.sh
  <id>`), not committed, so each spec skips when its pack is absent.
- `test/borders.spec.ts` — the Borders story on its committed pack: the
  world on a globe, 314 borders weighted by their length, the shortest
  chain of borders as a path query with its seven countries drawn, the
  21 countries with no border, and the morph of the border graph.
  Hermetic.
- `test/smoke.spec.ts` — a fixture GeoJSON import into the workspace
  persists across a reload, a GeoPackage layer can be selected and
  reprojected or the import cancelled, and a timetable in the convention's shape
  is read into trips and the space-time cube. Hermetic.
- `test/e2e.spec.ts` — the convention's node shape after an import, a
  one-block Overture `places` import from the real bucket, an Overture
  `transportation` import the tab then routes on and a `divisions` import
  with its `PART_OF` chain (both real-bucket), the GeoJSON
  export, the layer list, the basemap (default archive and a dead URL), the
  inspector, the graph view and the two-tab store lock. Needs the network.

The page exposes a `window.__app` handle for the assertions (`map`,
`currentStore`, `featureCount`, `resultCount`, `lastSummary`, `query`,
`selectStore`, `runTourStep`, `setArea`, `layers`, `renderedCount`,
`inspect`, `spokeCount`, `morph`, `graphNodeCount`, `graphNodeLabels`).

### JavaScript developer guide

The four [JavaScript guide pages](../examples/site/javascript.qmd) and the
[interactive overview](../examples/site/index.qmd) use the public package in
`browser/`. Vite emits `guide.js`, `fieldwork.js`, their workers and the WASM
assets alongside the explorer. The overview opens one experiment at a time
in a dedicated worker and retains the results for toggling scenarios.
Only the sightline experiment loads raster WASM. Quarto's post-render hook copies the bundle and the sample files.
Rebuild the app before rendering after TypeScript or Rust changes.

```sh
# From the repository root
npm ci --prefix browser
npm ci --prefix web
npm run build --prefix web
quarto render examples/site
npm run test:guide --prefix web
```

Use `CHROME_BIN` to specify a Chromium executable. The tests execute the
examples with the actual WASM binaries and synthetic S3 responses, then
serve the rendered guide under `/spatially-relate/` and exercise the five
query presets, edits, resets, mobile layout and NVL alignment. They also
check the fieldwork sample downloads, notebook links, point and footprint
joins, closed road, GPS gap and visibility with and without the screen. The local
[Portland street layer](src/guide/portland.json) is derived from Overture Maps
Foundation transportation data, © [OpenStreetMap contributors](https://www.openstreetmap.org/copyright)
under [ODbL 1.0](https://opendatacommons.org/licenses/odbl/1-0/).
[Regenerate the layer](scripts/portland.py) from the archived PDX graph.

### Small screens and keyboard navigation

Up to 980 CSS pixels wide or 520 pixels tall, the map takes the full width.
Use Expand, Hide and Show on the bottom bar. Fit returns to visible layers
or the store centre. It does not request your location. The top toolbar
and tab row scroll horizontally. In a tab, use the arrow keys, Home or End
to change tools. Escape collapses an open tool. Select Query, enter
`MATCH (b:Building) RETURN b` and press Ctrl+Enter (Cmd+Enter on macOS).
Tab to a result, press Enter to inspect its first keyed node and Escape to
return. Shift+Space toggles selection.

`npm run test:smoke -- compact.spec.ts` checks 360, 390, 768 and 1440 px,
including a short keyboard viewport, rotation and the warehouse store.
Build the PDX pack for the Portland case. Screenshots use public sample data.
Browser emulation covers viewport changes. Test a real OS keyboard, safe
areas and screen reader on the intended device before field deployment.

See the [accessibility checks](ACCESSIBILITY.md) for keyboard controls,
screen reader and daylight test steps. The Storage button identifies a
curated sample or local project and describes persistence. Use **Link to this
step** for a public story link. **Share view + query** exposes your camera
and query in the URL.
