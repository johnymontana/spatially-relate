# Recipe: H3 as a fusion lattice

*Places are points with categories; buildings are polygons with heights and footprints.
They share no key and no schema. Put both on one hexagon grid and they become comparable
cell by cell, and smoothable over neighbouring cells with a traversal.*

Start from a store with Overture places and buildings (see [overture.md](overture.md)).

## 1. Assign cells

```console
$ relate run geo-enrich --from Place --predicate h3 --res 9 -d ./pdx
merged 19690 :IN_CELL relationships (19690 created) into 233 cells at res 9, and 629 adjacent cell pairs (1258 :ADJACENT relationships created); run: a6953e785445

$ relate run geo-enrich --from Building --predicate h3 --res 9 -d ./pdx
merged 13150 :IN_CELL relationships (13150 created) into 239 cells at res 9, and 640 adjacent cell pairs (82 :ADJACENT relationships created); run: f30186ea44d6
```

Both labels now hang off the same `(:H3Cell)` nodes (resolution 9 is about 0.1 km² per
cell), and neighbouring cells are joined by `ADJACENT`. The second run created only the 82
adjacencies the first had not: cells are shared.

## 2. Compare per cell

Places per 1,000 m² of building footprint, a rough measure of how intensively the built
space is used:

```cypher
MATCH (c:H3Cell)
OPTIONAL MATCH (p:Place)-[:IN_CELL]->(c)
WITH c, count(p) AS places
OPTIONAL MATCH (b:Building)-[:IN_CELL]->(c)
WITH c, places, count(b) AS buildings, sum(b.areaM2) AS footprint
WHERE buildings >= 10
RETURN c.key AS cell, places, buildings, round(footprint) AS footprintM2,
       round(1000.0 * places / footprint) AS placesPer1000M2
ORDER BY placesPer1000M2 DESC LIMIT 5
```

| cell | places | buildings | footprintM2 | placesPer1000M2 |
| --- | --- | --- | --- | --- |
| 8928f00206bffff | 227 | 12 | 12,237 | 19 |
| 8928f00234bffff | 691 | 27 | 40,433 | 17 |
| 8928f002063ffff | 314 | 11 | 20,017 | 16 |
| 8928f0004b3ffff | 715 | 50 | 49,115 | 15 |
| 8928f000487ffff | 478 | 31 | 34,083 | 14 |

## 3. Smooth over neighbours

```cypher
MATCH (c:H3Cell)-[:ADJACENT*0..1]-(n:H3Cell)<-[:IN_CELL]-(p:Place)
RETURN c.key AS cell, count(DISTINCT p) AS placesWithinOneRing
ORDER BY placesWithinOneRing DESC LIMIT 3
```

The busiest cell and its six neighbours hold 3,640 places; the next two, 3,187 and 3,053.

## Notes

- A feature is assigned to the cell of its representative point (`loc`), so a large polygon
  lands in one cell. For area-weighted work, import at a finer grain or use a predicate
  join against the cells you care about.
- Any third dataset (permits, crime reports, transit stops) joins the same lattice with one
  more `geo-enrich --predicate h3`; nothing has to agree on a schema.
