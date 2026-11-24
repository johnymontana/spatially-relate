# Examples

The spatial extension packages build spatial knowledge graphs on the command
line. The examples here show what one of those graphs looks like once it
leaves the CLI: the same built stores, opened in the browser as an interactive
explorer and from Python through `relate-db` — one store directory, many
clients.

A live version of the site and app is deployed at
**<https://johnymontana.github.io/spatially-relate/>**.

## The stores

Three example stores, all written by this repository's packages
(`overture-to-graph`, `gtfs-to-graph`, `geo-import`, `geo-enrich`,
`geo-route`) into `examples/data/` (a generated, gitignored directory):

| Store | What is in it |
| --- | --- |
| `pdx` | downtown Portland in one graph: Overture places, buildings, streets and divisions, one TriMet GTFS service day, Metro RLIS parcels, and ten-/fifteen-minute walk-sheds with enrichment |
| `h3-fusion` | Overture places and buildings compared cell by cell on one H3 res-9 lattice |
| `fixtures` | the committed `fixtures/` data at toy scale — offline, and the store the app's tests load |
| `borders` | Natural Earth's 177 countries and the 314 borders between them, each a `TOUCHES` relationship with the length shared — small, world-scale, and the app's globe story |
| `warehouse` | a synthetic warehouse in a local frame of metres: rooms, shelves, a navigation graph and a three-robot plan — offline, and the app's floor-plan story |

Build them with the build script in [`tools/`](tools/README.md), which pins
its sources and installs its own data-local relate config (nothing outside
`examples/data/` is written):

```console
$ sh examples/tools/build_data.sh              # all three
$ sh examples/tools/build_data.sh pdx          # downtown Portland (networked, ~220 MB of downloads)
$ sh examples/tools/build_data.sh h3-fusion    # the H3 lattice store (networked)
$ sh examples/tools/build_data.sh fixtures     # the tiny offline store
```

`tools/README.md` has the full requirements (`relate` >= 1.2.0, `cargo`,
`curl`, `unzip`) and the exact commands each store runs.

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

1. [`01-first-queries.qmd`](notebooks/01-first-queries.qmd) — open a store, run Cypher, read the convention's properties back
2. [`02-geopandas-shapely-round-trip.qmd`](notebooks/02-geopandas-shapely-round-trip.qmd) — WKT geometry properties become GeoDataFrames and back
3. [`03-lonboard-deckgl-maps.qmd`](notebooks/03-lonboard-deckgl-maps.qmd) — query results on GPU-rendered maps
4. [`04-folium-contextily-basemaps.qmd`](notebooks/04-folium-contextily-basemaps.qmd) — leaflet maps over tiled basemaps
5. [`05-h3-networkx-osmnx-analytics.qmd`](notebooks/05-h3-networkx-osmnx-analytics.qmd) — the stored graph meets the analytics stack
6. [`06-duckdb-geoparquet-interchange.qmd`](notebooks/06-duckdb-geoparquet-interchange.qmd) — the store's Parquet shards in SQL
7. [`07-cross-domain-pdx.qmd`](notebooks/07-cross-domain-pdx.qmd) — parcel, walk-shed, stop and county in one Cypher query
8. [`08-rebuild-a-dataset.qmd`](notebooks/08-rebuild-a-dataset.qmd) — the CLI loop the build scripts automate
9. [`09-the-graph-on-the-map.qmd`](notebooks/09-the-graph-on-the-map.qmd) — relationships as arcs and flow maps, one node fanned out
10. [`10-a-day-of-transit.qmd`](notebooks/10-a-day-of-transit.qmd) — the timetable as moving vehicles, then as a space-time cube
11. [`11-network-science-on-streets.qmd`](notebooks/11-network-science-on-streets.qmd) — betweenness and articulation points, written back as properties
12. [`12-a-robots-building.qmd`](notebooks/12-a-robots-building.qmd) — a synthetic warehouse as a scene graph in a local frame, and a three-robot plan stored as a timetable

Notebooks 09 onward use [`py/spatially_relate`](py/), a small helper package
that turns a store's layers, relationships, street network and timetable
into GeoDataFrames, a networkx graph and trip tables (`pip install -e
examples/py`). `python examples/tools/run_notebook.py <notebook.qmd>` executes
a notebook's code cells in order without Quarto: a quick check that it runs.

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
