# Recipe: a fifteen-minute-city scorecard

*For every building, how many kinds of everyday amenity are within an 800 m walk? One
walk-shed per amenity, one containment join, one two-hop aggregate.*

Start from the store built in [walkshed.md](walkshed.md) (Overture places, buildings and
streets for downtown Portland).

## 1. One walk-shed per amenity

```console
$ relate run geo-route --mode isochrone --origins-from Place \
    --origins-where "n.category IN ['grocery_store','pharmacy','park','library','elementary_school','school']" \
    --bands 800 -d ./pdx
merged 202 isochrone bands (202 created) for 202 origins (walk by distance; bands 800 m); run: b715e4bc8073
```

202 walk-sheds in 2.7 s. Each `(:Isochrone)` points at the place it was computed from:
`(:Isochrone)-[:ISOCHRONE_OF]->(:Place)`.

## 2. Which buildings are in which walk-shed

```console
$ relate run geo-enrich --from Building --to Isochrone --predicate within \
    --type IN_WALKSHED --to-where "n.band = 800" -d ./pdx
merged 93038 :IN_WALKSHED relationships (93038 created) from 13150 :Building nodes (:Building → :Isochrone); run: 6088fc7de3b2
```

9 s.

## 3. Score

```cypher
MATCH (b:Building)
OPTIONAL MATCH (b)-[:IN_WALKSHED]->(:Isochrone)-[:ISOCHRONE_OF]->(p:Place)
WITH b, count(DISTINCT CASE p.category WHEN 'elementary_school' THEN 'school'
                                       ELSE p.category END) AS score
RETURN score, count(*) AS buildings ORDER BY score DESC
```

| Amenity kinds within 800 m | Buildings |
| --- | --- |
| 5 | 1,715 |
| 4 | 2,472 |
| 3 | 3,654 |
| 2 | 3,334 |
| 1 | 1,302 |
| 0 | 673 |

From here the graph answers follow-ups directly: the buildings scoring 0, grouped by
neighbourhood (add [containment.md](containment.md)); the amenity kind most often missing;
the effect of adding one grocery store at a given corner (compute one more isochrone and
re-run step 2, which creates only the relationships that are new).

## Notes

- The score counts kinds in this box only: an amenity just outside the imported area is not
  seen. Import a margin of at least the band distance around the area you report on.
- `--weight time --bands 900` scores a fifteen-minute walk by time instead of 800 m.
- For thousands of origins, `--origins-limit` windows the run and prints the continuation.
