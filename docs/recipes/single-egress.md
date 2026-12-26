# Recipe: which junctions in the hazard zone have one way out?

> **Planning illustration only. Never use these results for evacuation.**
> On the 1 January 2026 OpenStreetMap drive network, 1,615 distinct junctions
> in the original study area lose their path to the margin under at least
> one single-piece closure. The affected road differs by junction. The
> CAL FIRE zones describe land hazard, without current fire conditions,
> congestion, road capacity, orders or verified safe destinations.

## How much depends on the assumptions?

The extract covers (−121.680, 39.700) to (−121.530, 39.830). The original
box covers (−121.668, 39.710) to (−121.542, 39.820). The wider box moves
each side halfway to the extract edge, to (−121.674, 39.705) and
(−121.536, 39.825). Coordinates are longitude, latitude in degrees. Both
tests keep a margin so that there are still exits to count. No new roads
are fetched for the second test.

| Study boundary | Car access | Junctions | Already disconnected | Distinct keys affected | Affected within original box | New keys within original box vs first row |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| Original | Either direction permits both | 3,260 | 2 | 1,615 | 1,615 | 0 |
| Original | Respect direction | 3,260 | 2 | 1,668 | 1,668 | 53 |
| Wider | Either direction permits both | 3,350 | 2 | 1,669 | 1,620 | 5 |
| Wider | Respect direction | 3,350 | 2 | 1,723 | 1,673 | 58 |

The 53 additional junctions in the second row had an apparent alternative
that required travelling against a restriction. Moving the exit line changes
five classifications even among the original junctions. Comparing 1,669
directly with 1,615 would also include 49 affected junctions in the new strip.
No original affected keys dropped out in these runs. See the [recorded
key differences and set digests](../../examples/tools/egress_scenarios.json).

A possible error at the edge of a map looks like this.

```text
     west exit G ----- A ----- | ----- B ---- (road ends) ----- |    E
                            original                          wider
                            boundary                          boundary
```

Closing A–G looks harmless if B already counts as outside. In the wider
box B is a dead end. A missing connection from B to E, an inbound-only
street or a locked gate could all change the result. The
[small regression graph](../../examples/tools/test_egress_sensitivity.py)
tests each case, including an isolated junction and parallel roads.

The eligible arcs have `car = true` after the
[access overrides](../../extensions/osm-to-graph/README.md#access-rules).
Private access normally excludes a road unless a more specific vehicle
permission overrides it. Gates and bollards are absent. The first model
takes either legal direction as permission to use both. The directed
model only follows legal car arcs. Closing a physical piece removes both
directions. A reverse search from the margin finds all starts with an
exit. We exclude starts with no exit before the closure, then take the
union of lost junction keys over closures. Only pieces on the initial
search tree need testing, since removing any other piece leaves that
tree intact. Neither model accounts for turn restrictions.

After building the example, repeat the independent check with

```sh
python examples/tools/egress_sensitivity.py examples/data/one-way-out \
  --check examples/tools/egress_scenarios.json
python -m pytest -q examples/tools/test_egress_sensitivity.py
```

The build compares the baseline key set with the stored pocket members.
A changed car graph or different results stop publication. Inspect
`scenarios.json` in the story download directory, check the data versions
and update the fixture, story, tests and table together after review.
The key differences derive from © OpenStreetMap contributors under
[ODbL 1.0](https://opendatacommons.org/licenses/odbl/).

Recorded on 2026-11-23 with relate 1.2.0 and the 0.3.0 packages (release builds).
`examples/tools/build_data.sh one-way-out` runs the same sequence and writes the app's
pack; the browser story is "One way out".

## Why Paradise, California

Paradise sits on a ridge between two canyons and burned in the Camp Fire of November 2018.
Its streets are a few through roads with a great many dead-end roads hanging off them,
which is the property this recipe measures. Its hazard data is public: CAL FIRE maps Fire
Hazard Severity Zones for the whole state.

| Source | Pinned to | Licence and attribution |
| --- | --- | --- |
| Streets: Geofabrik's Northern California extract of OpenStreetMap | `norcal-260101.osm.pbf`, data of 2026-01-01T21:21:30Z, 630,703,883 bytes, md5 `c1cbc881afd46b362c64fdcdf8a29347` (as downloaded; Geofabrik's own `.md5` file timed out and was not compared) | [ODbL 1.0](https://opendatacommons.org/licenses/odbl/), © OpenStreetMap contributors |
| Hazard zones, state responsibility area: CAL FIRE / Office of the State Fire Marshal, feature service `FHSZSRA_23_3` | The map adopted on 2024-04-01; the service's data was last edited 2025-06-27. One query for the zones that intersect the box: 19 polygons, 6,994,675 bytes | No licence is named on the item. It carries CAL FIRE's disclaimer of warranty and liability and says to contact `calfire.egis@fire.ca.gov` about terms of use; CAL FIRE's older FRAP service for the 2007 map states "There are no restrictions on distribution of the data by users" and asks that CAL FIRE be cited as the source and changes be marked. Here the zones are clipped to the box |
| Hazard zones, local responsibility area: the same publisher, feature service `FHSALRA25_v1_All` (item title `FHSZLRA25_v1_All`) | The map dated 2025-03-24; data last edited 2025-09-10. One query: 1 polygon, 24,263 bytes | As above |

The repository includes the comparison results. Source downloads and complete store packs stay outside version control.

Needs, besides the packages: `ogr2ogr` (GDAL) to cut the zones to the box, and a Python
with `relate-db` for `examples/tools/make_egress.py`.

## 1. The streets, with `osm-to-graph`

```console
$ curl -LO https://download.geofabrik.de/north-america/us/california/norcal/norcal-260101.osm.pbf
$ relate run osm-to-graph norcal-260101.osm.pbf --network drive \
    --bbox -121.68,39.70,-121.53,39.83 -d ./paradise
merged 3517 junctions (3517 created) and 8174 segments (8174 created) from 1972 of 1972 ways, in norcal-260101.osm.pbf; run: 767e6bac8dea
```

17.6 seconds for the whole 631 MB file, with a peak resident size of 72 MB: the importer
reads the file in passes and holds only the node table of the ways it selects (374,340
bytes here, for 22,020 nodes). `--network drive` keeps the ways a car may use in at least
one direction; a way is kept whole when any of its nodes is in the box.

```cypher
MATCH (:Junction)-[s:SEGMENT]->(:Junction) WHERE s.key ENDS WITH '/f'
RETURN s.class AS class, count(s) AS pieces, round(sum(s.lengthM) / 1000) AS km
ORDER BY km DESC
```

| class | pieces | km |
| --- | --- | --- |
| residential | 2446 | 382 |
| tertiary | 351 | 82 |
| service | 960 | 74 |
| secondary | 271 | 55 |
| unclassified | 54 | 34 |
| primary | 5 | 6 |

4,087 pieces of street between junctions, 633 km. Every piece here has both of its
relationships (`/f` and `/r`): a one-way street's reverse is written with `car: false`
because it can be walked, so counting the `/f` ones counts each piece once.

## 2. The hazard zones, with `geo-import`

One request per service, for the zones that intersect the box:

```console
$ S=https://services1.arcgis.com/jUJYIo9tSA7EHvfZ/arcgis/rest/services
$ for layer in FHSZSRA_23_3 FHSALRA25_v1_All; do
    curl -G "$S/$layer/FeatureServer/0/query" -o $layer.geojson \
      --data-urlencode "where=1=1" --data-urlencode "geometry=-121.68,39.70,-121.53,39.83" \
      --data-urlencode "geometryType=esriGeometryEnvelope" --data-urlencode "inSR=4326" \
      --data-urlencode "spatialRel=esriSpatialRelIntersects" \
      --data-urlencode "outFields=OBJECTID,SRA,FHSZ,FHSZ_Description" \
      --data-urlencode "outSR=4326" --data-urlencode "f=geojson"
  done
```

The zones come whole, and one of them is a single Very High polygon over the northern
Sierra foothills: 178,625 vertices, from 38.9° to 41.8° north. `geo-import --bbox` selects
features, it does not cut them, so `ogr2ogr` cuts each zone to the box and names the
properties the store keeps:

```console
$ for layer in FHSZSRA_23_3 FHSALRA25_v1_All; do
    ogr2ogr -f GeoJSON -makevalid -clipsrc -121.68 39.70 -121.53 39.83 \
      -dialect SQLite -sql "SELECT 'fhsz/' || SRA || '/' || OBJECTID AS key,
        FHSZ_Description || ' (' || SRA || ')' AS name, FHSZ_Description AS zone,
        FHSZ AS fhsz, SRA AS responsibility, geometry FROM \"$layer\"" \
      -lco RFC7946=YES zones-$layer.geojson $layer.geojson
  done
$ relate run geo-import zones-FHSZSRA_23_3.geojson --label HazardZone --key key -d ./paradise
merged 19 features into :HazardZone (19 created) from zones-FHSZSRA_23_3.geojson; run: a3f2de8b9206
$ relate run geo-import zones-FHSALRA25_v1_All.geojson --label HazardZone --key key -d ./paradise
merged 1 features into :HazardZone (1 created) from zones-FHSALRA25_v1_All.geojson; run: 61179aab24be
```

```cypher
MATCH (z:HazardZone) RETURN z.name AS name, count(*) AS zones, round(sum(z.areaM2) / 10000) AS ha
ORDER BY ha DESC
```

| name | zones | ha |
| --- | --- | --- |
| Very High (SRA) | 5 | 10692 |
| Very High (LRA) | 1 | 4679 |
| High (SRA) | 14 | 1312 |

`LRA` is the town's own responsibility area (the Town of Paradise is one polygon, all Very
High); `SRA` is the state's, around it.

## 3. Which zone each junction is in, with `geo-enrich`

```console
$ relate run geo-enrich --from Junction --to HazardZone --predicate within --type IN_ZONE \
    --dry-run -d ./paradise
dry run: 3457 :IN_ZONE relationships would be written (:Junction → :HazardZone)
$ relate run geo-enrich --from Junction --to HazardZone --predicate within --type IN_ZONE \
    -d ./paradise
merged 3457 :IN_ZONE relationships (3457 created) from 3517 :Junction nodes (:Junction → :HazardZone); run: 65aeb150ade6
```

```cypher
MATCH (j:Junction) OPTIONAL MATCH (j)-[:IN_ZONE]->(z:HazardZone)
RETURN z.zone AS zone, z.responsibility AS responsibility, count(j) AS junctions
ORDER BY junctions DESC
```

| zone | responsibility | junctions |
| --- | --- | --- |
| Very High | LRA | 2720 |
| Very High | SRA | 664 |
| High | SRA | 73 |
| (none) | (none) | 60 |

3,384 of the 3,517 junctions, 96%, are in a Very High zone, and no junction is in two.
The hazard map does not tell one street of this town from the next.

## 4. What Cypher finds by itself: dead ends

A junction with exactly one neighbour is a dead end. The box in the query is the import's
box less about a kilometre on every side (see the next step for why):

```cypher
MATCH (j:Junction)-[:SEGMENT]-(n:Junction)
WHERE n <> j AND point.withinBBox(j.loc,
  point({longitude: -121.668, latitude: 39.71}), point({longitude: -121.542, latitude: 39.82}))
WITH j, count(DISTINCT n) AS neighbours
RETURN neighbours, count(j) AS junctions ORDER BY neighbours
```

| neighbours | junctions |
| --- | --- |
| 1 | 1130 |
| 2 | 271 |
| 3 | 1691 |
| 4 | 166 |

1,130 of the 3,260 junctions in that box are dead ends. (The table sums to 3,258: two
junctions, on Fieldstone Court and Stonecreek Court, are each touched only by a street
that loops back to itself and joins nothing else in the data.)

## 5. Everything behind one street: a bridge search

A dead end is the last junction of a longer thing: a road with side streets that all lead
back to one piece of street. That piece is a *bridge* of the graph, and finding bridges is
not a query in this engine and not a mode of any package. `examples/tools/make_egress.py`
does it: it reads the `SEGMENT` relationships a car may use back from the store, runs
Tarjan's bridge search (about forty lines), and writes each *pocket*, the junctions
behind one bridge, as a feature for `geo-import`.

The store is an extract, so its edge is not the end of the road. The script is given a box
inside the import's box; every junction outside it counts as one place, "outside", so a
street that leaves the box is a way out. A pocket is what can no longer reach outside once
its one street is closed.

```console
$ python examples/tools/make_egress.py pockets ./paradise ./work -121.668,39.71,-121.542,39.82
egress: {'junctions': 3517, 'streets': 4087, 'inTheBox': 3260, 'core': 1643, 'pockets': 864, 'inPockets': 1615, 'largest': 42, 'notConnectedToTheEdge': 2}
$ relate run geo-import ./work/pockets.geojson --label Pocket --key key -d ./paradise
merged 864 features into :Pocket (864 created) from pockets.geojson; run: 688a206601be
$ python examples/tools/make_egress.py link ./paradise ./work
egress: {'inPocket': 1615, 'gates': 864}
```

`link` writes the membership with Cypher: `(:Junction)-[:IN_POCKET]->(:Pocket)` and
`(:Pocket)-[:GATE]->(:Junction)`, the junction on the open side of the one street out. A
pocket's geometry is its streets, so it carries the convention's `lengthM`; its own
properties are `junctions`, `streets` (named ones), `deadEnds`, `streetM`, `farthestM` (the
network distance from the gate to its farthest junction) and where the gate is.

```cypher
MATCH (p:Pocket) RETURN p.name AS gateStreet, p.junctions AS junctions,
  round(p.streetM) AS streetM, round(p.farthestM) AS farthestM
ORDER BY junctions DESC, streetM DESC LIMIT 8
```

| gateStreet | junctions | streetM | farthestM |
| --- | --- | --- | --- |
| Sawmill Road | 42 | 4088 | 1135 |
| Merrill Road | 30 | 3875 | 1496 |
| Dean Road | 24 | 4376 | 2376 |
| Scottwood Road | 22 | 2840 | 1455 |
| Edgewood Lane | 17 | 2806 | 1613 |
| Herman Lane | 17 | 1416 | 645 |
| Likens Lane | 16 | 811 | 468 |
| Round Valley Ranch Road | 15 | 4947 | 2179 |

864 pockets hold 1,615 of the 3,260 junctions in the box and 230 km of street. 698 of them
are one dead-end junction; 22 hold ten junctions or more.

## 6. Ask

Inside the hazard zone, with one way out:

```cypher
MATCH (j:Junction)-[:IN_ZONE]->(z:HazardZone)
OPTIONAL MATCH (j)-[:IN_POCKET]->(p:Pocket)
RETURN z.zone AS zone, z.responsibility AS responsibility, count(j) AS junctions,
  count(p) AS oneWayOut, count(DISTINCT p) AS pockets ORDER BY junctions DESC
```

| zone | responsibility | junctions | oneWayOut | pockets |
| --- | --- | --- | --- | --- |
| Very High | LRA | 2720 | 1306 | 718 |
| Very High | SRA | 664 | 283 | 142 |
| High | SRA | 73 | 21 | 11 |

1,306 of the 2,720 junctions in the town's Very High zone, 48%, are behind one street.

That the stored pocket is what it claims can be checked in Cypher: count the streets that
leave it.

```cypher
MATCH (j:Junction)-[:IN_POCKET]->(p:Pocket {key: 'pocket/w10298703/29'})
MATCH (j)-[s:SEGMENT]-(o:Junction) WHERE NOT (o)-[:IN_POCKET]->(p)
RETURN p.name AS gateStreet, p.junctions AS junctions,
  count(DISTINCT s.sourceKey) AS streetsOut, round(p.farthestM) AS farthestM
```

| gateStreet | junctions | streetsOut | farthestM |
| --- | --- | --- | --- |
| Sawmill Road | 42 | 1 | 1135 |

And what is behind that gate, each piece of street counted once:

```cypher
MATCH (j:Junction)-[:IN_POCKET]->(p:Pocket {key: 'pocket/w10298703/29'})
MATCH (j)-[s:SEGMENT]-(:Junction) WHERE s.key ENDS WITH '/f'
WITH DISTINCT s RETURN s.name AS street, round(sum(s.lengthM)) AS metres ORDER BY metres DESC
```

Thirteen rows: 1,115 m with no name (driveways and service roads), Sawmill Road 938 m,
Beverly Glen Avenue 329 m, Frontier Road 284 m, and nine more streets; 4,087 m in all.

## Checked two other ways

- **By closing every street in turn.** `make_egress.py check` removes each of the 4,087
  pieces and floods the network from outside (2.4 s):

  ```console
  $ python examples/tools/make_egress.py check ./paradise -121.668,39.71,-121.542,39.82
  egress: {'streetsClosed': 4087, 'cutSomethingOff': 1463, 'gates': 864, 'gatesThatCutExactlyTheirPocket': 864, 'otherCuts': 599, 'otherCutsInsideAPocket': 599, 'junctionsCutBySomeClosure': 1615, 'inPockets': 1615}
  ```

  1,463 pieces cut something off: the 864 stored gates, each cutting exactly its pocket's
  members, and 599 more that lie inside a pocket and cut off a part of it. The same 1,615
  junctions as the bridge search.
- **By the app's router.** In the browser story the last step closes the Sawmill Road gate
  in the router held in memory (`geo-route`'s network code, compiled to WebAssembly): it
  reports 42 junctions cut off from the network, the 42 the build stored. A route from the
  pocket's far end to the Skyway at the west edge of town is 7,710 m with the gate open.
  With it closed the route's start is no longer on the network, so it snaps to the nearest
  street that is, and the answer (8,200 m) is a route from somewhere else.

## Notes

- **This is connectivity, not evacuation modelling.** A closure is one piece of street
  between two junctions. Nothing here knows about traffic, lanes, contraflow or where a
  fire is.
- **The count is of junctions**, 960 pieces of the network are `service` ways (driveways
  among them), and the store holds no buildings or addresses: it cannot say how many homes
  or people are behind a gate.
- **What the network leaves out.** `osm-to-graph` does not read barriers, so a gated road
  counts as open. `--network drive` leaves out ways no car may use (a `track` by default,
  private access without an override), so a forest track that would do on the day is not a way out
  here, and a private through road is not one either. A one-way street counts as a way out
  in both directions.
- **The edge of the extract.** A pocket is judged only inside the inner box; a road that
  reaches the margin is assumed to go on. Paradise's upper ridge (Magalia and beyond) is
  mostly outside this box and is not judged at all.
- **`geo-route --mode snap` is not used.** It attaches features that are off the network
  (homes, shelters) to it; this store's only features besides the zones are the junctions
  themselves.
- The bridge search took 0.3 s; the whole build, download apart, about 30 s.
