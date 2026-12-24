# Examples

The spatial extension packages build spatial knowledge graphs on the command
line. The examples here show what one of those graphs looks like once it
leaves the CLI: the same built stores, opened in the browser as an interactive
explorer and from Python through `relate-db` — one store directory, many
clients.

A live version of the site and app is deployed at
**<https://johnymontana.github.io/spatially-relate/>**.

## The stores

Five core example stores, all written by this repository's packages
(`overture-to-graph`, `gtfs-to-graph`, `geo-import`, `geo-enrich`,
`geo-route`) into `examples/data/` (a generated, gitignored directory):

| Store | What is in it |
| --- | --- |
| `pdx` | downtown Portland in one graph: Overture places, buildings, streets and divisions, one TriMet GTFS service day, Metro RLIS parcels, and ten-/fifteen-minute walk-sheds with enrichment |
| `h3-fusion` | Overture places and buildings compared cell by cell on one H3 res-9 lattice |
| `fixtures` | the committed `fixtures/` data at toy scale — offline, and the store the app's tests load |
| `borders` | Natural Earth's 177 countries and the 314 borders between them, each a `TOUCHES` relationship with the length shared — small, world-scale, and the app's globe story |
| `warehouse` | a synthetic warehouse in a local frame of metres: rooms, shelves, a navigation graph and a three-robot plan — offline, and the app's floor-plan story |

Use the Relate 1.7.0 CLI with the matching Python wheel. The [build
script](tools/README.md) installs the extensions under `examples/data/xdg`
and writes browser packs to `web/public/stores/`.

```console
$ python3 -m pip install -r examples/tools/requirements.txt
$ sh examples/tools/build_data.sh              # all stores
$ sh examples/tools/build_data.sh pdx          # downtown Portland (networked, ~220 MB of downloads)
$ sh examples/tools/build_data.sh h3-fusion    # the H3 lattice store (networked)
$ sh examples/tools/build_data.sh fixtures     # the tiny offline store
```

See [requirements](tools/README.md#requirements) for the other tools and the
commands each store runs.

## The app

[`web/`](../web/) is the one browser app (Vite + MapLibre, static, no
backend). It loads a built store through `@relate/relate-wasm` — from a
generated store pack, part by part, into a persisted OPFS database — and explores
it on a map, in a Cypher console, as a graph, and through guided tours
(committed as data in `web/src/tours/`). The same app imports your own files
into a store of your own.

```console
$ cd web
$ npm ci
$ npm run dev          # http://localhost:5199
```

`npm run build` produces the static bundle the deployed site serves, and
`npm run test:tours` / `npm run test:smoke` check the app against the
`fixtures` store. [`web/README.md`](../web/README.md) explains how a store
loads.

## The notebooks

[`notebooks/`](notebooks/) are executable Quarto (`.qmd`) Python notebooks
using `relate-db` against the built stores, in reading order:

1. [`01-first-queries.qmd`](notebooks/01-first-queries.qmd) — open a store, run Cypher, read the convention's properties and the run records back
2. [`02-geopandas-shapely-round-trip.qmd`](notebooks/02-geopandas-shapely-round-trip.qmd) — layers as GeoDataFrames, a join checked against the stored relationships, written to a scratch store and read back
3. [`03-lonboard-deckgl-maps.qmd`](notebooks/03-lonboard-deckgl-maps.qmd) — downtown Portland's buildings, streets and walk-shed places on GPU-rendered maps
4. [`04-folium-contextily-basemaps.qmd`](notebooks/04-folium-contextily-basemaps.qmd) — the walk-shed on a Leaflet map and as a static figure over basemap tiles
5. [`05-h3-networkx-osmnx-analytics.qmd`](notebooks/05-h3-networkx-osmnx-analytics.qmd) — places per H3 cell; the street network in networkx and OSMnx
6. [`06-duckdb-geoparquet-interchange.qmd`](notebooks/06-duckdb-geoparquet-interchange.qmd) — query results as Arrow in DuckDB, GeoParquet out and joined in SQL, and back into a store
7. [`07-cross-domain-pdx.qmd`](notebooks/07-cross-domain-pdx.qmd) — parcels, walk-shed, county and places in one Cypher statement
8. [`08-rebuild-a-dataset.qmd`](notebooks/08-rebuild-a-dataset.qmd) — the build's package commands run by hand into a scratch store, compared with the built one
9. [`09-the-graph-on-the-map.qmd`](notebooks/09-the-graph-on-the-map.qmd) — relationships as arcs and flow maps, one node fanned out, and the `GraphMap` widget
10. [`10-a-day-of-transit.qmd`](notebooks/10-a-day-of-transit.qmd) — the timetable as moving vehicles, then as a space-time cube
11. [`11-network-science-on-streets.qmd`](notebooks/11-network-science-on-streets.qmd) — which streets carry the shortest paths and which junctions are the only way through, on the Portland network, written back as properties
12. [`12-a-robots-building.qmd`](notebooks/12-a-robots-building.qmd) — a synthetic warehouse as a scene graph in a local frame, and a three-robot plan stored as a timetable
13. [`13-routing-lab.qmd`](notebooks/13-routing-lab.qmd) — `geo-route --no-write` driven by parameters: bands and paths by profile and weight
14. [`14-arrow-all-the-way.qmd`](notebooks/14-arrow-all-the-way.qmd) — the engine's Arrow output into lonboard and DuckDB spatial, with no GeoPandas
15. [`15-geo-semantic-search.qmd`](notebooks/15-geo-semantic-search.qmd) — a vector index over place text combined with walk-shed membership in one statement (a local lexical embedding, not a model)
16. [`16-moving-things.qmd`](notebooks/16-moving-things.qmd) — a synthetic position log snapped to the street network and scored against the true path
17. [`17-rasters-meet-the-graph.qmd`](notebooks/17-rasters-meet-the-graph.qmd) — elevation from a public cloud-optimised GeoTIFF sampled onto street segments, a slope-aware walk with `geo-route --weight`, and what a 30 m raster can and cannot say (needs `rasterio`)
18. [`18-an-agent-with-a-map.qmd`](notebooks/18-an-agent-with-a-map.qmd) — tools over the store called by hand, then by a model when an API key is set
19. [`19-a-spatial-question-benchmark.qmd`](notebooks/19-a-spatial-question-benchmark.qmd) — spatial questions with Cypher-computed answers, and three ways of asking a model
20. [`20-a-graph-neural-network-on-a-city.qmd`](notebooks/20-a-graph-neural-network-on-a-city.qmd) — streets exported to PyTorch Geometric, a held-out road class predicted with and without the graph, and the misses mapped (needs `torch` and `torch_geometric`)

The notebooks use [`py/spatially_relate`](py/), a small helper package that
turns a store's layers, relationships, street network and timetable into
GeoDataFrames, Arrow tables, a networkx graph and trip tables, runs the CLI
packages (`run`, `isochrones`, `routes`), and has a map widget for a cell
(`GraphMap`): `pip install -e examples/py`. Its tests are hermetic:
`python -m pytest examples/py/tests`.

`python examples/tools/run_notebook.py <notebook.qmd>` executes a notebook's
code cells in order without Quarto: a quick check that it runs.

Notebooks 13 and 15 also ship as reactive [marimo](https://marimo.io) apps in
[`notebooks/marimo/`](notebooks/marimo/)
(`marimo run examples/notebooks/marimo/13_routing_lab.py`).

Build the stores first (above); each notebook's header names its Python
dependencies (`relate-db`, `geopandas`, `lonboard`, …).

## The site

[`site/`](site/) is the Quarto project behind the deployed site: it renders
`site/index.qmd` plus the notebooks, and post-render copies the built app
bundle in as static assets. Render it locally with:

```console
$ sh examples/tools/build_data.sh fixtures          # the app needs a store to load
$ cd web && npm ci && npm run build
$ quarto render examples/site                       # into examples/site/_site/
```

The deployed copy renders the notebooks at
<https://johnymontana.github.io/spatially-relate/>.
