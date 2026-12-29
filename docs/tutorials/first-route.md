# Tutorial: your first route and walk-shed

In this lesson you import a small street network, route across it on foot
and by car, and draw the area reachable in a 200 metre walk. It takes about
ten minutes.

The network is the synthetic file `fixtures/osm/contract.osm.pbf`. It is not
real OpenStreetMap data.

## Before you start

Install the extensions as in the [first tutorial](first-graph.md) and run
the commands from the repository root. Output was recorded with the 0.4.0
packages and Relate 1.7.0.

## 1. Import the streets

```console
$ relate run osm-to-graph fixtures/osm/contract.osm.pbf -d ./streets
merged 13 junctions (13 created) and 27 segments (27 created) from 11 of 11 ways, in fixtures/osm/contract.osm.pbf; run: …
```

A street network is stored as `Junction` nodes joined by `SEGMENT`
relationships. Each segment has a direction and says who may use it.

## 2. Say where the trip starts and ends

Create `trips.csv` with one trip, from the south-west corner to a point in
the north-east:

```csv
fromLon,fromLat,toLon,toLat
-122.680,45.520,-122.677,45.522
```

## 3. Route on foot, then by car

```console
$ relate run geo-route --mode pairs --pairs trips.csv --profile walk -d ./streets
merged 1 route paths (1 created) of 1 pairs (walk by distance); warning: …
$ relate run geo-route --mode pairs --pairs trips.csv --profile drive -d ./streets
merged 1 route paths (1 created) of 1 pairs (drive by distance); warning: …
```

Each run stored one `RoutePath` node. The warnings state the limits of every
route: turn restrictions are ignored and the extract may not cover every road.

## 4. Compare the two routes

```console
$ relate query -d ./streets --markdown "MATCH (p:RoutePath)
    RETURN p.profile AS profile, p.destKey AS endsAt, round(p.destSnapM) AS metresFromPin,
           round(p.lengthM) AS metres ORDER BY profile"
```

| profile | endsAt | metresFromPin | metres |
| --- | --- | --- | --- |
| drive | n4 | 111 | 346 |
| walk | n13 | 78 | 379 |

The two routes end at different junctions. The walker can take a footpath to
junction `n13`, 78 metres from the pin. A car may not use that path, so the
drive ends at `n4`, the nearest junction it can reach.

The route's line is stored too:

```console
$ relate query -d ./streets --markdown "MATCH (p:RoutePath {profile: 'walk'}) RETURN p.geom"
```

You should see a `LINESTRING` of five points.

## 5. Draw a walk-shed

```console
$ relate run geo-route --mode isochrone --origin -122.680,45.520 --bands 200 \
    --profile walk --reachable -d ./streets
merged 1 isochrone bands (1 created) for 1 origins (walk by distance; bands 200 m), 2 REACHABLE relationships (2 created); warning: …
```

The reachable area is stored as an `Isochrone` node with a polygon, and each
junction inside it has a `REACHABLE` relationship to that node.

```console
$ relate query -d ./streets --markdown "MATCH (j:Junction)-[:REACHABLE]->(i:Isochrone)
    RETURN count(j) AS junctionsWithin200m, round(i.areaM2) AS areaM2"
```

| junctionsWithin200m | areaM2 |
| --- | --- |
| 2 | 8336 |

## 6. Save a route as a file

```console
$ relate run geo-route --mode pairs --pairs trips.csv --profile walk --no-write \
    --out walk.geojson -d ./streets
computed 1 route paths of 1 pairs (walk by distance) to walk.geojson; nothing written to the store; …
```

`--no-write` leaves the store unchanged.

## What you did

You imported a directed street network, routed with two travel profiles,
saw why their answers differ, and stored a walk-shed that other features can
relate to.

Next: count what lies inside a walk-shed with the
[walk-shed recipe](../recipes/walkshed.md), or look up every routing mode in
the [`geo-route` reference](../../extensions/geo-route/README.md).
