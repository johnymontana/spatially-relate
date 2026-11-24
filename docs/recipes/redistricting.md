# Recipe: is this districting plan contiguous and compact?

*The question: given a plan that assigns every census tract of a county to a district, do
the districts hold together, and how compact are they? It shows the redistricting dual
graph: tracts are nodes, a shared boundary is a relationship carrying its length, and a plan
is one property. Contiguity is then a path query and compactness is arithmetic over stored
measures. No geometry is opened after the import.*

Recorded on 2026-11-23 with relate 1.2.0 and the 0.3.0 packages, on the 2020 TIGER/Line
census tracts of Multnomah County, Oregon (U.S. Census Bureau, public domain).
`examples/tools/build_data.sh districts` runs all of it and dumps the pack the app's
*Drawing districts* story reads.

## 1. Get one county's tracts

TIGER/Line tracts come one state to a file, as a shapefile in NAD83 (EPSG:4269) with
clockwise outer rings. `ogr2ogr` cuts one county out and renames the four attributes worth
keeping; the result is still a NAD83 shapefile.

```console
$ curl -sSfLO https://www2.census.gov/geo/tiger/TIGER2020/TRACT/tl_2020_41_tract.zip   # 10.5 MB
$ unzip -q tl_2020_41_tract.zip -d state
$ mkdir county
$ ogr2ogr -sql "SELECT GEOID, NAMELSAD AS name, ALAND AS landM2, AWATER AS waterM2 \
    FROM tl_2020_41_tract WHERE COUNTYFP = '051'" county/tracts.shp state/tl_2020_41_tract.shp
```

`county/tracts.shp` is 437 kB: 197 tracts.

## 2. Import, then relate every pair that touches

```console
$ relate run geo-import county/tracts.shp --label Tract --key GEOID -d ./districts
merged 197 features into :Tract (197 created) from county/tracts.shp; run: 4d66e4d091fd

$ relate run geo-enrich --from Tract --predicate touches --props sharedBoundaryM -d ./districts
merged 610 :TOUCHES relationships (610 created) from 197 :Tract nodes (:Tract — :Tract); run: 273005f7e62d
```

0.8 s and 0.4 s. The import reprojected NAD83 to WGS 84 (`sourceSrid: 4269` on each node)
and re-wound the rings. Its geodesic `areaM2` can be checked against the Census Bureau's
own figures, which came along as attributes:

```cypher
MATCH (t:Tract)
RETURN count(t) AS tracts, round(sum(t.areaM2)) AS measuredM2, sum(t.landM2 + t.waterM2) AS censusM2
```

| tracts | measuredM2 | censusM2 |
| --- | --- | --- |
| 197 | 1204785450 | 1204785340 |

110 m² apart in 1,205 km².

**The tolerance.** TIGER tracts share their boundary vertices exactly, so
`--tolerance-m` does not matter here: `--dry-run` reports 610 pairs at 0, at the default
0.05 and at 5. (Boundaries digitised independently would need a tolerance; these were not.)

**Touching is not sharing a border.** `touches` includes pairs that meet at a single point:

```cypher
MATCH (:Tract)-[b:TOUCHES]->(:Tract)
RETURN count(b) AS pairs,
       sum(CASE WHEN b.sharedBoundaryM > 0 THEN 1 ELSE 0 END) AS shareALine,
       sum(CASE WHEN b.sharedBoundaryM > 0 THEN 0 ELSE 1 END) AS meetAtACorner,
       round(sum(b.sharedBoundaryM) / 1000) AS sharedKm
```

| pairs | shareALine | meetAtACorner | sharedKm |
| --- | --- | --- | --- |
| 610 | 510 | 100 | 656 |

An independent count over the same shapefile with shapely gives the same 510 and 100. A
district held together by a corner is not contiguous under most rules, so every query below
asks for `sharedBoundaryM > 0`. A self-join writes one relationship per pair: match it
without an arrow.

## 3. Population, and two plans

No package joins a table to nodes by key or assigns a plan, so a helper does both through
`relate-db` (`examples/tools/make_districts.py`; it parses no geometry). The population is
each tract's 2020 Census count from the Bureau's Centers of Population file; the Census
Data API would give the same number but now needs a key.

```console
$ curl -sSfLO https://www2.census.gov/geo/docs/reference/cenpop2020/tract/CenPop2020_Mean_TR41.txt   # 42 kB
$ python examples/tools/make_districts.py population ./districts CenPop2020_Mean_TR41.txt 051
set population on 197 tracts: 815428 people

$ python examples/tools/make_districts.py plans ./districts
grown: seeds 41051007100, 41051006801, 41051008903, 41051010500 (west to east), 3 tracts moved to even the populations
grown     D1:  54 tracts,  205015 people (+0.6%), one piece
grown     D2:  59 tracts,  202807 people (-0.5%), one piece
grown     D3:  42 tracts,  203022 people (-0.4%), one piece
grown     D4:  42 tracts,  204584 people (+0.4%), one piece
grown     keeps 442 of 510 borders inside a district
numbered  D1:  51 tracts,  205765 people (+0.9%), one piece
numbered  D2:  57 tracts,  204769 people (+0.4%), in pieces
numbered  D3:  48 tracts,  204881 people (+0.5%), one piece
numbered  D4:  41 tracts,  200013 people (-1.9%), in pieces
numbered  keeps 394 of 510 borders inside a district
```

Each plan is a property on the tracts, `D1` to `D4` (the county elects four commissioners
by district; neither plan is the county's adopted map):

- `grown`: four seed tracts spread across the county (the westernmost, then three times the
  tract farthest from every seed so far, by `point.distance` between stored `loc` points).
  The district with the fewest people takes the unassigned tract, among those sharing a
  border with it, nearest its seed, until none is left. Then a tract on a district's edge
  moves to a less populous neighbouring district for as long as that evens the populations
  and leaves the district it left in one piece (3 moves).
- `numbered`: the tracts in the order of their census numbers, cut into four runs of equal
  population. It never looks at the map.

Both plans balance people, not area or tract count: every district is within 0.6 % (grown)
or 1.9 % (numbered) of a quarter of the county's 815,428.

The helper's "one piece" lines are its own check. The rest of this recipe gets the same
answers from Cypher.

## 4. Contiguity is connectivity

A plan cuts the dual graph: a border either has the same district on both sides or is a
district line. The helper stores the first kind as its own relationship type with one
statement (for `grown`; `numbered` likewise, as `KEPT_NUMBERED`):

```cypher
MATCH (a:Tract)-[t:TOUCHES]->(b:Tract)
WHERE t.sharedBoundaryM > 0 AND a.grown = b.grown
MERGE (a)-[k:KEPT_GROWN]->(b)
SET k.district = a.grown, k.sharedBoundaryM = t.sharedBoundaryM
```

That type is needed because the engine's `shortestPath` takes no predicate on the path (see
the notes). With it, a district is contiguous when its tracts are one connected piece. A
tract starts a piece when no path of kept borders leads to a tract with a lower key:

```cypher
MATCH (t:Tract)
OPTIONAL MATCH p = shortestPath((t)-[:KEPT_GROWN*]-(u:Tract)) WHERE u.key < t.key
WITH t, count(p) AS lower
RETURN t.grown AS district, count(t) AS tracts,
       sum(CASE WHEN lower = 0 THEN 1 ELSE 0 END) AS pieces ORDER BY district
```

| district | tracts | pieces |
| --- | --- | --- |
| D1 | 54 | 1 |
| D2 | 59 | 1 |
| D3 | 42 | 1 |
| D4 | 42 | 1 |

## 5. Compactness is arithmetic

A district's area is the sum of its tracts' `areaM2`. Its perimeter is the sum of their
`perimeterM` less every border kept inside it, which the undirected match subtracts once
from each side. Polsby-Popper is 4π·area / perimeter²: 1 for a circle, near 0 for a ribbon.

```cypher
MATCH (t:Tract)
OPTIONAL MATCH (t)-[b:TOUCHES]-(n:Tract) WHERE n.grown = t.grown
WITH t, coalesce(sum(b.sharedBoundaryM), 0) AS inside
WITH t.grown AS district, sum(t.areaM2) AS area, sum(t.perimeterM - inside) AS perimeter
RETURN district, round(area / 1e6, 1) AS km2, round(perimeter / 1000, 1) AS perimeterKm,
       round(4 * pi() * area / (perimeter * perimeter), 3) AS polsbyPopper ORDER BY district
```

| district | km2 | perimeterKm | polsbyPopper |
| --- | --- | --- | --- |
| D1 | 355.3 | 116.2 | 0.331 |
| D2 | 93.8 | 47.1 | 0.531 |
| D3 | 85.1 | 47.6 | 0.472 |
| D4 | 670.6 | 184.8 | 0.247 |

## 6. A plan that balances people and fails

The same two measures in one query, for `numbered`:

```cypher
MATCH (t:Tract)
OPTIONAL MATCH (t)-[b:KEPT_NUMBERED]-(:Tract)
WITH t, coalesce(sum(b.sharedBoundaryM), 0) AS inside
OPTIONAL MATCH p = shortestPath((t)-[:KEPT_NUMBERED*]-(u:Tract)) WHERE u.key < t.key
WITH t, inside, count(p) AS lower
WITH t.numbered AS district, count(t) AS tracts, sum(t.population) AS people,
     sum(CASE WHEN lower = 0 THEN 1 ELSE 0 END) AS pieces, sum(t.areaM2) AS area,
     sum(t.perimeterM - inside) AS perimeter
RETURN district, tracts, people, pieces,
       round(4 * pi() * area / (perimeter * perimeter), 3) AS polsbyPopper ORDER BY district
```

| district | tracts | people | pieces | polsbyPopper |
| --- | --- | --- | --- | --- |
| D1 | 51 | 205765 | 1 | 0.435 |
| D2 | 57 | 204769 | 2 | 0.126 |
| D3 | 48 | 204881 | 1 | 0.093 |
| D4 | 41 | 200013 | 3 | 0.254 |

Seven pieces where there should be four, and a contiguous district (D3) that scores 0.093.
Which pieces, by the lowest-numbered tract of each:

```cypher
MATCH (r:Tract)
OPTIONAL MATCH p = shortestPath((r)-[:KEPT_NUMBERED*]-(u:Tract)) WHERE u <> r
WITH r, collect(u.key) AS others WHERE all(k IN others WHERE k > r.key)
RETURN r.numbered AS district, r.name AS lowestTract, size(others) + 1 AS tracts
ORDER BY district, tracts DESC
```

| district | lowestTract | tracts |
| --- | --- | --- |
| D1 | Census Tract 1.01 | 51 |
| D2 | Census Tract 30 | 54 |
| D2 | Census Tract 29.01 | 3 |
| D3 | Census Tract 63 | 48 |
| D4 | Census Tract 93.01 | 38 |
| D4 | Census Tract 106.01 | 2 |
| D4 | Census Tract 9800 | 1 |

The six stranded tracts hold 19,233 people.

## Notes

- **The derived perimeters were checked against geometry.** `perimeterM` is geodesic and
  agrees with pyproj's to the millimetre on all 197 tracts. `sharedBoundaryM` summed over
  the 610 borders is 657.8 km, the same as the geodesic length of the shared lines computed
  pair by pair with shapely and pyproj on the stored geometry. Against each district's
  tracts dissolved into one polygon:

  | plan | district | derived perimeter km | dissolved km | Polsby-Popper derived | dissolved |
  | --- | --- | --- | --- | --- | --- |
  | grown | D1 | 116.2 | 116.2 | 0.331 | 0.331 |
  | grown | D2 | 47.1 | 47.1 | 0.531 | 0.531 |
  | grown | D3 | 47.6 | 47.6 | 0.472 | 0.472 |
  | grown | D4 | 184.8 | 184.7 | 0.247 | 0.247 |
  | numbered | D1 | 44.5 | 44.5 | 0.435 | 0.435 |
  | numbered | D2 | 101.4 | 101.4 | 0.126 | 0.127 |
  | numbered | D3 | 219.2 | 219.2 | 0.093 | 0.093 |
  | numbered | D4 | 183.3 | 183.3 | 0.254 | 0.254 |

  The dissolve also confirms the pieces: one polygon for every district except numbered D2
  (two) and D4 (three). The areas agree to the last figure shown. (The first run of this
  recipe found `sharedBoundaryM` 0.15 % to 0.51 % short at this latitude, which made the
  derived perimeters up to 2.1 % long. That was a fault in the kernel's local metric frame
  and has been fixed; the numbers here are from the rebuilt store.)
- **`shortestPath` and predicates.** `shortestPath((a)-[:TOUCHES*]-(b)) WHERE all(n IN
  nodes(p) WHERE n.grown = 'D1')` did not return in 40 s on this store, and a property map
  inside it (`[:TOUCHES* {grown: 'D1'}]`) is refused: "properties are not supported in the
  shortestPath() function". Hence the `KEPT_*` relationship types. `shortestPath` between a
  node and itself is an error, so the queries exclude it (`u.key < t.key`, `u <> r`).
- **What the plans are not.** They balance total population and nothing else: no minority
  representation, no communities of interest, no city or precinct lines. Real districts
  split tracts along census blocks; these do not. The grown plan depends on its seeds; a
  different first seed gives a different plan.
- **Not built.** Painting a plan by hand in the app. It would need a tool that writes the
  district property on the tracts it is given and rewrites the `KEPT_*` relationships of
  the districts it touched; the queries above would then answer for the new plan as they
  are.
- Each step ran in under a second. The store is 201 nodes and 1,446 relationships (197
  tracts, two plan records and two run records; 610 `TOUCHES`, 442 `KEPT_GROWN`, 394
  `KEPT_NUMBERED`); its pack is 0.17 MB.
