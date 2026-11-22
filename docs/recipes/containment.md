# Recipe: administrative containment as a traversal

*Which neighbourhood, city, county and state is this place in? In a spatial database that
is a chain of point-in-polygon joins. Here it is one precomputed relationship and a
`PART_OF*` traversal.*

Start from a store with Overture places (see [overture.md](overture.md)).

## 1. Import the divisions that cover the area

```console
$ relate run overture-to-graph --theme divisions --release 2026-11-18.0 \
    --bbox -122.70,45.50,-122.64,45.54 -d ./pdx
merged 27 divisions (9 created), 34 division areas (34 created), 0 stub parents (0 created), 31 PART_OF relationships (31 created) from s3://overturemaps-us-west-2/release/2026-11-18.0; run: 3f82bac8b101
```

Each `(:Division)` carries its polygon and its `subtype`; the hierarchy is
`(child)-[:PART_OF]->(parent)`:

| subtype | divisions |
| --- | --- |
| macrohood | 20 |
| microhood | 9 |
| neighborhood | 8 |
| country | 3 |
| region, county, locality | 1 each |

A parent that lies outside the data being imported is kept as a named stub
(`stub: true`, no geometry) so the chain is never broken.

## 2. Relate places to the divisions they are in

```console
$ relate run geo-enrich --from Place --to Division --predicate within \
    --to-where "n.subtype IN ['neighborhood','macrohood','locality'] AND n.geomType <> 'Point'" -d ./pdx
merged 39534 :WITHIN relationships (39534 created) from 19690 :Place nodes (:Place → :Division); run: 35150923b137
```

## 3. Ask

```cypher
MATCH (p:Place {name: 'Caffe Umbria'})-[:WITHIN]->(d:Division {subtype: 'macrohood'})
MATCH path = (d)-[:PART_OF*]->(top:Division) WHERE NOT (top)-[:PART_OF]->()
RETURN p.address AS address, [x IN nodes(path) | x.name] AS chain
```

| address | chain |
| --- | --- |
| 710 SW Madison St | Downtown, Portland, Multnomah County, Oregon, United States |
| 1700 NW Marshall St | Northwest District, Portland, Multnomah County, Oregon, United States |
| 303 NW 12th Ave | Pearl District, Portland, Multnomah County, Oregon, United States |
| 200 SW Market St p106 | Downtown, Portland, Multnomah County, Oregon, United States |

Counting by any level is now a traversal with no geometry in it:

```cypher
MATCH (p:Place)-[:WITHIN]->(d:Division {subtype: 'macrohood'})
RETURN d.name AS district, count(*) AS places ORDER BY places DESC LIMIT 5
```

| district | places |
| --- | --- |
| Downtown | 5,813 |
| Buckman | 2,704 |
| Northwest District | 2,392 |
| Pearl District | 1,874 |
| Hosford-Abernethy | 1,242 |

## Notes

- `(a)-[:WITHIN]->(b)` always means a is within b, including when both are the same label
  (districts within districts).
- Country polygons are large (the United States is several megabytes of WKT) and are
  imported whole. If you only need the local levels, leave the country and region out of
  the `--to-where` filter, as above, so the big polygons are never tested against.
