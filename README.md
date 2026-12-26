# ![spatially-relate](examples/site/images/banner.svg)

Build spatial knowledge graphs with [Relate](https://relatedb.ai/), an embedded graph database. Run the spatial extensions through the native CLI or use the JavaScript package in a browser.

Import places from CSV, building footprints from GeoJSON or streets from OpenStreetMap.
[Choose an input format](docs/source-matrix.md) and check how keys, geometry and nulls survive a round trip.

Use `geo-enrich` to connect nearby places with `NEAR` or link a building to its zone
with `WITHIN`. Cypher can follow stored relationships without recomputing the join.
You can also measure point distances at query time. [Refresh derived links after a move](examples/refresh/README.md).
Replaying a join can leave old edges in place, even when it finds zero pairs.

[![CI](https://github.com/johnymontana/spatially-relate/actions/workflows/ci.yml/badge.svg)](https://github.com/johnymontana/spatially-relate/actions/workflows/ci.yml)
[![Relate 1.7.0](https://img.shields.io/badge/Relate-1.7.0-106354)](https://github.com/relatedb/relate/releases/tag/v1.7.0)
[![Spatial extensions 0.4.0](https://img.shields.io/badge/spatial_extensions-0.4.0-164562)](#packages)

[Documentation](https://johnymontana.github.io/spatially-relate/) · [**Open the map**](https://johnymontana.github.io/spatially-relate/app/) · [Try live Cypher](https://johnymontana.github.io/spatially-relate/live.html) · [Quick start](#quick-start) · [Native analysis and MCP](#native-analysis-and-mcp) · [Browser package](#browser-package) · [Packages](#packages) · [Recipes](docs/recipes/README.md) · [Architecture](#architecture) · [Decisions](docs/adr/README.md)

[Choose a runtime](https://johnymontana.github.io/spatially-relate/runtime.html) ·
[Read a prepared graph without starting commands](examples/tools/read_prepared.py) ·
[Software license](LICENSE) · [Example data and artwork rights](docs/attribution.md)

This project maintains the spatial tools, examples and notebook helper.
[Upstream Relate](https://github.com/relatedb/relate) maintains the engine and host.
The examples run on Relate's Cypher implementation. See the [offline Neo4j Spatial migration](docs/recipes/neo4j-spatial.md) for a worked example with existing source IDs and directed links.
See the [compatibility matrix](examples/site/runtime.qmd) for tested combinations,
optional integrations and support boundaries.

## Quick start

**Which places are within 100 metres of Pioneer Square in Portland?**
Start with four points. Import them as `Place` nodes, then use `dwithin` to find
pairs within 100 metres of each other in a straight line.

![Four CSV rows become four Place nodes. One NEAR edge leads to one result.](examples/site/images/proximity.nifdi.svg)

**You should see one row** with `Pioneer Courthouse` in the `nearby` column.
The graph stores one `NEAR` relationship per pair, so the query matches it in either
direction. To measure walking distance along streets, use `geo-route` with a street network.

Choose [npm for the browser](#browser-with-npm) or [Relate extensions for the CLI](#on-device-with-relate-extensions).

### Browser with npm

Install the [browser package](https://www.npmjs.com/package/@johnymontana/spatially-relate)
in your JavaScript project. It includes the spatial WebAssembly module and pulls in
`@relate/relate-wasm` for the embedded database.

```sh
npm install --save-exact @johnymontana/spatially-relate@0.4.0
```

For a ready-to-run project, copy the [Vite worker example](https://github.com/johnymontana/spatially-relate/tree/main/examples/worker-quickstart),
run `npm ci` and `npm run dev`, then open `/field/`. The included four
places should produce **Pioneer Courthouse**. The example also covers
production builds and an offline reinstall from a prefetched cache.

Run this ES module in your browser app with a bundler that serves WebAssembly assets.
It creates an in-memory graph in the tab and prints the result in the browser console.

```js
import { openSpatial } from "@johnymontana/spatially-relate";

const graph = await openSpatial();
try {
  const places = new File([`name,lon,lat
Pioneer Square,-122.6775,45.5189
Pioneer Courthouse,-122.6779,45.5184
Director Park,-122.6818,45.5186
Powell's City of Books,-122.6815,45.5231
`], "places.csv");

  await graph.run("geo-import", { label: "Place", key: "name" }, places);
  await graph.run("geo-enrich", {
    from: "Place", predicate: "dwithin", "distance-m": 100
  });

  const { rows } = await graph.query(`
    MATCH (:Place {name: 'Pioneer Square'})-[:NEAR]-(p:Place)
    RETURN p.name AS nearby
  `);
  console.table(rows);
} finally {
  await graph.close();
}
```

If Vite moves the WebAssembly files during development, add both packages to
[`optimizeDeps.exclude`](https://vite.dev/config/dep-optimization-options.html#optimizedeps-exclude).

### On device with Relate extensions

With [Relate 1.7.0](https://github.com/relatedb/relate/releases/tag/v1.7.0),
[Rust 1.99 or newer](https://rustup.rs/) and a C compiler on your PATH, build and install the two
command extensions for this example. Run these commands in a POSIX shell.
If you already have a checkout, start at `cargo build` in the repository root.

```sh
git clone https://github.com/johnymontana/spatially-relate.git
cd spatially-relate
cargo build --release --locked -p geo-import -p geo-enrich
for name in geo-import geo-enrich; do
  mkdir -p "dist/$name"
  cp "extensions/$name/package/extension.json" "target/release/$name" "dist/$name/"
  relate extension check "./dist/$name" &&
    relate extension install "$name" --from "./dist/$name"
done
```

From the repository root, load the sample CSV into a new local store and query it.

```sh
relate run geo-import fixtures/downtown-pois.csv --label Place --key name -d ./pdx
relate run geo-enrich --from Place --predicate dwithin --distance-m 100 -d ./pdx
relate query -d ./pdx "
  MATCH (:Place {name: 'Pioneer Square'})-[:NEAR]-(p:Place)
  RETURN p.name AS nearby"
```

For routing, inspection and the other commands, [install all ten extensions](#install-all-ten-extensions).

## Can the inspection crew get home?

[Try the closure in the browser](https://johnymontana.github.io/spatially-relate/#detour). Select **Close a–b**, then **Reset · open**.
The Lab-1 exercise uses only bundled files. For the same offline CLI replay,
[install the extensions](#install-all-ten-extensions) and run `python3 examples/routing/inspect_shift.py`
from the checkout. The [script](examples/routing/inspect_shift.py) shows every command and checks the results.

Two building footprints lie within 100 m of both road sections. Each section’s
crew stages at junction **b**. The work assignment connects geographic sections
to a synthetic network in local metres. No coordinate conversion or driveway
access is implied. Follow the stored links and count each building once.

```cypher
MATCH (b:Building)<-[:NEAR]-(s:Section)-[:STAGED_AT]->(j:Junction)
RETURN DISTINCT b.key AS building, j.key AS stage
ORDER BY building
```

| Driving from a | Within 100 m | Reachable at b | Can return to a |
|---|---|---|---|
| Open | `long`, `shared` | Both in 1,000 m | Both, 2,000 m round trip |
| Closure C-01 | `long`, `shared` | Both via c in 1,600 m | Neither. Leg 1 (b → a) fails |

The fork runs one way. Keep the import and join run IDs shown with the result
to identify the source of the work list. Changing the route leaves that list
intact. If a footprint changes, refresh the spatial links.

Use indexed point distance for a one-off radius filter on points. Store a
spatial join when repeated questions follow relationships such as assignments
and road directions. Spatial SQL suits set-based overlays and aggregation.
Use a specialist router when you need conditional turns, via-way restrictions or live traffic.

## Which zone has the tallest building?

Start with the [building footprints](fixtures/downtown-buildings.geojson) and [zoning polygons](fixtures/downtown-zoning.geojson) included in this checkout. These commands work offline after installation. Use a fresh store for the example.

```sh
db=./out/zoning
relate run geo-import fixtures/downtown-buildings.geojson --label Building -d "$db"
relate run geo-import fixtures/downtown-zoning.geojson --label Zoning -d "$db"
relate run geo-enrich --from Building --to Zoning --predicate within -d "$db"

relate query -d "$db" --markdown '
  MATCH (b:Building)-[:WITHIN]->(z:Zoning)
  RETURN z.zone AS zone, count(b) AS buildings, max(b.floors) AS tallest
  ORDER BY zone'
```

| Zone | Buildings | Tallest (floors) |
| :--- | ---: | ---: |
| CX | 3 | 42 |
| RX | 1 | 6 |

**CX contains the 42-story Pioneer Tower.** To get the name, return `b.name` and `b.floors` and order by `b.floors DESC`. The four `WITHIN` relationships are already in the store, so you can change the question without running the join again.

Try [shared walls and nearest neighbors](docs/recipes/buildings-and-zoning.md) with the same files. For your own data, `geo-inspect` reports the coordinate system, extent, columns and candidate keys, then suggests an import command.

## An 800 m walk through Portland

Which places lie inside an 800 m walk from Pioneer Courthouse Square? Import streets and places from Overture Maps. The routing step creates an `Isochrone` node with a polygon. The enrichment step connects each place inside that polygon to the new node.

Install `overture-to-graph` and `geo-route` using the [full installation](#install-all-ten-extensions) below. This example needs internet access. The bounding box limits the area read from Overture’s public bucket. Results vary with the release. `latest` resolves at import time. For repeatable results, pass the same explicit release ID to both imports and retain the run records.

```sh
bb="-122.70,45.50,-122.64,45.54"
db=./out/pdx
relate run overture-to-graph --theme places --release latest --bbox "$bb" -d "$db"
relate run overture-to-graph --theme transportation --release latest --bbox "$bb" -d "$db"
relate run geo-route --mode isochrone --origin -122.6794,45.5189 --bands 800 -d "$db"
relate run geo-enrich --from Place --to Isochrone --predicate within \
  --to-where "n.band = 800" --type IN_WALKSHED -d "$db"
relate query -d "$db" '
  MATCH (p:Place)-[:IN_WALKSHED]->(:Isochrone {band: 800})
  RETURN p.category AS category, count(*) AS places
  ORDER BY places DESC LIMIT 10'
```

The polygon is a hull around reachable junctions. It approximates the walkable area. A place inside the hull may still require a longer route to its entrance. See the [recorded walk](docs/recipes/walkshed.md) for two distance bands, sample results and a GeoJSON export.

## Explore the graph

The [browser app](https://johnymontana.github.io/spatially-relate/app/) links a map, a graph view and a results table. Open a guided story or choose **My data** to import a file into a separate browser store. Larger stories load in parts. Load every part before counting the entire graph.

| [Buildings in 3D](examples/notebooks/03-lonboard-deckgl-maps.qmd) | [Walkable places](examples/notebooks/09-the-graph-on-the-map.qmd) | [A day of transit](examples/notebooks/10-a-day-of-transit.qmd) |
| :---: | :---: | :---: |
| [![Blue building footprints extruded above a street map](examples/site/thumbs/03.jpg)](examples/notebooks/03-lonboard-deckgl-maps.qmd) | [![Selected places linked to a Portland walk-shed](examples/site/thumbs/09.jpg)](examples/notebooks/09-the-graph-on-the-map.qmd) | [![Color-coded transit lines crossing downtown Portland](examples/site/thumbs/10.jpg)](examples/notebooks/10-a-day-of-transit.qmd) |

[Browse 23 notebooks](https://johnymontana.github.io/spatially-relate/gallery.html) · [Route robots in a warehouse](https://johnymontana.github.io/spatially-relate/app/?store=warehouse) · [Build the example stores](examples/tools/README.md) · [Use the Python helpers](examples/py/spatially_relate/)

Try [three interactive fieldwork examples](https://johnymontana.github.io/spatially-relate/#roadside)
or run their Python notebooks locally. [Compare walls with points](examples/notebooks/21-roadside-buildings.qmd),
[rehearse a detour](examples/notebooks/22-route-rehearsal.qmd) and
[check a driver's view from a bridge](examples/notebooks/23-reading-a-crossing.qmd).
The [offline setup](examples/README.md#offline-fieldwork) uses only small, included samples.

To rehearse an inspection without a server, [build the field viewer](examples/field/OFFLINE.md)
and [follow the two-road assignment](examples/field/INSPECTION.md).
Check [measured limits and device status](examples/field/QUALIFICATION.md)
before planning a trial. Physical recording support remains unverified.

## Native analysis and MCP

The [regional workflow guide](docs/regional-workflows.md) maps the command,
MCP and JavaScript interfaces to each feature. Try three offline queries
after installing the extensions. These commands leave the graph unchanged.

```sh
relate run geo-analyze -d demo --operation substring --request @examples/geometry/substring.json --json
relate run geo-analyze -d demo --operation profile --request @examples/terrain/native/profile.json --json
python3 mcp/server.py --database demo < examples/mcp/analysis.jsonl
```

Inspect `details.result` in CLI JSON or `structuredContent.details.result`
in an MCP tool reply. See [geometry and feature pages](extensions/geo-analyze/README.md),
[waypoints and track matching](docs/native-routing.md) and
[import planning, progress and cancellation](docs/native-imports.md).
The [MCP adapter](mcp/README.md) defaults to read-only tools. Its
[roadside example](examples/mcp/roadside.jsonl) demonstrates explicit
access to two inputs and a writable graph.

## Browser package

[JavaScript developer guide and editable Cypher examples](https://johnymontana.github.io/spatially-relate/javascript.html) · [Import and enrich](https://johnymontana.github.io/spatially-relate/javascript-data.html) · [Route and export](https://johnymontana.github.io/spatially-relate/javascript-routing.html)

The [`@johnymontana/spatially-relate` npm package](browser/README.md) runs nine commands in
WebAssembly and provides the `geo-analyze` operations through typed store and raster methods. Import a selected file, run spatial operations and query the graph
in the same tab. Open a second instance for an independent graph. A dedicated
worker can persist either graph in OPFS.

```js
import { openSpatial } from "@johnymontana/spatially-relate";

const graph = await openSpatial();
try {
  await graph.run("geo-import", { label: "Building" }, buildingsFile);
  await graph.run("geo-import", { label: "Zoning" }, zoningFile);
  await graph.run("geo-enrich", { from: "Building", to: "Zoning", predicate: "within" });
  const { rows } = await graph.query(
    "MATCH (b:Building)-[:WITHIN]->(z:Zoning) RETURN b.name, z.zone"
  );
  console.table(rows);
  console.log(await graph.getOntology());
} finally {
  await graph.close();
}
```

Use the [two-database example](browser/example/) to compare the four buildings
above before and after the join. Build the [package locally](browser/README.md#development)
or, when available, install the archive from a [versioned browser release](https://github.com/johnymontana/spatially-relate/releases).
See the [browser changelog](browser/CHANGELOG.md) and [release guide](docs/npm-releases.md)
for the GitHub Actions workflow that publishes the tested archive to npm and GitHub.

### Build a regional map

Start with the [regional workflow guide](docs/regional-workflows.md) or try
the [roadside example](examples/roadside/README.md). Two short street sections
share two nearby buildings. The worker measures distance to each footprint
and sends one copy of its geometry with all four associations.

| Task | Guide and example |
| --- | --- |
| Select terrain features, building parts and road attributes | [Regional imports and coverage](docs/recipes/regional-imports.md) with [synthetic Overture extracts](fixtures/overture/README.md#regional-extracts) and [OSM ways](fixtures/osm/README.md) |
| Estimate network reads, cancel a job or transfer results | [Browser import controls and feature pages](docs/browser-imports.md), [worker source](examples/roadside/worker.js) and [geometry transfer measurements](docs/column-benchmark.md) |
| Cut a corridor, route through stops and match a track | [Line operations and routing](docs/linear-routing.md) and [TypeScript worker](examples/route-worker.ts) |
| Locate crossings, sample slopes and check visibility | [Route encounters and terrain](docs/terrain.md) with [Rust and browser examples](examples/terrain/README.md) |
| Compare sources and update reviewed relationships | [Match proposals and reconciliation](docs/recipes/derived-evidence.md) |

### Store ontologies

The browser package and example stores enable Relate’s ontology preview.
The [profiles](browser/ontology/profiles.js) describe node labels, keys,
property types, units and directed relationships. The app offers **Layers →
Download ontology · JSON**. A workspace adapts to imported data. Each example
describes its complete graph, including parts that load on demand.

For an existing native example, follow the [installation instructions](examples/tools/README.md#store-ontologies).
Read its document with `CALL db.ontology.get('json')`.

## Packages

| Command | Use it to |
| --- | --- |
| [`geo-inspect`](extensions/geo-inspect/README.md) | Check a file and choose a key before importing. |
| [`geo-import`](extensions/geo-import/README.md) | Load GeoJSON, CSV with WKT or coordinates, Shapefile, FlatGeobuf, GeoParquet, GeoPackage or GPX. |
| [`overture-to-graph`](extensions/overture-to-graph/README.md) | Import selected Base layers, places, buildings and parts, divisions or streets. Optionally retain source provenance and road attribute intervals. |
| [`osm-to-graph`](extensions/osm-to-graph/README.md) | Build a street network from a PBF extract. Select way tags for directed arcs independently of points of interest. |
| [`gtfs-to-graph`](extensions/gtfs-to-graph/README.md) | Import a service day with stops, routes, frequencies, transfers and an optional timetable. |
| [`geo-enrich`](extensions/geo-enrich/README.md) | Join nearby or intersecting features, review possible matches, refresh derived links, or compute H3 cells and mesh adjacency. |
| [`geo-analyze`](extensions/geo-analyze/README.md) | Buffer, cut and project lines, inspect encounters and crossings, query supplied terrain grids or page joined features. |
| [`geo-route`](extensions/geo-route/README.md) | Snap locations to junctions or street edges, route via ordered stops, compare alternatives, match tracks, compute isochrones and cost matrices, or find the earliest transit arrival. |
| [`geo-export`](extensions/geo-export/README.md) | Export nodes or relationships to GeoJSON, newline-delimited GeoJSON or CSV. |
| [`geo-describe`](extensions/geo-describe/README.md) | Inspect layers and runs, audit missing fields and measure the physical road length covered by an attribute. |

[Choose a predicate](examples/site/predicates.qmd) using a gate on a wall, a road two metres away and a bridge on a separate level. The guide includes both runtimes, coordinate order and distance limits.

Run `relate run <package> --help` for flags. Use `--flag value` with a space, even for negative coordinates. Boolean flags stand alone. For example, add `--dry-run --json` to a `geo-enrich` command to inspect candidate pairs before writing.

### Install all ten extensions

Use a current stable Rust toolchain (1.99 or later), a C compiler and the [Relate 1.7.0 CLI](https://github.com/relatedb/relate/releases/tag/v1.7.0) on your path. From the repository root, build and install the ten extensions. Each package consists of a manifest and an executable.

```sh
relate --version
cargo build --release --locked
for pkg in geo-inspect geo-import overture-to-graph osm-to-graph gtfs-to-graph \
           geo-enrich geo-route geo-analyze geo-export geo-describe; do
  dir="dist/$pkg"
  mkdir -p "$dir"
  cp "extensions/$pkg/package/extension.json" "target/release/$pkg" "$dir/"
  relate extension check "./$dir" && relate extension install "$pkg" --from "./$dir"
done
```

For packaged installs, first check the [native archive support table and
rehearsal procedure](docs/native-releases.md). A target needs its own
successful installation record for the selected version.

### What gets stored

- **Features** have a stable `key`, a representative point in `loc`, full WKT geometry in `geom`, `geomType`, `bbox` and applicable measures. Relate’s point functions and point indexes work on `loc`. Use the full shape for containment or shared boundaries.
- **Coordinates** default to WGS 84 with seven decimal places. For floor plans and robotics, `geo-import --frame` stores local metres to millimetre precision. Keep one coordinate space per label. Spatial joins require both labels to use the same space.
- **Networks** use directed `SEGMENT` relationships with `foot`, `bike` and `car` flags. A computed path is a `RoutePath`. A transit line is a `Route`.
- **Runs** report the host’s actual write counts. Reimporting features with unchanged keys merges them. Writing runs record a `GeoImportRun` and `--json` prints the summary. Check warnings for skipped features and use the continuation command after a windowed run. A store capacity stop leaves earlier committed batches intact.

Read the [full convention](docs/conventions.md) before writing your own Cypher. Recompute affected joins and routes when the underlying geometry changes.

### Limits to keep in mind

OSM imports skip multipolygon and boundary relations. Routing ignores turn restrictions by default. The checkout supports [opt-in via-node rules](extensions/geo-route/README.md#apply-stored-turns-and-costs) on ordered paths. Transit optimizes earliest arrival and can require substantial memory for a full timetable. Remote reads require anonymous access. Datum grid shifts are unavailable, and GeoParquet and FlatGeobuf support is read-only.

## Architecture

![A browser app calls spatial WebAssembly and RelateDb. The CLI runs native extensions against a Relate store.](examples/site/images/architecture.nifdi.svg)

The **CLI** launches each extension as a separate process. The [session layer](crates/relate-geo-child/) sends parameterized Cypher over MCP. Only the host opens the store. In the **browser**, the [WebAssembly bridge](crates/relate-geo-web/README.md) runs the same package logic against `@relate/relate-wasm` in a worker. The [app](web/README.md) saves its stores in the browser’s origin private file system (OPFS).

Both paths use the [geometry and routing kernel](crates/relate-geo/), [format readers and writers](crates/relate-geo-io/) and [shared statements](crates/relate-geo-child/src/statements.rs). The [agent skill](skills/spatially-relate/SKILL.md) walks coding agents through inspecting, importing, previewing and querying a graph.

The [raster crate](crates/relate-geo-raster/) also runs independently in
Rust or through the browser package's `/raster` module. Applications supply
pixels or a tile reader and choose limits on decoded bytes and cells.

### Architecture decisions

Browse the [decision index](docs/adr/README.md) or query the Markdown vault directly. For example, find the decisions that depend on the [directed street model](docs/adr/ADR/0004.md).

```sh
relate query --database docs/adr --snapshot-format markdown --read-only --mode jsonl \
  'MATCH (a:ADR)-[:DEPENDS_ON]->(:ADR {name: "0004"}) RETURN a.name, a.title ORDER BY a.name'
```

The [research](relate-spatial-extension-research.md), [original plan](relate-spatial-t3-implementation-plan.md), [review](relate-spatial-adversarial-review.md), [remediation plan](relate-spatial-remediation-plan.md) and [experience plan](relate-spatial-experience-plan.md) provide historical context. [`geo-enrich-py`](docs/geo-enrich-py.md) remains a design proposal.

## Development

```sh
cargo test --locked --workspace --exclude e2e
cargo build --locked --workspace
cargo test --locked -p e2e
cargo fmt --all -- --check
cargo clippy --locked --workspace --all-targets -- -D warnings
python3 tests/check_adr.py
```

The end-to-end tests use `RELATE_BIN` or `relate` on your path. Locally they skip
without a compatible host. CI requires the pinned CLI and a nightly run also
checks the newest stable CLI tag. See [AGENTS.md](AGENTS.md) for dependency pins.

### What runs on a pull request

| Suite | What it checks |
| --- | --- |
| Native | Formatting, Clippy, unit and integration tests on Linux and macOS, all ten extension handshakes, CLI workflows and MCP round trips |
| Live data | Public S3 range reads, Overture imports, and routing on a real OpenStreetMap extract |
| WebAssembly | [Bridge tests](crates/relate-geo-web/tests/web.rs) compiled for wasm32 and run with the embedded database in Node |
| JavaScript | [Unit and integration tests](browser/test/), a fresh tarball install, TypeScript checks and a dedicated Chrome worker using OPFS |
| Browser | Every [Playwright spec](web/test/), including live imports and four generated stories, plus guided queries and the production build |
| Examples | Python helpers, native ontology installation, [benchmark graphs](examples/bench/fixtures/README.md), the ADR vault and Quarto rendering |

The [workflow](.github/workflows/ci.yml) rebuilds the native fixtures pack and
compares it to a browser import from the same revision. The comparison covers
keys, properties, geometry, directed endpoints and relationship properties.
The [offline road and building comparison](tests/parity/README.md) also
replays a join and a route in both the CLI and a worker using the packed
JavaScript library, with full and windowed imports.
The [browser guide](browser/README.md#development) and [app checks](web/README.md#checks)
give the local commands.

Edit the [README diagrams](examples/site/images/) in [Nifdi](https://nifdi.app/) or with its local MCP server (`npx -y @nifdi/mcp`). Keep the `.nifdi.svg` extension and embedded model so each SVG stays editable.
