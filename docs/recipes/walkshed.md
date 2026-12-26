# Recipe: what is within an 800 m walk?

*The question: what is within an 800 metre walk of Pioneer Courthouse Square in Portland?
It shows the composition this toolchain is for: a routing result becomes a node with a
polygon, and everything else relates to it with one more `geo-enrich`.*

## 1. Load places, buildings and streets for the area

See [overture.md](overture.md). Three commands, under a minute, nothing downloaded first:

```console
$ BB="-122.70,45.50,-122.64,45.54"
$ relate run overture-to-graph --theme places         --release 2026-11-18.0 --bbox $BB -d ./pdx
$ relate run overture-to-graph --theme buildings      --release 2026-11-18.0 --bbox $BB -d ./pdx
$ relate run overture-to-graph --theme transportation --release 2026-11-18.0 --bbox $BB -d ./pdx
```

## 2. Compute the walk-shed

```console
$ relate run geo-route --mode isochrone --origin -122.6794,45.5189 --bands 400 --bands 800 -d ./pdx
merged 2 isochrone bands (2 created) for 1 origins (walk by distance; bands 400, 800 m); run: 6e4ffb089661
```

The origin is snapped to the street network, and each band is stored as an `(:Isochrone)`
node with a polygon:

```console
$ relate query -d ./pdx --mode jsonl \
    "MATCH (i:Isochrone) RETURN i.band AS band, i.nodes AS junctions, round(i.areaM2) AS areaM2 ORDER BY band"
{"areaM2":297786.0,"band":400.0,"junctions":758}
{"areaM2":1218647.0,"band":800.0,"junctions":2963}
```

`--profile walk` and `--weight distance` are the defaults. `--weight time --bands 600`
gives a ten-minute walk-shed in seconds instead; `--profile drive` respects one-way
streets.

## 3. Relate things to it

```console
$ relate run geo-enrich --from Place --to Isochrone --predicate within \
    --type IN_WALKSHED --to-where "n.band = 800" -d ./pdx
merged 5027 :IN_WALKSHED relationships (5027 created) from 19690 :Place nodes (:Place → :Isochrone); run: bf02bcac0e10

$ relate run geo-enrich --from Building --to Isochrone --predicate within \
    --type IN_WALKSHED --to-where "n.band = 400" -d ./pdx
merged 114 :IN_WALKSHED relationships (114 created) from 13150 :Building nodes (:Building → :Isochrone); run: 5605ab197eb7
```

## 4. Ask

```cypher
MATCH (p:Place)-[:IN_WALKSHED]->(:Isochrone {band: 800})
RETURN p.category AS category, count(*) AS n ORDER BY n DESC LIMIT 6
```

| category | n |
| --- | --- |
| legal_service | 267 |
| (none) | 162 |
| attorney_or_law_firm | 150 |
| software_development | 131 |
| real_estate_service | 90 |
| historic_site | 86 |

```cypher
MATCH (p:Place {category: 'coffee_shop'})-[:IN_WALKSHED]->(:Isochrone {band: 800})
RETURN p.name AS name, p.address AS address ORDER BY name LIMIT 5
```

| name | address |
| --- | --- |
| 40 LBS Coffee Bar | 824 SW 2nd Ave |
| Barista | 529 SW 3rd Ave |
| Bridgetown Caffe | 1003 SW 5th Ave |
| Broobee Café | 433 NW 10th Ave |
| Caffe Umbria | 710 SW Madison St |

```cypher
MATCH (b:Building)-[:IN_WALKSHED]->(:Isochrone {band: 400})
RETURN count(b) AS buildings, count(b.height) AS withHeight,
       round(avg(b.height)) AS meanHeight, max(b.height) AS tallest
```

114 buildings, 98 with a height, mean 33 m, tallest 140 m.

## Portland's time bands

The [Portland tour](https://johnymontana.github.io/spatially-relate/app/?tour=pdx-walkshed)
uses **seconds**. The example above uses metres. To reproduce the time bands
in a fresh store with the Portland streets, run

```sh
relate run geo-route --mode isochrone --origin -122.6794,45.5189 \
  --profile walk --weight time --bands 600 --bands 900 --reachable -d ./pdx
```

`REACHABLE` assigns each junction to the first band it qualifies for. For
a 15-minute total, include both bands. Keep one street release per store.
The query groups by origin and limits both the bands and the links to the
same profile, weight and unit. Distinct junction keys prevent multiple
paths from inflating counts.

```cypher
MATCH (i:Isochrone {profile:'walk', weight:'time', unit:'s'})
OPTIONAL MATCH (j:Junction)-[r:REACHABLE]->(k:Isochrone {profile:'walk', weight:'time', unit:'s'})
WHERE i.originKey = k.originKey AND k.band <= i.band
  AND r.profile = 'walk' AND r.weight = 'time' AND r.unit = 's'
RETURN i.originKey AS origin, i.band AS seconds,
       count(DISTINCT CASE WHEN k.band = i.band THEN j.key ELSE null END) AS assignedHere,
       count(DISTINCT j.key) AS reachedBy
ORDER BY origin, seconds
```

The Pioneer Square example on Overture `2026-11-18.0` gives these counts.

| Walking time | Newly reached | Cumulative |
| --- | ---: | ---: |
| 600 s | 3,064 | 3,064 |
| 900 s | 2,650 | 5,714 |

Check that the run used `--reachable` and that the relationship layer
has loaded before interpreting zeros. With no links, `i.nodes` still
reports the number of junctions reached by the threshold. A hull can cover
an area between junctions that the network cannot traverse.

### Which geometry qualifies?

The example builds `IN_WALKSHED` with the whole `geom` and `within`.
It uses **600 s for Building** and **900 s for Place and Parcel**.
One link from a coffee shop point reaches a hull. Continue to the
origin junction for a two-hop check.

```cypher
MATCH (p:Place {category:'coffee_shop'})-[:IN_WALKSHED]->
      (i:Isochrone {band:900,profile:'walk',weight:'time',unit:'s'})-[:ISOCHRONE_OF]->(j:Junction)
RETURN p.name AS coffee, j.key AS origin ORDER BY coffee LIMIT 8
```

An independent Shapely check on 13,150 buildings reproduced all 472
linked footprint keys. Testing `loc` instead found 488, with 16 keys
in the symmetric difference. The tour recalculates those sets on each
pack build. Select a differing key to compare views. The example door
is a **hypothetical** point on an exterior wall beyond the polygon.
Routing to the nearest network junction does not establish a usable
path to that door. Verify the actual entrance, gate hours, crossing
and last accessible link before treating a screening result as access.

## Notes

- Each step took one to three seconds once the data was loaded.
- The polygon is the hull of the junctions reached. It can span fences, water and missing links.
- Re-running step 2 with different bands replaces the earlier bands for that origin.
- `geo-export --label Isochrone --out walkshed.geojson -d ./pdx` writes the polygons for a
  map.
