# Recipe: a multimodal trip question (street + transit)

*The M2 exit recipe (plan §8): a routable street network, a transit feed joined by `WALK`
edges, and one Cypher variable-length match across both layers. The e2e suite
(`tests/e2e/tests/gtfs.rs`, `route_export.rs`) runs this against a real `relate` binary with
a synthetic feed and hand-loaded grid; the exact commands here are the same shape for real
data.*

Prerequisites: `osm-to-graph`, `gtfs-to-graph`, `geo-route` installed (`relate extension
install <name> --from ./dist/<name>` after `cargo build --release`).

## 1. Import a street network

```console
$ relate run osm-to-graph portland.osm.pbf --network drive -d ./mm-store
imported 4123 junctions, 8921 segments (2760 ways kept, 14 restrictions, 0 POIs) from portland.osm.pbf
```

The graph is `(:Junction)-[:SEGMENT {lengthM, highway, maxspeedKph, oneway}]->(:Junction)`,
already simplified: ways split at intersections, one-way pairs share a `wayId`.

## 2. Import a GTFS feed and join it to the street graph

```console
$ relate run gtfs-to-graph trimet.zip --date 20261109 --transfer-m 200 --walk-to Junction -d ./mm-store
imported 6,214 stops, 88 routes, 3,412 trips, 6,401 NEXT_STOP edges, 1,205 TRANSFER edges, 3,890 WALK edges
```

`WALK` edges connect every stop to its nearest junction, so the transit layer and the street
layer are one graph.

## 3. Route to a stop, then ride

`geo-route` writes the walking leg as a `Route` node with `ROUTE_STEP` edges; the transit leg
is a plain Cypher traversal:

```cypher
// How far is the ride from junction j0 to the nearest stop that reaches s3?
MATCH (j:Junction {key: 'j0'})
MATCH (stop:Stop)-[:WALK]->(j)
MATCH (stop)-[:NEXT_STOP|TRANSFER*1..6]->(dest:Stop {key: 's3'})
RETURN stop.key, dest.key, length(rels) AS hops
```

And the drive-time alternative, out of process:

```console
$ relate run geo-route --mode isochrone --origin j0 --bands 300 --bands 600 -d ./mm-store
isochrone from 'j0': 2 bands, 891 junctions within 600
```

## 4. The multimodal question in one match

Every stop within 400 m of a junction reachable in a 600 s drive band, then two transit hops
on:

```cypher
MATCH (i:Isochrone {band: 600})-[:REACHABLE]-(j:Junction)
MATCH (stop:Stop)-[:WALK]->(j)
MATCH (stop)-[:NEXT_STOP|TRANSFER*2..2]->(dest:Stop)
WHERE dest.name CONTAINS 'Main'
RETURN stop.name, dest.name, count(*) AS ways
ORDER BY ways DESC
```

No spatial or routing predicate ran at query time — the importers and `geo-route` precomputed
every geometry and cost question this asks.
