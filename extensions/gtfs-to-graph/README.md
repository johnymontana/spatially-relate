# gtfs-to-graph

Use [`--plan --json`](../../docs/native-imports.md) for a read-only preflight.
Apply `--max-transfer-bytes`, `--max-decoded-bytes` and `--max-features`
on the actual import. See [progress and cancellation](../../docs/native-imports.md#observe-and-cancel-a-native-operation).

One service day of a GTFS feed (a zip or a directory of `.txt` tables) → the transit graph
of [docs/conventions.md](../../docs/conventions.md#transit).

```
relate run gtfs-to-graph <FEED> [flags] -d <store>
```

Flags (from `package/extension.json`):

| Flag | Kind | Default | Meaning |
| --- | --- | --- | --- |
| `FEED` | positional | — | The feed: a `.zip`, or a directory holding `stops.txt`, `routes.txt`, `trips.txt` and `stop_times.txt` |
| `--date` | string | — | The service day, `YYYYMMDD`. `calendar.txt` and `calendar_dates.txt` decide which trips run. Without it every trip of the feed is overlaid as if on one day, and the run warns that `trips` and `headwaySeconds` then count every service pattern at once |
| `--transfer-m` | integer | `200` | Radius in metres of the proximity `TRANSFER`s between boardable stops. `0` writes only the transfers the feed declares |
| `--walk-to` | string | `Junction` | Label of the street-network nodes that stops snap to with `WALK`. Overture connectors are `:Connector:Junction`, so the default fits both network importers. `--walk-to ''` skips the phase |
| `--walk-max-m` | integer | `250` | The farthest a stop may be from its `WALK` target. Stops with nothing in reach are counted in a warning |
| `--time-expanded` | boolean | `false` | Also write the timetable itself: `StopTime` nodes with `AT`, `RIDE` and `WAIT` |
| `--max-trips` | integer | `0` | Window of the time-expanded phase: how many of the day's trips this run writes. `0` is all of them |
| `--offset` | integer | `0` | Window of the time-expanded phase: the ordinal of its first trip |
| `--json` | boolean | `false` | Print the run summary as one JSON object |

## What it writes

The shapes are the convention's; this is how they are derived.

| Shape | From |
| --- | --- |
| `(:Stop {key, name, code, desc, locationType, platformCode, zoneId, wheelchairBoarding})` plus `loc`, `geom`, `geomType`, `bbox`, `srid` | Every row of `stops.txt` that has coordinates, whatever its `location_type` (a blank one reads as `0`). `key` is the `stop_id` |
| `(:Stop)-[:PART_OF]->(:Stop)` | `parent_station` |
| `(:Route {key, shortName, longName, type, agency})` | `routes.txt`; `agency` is the `agency_name` the route's `agency_id` names |
| `(:Trip {key, routeKey, serviceId, headsign, directionId})` | Each trip that runs on the day. A trip listed in `frequencies.txt` becomes one `Trip` per departure, keyed `<trip_id>@HH:MM:SS` |
| `(a:Stop)-[:NEXT_STOP {key, routeKey, directionId, trips, minSeconds, medianSeconds, headwaySeconds, firstDepartsS, lastDepartsS}]->(b:Stop)` | One per route, direction and consecutive stop pair, over the day's trips. `key` is `<route_id>/<direction_id or ->/<from stop_id>/<to stop_id>`. `minSeconds` and `medianSeconds` are from leaving `a` to arriving at `b`; `headwaySeconds` is the median gap between those trips' consecutive departures from `a`, and null for a single trip |
| `(a:Stop)-[:TRANSFER {distanceM, minTransferS, source}]->(b:Stop)` | One per direction. `source: 'transfers.txt'` for a row of that file (a station id stands for its platforms); `source: 'proximity'` for every other ordered pair of boardable stops within `--transfer-m`. `transfer_type` 3 ("not possible") writes nothing and proximity does not bridge it. `minTransferS` is the row's `min_transfer_time`; without one it is 0 for a timed transfer (type 1), else the walk between the stops at 5 km/h. A row that pairs a stop with itself is written only when it gives a minimum time (the time to change vehicles there) |
| `(:Stop)-[:WALK {distanceM}]->(:Junction)` | Each stop to the nearest `--walk-to` node within `--walk-max-m` (geodesic). A stop has one `WALK` per label: a re-run against a changed network moves it |

With `--time-expanded`:

| Shape | From |
| --- | --- |
| `(:StopTime {key, tripKey, stopKey, routeKey, seq, arrivesS, departsS})-[:AT]->(:Stop)` | One per call. `key` is `<Trip.key>/<stop_sequence>` |
| `(:StopTime)-[:RIDE {seconds}]->(:StopTime)` | A trip's consecutive calls; `seconds` is from the departure to the next arrival |
| `(:StopTime)-[:WAIT {seconds}]->(:StopTime)` | The calls at one stop chained in order of `departsS` (ties by `key`); `seconds` is the gap between the two departures |

Times are seconds since the service day's midnight and pass 86,400 for trips that run after
midnight. `RIDE` and `WAIT` only ever lead forward in time, so the time-expanded graph is
acyclic and an earliest arrival is a plain traversal. The `WAIT` chain is ordered by
departure, so it offers a change onto anything that leaves the stop after your own vehicle
does (a zero-second change only when the other call's key sorts later), with no minimum
transfer time:

```cypher
MATCH (:StopTime {key: $boarding})-[:RIDE|WAIT*1..12]->(st:StopTime)-[:AT]->(:Stop {key: $to})
RETURN min(st.arrivesS) AS arrivesS
```

`geo-route --mode transit` answers the same question properly (with transfers on foot) from
the `StopTime` nodes and the `TRANSFER` relationships.

Indexes: a range index on `key` for `Stop`, `Route`, `Trip` and `StopTime`, and a point
index on `Stop.loc`.

## Example

```console
$ relate run gtfs-to-graph trimet.zip --date 20261118 -d ./pdx
merged 6029 stops (6029 created), 82 routes (82 created), 6158 trips (6158 created),
7589 NEXT_STOP (7589 created), 15658 TRANSFER (15658 created), 137 PART_OF (137 created)
from trimet.zip (service day 20261118); run: 55f614ce96a1

$ relate query -d ./pdx "MATCH (a:Stop)-[n:NEXT_STOP]->(b:Stop)
    RETURN n.routeKey, a.name, b.name, n.trips, n.headwaySeconds ORDER BY n.trips DESC LIMIT 5"

# The timetable too, in two windows; the summary prints the command that continues
$ relate run gtfs-to-graph trimet.zip --date 20261118 --time-expanded --max-trips 3500 -d ./pdx
$ relate run gtfs-to-graph trimet.zip --date 20261118 --time-expanded --max-trips 3500 --offset 3500 -d ./pdx
```

Import the street network first (`osm-to-graph` or `overture-to-graph`) and the stops are
tied to it with `WALK` in the same run.

## Runs, windows and re-runs

- Every count in the summary is the host's: rows it accepted and how many of them were new
  (`merged N … (M created)`). A second run of the same command creates nothing.
- The base graph (stops, routes, trips, `PART_OF`, `TRANSFER`, `WALK`, `NEXT_STOP`) is
  written whole on every run, before the timetable. `NEXT_STOP` aggregates the whole day,
  so it cannot be windowed; it is a few thousand rows.
- `--max-trips` and `--offset` window the time-expanded phase only, and refuse without
  `--time-expanded`. The unit is one trip of the service day, in `trip_id` order (a
  frequency-based trip counts once, with all its departures). A windowed run ends with
  status `window` and the full command that continues. Windows may be imported in any
  order; together they equal one unwindowed run. A window sends every `WAIT` that touches
  one of its calls; a `WAIT` whose other end belongs to a window not yet imported matches
  nothing until that window runs, so in a windowed run the `WAIT` rows sent can exceed the
  relationships created.
- If the store runs out of room the run stops at a chunk boundary with status `capacity`
  and reports what landed. Raise the store's size limit and run the same command again.
- A store holds one service day. Importing a second date into the same store adds its
  trips beside the first day's and overwrites the `NEXT_STOP` aggregates the two share.
  Likewise a smaller `--transfer-m` on a re-run does not remove the wider transfers
  already written.

## What it tolerates

Legal-but-awkward input is handled; unusable records are skipped, counted in `skipped` and
named in the run's warnings (the first 20).

- **Blank `arrival_time` / `departure_time`.** A call with only one of the two uses it for
  both. A call with neither is placed linearly between the timed calls around it, by its
  position in the trip. A trip whose first or last call is untimed is skipped.
- **Blank coordinates.** Stations, entrances and other rows without `stop_lat`/`stop_lon`
  are skipped and counted, as are stops; calls at a stop that is not in the graph are left
  out of their trips and counted in a warning.
- **`stop_times.txt` not grouped by trip.** Detected while streaming; the file is then
  sorted on disk in a temporary directory (removed afterwards) and the run notes it.
- A UTF-8 byte-order mark, padded cells, missing optional files and columns, a zip that
  wraps the tables in one folder, rows naming an unknown trip or stop, repeated ids.

Not read: `shapes.txt`, fares, `pathways.txt`, `stop_times.pickup_type`/`drop_off_type`,
and the in-seat transfer types (4 and 5) of `transfers.txt`.

## Cost

`stop_times.txt` is streamed, never held: memory is about eight bytes per consecutive stop
pair of the day, plus twenty per call with `--time-expanded`. Measured on the TriMet feed
of 2026-11-18 (32 MB zip; 52,877 trips, 2,638,858 stop times) with relate 1.2.0 on an Apple
M4 Max, release build:

| Run | Wall time | Peak memory (the package) | Written |
| --- | --- | --- | --- |
| Default, whole feed (no `--date`) | 3.9 s | 83 MB | 58,988 nodes, 23,508 relationships |
| `--date 20261118` | 2.3 s | 43 MB | 12,269 nodes, 23,435 relationships |
| `--date 20261118 --time-expanded` | 35 s | 68 MB | 314,103 nodes, 916,833 relationships |
| `--time-expanded`, whole feed | 5 min 41 s | 154 MB | 2,697,846 nodes, 7,881,245 relationships |
| Default, whole feed, `stop_times.txt` shuffled (sorted on disk) | 4.2 s | 94 MB | the same graph as the first row |

The time of a time-expanded import is almost all the host's, and so is most of the memory:
the `relate` process itself peaked at 0.9 GB for the one day and 6.4 GB for the whole feed.
That follows the size of the graph in the store, not the size of a window, so
`--max-trips` bounds how long one run takes rather than how much memory the host needs.

See [isolated network scenarios and GTFS day replacement](../../docs/recipes/scenarios.md) for executable retry and migration checks.
