# spatially-relate: every flag

`relate run <package> --help` lists flag names and kinds only. This is what they mean.
Booleans are bare flags; everything else is `--flag value`. Every package takes `--json`
(print the run summary as one JSON object) and the host's `-d <store>`.

The five import commands accept `--plan` for a read-only preflight.
Reapply `--max-transfer-bytes`, `--max-decoded-bytes` and `--max-features`
on execution. Zero disables a limit. Earlier batches can survive a refusal.
See [import controls](../../docs/native-imports.md).

## geo-inspect `<FILE>`

Describe a file (or directory, glob, `s3://` or `https://` path) before importing. Writes
nothing.

| Flag | Meaning |
| --- | --- |
| `--layer` | The layer of a GeoPackage |
| `--srid` | Treat the file as this EPSG code (as `geo-import --srid` would) |
| `--frame` | Read the file as metres in the local frame of this key (as `geo-import --frame` would): a floor plan, a robot's map |
| `--sample` | Features to scan for types, null rates and uniqueness (default 10000) |
| `--full` | Scan everything instead of a sample |
| `--bbox` | Inspect only features inside `minLon,minLat,maxLon,maxLat` |
| `--wkt-column`, `--lon-column`, `--lat-column`, `--types` | CSV handling, as in `geo-import` |
| `--key` | Check this property as the stable key: missing values are reported as rejections |
| `--validate` | Also check geometry topology and encoding, and reject invalid features |
| `--report-offset`, `--report-limit` | Page through the rejection report in `details.rejections`: start (from 0) and page size (1 to 100, default 20). Not the feature `--offset` |
| `--json` | Print the run summary as one JSON object and nothing else |

## geo-import `<FILE>`

Any GeoJSON, CSV, Shapefile, FlatGeobuf, GeoParquet, GeoPackage or GPX file (or directory,
glob, `s3://`/`https://` GeoParquet) to nodes of one label.

| Flag | Meaning |
| --- | --- |
| `--label` | The node label (default `Feature`) |
| `--key` | The property to use as each node's stable key. Without it: the format's own feature id, else a content hash |
| `--attach` | FILE is a CSV table with no geometry: set each row's values on the stored `--label` node whose key is the row's `--key` cell. Creates nothing. Unmatched rows are skipped and counted |
| `--props` | Repeatable: keep only these properties (default: all) |
| `--srid` | The source's EPSG code, when the file does not declare it or declares it wrongly |
| `--frame` | Import into the local frame of this key: the coordinates are metres and are stored as they are, not reprojected (indoor and robotics data). Not with `--srid` or `--h3`; `--simplify-m` and `--bbox` are then in the frame's metres |
| `--floor` | With `--frame`: the storey every feature of the file is on |
| `--frame-origin`, `--frame-bearing` | With `--frame`: where the frame's origin is (`lon,lat`) and which way its +y axis points (degrees clockwise from north), when it is georeferenced |
| `--layer` | GeoPackage layer |
| `--wkt-column` / `--lon-column`, `--lat-column` | CSV: where the geometry is, when not obvious from the header |
| `--types` | CSV: force column types, `zip:string,pop:int` |
| `--bbox` | Import only features whose bounding box intersects `minLon,minLat,maxLon,maxLat` (WGS 84, whatever the source CRS) |
| `--limit`, `--offset` | Import a window of the features; the summary prints the command that continues |
| `--simplify-m` | Simplify lines and polygons with this tolerance in metres |
| `--max-vertices` | Skip (and name) a feature with more vertices than this after simplification (default 50000) |
| `--h3` | Repeatable resolution: also store the H3 cell of each feature as `h3r<res>` |
| `--flatten` | Lift one level of nested fields to `parent_child` properties instead of storing them as JSON strings |
| `--no-point-index` | Do not create the point index on `loc` |
| `--strict` | Fail on the first feature that cannot be imported instead of skipping it |
| `--allow-full-remote` | Allow a remote read with no `--bbox` |
| `--plan` | Read-only preflight: estimate transfer, decoded bytes and features. Writes nothing and records no run |
| `--max-transfer-bytes`, `--max-decoded-bytes`, `--max-features` | Refuse to go past this budget (0, the default, disables it). Pass the same values to the plan and the execution. A refusal never advances the source cursor |
| `--validate` | Also check geometry topology and encoding, and reject invalid features |
| `--report-offset`, `--report-limit` | Page through the rejection report in `details.rejections`: start (from 0) and page size (1 to 100, default 20). Not the feature `--offset` |
| `--json` | Print the run summary as one JSON object and nothing else |

## overture-to-graph `[PATH_OR_URL]`

Overture Maps themes, from a local extract or straight from the public bucket.

| Flag | Meaning |
| --- | --- |
| `--type` | Repeat one or more Base types (infrastructure, water, land, land_cover, land_use) or building types (building, building_part) |
| `--parts` | Separate parts extract alongside a parent building extract |
| `--polygon` | WGS84 GeoJSON polygon or multipolygon for Base, places or buildings |
| `--field` | Repeat selected source paths for Base, places or buildings. Incompatible with raw properties |
| `--provenance` | Keep source identity, release and ordered source records when available |
| `--intervals` | Preserve road evidence per directed connector piece |
| `--theme` | `base`, `places`, `addresses`, `buildings`, `divisions` or `transportation` (required) |
| `--release` | Read from the public bucket: a release id (`2026-11-18.0`) or `latest`. Needs `--bbox`. Instead of a path |
| `--bbox` | `minLon,minLat,maxLon,maxLat` |
| `--max-rows`, `--offset` | A window of features (segments for transportation); not for divisions |
| `--raw-props` | Also keep the nested source columns whole as `raw_<column>` JSON strings |
| `--subtypes` | Transportation: comma list of `road`, `rail`, `water` (default `road`, which includes footways, steps and paths) |
| `--segments`, `--connectors` | Transportation: the two inputs, when they are separate local files |
| `--segment-nodes` | Transportation: also write each segment as a `(:Segment)` node |
| `--simplify-m`, `--max-vertices` | Buildings and divisions: as in `geo-import` (default: no cap) |
| `--audit-limit` | Transportation: report up to this many (at most 1000) omitted connector pairs of the current window (default 0: no report) |
| `--plan` | Read-only preflight: estimate transfer, decoded bytes and features. Writes nothing and records no run |
| `--max-transfer-bytes`, `--max-decoded-bytes`, `--max-features` | Refuse to go past this budget (0, the default, disables it). Pass the same values to the plan and the execution. A refusal never advances the source cursor |
| `--json` | Print the run summary as one JSON object and nothing else |

## osm-to-graph `<FILE.osm.pbf>`

An OpenStreetMap extract as a street network.

| Flag | Meaning |
| --- | --- |
| `--network` | Which ways to import: `all` (default), `drive`, `walk`, `bike` |
| `--bbox` | Only ways with a node inside the box |
| `--no-simplify` | Make every way node a junction instead of only real intersections |
| `--pois` | Also write tagged nodes as `(:Place)` |
| `--tags` | Repeatable tag key (`amenity`, `shop`): which nodes become places (implies `--pois`) |
| `--way-tag` | Repeat a way tag to retain on directed SEGMENT relationships |
| `--turn-restrictions` | Also store turn restrictions as `NO_TURN` / `ONLY_TURN` (experimental). Routing ignores them unless you pass `geo-route --turns` |
| `--max-ways`, `--offset` | Import a window of ways |
| `--plan` | Read-only preflight: estimate transfer, decoded bytes and features. Writes nothing and records no run |
| `--max-transfer-bytes`, `--max-decoded-bytes`, `--max-features` | Refuse to go past this budget (0, the default, disables it). Pass the same values to the plan and the execution. A refusal never advances the source cursor |
| `--json` | Print the run summary as one JSON object and nothing else |

## gtfs-to-graph `<FEED.zip or directory>`

One service day of a transit feed.

| Flag | Meaning |
| --- | --- |
| `--date` | The service day, `YYYYMMDD`. Always pass it |
| `--time-expanded` | Also store the timetable (`StopTime`, `RIDE`, `WAIT`); needed for transit routing |
| `--transfer-m` | Stops within this many metres get a `TRANSFER` (default 200; 0 turns it off) |
| `--walk-to` | The street-network label stops are joined to with `WALK` (default `Junction`; empty to skip) |
| `--walk-max-m` | Do not join a stop farther than this from the network (default 250) |
| `--max-trips`, `--offset` | A window of trips for the timetable (only with `--time-expanded`) |
| `--plan` | Read-only preflight: estimate transfer, decoded bytes and features. Writes nothing and records no run |
| `--max-transfer-bytes`, `--max-decoded-bytes`, `--max-features` | Refuse to go past this budget (0, the default, disables it). Pass the same values to the plan and the execution. A refusal never advances the source cursor |
| `--json` | Print the run summary as one JSON object and nothing else |

## parcel-to-graph `<PATH_OR_URL>`

Land parcels in the [parcel schema](../../parcels/schema/parcel.md), from one GeoParquet file
or a directory of them, or from a published release, to `Parcel` nodes. No public parcel
release exists yet, and no address is built in.

| Flag | Meaning |
| --- | --- |
| `--release` | Read a published release instead of the positional: an `https` address or a local directory, with or without a release id at its end. `latest` or a bare release id reads this project's address, which has no release yet. Needs `--area`, `--bbox` or `--polygon`, except with `--list-areas`. Its files are checked against its manifest before anything is written |
| `--area` | Repeatable: import the parcels that lie in this area, `<country>/<kind>/<code>`, such as `us/county/55025` or `gb/lad/E09000033`. Repeats are a union. `--list-areas` shows the codes present |
| `--bbox` | `minLon,minLat,maxLon,maxLat`. Keeps parcels whose bounds meet the box |
| `--polygon` | WKT, or a file of GeoJSON or WKT polygons, in WGS 84. Keeps parcels that intersect one of them |
| `--no-share-alike` | Leave out the files with a share-alike source, whose terms bind what is derived from them. Not with `--list-areas` |
| `--list-areas` | Read-only: count the selected parcels in each area and write nothing. Takes the selection flags only. With `--release` and no selector it reads the release's index and no parcel |
| `--area-name` | With `--list-areas` and `--release`: list only the areas whose name contains this text, in any case. Use the selector it prints with `--area` |
| `--max-rows`, `--offset` | A window of parcels, counted in file order after the selection. `--offset` with `--release` needs the release id in the address |
| `--label` | The node label (default `Parcel`) |
| `--field` | Repeatable: keep only these property groups (`address`, `use`, `value`, `tax`, `improvements`, `lot`, `sale`, `owner`, `stack`, `area`) or single columns. Identity and geometry are always written, and money always brings `currency` |
| `--owners` | Also write `(:Owner)` nodes and `OWNED_BY`, where the file holds a name. Takes away links that a later file no longer gives |
| `--history` | Also write an `(:Assessment)` node for the roll year and `HAS_ASSESSMENT` |
| `--sales` | Also write a `(:Sale)` node for the last sale and `HAS_SALE` |
| `--raw-props` | Keep the unmapped source columns as the JSON text `raw`, which only full-profile files hold |
| `--provenance` | Keep the day the source was retrieved, as `retrieved`, and the release id, as `releaseId` |
| `--simplify-m` | Simplify boundaries with this tolerance in metres. Neighbours can then stop touching |
| `--max-vertices` | Skip (and name) a parcel with more vertices than this after simplification (default 50000, 0 for no cap) |
| `--strict` | Fail on the first parcel that cannot be read or stored instead of skipping it |
| `--plan` | Read-only: estimate parcels, nodes, relationships and the memory to open the store. Of a release it reads no parcel and gives the most there can be (`rowUpperBound`, `transferBytes`). Writes nothing and records no run |
| `--max-transfer-bytes`, `--max-decoded-bytes`, `--max-features` | Refuse to go past this budget (0, the default, disables it). `--max-features` counts rows sent, which `writeRows` of a plan against the same store gives; the plan of a release cannot, and refuses it. A refusal never advances the source cursor |
| `--json` | Print the run summary as one JSON object and nothing else |

## geo-enrich

Relate two labels spatially. Needs `--from` and `--predicate`.

| Flag | Meaning |
| --- | --- |
| `--from`, `--to` | The two labels (`--to` defaults to `--from`: a self-join) |
| `--predicate` | `within`, `contains`, `covers`, `intersects`, `touches`, `overlaps`, `crosses`, `equals` (on full geometries); `dwithin` (radius); `knn` (nearest); `h3` (hexagon grid); `delaunay`, `voronoi` (mesh adjacency), `match` (read-only proposals), `facts` (scoped replacement) |
| `--type` | The relationship type to write (default from the predicate: `WITHIN`, `TOUCHES`, `NEAR`, `IN_CELL`, `ADJACENT`, …). Use it to keep two results apart |
| `--distance-m` | Radius for `dwithin` or candidate search for `match` |
| `--min-score`, `--match-margin` | For predicate `match`, minimum score (0.5) and ambiguity margin (0.05) |
| `--scope` | Opt in to revision-checked replacement with a complete JSON partition and trusted counts |
| `--facts` | Complete JSON array of derived assertions for predicate `facts`. Requires a scope |
| `--k` | Neighbours for `knn` (default 5) |
| `--res` | H3 resolution (default 9, about 0.1 km² per cell) |
| `--props` | Repeatable measures to store on each relationship: `distanceM`, `sharedBoundaryM`, `overlapAreaM2`, `overlapFraction` |
| `--geometry` | `dwithin` between full geometries (edge to edge) instead of between representative points |
| `--tolerance-m` | How close two boundaries must run to count as touching (default 0.05; 0 is exact) |
| `--directed` | For a symmetric self-join, write both directions instead of one per pair |
| `--from-where`, `--to-where` | A Cypher predicate over `n` narrowing that side: `"n.band = 800"`, `"n.category = 'park'"` |
| `--bbox` | Only from-side features whose `loc` is in the box |
| `--from-limit`, `--from-cursor` | Process a window of from-side nodes; the summary prints the continuation |
| `--dry-run` | Count what would be written (`details.pairs`); write nothing |
| `--json` | Print the run summary as one JSON object and nothing else |

Both labels must be in one space: WGS 84, or the same local frame (then every distance is
the frame's metres). A join across two spaces is refused; so is `h3` in a frame.

## geo-analyze

Read-only command. Use [geometry and terrain examples](../../extensions/geo-analyze/README.md).

| Flag | Meaning |
| --- | --- |
| `--operation` | `corridor`, `substring`, `project`, `overlay`, `overlay-windows`, `interior-metres`, `assess-crossing`, `feature-page`, `points`, `profile`, `zones`, `point-series`, `zone-series`, `visibility`, `horizon` or `surface-from-height` |
| `--request` | Inline JSON or an explicit `@file`. Read the reply from `details.result` with `--json`. |
| `--json` | Print the run summary as one JSON object and nothing else |

## geo-route

Routing over a street network already in the store. Needs `--mode`.

| Flag | Meaning |
| --- | --- |
| `--snap-mode` | Pairs use junctions by default. Set `edge` for exact positions on directed segments |
| `--prorate-custom` | Allow proportional custom weights on partial segments only when meaningful |
| `--mode` | `isochrone`, `pairs`, `snap`, `matrix`, `nearest-facility`, `transit`, `waypoints`, `alternatives`, `match-track` |
| `--request` | [Read-only routing input](../../docs/native-routing.md) for the last three modes, as inline JSON or `@file` |
| `--profile` | `walk` (default), `bike`, `drive`: which streets may be used and how fast. `drive` respects one-way streets |
| `--weight` | `distance` (metres, default), `time` (seconds), or a numeric relationship property |
| `--speed-mps` | With `--weight time`: one constant speed in metres per second, in place of the profile's (a robot, a cart) |
| `--origin` | Isochrone origin: `lon,lat` (snapped to the network) or a junction key |
| `--origins-from`, `--origins-where` | Isochrones around every feature of a label, optionally filtered by a predicate over `n` |
| `--origins-limit`, `--origins-cursor` | A window of those origins |
| `--bands` | Repeatable band limit in the weight's unit (metres, or seconds with `--weight time`) |
| `--reachable` | Isochrone: also link every reached junction to its band with `REACHABLE {cost}` |
| `--pairs` | `pairs` mode: a CSV with `fromKey,toKey` or `fromLon,fromLat,toLon,toLat` |
| `--steps` | `pairs` mode: also write the path as `ROUTE_STEP {seq}` relationships |
| `--snap-label` | `snap`, `matrix`, `nearest-facility`: the features to attach to the network |
| `--facility-label` | `nearest-facility`: the destinations |
| `--k` | How many neighbours (`matrix` default 5, `nearest-facility` default 1) |
| `--max-snap-m` | Do not snap a feature farther than this from the network (default 250); it is counted in a warning |
| `--any-component` | Allow snapping to disconnected fragments of the network |
| `--from-stop`, `--to-stop`, `--depart` | `transit` mode: stop keys and `HH:MM` |
| `--node-label`, `--edge-type` | The network's label and relationship type, when not `Junction`/`SEGMENT` |
| `--out` | Also write the results to this GeoJSON file |
| `--no-write` | Write only the file, nothing to the store (needs `--out`) |
| `--turns` | `pairs`, `waypoints`, `alternatives`: honour stored `NO_TURN` / `ONLY_TURN` via-node rules (off by default). Check `details.diagnostics.turnCoverage` |
| `--turn-penalties` | A JSON array of extra costs for a turn from one directed arc to another through a shared junction |
| `--network-revision`, `--coverage` | Declare which edition of the network this is, and whether it is `unknown` (default), `sampled`, `clipped` or `complete`. Echoed in the result; changes no route |
| `--service-date` | `YYYYMMDD` label for the timetable day in the result. It never filters a feed: select service at import |
| `--json` | Print the run summary as one JSON object and nothing else |

## geo-export

Write a label (or relationships with geometry) to a file. Writes nothing to the store.

| Flag | Meaning |
| --- | --- |
| `--label` or `--rel-type` | What to export: nodes of a label, or relationships of a type that carry `geom` (street `SEGMENT`s). Exactly one |
| `--out` | The file to write (required). `.geojson`, `.geojsonl`, `.csv` or `.parquet` picks the format |
| `--format` | `geojson`, `geojsonl`, `csv` or `geoparquet`, when the extension does not say |
| `--props` | Repeatable: export only these properties (default: all) |
| `--no-props` | Geometry and key only |
| `--where` | A Cypher predicate over `n` (or `r`) |
| `--bbox`, `--limit` | Restrict what is exported |
| `--rels-as-lines` | With `--rel-type`: draw relationships without `geom` as straight lines between their endpoints |
| `--overwrite` | Replace an existing file |
| `--json` | Print the run summary as one JSON object and nothing else |

A label in a local frame exports to CSV in the frame's metres. To GeoJSON it is converted
to WGS 84 if its frame is georeferenced (`geo-import --frame-origin --frame-bearing`) and
refused if not.

## geo-describe

| Flag | Meaning |
| --- | --- |
| `--label` | Describe one label, with its property names |
| `--rel-type` | Select a relationship type for a coverage report |
| `--field` | Repeat property names to measure coverage on the selected label or relationship type |
| `--inferred-field` | Boolean property marking estimates |
| `--length-weighted` | Also count measured physical road metres, deduplicating reverse directions |
| `--runs` | How many recent runs to list (default 10) |
| `--json` | Print the run summary as one JSON object and nothing else |
