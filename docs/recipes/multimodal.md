# Recipe: transit and streets in one store

*A street network, a transit feed joined to it by `WALK` relationships, and an
earliest-arrival question answered from the stored timetable. Recorded on the TriMet GTFS
feed (Portland, 2,638,858 stop times) and the Overture street network.*

## 1. A street network

Any network in the [network convention](../conventions.md#network) works: `osm-to-graph`
from an OpenStreetMap extract, or Overture as here (see [overture.md](overture.md)):

```console
$ relate run overture-to-graph --theme transportation --release 2026-11-18.0 \
    --bbox -122.70,45.50,-122.64,45.54 -d ./pdx
merged 21652 junctions (21652 created) and 63507 SEGMENT arcs (63507 created) from 13059 segments, …
```

## 2. One service day of the feed, with its timetable

```console
$ relate run gtfs-to-graph trimet.zip --date 20261118 --walk-to Junction --time-expanded -d ./pdx
merged 6029 stops (6029 created), 82 routes (82 created), 6158 trips (6158 created),
7589 NEXT_STOP (7589 created), 15658 TRANSFER (15658 created), 137 PART_OF (137 created),
595 WALK to :Junction (595 created) from trimet.zip (service day 20261118);
timetable for trips 0..6158 of 6158: merged 301834 StopTime (301834 created, 301834 AT created),
295676 RIDE (295676 created), 295888 WAIT (295888 created);
warning: 5434 of 6029 stops have no :Junction node within 250 m; no WALK was written for them
(raise --walk-max-m, or import the street network around them)
```

31 seconds. The warning is the package telling the truth: the feed covers the whole region
and the street network here is only downtown, so most stops have nothing to attach to.
Every count in that line is the database's own.

What is in the store now:

- `(:Stop)-[:NEXT_STOP]->(:Stop)`, one per route, direction and stop pair, aggregated over
  the day:

  ```cypher
  MATCH (:Stop {key: '9818'})-[n:NEXT_STOP]->(b:Stop)
  RETURN b.name AS next, n.routeKey AS route, n.trips AS trips,
         n.medianSeconds AS medianS, n.headwaySeconds AS headwayS
  ```

  | next | route | trips | medianS | headwayS |
  | --- | --- | --- | --- | --- |
  | Beaverton Central MAX Station | 100 (MAX Blue Line) | 72 | 80 | 900 |
  | Beaverton Central MAX Station | 90 (MAX Red Line) | 68 | 80 | 900 |

- `(:Stop)-[:TRANSFER]->(:Stop)` for interchanges (from `transfers.txt` and by proximity),
  `(:Stop)-[:PART_OF]->(:Stop)` for platforms of a station, and
  `(:Stop)-[:WALK {distanceM}]->(:Junction)` joining the two layers (595 of them here, 25 m
  on average).
- With `--time-expanded`, every scheduled call as a `(:StopTime)`, joined by `RIDE` (stay on
  the vehicle) and `WAIT` (wait at the stop for the next departure).

## 3. Earliest arrival

```console
$ relate run geo-route --mode transit --from-stop 9821 --to-stop 10579 --depart 08:00 -d ./pdx
merged 1 transit path (1 created): stop '9821' to stop '10579': depart 08:00:00, arrive 09:12:35 (4355 s), 1 transfers, 4 legs; 26 ROUTE_STEP relationships (26 created)
```

Beaverton Transit Center to Portland International Airport, leaving at 08:00. The answer is
stored as a `(:RoutePath {mode: 'transit'})` with its legs:

| leg | from | to | depart | arrive |
| --- | --- | --- | --- | --- |
| walk | 9821 | 9818 | 08:00:00 | 08:00:42 |
| trip 18331227 (MAX Blue Line) | 9818 | 9823 | 08:06:40 | 08:08:00 |
| walk | 9823 | 9824 | 08:08:00 | 08:08:39 |
| trip 18328750 (MAX Red Line) | 9824 | 10579 | 08:10:10 | 09:12:35 |

and `ROUTE_STEP` relationships to the 26 stops along the way, so the trip itself can be
joined to anything else in the store.

## 4. Questions across both layers

Stops, streets, places and walk-sheds are one graph, so they combine in a query. Recompute
the walk-shed from [walkshed.md](walkshed.md) with `--reachable`, which links every reached
junction to its band:

```console
$ relate run geo-route --mode isochrone --origin -122.6794,45.5189 --bands 400 --bands 800 --reachable -d ./pdx
merged 2 isochrone bands (0 created) for 1 origins (walk by distance; bands 400, 800 m), 2963 REACHABLE relationships (2963 created)
```

Which transit lines can you board within a 400 m walk of the square, and how many
departures do they offer that day? Stop → street junction → walk-shed, then the stop's
service:

```cypher
MATCH (s:Stop)-[:WALK]->(:Junction)-[:REACHABLE]->(:Isochrone {band: 400})
MATCH (s)-[n:NEXT_STOP]->()
RETURN n.routeKey AS route, sum(n.trips) AS departures ORDER BY departures DESC LIMIT 5
```

| route | departures |
| --- | --- |
| 100 (MAX Blue Line) | 360 |
| 90 (MAX Red Line) | 340 |
| 2 | 334 |
| 15 | 278 |
| 4 | 274 |

30 stops are inside the 400 m band and another 54 between 400 and 800 m.

## Notes

- Pass `--date`. Without it every trip in the feed is overlaid and trip counts and headways
  mix all service patterns; the run warns.
- A single service day with its timetable is about 300,000 `StopTime` nodes and takes about
  half a minute. The whole feed's timetable (2.6 million calls) also imports in one run, in
  under six minutes, but takes the `relate` process to about 6 GB of memory.
- Transit routing gives the earliest arrival; it does not minimise transfers, and it does
  not yet search street walking legs to and from the first and last stop.
- Re-importing a different `--date` into the same store adds to what is there. Use a fresh
  store per service day.

## Count trips, traversals and departures separately

This recipe imports the full service day. The Portland browser example
limits timed trips by default. [Check coverage](../../examples/tools/README.md#timetable-coverage)
before interpreting a blank result. Keep each service day in a separate store
because the convention keys trips by trip ID.

```cypher
MATCH (t:Trip)
RETURN t.routeKey AS route, count(DISTINCT t.key) AS scheduledTrips
ORDER BY scheduledTrips DESC
```

A ten-stop trip contributes one trip and nine consecutive traversals.
Summing `NEXT_STOP.trips` measures those traversals. For scheduled
departures at one stop use distinct call keys with an onward ride.
For example, the Portland tour uses 08:00 inclusive through 09:00
exclusive, route 2, direction 0, on the pack's service day.

```cypher
MATCH (:Stop {key:'9301'})<-[:AT]-(c:StopTime)-[:RIDE]->(:StopTime)
WHERE c.routeKey = '2' AND c.departsS >= 28800 AND c.departsS < 32400
MATCH (t:Trip {key:c.tripKey}) WHERE t.directionId = 0
RETURN count(DISTINCT c.key) AS scheduledDepartures
```

A terminal call contributes no departure. A loop can call twice at the
same stop. If a walking join precedes this query, deduplicate the stop
before expanding its calls. Use 90,000 seconds for 25:00 on this service
day. The counts describe the schedule and make no claim about pickup
permissions, passenger demand or actual service.
