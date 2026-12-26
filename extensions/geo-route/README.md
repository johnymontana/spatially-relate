# geo-route

Routing over a street network stored in the graph: shortest paths, isochrones, snapping,
cost matrices and nearest facilities, computed out of process and written back as graph
structure. [Ordered stops, alternatives and track matching](../../docs/native-routing.md)
return read-only results. `--mode transit` answers earliest-arrival questions from a stored timetable.

It reads the network contract of [`docs/conventions.md`](../../docs/conventions.md)
("Network": `(:Junction)-[:SEGMENT]->(:Junction)`, one relationship per direction of travel,
as `osm-to-graph` and `overture-to-graph` write it) and writes the shapes of "Routing
results".

```
relate run geo-route --mode <mode> [flags] -d <store>
```

## Modes

| Mode | Needs | Writes |
| --- | --- | --- |
| `pairs` | `--pairs <csv>` | One `(:RoutePath)` per row; with `--steps`, `(:RoutePath)-[:ROUTE_STEP {seq}]->(:Junction)` |
| `waypoints` | `--request` with ordered `stops` | Read-only journey with geometry, costs, snaps and per-leg offsets |
| `alternatives` | `--request` with ordered `stops` | Read-only routes with overlaps and a search stopping reason |
| `access` | `--request` with entrance keys and policy | Read-only [directed entrance route and reasons](../../docs/recipes/entrances.md) |
| `match-track` | `--request` with GPX or GeoJSON | Read-only matched segments, projected samples, gaps and uncertain intervals |
| `isochrone` | `--origin <key \| lon,lat>` or `--origins-from <Label>`, and `--bands` | One `(:Isochrone)` polygon per origin and band, `(:Isochrone)-[:ISOCHRONE_OF]->(origin)`; with `--reachable`, `(:Junction)-[:REACHABLE]->(:Isochrone)` |
| `snap` | `--snap-label <Label>` | `(feature)-[:NEAREST_NODE]->(:Junction)` |
| `matrix` | `--snap-label <Label>` | `(a)-[:NETWORK_DISTANCE]->(b)` from each feature to its `--k` nearest others (never all pairs) |
| `nearest-facility` | `--snap-label <Places>`, `--facility-label <Facilities>` | `(place)-[:NEAREST_FACILITY {rank}]->(facility)` for the `--k` cheapest facilities to travel to |
| `transit` | `--from-stop`, `--to-stop`, `--depart` | One `(:RoutePath {mode: 'transit'})` with `ROUTE_STEP` to the `Stop` nodes along the way |

## Flags

Booleans are bare flags (`--steps`, never `--steps true`). Values follow a space: write
`--flag value`, never `--flag=value`. A value that starts with `-` is fine after the space:
`--origin -122.68,45.52`.

| Flag | Default | Meaning |
| --- | --- | --- |
| `--mode` | (required) | `pairs`, `waypoints`, `alternatives`, `match-track`, `isochrone`, `snap`, `matrix`, `nearest-facility`, `transit`, `access` |
| `--request` | | Inline JSON or `@path` for the [read-only modes](../../docs/native-routing.md) |
| `--node-label` | `Junction` | The network's node label. Used by every read and every write |
| `--edge-type` | `SEGMENT` | The network's relationship type |
| `--profile` | `walk` | `walk`, `bike` or `drive`: which arcs may be used, and how fast |
| `--weight` | `distance` | `distance` (metres), `time` (seconds), or the name of a numeric relationship property |
| `--speed-mps` | | With `--weight time`: one constant speed in metres per second for every arc, in place of the profile's speeds |
| `--pairs` | | CSV with `fromKey,toKey` (node keys) or `fromLon,fromLat,toLon,toLat` columns (mode `pairs`) |
| `--snap-mode` | `junction` | Set `edge` for partial roads in pairs, waypoints, alternatives and temporary closures. Matching always projects onto edges |
| `--prorate-custom` | off | Permit proportional allocation of a custom weight in edge mode |
| `--steps` | off | Also write `ROUTE_STEP` relationships (mode `pairs`) |
| `--origin` | | A node key, or `lon,lat` to snap (mode `isochrone`) |
| `--origins-from` | | A label: one band set per feature of it, each snapped to the network (mode `isochrone`) |
| `--origins-where` | | A Cypher predicate over `n` that narrows `--origins-from`, e.g. `n.kind = 'school'` |
| `--origins-limit` | `0` (all) | Consider at most this many origin features in this run |
| `--origins-cursor` | `0` | Start at the origin feature with this node id (a previous run's `nextOffset`) |
| `--bands` | | Repeatable band limit, in the weight's unit: metres for `distance`, seconds for `time` (mode `isochrone`) |
| `--reachable` | off | Also write `REACHABLE` relationships (mode `isochrone`) |
| `--snap-label` | | The features to snap (modes `snap`, `matrix`, `nearest-facility`) |
| `--facility-label` | | The facilities (mode `nearest-facility`) |
| `--k` | `0` | How many neighbours: `0` is the mode's default (`matrix` 5, `nearest-facility` 1) |
| `--max-snap-m` | `250` | Features farther than this from the network are not snapped |
| `--any-component` | off | Snap to any part of the network, not only its largest connected component |
| `--from-stop`, `--to-stop` | | `Stop` keys (mode `transit`) |
| `--depart` | | `HH:MM` or `HH:MM:SS` on the stored service day; hours may pass 24 (mode `transit`) |
| `--out` | | Also write the results as a GeoJSON FeatureCollection to this file (modes `pairs`, `isochrone`, `transit`) |
| `--no-write` | off | Write nothing to the store; needs `--out` |
| `--json` | off | Print the run summary as one JSON object |

A flag given to a mode that does not read it is an error, not a no-op.

Removed since 0.1: `--speed-kph` (speeds now come from the profile table) and `--write`
(a boolean that defaulted to true could not be turned off; use `--no-write`).

## Profiles and weights

The profile decides which arcs are loaded: `walk` needs `foot = true`, `bike` needs
`bike = true`, `drive` needs `car = true`. An arc that carries **none** of `foot`, `bike`
and `car` (your own graph, or a store written before the network contract) is usable by
every profile.

The weight decides what an arc costs and the unit of every result:

| `--weight` | Cost of an arc | `unit` | Alias written |
| --- | --- | --- | --- |
| `distance` (also `lengthM`) | its `lengthM` | `m` | `distanceM` |
| `time` | `lengthM` at the profile's speed for the arc's `class` and `maxspeedKph` | `s` | `costS` |
| any other name | that relationship property | `custom` | none |

Speeds come from the one table in `relate_geo::profile`: 5 km/h on foot (2.5 on steps),
about 16 km/h by bike, and for driving the posted limit or a default by class.

The run fails, rather than routing on an empty network, when no arc is usable by the
profile, when no arc has a `lengthM`, or when no arc has the named weight property. Arcs
that lack what the weight needs are left out and counted in a warning.

Paths are found with A* for `distance` and `time` and with Dijkstra for a custom weight.
The A* bound is `0.995 x haversine` (divided by the profile's top speed for `time`), less
the total by which any arc of the loaded network undercuts that bound, so it never
overestimates whatever the data says.

## Networks in a local frame

A network whose nodes carry `frame` (`docs/conventions.md`, "Local frames": a warehouse's
waypoints and lanes, say) is routed on a plane: lengths, the A* bound and snapping are in
the frame's metres. Name it with `--node-label` and `--edge-type`; its arcs need a
`lengthM`, and none of the access properties, so every profile may use them.

```console
$ relate run geo-route --mode pairs --pairs jobs.csv --node-label Waypoint --edge-type LANE \
    --weight time --speed-mps 1.2 -d ./store
$ relate run geo-route --mode isochrone --origin 8,-3 --bands 30 --node-label Waypoint \
    --edge-type LANE -d ./store
```

An `--origin` or a pairs file given as coordinates is read in the frame's metres. A
longitude and latitude given there by mistake would snap to whichever corner of the floor
is nearest those numbers, so the package checks what it can: on a georeferenced frame
(`geo-import --frame-origin --frame-bearing`) a position that lands on the network when
read as WGS 84, and not when read as metres, is refused with the frame coordinates to pass
instead; on a frame with no georeference the two cannot be told apart, and a position
outside the network's extent is a warning. Results
are stored in the frame and name it. A network whose nodes are in more than one space is
refused, and so is a label of features in another space than the network's (a WGS 84 label
snapped to a framed network). `--mode transit` reads the timetable and is not affected.

## Results

Every result carries `cost`, `unit`, `profile` and `weight`, plus `distanceM` or `costS`
when the unit is metres or seconds.

```cypher
(:RoutePath {key, originKey, destKey, cost, unit, profile, weight, lengthM, nodes, geom, …})
(:RoutePath)-[:ROUTE_STEP {seq}]->(:Junction)
(:Isochrone {key, originKey, junctionKey, band, cost, unit, profile, weight, nodes, areaM2, geom, …})
(:Junction)-[:REACHABLE {cost, unit, profile, weight}]->(:Isochrone)   // the smallest band that contains it
(:Isochrone)-[:ISOCHRONE_OF]->(origin)                                 // the feature, else the junction
(feature)-[:NEAREST_NODE {profile, distanceM, alongM, segmentKey}]->(:Junction)
(a)-[:NETWORK_DISTANCE {cost, unit, profile, weight, rank}]->(b)
(place)-[:NEAREST_FACILITY {cost, unit, profile, weight, rank}]->(facility)
```

`nodes` counts the junctions on a path or inside a band. `originSnapM` and `destSnapM`
appear when an end was given as `lon,lat` or came from `--origins-from`: the distance from
that point to the junction it was attached to (offset plus the stretch along the arc).

`RoutePath` and `Isochrone` nodes carry the full geometry convention (`loc`, `geom`,
`geomType`, `bbox`, `srid`, `lengthM` or `areaM2`/`perimeterM`). A path's line is its arcs'
own geometries stitched in order; an arc without a `geom` contributes the straight line
between its junctions.

Keys identify the question, so a re-run replaces its earlier answer:

- `route/<origin>/<dest>/<profile>/<weight>`, origin and destination being junction keys.
  Earlier `ROUTE_STEP`s of a rewritten path are removed first; a pair that has no path any
  more loses its earlier `RoutePath`.
- `iso/<origin>/<profile>/<weight>/<band>`. `<origin>` is the feature's key with
  `--origins-from`, otherwise the junction's. Before writing, the origin's earlier bands
  for the same profile and weight that are not in the new band list are deleted, and its
  `REACHABLE` relationships are rewritten.
- `NEAREST_NODE` (per profile), `NETWORK_DISTANCE` and `NEAREST_FACILITY` (per profile and
  weight) are deleted for every from-feature the run considers before the new ones are
  written, so a feature that now snaps elsewhere, or not at all, keeps no stale answer.

Results for a different profile or weight are different results and stay.

Costs run in the direction of the relationship: `NEAREST_FACILITY.cost` is the cost of
travelling from the place to the facility (searched on the reversed graph from the
facilities), so one-way streets count the right way round. `cost` is junction to junction
on the network; the snap offsets at either end are not added.

## Snapping

For exact pairs, supply the usual coordinate CSV and enable edge positions.

```sh
relate run geo-route --mode pairs --pairs pins.csv --snap-mode edge \
  --weight time --speed-mps 10 -d city
```

Two pins at 25% and 75% of a 1,000 m road now cover 500 m in 50 seconds.
Coordinates project onto a permitted arc. A reverse trip needs a permitted
reverse arc or a detour. A stationary trip costs zero. A custom weight
requires `--prorate-custom` and should be uniform along each road.
Interior endpoints require stable segment keys. Results keep source
fractions, actual junction steps and separate off-road approach distances.
See [the edge route convention](../../docs/conventions.md#routing-results)
and [ordered stops, alternatives and matching](../../docs/linear-routing.md).

The following rules describe default junction snapping.

Features and `lon,lat` endpoints are snapped to the **nearest point on an arc's geometry**
(the straight line between its junctions when it has none), found through an R-tree, and
attached to the nearer end of that arc. On `NEAREST_NODE`:

- `distanceM` is the offset from the feature to that point on the network;
- `alongM` is the distance from there along the arc to the junction;
- `segmentKey` is the arc's `key`, when it has one.

A feature farther than `--max-snap-m` from the network is not snapped. The run counts such
features, names the first few in a warning and reports the count as `details.unsnapped`.

By default only the largest (weakly) connected component of the loaded, profile-filtered
network is a snap target, so nothing attaches to an island it cannot leave.
`--any-component` turns that off. Node keys given explicitly (`--origin j42`, `fromKey`)
are used as given.

## Isochrones for many origins

With `--reachable`, a junction links to the smallest qualifying band.
An exact band filter counts the newly reached junctions. For a cumulative
count, include all smaller bands in the same run and deduplicate keys.
Use one network revision and keep origin, profile, weight and unit fixed.
The [worked Portland query](../../docs/recipes/walkshed.md#portlands-time-bands)
returns 2,650 new junctions and 5,714 total at 900 seconds.

```
relate run geo-route --mode isochrone --origins-from School \
  --origins-where "n.kind = 'primary'" --bands 400 --bands 800 --reachable -d city
```

writes one band set per school, `originKey` being the school's key and `ISOCHRONE_OF`
pointing at the school. `--origins-limit N` stops after `N` features and prints the command
that continues (`--origins-cursor <id>`); the windows together equal one full run.

Bands are concave hulls of the junctions reached within each limit; junctions that all
lie on one straight street become a 20 m corridor along it, so every band is a polygon
with area.

## Transit

```
relate run geo-route --mode transit --from-stop A --to-stop D --depart 07:55 -d city
```

reads the timetable that `gtfs-to-graph --time-expanded` writes, `(:StopTime {tripKey,
stopKey, seq, arrivesS, departsS})`, `(:Stop)-[:TRANSFER {minTransferS, distanceM}]->(:Stop)`
and `(:Stop {key, loc})`, and finds the earliest arrival for a rider ready at `--depart`
with the connection scan algorithm. Consecutive calls of a trip are connections. A
`TRANSFER` is a footpath lasting `minTransferS` when set, else `distanceM` at 5 km/h.
Staying on a vehicle costs nothing; changing vehicles at a stop costs the `minTransferS`
of a `TRANSFER` from that stop to itself, when there is one, else nothing.

The answer is one `RoutePath` keyed `route/<from>/<to>/transit/<departS>` with `mode:
'transit'`, `departS`, `arriveS`, `cost` and `costS` (seconds from `--depart` to arrival),
`unit: 's'`, `transfers`, and `legs`, a JSON string with one object per leg (`tripKey` or
`"walk"`, `from`, `to`, `departS`, `arriveS`). Its line runs through the stops called at,
and `ROUTE_STEP {seq}` relationships point at those `Stop` nodes in order. When the day's
timetable has no path the run says so, writes nothing and still completes.

## `--out` and `--no-write`

`--out routes.geojson` writes the run's paths or bands as a GeoJSON FeatureCollection
(feature `id` is the result key; properties are the result's). With `--no-write` nothing
reaches the store, not even the run record, and the summary's status is `dry-run`.

## What the summary reports

For `waypoints`, `alternatives` and `match-track`, read `details.result` in the
`--json` summary. These modes never write to the graph, even on failure.
They do not take `--out` or `--no-write`. See the [CLI and MCP examples](../../docs/native-routing.md).


Besides the counters every package prints, `details` (in `--json`) carries `junctions`,
`arcs`, `components` and `largestComponentJunctions` for the loaded network, `loadMs`,
`unsnapped`, `search` (`astar` or `dijkstra`, mode `pairs`), and per mode `pairs`/`paths`/
`unreachable`, `origins`/`originsConsidered`/`bands`, or `stopTimes`/`trips`/`connections`/
`footpaths`/`found`. Pairs that cannot be routed (unknown key, too far to snap, no path)
are skipped, counted in `skipped` and named in the warnings.

## Limits

- Stored turns are ignored by default. See [via-node enforcement](#apply-stored-turns-and-costs).
- The whole profile-filtered network is loaded into the child's memory; there is no
  `--bbox` window. Loading is the slow part (about 4 s for 125,000 arcs; snapping 20,000
  features onto them then takes under 0.1 s). Contraction hierarchies are not used: one A* per pair, one bounded
  Dijkstra per isochrone origin, one multi-target search for a matrix or nearest facility.
- By default, coordinate stops attach to the nearer end of the nearest usable arc.
  Use `--snap-mode edge` for exact positions on roads.
- Largest-component filtering is by weak connectivity: a junction reachable only against a
  one-way street still counts as connected.
- Isochrone polygons are hulls of the reached junctions, not buffers of the reached arcs.
- Result keys do not include `--node-label`: two networks whose nodes share keys would
  share result keys.
- Transit: one service day as stored; footpaths are taken one at a time (no walk after a
  walk); the answer is earliest arrival, not fewest transfers; street walking to and from
  stops (`WALK` relationships) is not part of the search.

See [isolated network scenarios and GTFS day replacement](../../docs/recipes/scenarios.md) for executable retry and migration checks.

## Interpret an answer

Inspect the run status first. CLI JSON, the JavaScript command and MCP expose
`details.diagnostics` (schema 1) alongside the original fields. The current
checkout adds this object. An older release may omit it. Assume unknown coverage
and unenforced turns in that case.

| Value | Interpretation |
| --- | --- |
| `revision`, `coverage`, `coverageSource` | Caller declarations from `--network-revision` and `--coverage`. Use an edition ID up to 128 bytes and one of `unknown` (default), `sampled`, `clipped` or `complete`. Check the manifest before declaring completeness. |
| `network`, `profile`, `weight`, `speedMps`, `unit`, `loadMs` | All usable directed arcs for the selected profile are loaded. Counts describe the working graph. Bounds describe junction extrema in the named frame, including isolated nodes. A WGS 84 box across the date line can be very wide. |
| `snap`, `approachM`, `accessIncluded` | Coordinate searches default to the largest weak component. Keys can select any component. The radius limits distance to an arc. Maximum observed approach also includes the distance along the arc to the nearer end for junction snaps. Edge snaps exclude that extra leg. Null means no measured approach. Access cost is omitted. |
| `turnRestrictions`, `approximateHull` | Check both before using the result. An ignored turn rule can make a returned path illegal. An isochrone can enclose unreachable ground. |
| `outcome`, `outsideExtent`, `unsnapped`, `unreachable`, `ambiguous`, `gaps` | Counts can overlap. An outside position may snap successfully. A reverse leg can be unreachable inside a weak component. Inspect the original leg index, per-observation candidates, gap reasons and skips. A failed load can report `network-unavailable`. Invalid requests can fail before a report exists. |
| `timetable` | Observed stop, connection and call counts, time span in service-day seconds, transfer policy, and omitted street legs. Optional `--service-date YYYYMMDD` identifies the declared day. It never filters a feed. Select service at import. A `no-stored-journey` result cannot rule out service beyond this extract. |

### Try the same two positions

Use a fresh local store with the [five-junction example](../../examples/routing/network.cypher).
Run the following from the checkout with the current extension installed.

```sh
relate query -d yard "$(cat examples/routing/network.cypher)"
for snap in junction edge
do
  relate run geo-route -d yard --json --mode waypoints --profile drive \
    --network-revision yard-v2 --coverage clipped --snap-mode "$snap" \
    --request '{"stops":[[100,0],[250,0]]}'
done
relate run geo-route -d yard --json --mode waypoints --profile drive \
  --request '{"stops":["e","d"]}'
```

Both positions select the same nearer end. The first run costs zero with a
250 m maximum approach. The edge run costs 150 m with no approach. On the
island, d to e costs 100 m. The final command reverses it and identifies
leg zero as unreachable. There is no proof of a prohibited maneuver from
this result alone. A restriction check needs an applicable rule and its
incoming and outgoing arcs.

## Apply stored turns and costs

Use the checkout build for this experimental option. For OpenStreetMap, first
import a fresh store with `osm-to-graph --turn-restrictions --way-tag junction`.
Review `details.turnRestrictionsNotStored`. Conditional, mode-specific and
via-way relations cannot be resolved by this model. Earlier imports skipped
some exceptions and may have no restrictions. Check the edition before use.

For a local example, load [the six-junction network](../../examples/routing/turns.cypher)
in a fresh database. The following commands keep the query result in memory.

```sh
relate query -d turns "$(cat examples/routing/turns.cypher)"
relate run geo-route -d turns --json --profile drive --mode waypoints --turns \
  --request '{"stops":["a","b","b","c"]}' \
  --turn-penalties '[{"from":"eb","via":"b","to":"bc","profile":"drive","unit":"m","cost":3}]'
```

The direct ab → bc would cost 20 but is prohibited for this drive. Approaching
b through e costs 17. The repeated stop adds zero. The last leg costs 10 + 3,
so the total is 30 metre equivalents for 27 m of travel. At a penalty of 20,
the 40 m route through d wins. The bicycle exemption allows ab → bc.
From u the only legal exit is bd. Closing bd leaves no permitted journey.
Run `python examples/routing/check_turns.py` for a separate path enumeration.

- `--turns` is off by default. It supports `pairs`, `waypoints` and
  `alternatives`. A reusable router also applies it to `path()`. Other command
  modes and the snapshot's isochrone and track methods reject this option.
  The web demo uses the default. The core search expands directed arrivals and
  stop progress together. An interior stop has to continue along its incoming
  direction to a junction before reversing.
- Each arc needs a unique, stable key. A rule identifies incoming and outgoing
  segments by the endpoints and via key plus either the directed key or
  the exact sourceKey of the way. Ambiguous and missing members are counted in
  `details.diagnostics.turnCoverage.unresolved`. An unresolved mandatory exit
  with a known approach blocks other exits unless another mandatory exit is
  resolved. The allowed exits form a union. An explicit prohibition wins.
  A rule with an unknown approach cannot be applied. Check `applied`,
  `exempt` and `unresolved`. Coverage remains incomplete even if all stored
  rules resolve. Walking ignores generic vehicle rules. Cycling honors
  `bicycle` and `vehicle` exemptions. Driving honors `motor_vehicle`,
  `motorcar` and `vehicle`.
- Optional `--turn-penalties` is a JSON array of up to 64 KiB. Each entry
  requires two directed arc keys, the shared via key, matching profile, unit
  (`s`, `m` or `custom`) and a finite nonnegative cost. The default is zero.
  Duplicates, disconnected arcs and mismatched units are rejected.
  `prohibited` means an unrestricted path exists but the transition search
  cannot complete the requested journey. Unconnected endpoints remain
  `unreachable`. Check the affected leg and the coverage limits.
- `result.legs[].maneuvers` identifies the outgoing road, incoming arc,
  junction or partial start fraction, coordinates, road name when available,
  direction, travel cost and turn cost. Sum these last two fields over all spans
  for total cost. Directions describe geometry using a 25° straight threshold.
  Roundabout labels require the junction tag. They do not count exits.
  The instructions are for analysis, without lane or live traffic information.
- For stored pairs supply `--network-revision` to identify the combined data
  and policy edition. Turn-aware keys include that revision and the ordinary
  endpoint key. `--steps` annotates each visited junction with its outgoing
  maneuver and keeps the final arrival row. An initial partial arc has no
  starting junction. Use the GeoJSON `maneuvers` or path totals for that span.
  `distanceM` excludes penalties while distance-weighted `cost` includes them.
  Keep the previous database until the new import and controls pass.

### Observation-aware track matching

On a matching checkout, pass [aligned seconds, horizontal accuracy in
metres and explicit level hints](../../docs/linear-routing.md#time-accuracy-and-levels)
to `match-track`. Inspect `details.result.parts[].gaps` as well as the
uncalibrated prefix margins. The command never bridges a gap. It does
not extract a clock or level from GPX or other source properties.

### A walk, a transfer and a final walk

The [overnight example](../../docs/recipes/multimodal.md#from-a-plaza-to-a-clinic-after-midnight)
uses `--mode access` with an optional `transit` object. It checks the
service-day marker, compares platform routes and returns waits,
transfer time, directed entrance links and coverage. A recorded GTFS
Realtime delay changes the connection and the reported arrival. Check
`details.result.service.freshness` for the source, age and fallback.
