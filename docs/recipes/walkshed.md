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

## Notes

- Each step took one to three seconds once the data was loaded.
- The polygon is the hull of the junctions reached, so it is a good approximation of the
  walkable area, not a buffer of the streets themselves.
- Re-running step 2 with different bands replaces the earlier bands for that origin.
- `geo-export --label Isochrone --out walkshed.geojson -d ./pdx` writes the polygons for a
  map.
