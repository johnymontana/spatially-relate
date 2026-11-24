# Example dataset build tooling

Builds the example stores into `examples/data/`:

| Store | Command | Source | Network? |
| --- | --- | --- | --- |
| `pdx` | `./build_data.sh pdx` | Overture places, buildings, transportation, divisions; one TriMet GTFS service day; Metro RLIS taxlots — all co-located in one store | yes |
| `h3-fusion` | `./build_data.sh h3-fusion` | Overture places and buildings on one H3 res-9 lattice (`geo-enrich --predicate h3`) | yes |
| `fixtures` | `./build_data.sh fixtures` | the committed `fixtures/` data (synthetic Overture-shaped GeoParquet, downtown GeoJSON/CSV) | no |
| `warehouse` | `./build_data.sh warehouse` | `fixtures/warehouse/`: a synthetic warehouse in a local frame of metres (`geo-import --frame`, `geo-route --mode snap`, `geo-enrich` on the floor's own metres, and a three-robot plan stored as a timetable); for notebook 12 and the app's floor-plan story. Needs a Python with `relate-db` (`PYTHON=.venv/bin/python`) | no |

| `borders` | `./build_data.sh borders` | Natural Earth 1:110m countries (public domain; one 0.8 MB download, pinned to release v5.1.2, trimmed by `make_borders.py`) through `geo-import`, and every pair that shares a border through `geo-enrich --predicate touches --props sharedBoundaryM`: 177 countries, 314 borders | once |

`./build_data.sh` with no argument builds all five. The script runs `cargo build --release` for each package every time (a no-op when nothing
changed) and re-assembles and re-installs a package whose executable is newer than the copy
in `dist/`, so a store is never built with a stale package. Every build starts from an
empty store directory: everything under `examples/data/` is a generated
artifact (gitignored), so a rebuild is always clean. The networked builds cache
their downloads in `examples/data/downloads/`.

## Requirements

- `relate` >= 1.2.0 on `PATH` (the script checks).
- `cargo` (release channel), `curl`, `unzip`.
- `python3` with the `relate-db` wheel installed (`examples/tools/requirements.txt`),
  for the pack dump every build ends with.
- The five extension packages the builds use — `geo-import`, `geo-enrich`,
  `geo-route`, `overture-to-graph`, `gtfs-to-graph` — are built from this repo
  on first run (`cargo build --release`) and installed into a data-local
  relate config at `examples/data/xdg/`; nothing outside `examples/data/` is
  written. The script always uses that config, so a pre-existing global
  install is neither used nor touched.

## Sources (pinned)

| Source | Value | Licence |
| --- | --- | --- |
| Overture release | `2026-11-18.0` (schema v2.0.0) | Overture places CDLA-Permissive 2.0; buildings and transportation derive from OpenStreetMap, ODbL |
| TriMet GTFS | `https://developer.trimet.org/schedule/gtfs.zip`, service day `20261118` | TriMet open data |
| Parcels | Metro RLIS "Taxlots (Public) - Download" item `9d3c396ffad44649bc7451465aa300f0` (`taxlots_public.zip`, ~220 MB, EPSG:2913) | [RLIS Open Database End User License Agreement](https://rlisdiscovery.oregonmetro.gov/pages/open-database-license) |
| Countries | Natural Earth 1:110m `ne_110m_admin_0_countries` (GeoJSON from `nvkelso/natural-earth-vector` at tag `v5.1.2`, 0.8 MB) | [Public domain](https://www.naturalearthdata.com/about/terms-of-use/) |
| Bbox | `-122.7000000,45.5000000,-122.6400000,45.5400000` (downtown Portland, `minLon,minLat,maxLon,maxLat`) | — |

Each has an environment override: `OVERTURE_RELEASE`, `TRIMET_GTFS_URL`,
`GTFS_DATE`, `MAX_TRIPS`, `PARCELS_URL`, `PDX_BBOX`. The GTFS date must fall inside the
feed's service window; bump `GTFS_DATE` when the feed has moved past
`20261118`. `MAX_TRIPS` windows the time-expanded timetable (default 1000
trips): the full service day is ~300k `StopTime` nodes, more than a browser
tab should be asked to hold.

The parcels shapefile is projected (NAD83 Oregon Statewide Lambert, feet,
EPSG:2913); the build passes `--srid 2913` explicitly and `geo-import`
reprojects to WGS 84, clipping to the bbox, per the convention (WGS 84 only).

## What each build runs

`pdx` — downtown Portland in one graph, so cross-domain queries join without
leaving the store:

```console
$ relate run overture-to-graph --theme places         --release 2026-11-18.0 --bbox $PDX_BBOX -d ../data/pdx
$ relate run overture-to-graph --theme buildings      --release 2026-11-18.0 --bbox $PDX_BBOX -d ../data/pdx
$ relate run overture-to-graph --theme transportation --release 2026-11-18.0 --bbox $PDX_BBOX -d ../data/pdx
$ relate run overture-to-graph --theme divisions      --release 2026-11-18.0 --bbox $PDX_BBOX -d ../data/pdx
$ relate run gtfs-to-graph ../data/downloads/trimet.zip --date 20261118 --walk-to Junction --time-expanded --max-trips "$MAX_TRIPS" -d ../data/pdx
$ relate run geo-import ../data/downloads/taxlots/taxlots.shp --label Parcel --key TLID --srid 2913 --bbox $PDX_BBOX -d ../data/pdx
$ relate run geo-route --mode isochrone --origin -122.6794,45.5189 --weight time --bands 600 --bands 900 --reachable -d ../data/pdx
$ relate run geo-enrich --from Place    --to Isochrone --predicate within --type IN_WALKSHED --to-where "n.band = 900" -d ../data/pdx
$ relate run geo-enrich --from Building --to Isochrone --predicate within --type IN_WALKSHED --to-where "n.band = 600" -d ../data/pdx
$ relate run geo-enrich --from Parcel   --to Isochrone --predicate within --type IN_WALKSHED --to-where "n.band = 900" -d ../data/pdx
$ relate run geo-enrich --from Parcel   --to Division  --predicate within --to-where "n.subtype = 'county'" -d ../data/pdx
```

The walk-shed is Pioneer Courthouse Square at ten- and fifteen-minute bands
(`docs/recipes/walkshed.md`); the parcels join the division hierarchy at the
county level (`docs/recipes/containment.md`).

`h3-fusion` — places and buildings compared cell by cell on one lattice:

```console
$ relate run overture-to-graph --theme places    --release 2026-11-18.0 --bbox $PDX_BBOX -d ../data/h3-fusion
$ relate run overture-to-graph --theme buildings --release 2026-11-18.0 --bbox $PDX_BBOX -d ../data/h3-fusion
$ relate run geo-enrich --from Place    --predicate h3 --res 9 -d ../data/h3-fusion
$ relate run geo-enrich --from Building --predicate h3 --res 9 -d ../data/h3-fusion
```

`fixtures` — the same shapes at toy scale, offline:

```console
$ relate run overture-to-graph ../../fixtures/overture/places --theme places -d ../data/fixtures
$ relate run overture-to-graph ../../fixtures/overture/buildings.parquet --theme buildings -d ../data/fixtures
$ relate run overture-to-graph ../../fixtures/overture/divisions --theme divisions -d ../data/fixtures
$ relate run overture-to-graph ../../fixtures/overture/transportation --theme transportation -d ../data/fixtures
$ relate run geo-import ../../fixtures/downtown-buildings.geojson --label Building -d ../data/fixtures
$ relate run geo-import ../../fixtures/downtown-zoning.geojson --label Zone -d ../data/fixtures
$ relate run geo-import ../../fixtures/downtown-pois.csv --label Poi --key name -d ../data/fixtures
$ relate run geo-enrich --from Building --to Zone --predicate within -d ../data/fixtures
```

Every build ends by dumping the store to the app's store pack — the files
the browser app fetches (`web/public/stores/<store>/`, via `dump_pack.py`), so
a rebuild and the served pack cannot diverge:

```console
$ python3 dump_pack.py ../data/pdx ../../web/public/stores/pdx
$ python3 dump_pack.py ../data/fixtures ../../web/public/stores/fixtures --plain
```

A pack is a `manifest.json` and one JSON Lines part per node label set and per
(start label, relationship type, end label), gzip-compressed. The app loads a
part in batches through the engine's public API, and only the parts a story,
a layer or a query needs (ADR 0016). `--plain` writes the parts uncompressed
so they diff: the form of the three committed packs, `fixtures`, `warehouse` and `borders`.

Smoke-check a built store:

```console
$ relate query -d ../data/fixtures "MATCH (n) RETURN count(n) AS c"
```

## Notes

- Every count a run prints is the host's own; a re-run over an existing store
  merges on stable keys and creates nothing new. The script still starts each
  store fresh so a build is reproducible.
- One TriMet service day with `--time-expanded` windowed to `MAX_TRIPS`
  (default 1000) trips is ~59k `StopTime` nodes; the unwindowed service day is
  ~300k — and the whole-feed timetable (no `--date`) takes minutes and ~6 GB —
  do not.
- `GTFS_DATE` must be a service day the feed covers; a feed older or newer
  than the pinned date fails (or imports an empty day).
