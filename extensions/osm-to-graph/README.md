# osm-to-graph

OSM PBF → a routable, OSMnx-style simplified street graph (plan §6.3), plus optional POIs and
turn restrictions.

```
relate run osm-to-graph <FILE.osm.pbf> [flags]
```

| Flag | Kind | Default | Meaning |
| --- | --- | --- | --- |
| `FILE` | positional | — | The `.osm.pbf` extract |
| `--bbox` | string | — | `minLon,minLat,maxLon,maxLat` (filters POIs; way geometry stays whole) |
| `--network` | string | `drive` | `drive` \| `walk` \| `bike` \| `all` |
| `--simplify` | boolean | `true` | Split ways at intersections, keeping polyline geometry per piece |
| `--pois` | boolean | `false` | amenity/shop/tourism nodes as `(:Place)` |
| `--boundaries` | boolean | `false` | **deferred** (relation ring assembly) — refuses with a note |
| `--turn-restrictions` | boolean | `true` | Restriction relations → `NO_TURN`/`ONLY_TURN` edges |
| `--tags` | repeatable | — | Extra way tags to keep (reserved) |
| `--max-ways`, `--offset` | integer | — | Window over kept ways (resume big extracts) |

Graph:

```cypher
(:Junction {key, loc})-[:SEGMENT {key, lengthM, highway, maxspeedKph, oneway, geom, bbox, wayId}]->(:Junction)
(:Junction)-[:NO_TURN {via, kind}]->(:Junction)
(:Place {key, loc, name, amenity, shop, tourism})
```

One-way streets are one edge; two-way streets are two edges sharing `wayId`. Junctions are way
endpoints plus nodes shared by multiple ways; degree-2 nodes collapse into the segment
geometry. Cross-way chain merging (full OSMnx simplification) is a documented deferral.

Route on it with `geo-route --node-label Junction --edge-type SEGMENT`, join transit with
`gtfs-to-graph`, snap POIs with `geo-route --mode snap`.
