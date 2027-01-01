---
name: spatially-relate
description: Build and query spatial graphs in a Relate store with the spatially-relate extension packages (geo-inspect, geo-import, geo-enrich, geo-route, geo-analyze, geo-export, geo-describe, overture-to-graph, osm-to-graph, gtfs-to-graph, parcel-to-graph). Use when the user wants to load geospatial files or Overture Maps / OpenStreetMap / GTFS data into Relate, relate features spatially (within, touches, near, nearest), compute walk-sheds, routes or transit trips, or answer "what is near / inside / reachable from" questions with Cypher.
---

# spatially-relate

Spatial extension packages for the Relate graph database. They turn geometry into graph
structure: you **precompute** spatial relationships once, then answer questions with plain
Cypher traversals. Relate has no spatial join at query time; these packages are how spatial
data becomes traversable.

Every package runs as `relate run <package> [args] -d <store>`. This skill assumes the
`relate` skill for general Cypher and CLI use.

## The loop

1. **Look before loading.** `relate run geo-inspect <file>` reports format, CRS, feature
   count, extent, columns and a ready-to-run import command. `relate run geo-describe -d
   <store>` reports what a store already holds and how it got there.
2. **Import.** `geo-import` for any file; `overture-to-graph`, `osm-to-graph`,
   `gtfs-to-graph` for those datasets; `parcel-to-graph` for normalised parcel files.
3. **Size, then enrich.** `geo-enrich … --dry-run` says how many relationships a join
   would write. Then run it without `--dry-run`.
4. **Query with Cypher.** `relate query -d <store> --mode jsonl "MATCH …"`.
5. **Export** a result for a map with `geo-export`.

## Rules that prevent wrong answers

- **Flags:** booleans are bare (`--dry-run`, never `--dry-run true`). Write `--flag value`,
  never `--flag=value`. A value starting with `-` is fine after the space
  (`--bbox -122.70,45.50,-122.64,45.54`). Repeat a repeatable flag: `--props a --props b`.
- **Always pass `--json`** when you will act on the result. It prints one JSON object:
  `status`, `message` (the one-line headline), `rowsSent`, `nodesCreated`,
  `relationshipsCreated`, `skipped`, `warnings`, `nextOffset`, `continuation`, `details`
  (package-specific facts) and `starters` (ready-to-run Cypher for what was just written:
  read them, they show the shapes and property names). Counts are the database's own.
- **Check `status`.** `complete` is done. `window` means a requested window finished: run
  the `continuation` command (replace `<store>`) until status is `complete`. `capacity`
  means the store is full: tell the user. `dry-run` wrote nothing; the count is in
  `details.pairs`. Read `warnings`; `skipped > 0` means some source records were not
  imported.
- **`--help` only lists flag names and kinds.** What each flag means is in
  [flags.md](flags.md), next to this file.
- **`rowsSent` is not `created`.** Re-running a command merges the same rows and creates
  nothing. That is success, not failure. Do not retry because `nodesCreated` is 0 on a
  re-run.
- **Everything is stored in WGS 84** (lon, lat), with one exception below. `--bbox` is
  `minLon,minLat,maxLon,maxLat`. If `geo-inspect` says the CRS is undeclared or the
  coordinates do not look like degrees, pass `--srid <EPSG>` to the import.
- **Indoor and robotics data lives in a local frame.** A floor plan or a robot's map is in
  metres from its own origin, not in degrees: import it with `--frame <key>` (and inspect
  it with `geo-inspect --frame <key>`). Nothing is reprojected; `loc` is a Cartesian point
  (`n.loc.x`, `n.loc.y`, not `.longitude`), `geom` is WKT in metres, measures are planar,
  and every feature carries `frame`. A label is entirely WGS 84 or entirely one frame, and
  the packages refuse to join two spaces. `geo-enrich` and `geo-route` work in a frame
  unchanged (give `geo-route` the network with `--node-label`/`--edge-type`, and
  `--speed-mps` for travel time); `geo-export` writes a framed label as CSV, or as GeoJSON
  only if the frame was given `--frame-origin` and `--frame-bearing`. `--bbox` and
  `--origin` are then the frame's metres. The contract is `docs/conventions.md`.
- **Direction of relationships:** `(a)-[:WITHIN]->(b)` means a is within b. Symmetric
  relationships from a self-join (`TOUCHES`, `NEAR` from `dwithin`, `ADJACENT`) are stored
  once per pair: match them without an arrow, `(a)-[:TOUCHES]-(b)`.
- **A street network is directional:** `(a)-[:SEGMENT]->(b)` means you can travel a to b;
  `foot`, `bike`, `car` on the relationship say who can. Use `geo-route` for routing rather
  than variable-length Cypher over `SEGMENT` on a real city (too many paths).
- **Remote reads need a box.** `--release` and `s3://`/`https://` paths require `--bbox`.
  Expect 5 to 25 seconds and tens to hundreds of megabytes per theme (mostly file indexes),
  whatever the box size.
- **Make the box bigger than the question.** Anything outside the imported box does not
  exist: a walk-shed or radius that reaches the edge is silently cut off there. For an
  N-metre question import at least N plus half again on every side. One degree of latitude
  is about 111 km; one degree of longitude is about 111 km × cos(latitude). Afterwards,
  compare the result's `bbox` with the box you imported.
- **`within` means the whole geometry.** `geo-enrich --predicate within` relates a building
  only if its entire footprint is inside the polygon; one straddling the edge is not. Use
  `intersects` to include those.

## What every imported node has

`key` (stable id; all writes MERGE on it), `loc` (a POINT: the feature itself, a line's
midpoint, or a polygon's interior centre), `geom` (WKT), `geomType`, `bbox`
(`[west, south, east, north]`), and where they apply `lengthM`, `areaM2`, `perimeterM`.
Source attributes are ordinary properties. A source column named like a convention property
is stored as `src_<name>`.

Useful Cypher on those:

```cypher
// within 500 m of a point (uses the point index)
MATCH (n:Place)
WHERE point.distance(n.loc, point({longitude: -122.679, latitude: 45.519})) < 500
RETURN n.name, n.category
// bbox pre-filter without parsing WKT
MATCH (n:Building) WHERE n.bbox[0] <= $east AND n.bbox[2] >= $west
                     AND n.bbox[1] <= $north AND n.bbox[3] >= $south RETURN n.key
```

## Which package answers which question

| Question | Do this |
| --- | --- |
| What is in this file? | `geo-inspect <file>` |
| What is in this store? | `geo-describe` (add `--label X` for one label's properties) |
| Load a GeoJSON / CSV / Shapefile / GeoPackage / FlatGeobuf / GeoParquet / GPX file | `geo-import <file> --label X [--key col] [--srid N]` |
| Load bike or scooter share stations (GBFS) | `geo-import station_information.json --label Station` (download the feed first) |
| Join a statistics table (census, sales) to stored boundaries | `geo-import table.csv --label X --attach --key <id column>` |
| Load places, buildings, streets or admin areas for an area | `overture-to-graph --theme places\|buildings\|transportation\|divisions --release latest --bbox …` |
| Where is this street address? | `overture-to-graph --theme addresses --release <id> --bbox …`, then `MATCH (a:Address {number: '110', street: 'Main St'}) RETURN a.loc`. Matching is exact: no fuzzy search |
| Inspect selected Base features | `overture-to-graph --theme base --type water --type infrastructure --release <id> --bbox …` |
| How much road length has a known surface? | Import transportation with `--intervals`, then `geo-describe --rel-type SEGMENT --field roadSurface --length-weighted --json` |
| Compare two footprint datasets | `geo-enrich --from Building --to Survey --predicate match --json`. Review ties and source versions before accepting any value |
| Load a street network from an OSM extract | `osm-to-graph <file.osm.pbf>` |
| Load a transit feed | `gtfs-to-graph <feed.zip> --date YYYYMMDD [--time-expanded]` |
| Which A are inside which B? | `geo-enrich --from A --to B --predicate within` then `(a)-[:WITHIN]->(b)` |
| Which features share a border? (adjacency / dual graph) | `geo-enrich --from A --predicate touches --props sharedBoundaryM` |
| Which A are within N metres of B? | `geo-enrich --from A --to B --predicate dwithin --distance-m N --props distanceM` (add `--geometry` for edge-to-edge distance between lines/polygons) |
| The k nearest B for every A | `geo-enrich --from A --to B --predicate knn --k K --props distanceM` → `[:NEAR {rank, distanceM}]` |
| Put several datasets on one grid | `geo-enrich --from A --predicate h3 --res 9` for each label → `(a)-[:IN_CELL]->(:H3Cell)` |
| What can be reached within N metres or seconds? | `geo-route --mode isochrone --origin lon,lat --bands N [--weight time] [--profile walk\|bike\|drive]`, then `geo-enrich --from A --to Isochrone --predicate within` |
| Walk-sheds around many things at once | `geo-route --mode isochrone --origins-from Label [--origins-where "n.category = 'school'"] --bands N` |
| Cut a line, review a crossing, sample terrain or return a feature page | `geo-analyze --operation OP --request @request.json --json` |
| Route through stops, compare alternatives or match a track | `geo-route --mode waypoints\|alternatives\|match-track --request @request.json --json` |
| Route between points | `geo-route --mode pairs --pairs pairs.csv [--steps]` |
| Nearest hospital by road, for every place | `geo-route --mode nearest-facility --snap-label Place --facility-label Hospital` |
| Earliest arrival by transit | `geo-route --mode transit --from-stop K --to-stop K --depart HH:MM` (needs `gtfs-to-graph --time-expanded`) |
| Make a map file | `geo-export --label X --out x.geojson` (or `--rel-type SEGMENT`) |
| Hand a layer to DuckDB or GeoPandas | `geo-export --label X --out x.parquet` (GeoParquet, typed columns) |

[flags.md](flags.md) explains every flag of every package.

## Worked example: what is within an 800 m walk?

```sh
BB="-122.70,45.50,-122.64,45.54"            # downtown Portland
relate run overture-to-graph --theme places         --release latest --bbox $BB -d ./pdx --json
relate run overture-to-graph --theme transportation --release latest --bbox $BB -d ./pdx --json
relate run geo-route --mode isochrone --origin -122.6794,45.5189 --bands 800 -d ./pdx --json
relate run geo-enrich --from Place --to Isochrone --predicate within \
    --type IN_WALKSHED --to-where "n.band = 800" -d ./pdx --json
relate query -d ./pdx --mode jsonl \
  "MATCH (p:Place)-[:IN_WALKSHED]->(:Isochrone {band: 800})
   WHERE p.category IS NOT NULL
   RETURN p.category AS category, count(*) AS n ORDER BY n DESC, category LIMIT 10"
```

An isochrone is a node with a polygon, so "inside the walk-shed" is one more `geo-enrich`
and then ordinary Cypher. Good to know about the result:

- `--origin lon,lat` is snapped to the nearest street junction (up to `--max-snap-m`,
  250 m); `(:Isochrone)-[:ISOCHRONE_OF]->(:Junction)` points at it and `originSnapM` says
  how far it moved.
- `(:Isochrone)` has `band` (a float: `{band: 800}` matches 800.0), `unit` (`m` or `s`),
  `profile`, `weight`, `nodes` (how many junctions it reached), `areaM2`, `originKey` and
  the usual `geom`/`bbox`.
- Add `--reachable` to also write `(:Junction)-[:REACHABLE {cost}]->(:Isochrone)` for every
  junction reached. Re-running with `--reachable` later adds them without disturbing
  anything else.
- Re-running the same origin, profile and weight keeps bands you list again (and whatever
  is related to them) and deletes bands you no longer list.
- `--bands` is in metres by default. For time, pass `--weight time` and give seconds:
  `--weight time --bands 600` is a ten-minute walk at 5 km/h.
- A `Junction` is any network node, including mid-block shape breaks and dead ends, not
  only street intersections. For intersections, count junctions with three or more
  distinct neighbours. The same pattern scores every building by the amenities it can
walk to: isochrones `--origins-from Place --origins-where "n.category IN [...]"`, then
`geo-enrich --from Building --to Isochrone --predicate within`, then
`(b:Building)-[:WITHIN]->(:Isochrone)-[:ISOCHRONE_OF]->(p:Place)`.

## Overture property names

- `Place`: `name`, `category`, `basic_category`, `address`, `locality`, `region`,
  `postcode`, `country`, `brand`, `website`, `phone`, `confidence`.
  - `category` is Overture's fine-grained taxonomy value in snake_case (`coffee_shop`,
    `cafe`, `grocery_store`, `legal_service`); `basic_category` is a coarser roll-up
    (`restaurant`, `professional_service`). They give different top-tens: say which you
    used. Some places have neither. Find values with
    `MATCH (p:Place) RETURN p.category, count(*) ORDER BY count(*) DESC`.
  - `confidence` is Overture's 0-to-1 belief that the place exists. Nothing is filtered on
    import; for counts of real, current businesses consider `WHERE p.confidence >= 0.8`,
    and say so.
- `Address`: `number`, `street`, `unit`, `postcode`, `postalCity`, `country`, `levels`
  (administrative areas, largest first), `region`, `locality`, `address` (number, street
  and unit on one line). Coverage varies by country: say so when a lookup finds nothing.
- `Building`: `name`, `height` (metres), `numFloors`, `class`, `subtype`. Many buildings
  have no `height`. Request both `--type building --type building_part`
  for `(part:BuildingPart)-[:PART_OF]->(parent:Building)`. Use the source
  parent ID to resolve orphans on a later import.
- `Division`: `name`, `subtype` (`country`, `region`, `county`, `locality`, `macrohood`,
  `neighborhood`, …), with `(child)-[:PART_OF]->(parent)`.
- `Junction` (also labelled `Connector`) and `SEGMENT` relationships: the street network.
  The default import (`--subtypes road`) includes footways, steps, cycleways and paths as
  well as roads; rail and water are left out.

Use the [regional workflow guide](../../docs/regional-workflows.md) for
line measures, temporary edge positions, track matching, terrain, crossing
evidence and managed updates. Ordinary joins are additive. A scoped
replacement can retract previous assertions, so verify the owner, complete
partition, dataset versions and expected revision before publishing.

## Limits to tell the user about

- Geometry-to-geometry joins hold the `--to` side in memory: fine for millions of simple
  features, not for a planet.
- No reprojection grids: datum shifts such as NAD27 to WGS 84 are approximate.
- Isochrone polygons are hulls of the reached junctions, not buffers of the streets.
- Turn restrictions are stored by `osm-to-graph --turn-restrictions` and ignored by `geo-route`
  unless you pass `--turns`, which covers via-node rules in `pairs`, `waypoints` and
  `alternatives` only.
- Transit routing finds the earliest arrival for one service day; it does not minimise
  transfers.
- Private S3 buckets are not supported; remote reads are anonymous.
