# Example dataset build tooling

Builds the example stores into `examples/data/`:

| Store | Command | Source | Network? |
| --- | --- | --- | --- |
| `pdx` | `./build_data.sh pdx` | Overture places, buildings, transportation, divisions; one TriMet GTFS service day; Metro RLIS taxlots — all co-located in one store | yes |
| `h3-fusion` | `./build_data.sh h3-fusion` | Overture places and buildings on one H3 res-9 lattice (`geo-enrich --predicate h3`) | yes |
| `fixtures` | `./build_data.sh fixtures` | the committed `fixtures/` data (synthetic Overture-shaped GeoParquet, downtown GeoJSON/CSV) | no |
| `warehouse` | `./build_data.sh warehouse` | `fixtures/warehouse/`: a synthetic warehouse in a local frame of metres (`geo-import --frame`, `geo-route --mode snap`, `geo-enrich` on the floor's own metres, and a three-robot plan stored as a timetable); for notebook 12 and the app's floor-plan story. Needs a Python with `relate-db` (`PYTHON=.venv/bin/python`) | no |
| `borders` | `./build_data.sh borders` | Natural Earth 1:110m countries (public domain; one 0.8 MB download, pinned to release v5.1.2, trimmed by `make_borders.py`) through `geo-import`, and every pair that shares a border through `geo-enrich --predicate touches --props sharedBoundaryM`: 177 countries, 314 borders | once |
| `districts` | `./build_data.sh districts` | 2020 TIGER/Line census tracts of Multnomah County, Oregon (one county cut from the state's file by `ogr2ogr`, which must be on `PATH`) through `geo-import`; every pair that touches through `geo-enrich --predicate touches --props sharedBoundaryM`; each tract's 2020 Census population and two plans of four districts set by `make_districts.py`: 197 tracts, 610 touching pairs. `stores/districts.sh`; recipe `docs/recipes/redistricting.md`. Needs a Python with `relate-db` | once (10.5 MB) |
| `conflation` | `./build_data.sh conflation` | OpenStreetMap points of interest (`osm-to-graph` on Geofabrik's Oregon extract) and Overture places for Nob Hill and the Pearl District; the pairs within 50 m through `geo-enrich --predicate dwithin`; names scored and matches stored by `make_conflation.py`: 818 named points, 5,117 places, 22,696 candidates, 536 matches. `stores/conflation.sh` (uses `story_lib.sh` to install `osm-to-graph`); recipe `docs/recipes/conflation.md`. Needs a Python with `relate-db` | yes (244 MB once, then Overture) |
| `one-way-out` | `./build_data.sh one-way-out` | The streets of Paradise, California a car may use (`osm-to-graph --network drive` on Geofabrik's Northern California extract, windowed by `--bbox`); CAL FIRE's Fire Hazard Severity Zones, cut to the box by `ogr2ogr` (which must be on `PATH`) and imported by `geo-import`; each junction's zone through `geo-enrich --predicate within`; the pockets one closed street cuts off, found by `make_egress.py` and imported by `geo-import`: 3,517 junctions, 8,174 segments, 20 zones, 864 pockets. `stores/one-way-out.sh` (uses `story_lib.sh`); recipe `docs/recipes/single-egress.md`. Needs a Python with `relate-db` | yes (631 MB once, shared with `trace`; then 7 MB) |
| `trace` | `./build_data.sh trace` | One OpenStreetMap public GPS trace (a drive through north Berkeley, California) thinned and trimmed by `make_trace.py`, its track and fixes through `geo-import` (GPX); the streets around it through `osm-to-graph`; each fix snapped by `geo-route --mode snap` and the drive rebuilt by `geo-route --mode pairs --steps`: 497 fixes, 1,079 junctions, 64 routed legs. `stores/trace.sh` (uses `story_lib.sh`); recipe `docs/recipes/gps-trace.md`. Needs a Python with `relate-db` and `defusedxml` | yes (the same 631 MB once; then 0.9 MB) |

`./build_data.sh` with no argument builds all nine stores. The script runs `cargo build --release` for each package every time (a no-op when nothing
changed) and re-assembles and re-installs a package whose executable is newer than the copy
in `dist/`, so a store is never built with a stale package. Every build starts from an
empty store directory: everything under `examples/data/` is a generated
artifact (gitignored), so a rebuild is always clean. The networked builds cache
their downloads in `examples/data/downloads/`.

## Requirements

- `relate` >= 1.7.0 on `PATH` (the script checks).
- `cargo` (release channel), `curl`, `unzip`, Node.js 22 or newer for ontology installation.
- `python3` with `relate-db` 1.7.0 for dumping the browser packs. Install it
  from the repository root with `python3 -m pip install -r examples/tools/requirements.txt`.
- The packages for the stores and notebooks — `geo-import`, `geo-enrich`,
  `geo-describe`, `geo-analyze`, `geo-route`, `overture-to-graph`, `gtfs-to-graph` — are built from this repo
  on first run (`cargo build --release`) and installed into a data-local
  relate config at `examples/data/xdg/`; nothing outside `examples/data/` is
  written. The script always uses that config, so a pre-existing global
  install is neither used nor touched.

## Store ontologies

Each build installs the corresponding [ontology profile](../../browser/ontology/profiles.js)
before exporting a pack. The browser app uses that same profile on opening the pack,
including parts that have yet to load. No npm install is needed for the native installer.

To add or update metadata on an **existing** example database without rebuilding its data,
run these commands from the repository root. The directory name selects the profile.
Pass the profile as a second argument if you renamed the database.

```sh
node examples/tools/install_ontology.mjs examples/data/fixtures
relate query -d examples/data/fixtures --read-only --mode jsonl "CALL db.ontology.get('json')"
```

The installer creates `relate.yaml` with ontology preview enabled if missing. It leaves
existing configuration and custom ontologies intact. For an existing config without
preview, add `ontology` to its `preview` list or use `--preview ontology` when querying. The installer calls
`db.ontology.set` and verifies the result. It never runs `db.ontology.apply`.

## Sources (pinned)

| Source | Value | Licence |
| --- | --- | --- |
| Overture release | `2026-11-18.0` (schema v2.0.0) | Overture places CDLA-Permissive 2.0; buildings and transportation derive from OpenStreetMap, ODbL |
| TriMet GTFS | `https://developer.trimet.org/schedule/gtfs.zip`, service day `20270113` | TriMet open data |
| Parcels | Metro RLIS "Taxlots (Public) - Download" item `9d3c396ffad44649bc7451465aa300f0` (`taxlots_public.zip`, ~220 MB, EPSG:2913) | [RLIS Open Database End User License Agreement](https://rlisdiscovery.oregonmetro.gov/pages/open-database-license) |
| Countries | Natural Earth 1:110m `ne_110m_admin_0_countries` (GeoJSON from `nvkelso/natural-earth-vector` at tag `v5.1.2`, 0.8 MB) | [Public domain](https://www.naturalearthdata.com/about/terms-of-use/) |
| Census tracts (`districts`) | U.S. Census Bureau 2020 TIGER/Line tracts for Oregon, `https://www2.census.gov/geo/tiger/TIGER2020/TRACT/tl_2020_41_tract.zip` (10.5 MB, NAD83; county `051` kept). Overrides: `TIGER_TRACTS_URL`, `DISTRICTS_COUNTY` | Public domain (U.S. Government work); cite as U.S. Census Bureau, TIGER/Line Shapefiles, 2020 |
| Tract populations (`districts`) | U.S. Census Bureau 2020 Centers of Population by tract for Oregon, `https://www2.census.gov/geo/docs/reference/cenpop2020/tract/CenPop2020_Mean_TR41.txt` (42 kB; its `POPULATION` column is the 2020 Census count). Override: `CENPOP_TRACTS_URL` | Public domain (U.S. Government work) |
| OpenStreetMap (`conflation`) | Geofabrik's Oregon extract, the snapshot of 2026-01-01: `https://download.geofabrik.de/north-america/us/oregon-260101.osm.pbf` (244 MB), windowed to `-122.7050000,45.5220000,-122.6750000,45.5360000`. Overrides: `CONFLATION_OSM_URL`, `CONFLATION_BBOX`, `CONFLATION_RADIUS_M` | [ODbL 1.0](https://www.openstreetmap.org/copyright), © OpenStreetMap contributors |
| Overture places (`conflation`) | The Overture release above, for the same box | CDLA-Permissive 2.0 |
| OpenStreetMap (`one-way-out`, `trace`) | Geofabrik's Northern California extract, the snapshot of 2026-01-01: `https://download.geofabrik.de/north-america/us/california/norcal/norcal-260101.osm.pbf` (631 MB; md5 `c1cbc881afd46b362c64fdcdf8a29347` as downloaded), windowed to `-121.6800000,39.7000000,-121.5300000,39.8300000` (Paradise) and `-122.2910000,37.8740000,-122.2650000,37.8930000` (north Berkeley). Overrides: `OWO_OSM_URL`, `OWO_BBOX`, `OWO_JUDGED`, `TRACE_OSM_URL`, `TRACE_BBOX` | [ODbL 1.0](https://www.openstreetmap.org/copyright), © OpenStreetMap contributors |
| Fire hazard zones (`one-way-out`) | CAL FIRE / Office of the State Fire Marshal, Fire Hazard Severity Zones: the State Responsibility Area map adopted 2024-04-01 (feature service `FHSZSRA_23_3`, 7.0 MB for the box) and the Local Responsibility Area map dated 2025-03-24 (`FHSALRA25_v1_All`, 24 kB), from `https://services1.arcgis.com/jUJYIo9tSA7EHvfZ/arcgis/rest/services`; one query each for the zones that intersect the box. Override: `FHSZ_SERVICES` | No licence is named. The items carry CAL FIRE's disclaimer of warranty and liability and refer questions on terms of use to `calfire.egis@fire.ca.gov`; cite the California Department of Forestry and Fire Protection, and note that the zones are clipped here |
| GPS trace (`trace`) | OpenStreetMap public GPS trace `11114865` (identifiable; account `sunnypilot`; recorded 2023-10-16), `https://www.openstreetmap.org/trace/11114865/data` (0.9 MB; sha256 `b33af6f7d68fa7b414cbd483e4a579bbf60bdbf370af334d000d128341e0dc59`). Overrides: `TRACE_ID`, `TRACE_GPX_URL`, `TRACE_MAX_SNAP_M` | Contributed under the [OpenStreetMap Contributor Terms](https://osmfoundation.org/wiki/Licence/Contributor_Terms) (the OSMF may distribute under ODbL 1.0); OSM names no separate licence for traces. © OpenStreetMap contributors |
| Bbox | `-122.7000000,45.5000000,-122.6400000,45.5400000` (downtown Portland, `minLon,minLat,maxLon,maxLat`) | — |

Each has an environment override: `OVERTURE_RELEASE`, `TRIMET_GTFS_URL`,
`GTFS_DATE`, `MAX_TRIPS`, `PARCELS_URL`, `PDX_BBOX`. The GTFS date must fall inside the
feed's service window; bump `GTFS_DATE` when the feed has moved past
`20270113`. `MAX_TRIPS` windows the time-expanded timetable (default 1000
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
$ relate run gtfs-to-graph ../data/downloads/trimet.zip --date 20270113 --walk-to Junction --time-expanded --max-trips "$MAX_TRIPS" -d ../data/pdx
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
$ python3 dump_pack.py ../data/pdx ../../web/public/stores/pdx --pdx-walkshed --gtfs-feed ../data/downloads/trimet.zip
$ python3 dump_pack.py ../data/fixtures ../../web/public/stores/fixtures --plain
```

For Portland, `--pdx-walkshed` uses Shapely 2 to verify the full set
of building keys against the 600-second hull before replacing the pack.
It records the street release, run, origin, footprint and point totals
and disagreement keys for the [walkshed comparison](../../docs/recipes/walkshed.md#which-geometry-qualifies).
Example doors are illustrative wall locations. The comparison rejects
ambiguous builds with multiple street releases or walking runs.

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

## The site's pictures

`node examples/tools/site_thumbs.mjs` opens every notebook page of a rendered site
(`quarto render examples/site --execute` first) in the installed Chrome and saves a 480 px
picture of its most telling output to `examples/site/thumbs/NN.jpg`, which the gallery page
shows. The pictures are committed; run it again after a notebook's figures change.

## Timetable coverage

The Portland build selects **one TriMet service day** in America/Los_Angeles.
The default cap of 1,000 trips takes a window in trip ID order. It can leave
entire routes out of a clock, journey or call ranking. Loading more browser
parts cannot reconstruct those calls. For the 2027-01-13 reference build,
58,873 calls represent 1,000 of 6,157 trips and 10 of 81 route keys.

`dump_pack.py` writes an optional `timetable` entry in `manifest.json`.
Compare distinct `Trip.key` values against `StopTime.tripKey` for each
`routeKey`. A timed trip here means at least one matching call. Playback
needs two located calls. The latest GTFS run provides the date, cap, run
key and status. The Portland builder supplies `--gtfs-feed` so the manifest
also records the ZIP's SHA-256. Compare this digest when reproducing results
because the feed URL changes in place.

- **Complete** requires a completed import with a timed call for every trip.
- **Partial** indicates an import window or trips without calls.
- **Interrupted** indicates an unsuccessful import, skips, missing date or inconsistent trip keys.
- **Empty** means a successful day with no scheduled trips. Check the date.

To build every timed trip, use a separate checkout or save any example
data first. The script rebuilds the example store and replaces its pack.
Select a date covered by your cached `examples/data/downloads/trimet.zip`.

```sh
GTFS_DATE=20270113 MAX_TRIPS=0 sh examples/tools/build_data.sh pdx
python3 -c 'import json; print(json.load(open("web/public/stores/pdx/manifest.json"))["timetable"])'
```

Verify `state` is `complete` and the dates and digest match before comparing
journeys. A full service day can exceed a browser's memory budget. The
[CLI recipe](../../docs/recipes/multimodal.md) shows how to query it on disk.
Even complete timetables describe scheduled service. They cannot establish
passenger counts, actual vehicle positions, cancellations or delays.

### Pack revisions and coverage

Each new format-1 manifest records the uncompressed UTF-8 byte length
(`decodedBytes`) and SHA-256 of each JSON Lines stream (`sha256`). The
snapshot `revision` hashes the sorted-key JSON manifest including those
part descriptors, before optional story summaries. Even a same-length
coordinate edit changes the revision. The map uses it to invalidate the
curated OPFS copy and uses the part hashes to key downloads. These are
cache identifiers. The loader verifies row counts, without authenticating
the publisher or the payload. Older packs use the legacy counts-and-size
fingerprint and cannot detect same-size replacements. Rebuild them to
enable revision checks. See [Coverage](../../web/README.md) for query scope.

The borders pack retains all 177 Natural Earth country outlines. The polar
outline of Antarctica spans every longitude. The pack was built when joins
required extents under 180°, so both sides of the border join and the list
of countries without a recorded border exclude `ATA`. The other 176 outlines
yield 314 pairs. `geo-enrich` now accepts `ATA` too and finds no neighbour
for it, which leaves those pairs unchanged.
