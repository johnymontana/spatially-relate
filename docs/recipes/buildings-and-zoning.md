# Recipe: buildings, zoning and proximity in downtown Portland

*The M1 exit recipe (plan §8). Every command below is also an e2e test
(`tests/e2e/tests/import_enrich.rs`), so the recorded outputs are checked in CI against a
real `relate` binary.*

Prerequisites: a `relate` binary (v0.16.1+), this repository built, and both packages
installed:

```console
$ cargo build --release -p geo-import -p geo-enrich
$ mkdir -p dist/geo-import dist/geo-enrich
$ cp extensions/geo-import/package/extension.json target/release/geo-import dist/geo-import/
$ cp extensions/geo-enrich/package/extension.json target/release/geo-enrich dist/geo-enrich/
$ relate extension install geo-import --from ./dist/geo-import
$ relate extension install geo-enrich --from ./dist/geo-enrich
```

## 1. Import the building footprints

```console
$ relate run geo-import fixtures/downtown-buildings.geojson --label Building -d ./pdx-store
imported 4 features into :Building from fixtures/downtown-buildings.geojson
  MATCH (n:`Building`) RETURN n.geomType AS type, count(*) AS c ORDER BY c DESC
  MATCH (n:`Building`) WHERE point.withinBBox(n.loc, point({longitude: -122.679, latitude: 45.517}), point({longitude: -122.676, latitude: 45.52})) RETURN n.key, n.geomType LIMIT 25
  MATCH (n:`Building`) WITH n, point.distance(n.loc, point({longitude: -122.67750000000001, latitude: 45.5185})) AS d ORDER BY d LIMIT 10 RETURN n.key, round(d) AS metres
```

The summary's starters are executable queries: a `geomType` histogram, a bbox query over the
file's extent, and a nearest-k ranking from the extent's centroid. The store also gained a
range index on `key` and a POINT INDEX on `loc` (the import creates both before writing).

## 2. Import the zoning polygons with H3 cells

```console
$ relate run geo-import fixtures/downtown-zoning.geojson --label Zoning --h3 9 -d ./pdx-store
imported 2 features into :Zoning from fixtures/downtown-zoning.geojson
```

Each zoning node now carries `h3r9` — the H3 cell of its representative point.

## 3. Import the POIs from CSV

```console
$ relate run geo-import fixtures/downtown-pois.csv --label Place -d ./pdx-store
imported 4 features into :Place from fixtures/downtown-pois.csv
```

The CSV had no WKT column; the reader sniffed `lon`/`lat` and made points.

## 4. Materialise the adjacency dual graph

```console
$ relate run geo-enrich --from Building --predicate touches --props sharedBoundaryM -d ./pdx-store
wrote 3 :TOUCHES relationships (:Building → :Building)
```

Three of the four blocks touch a neighbour (`b4` stands apart); the shared-boundary measure
distinguishes a full shared edge from a corner contact:

```console
$ relate query -d ./pdx-store --mode json \
    'MATCH (a:Building)-[r:TOUCHES]->(b:Building) RETURN a.key, b.key, round(r.sharedBoundaryM) AS m'
[{"a.key":"b1","b.key":"b2","m":111.0},{"a.key":"b1","b.key":"b3","m":78.0},{"a.key":"b2","b.key":"b3","m":0.0}]
```

This is the GerryChain dual graph of the blocks — one `TOUCHES` hop is one adjacency.

## 5. Containment

```console
$ relate run geo-enrich --from Building --to Zoning --predicate within -d ./pdx-store
wrote 4 :WITHIN relationships (:Building → :Zoning)
```

```console
$ relate query -d ./pdx-store --mode json \
    'MATCH (b:Building)-[:WITHIN]->(z:Zoning) RETURN z.zone AS zone, count(*) AS n'
[{"n":3,"zone":"CX"},{"n":1,"zone":"RX"}]
```

## 6. Proximity

```console
$ relate run geo-enrich --from Place --predicate knn --k 2 -d ./pdx-store
wrote 5 :NEAR relationships (:Place → :Place, 2 nearest)

$ relate run geo-enrich --from Place --predicate dwithin --distance-m 500 --props distanceM -d ./pdx-store
wrote 6 :NEAR relationships (:Place → :Place, within 500 m)
```

The kNN run wrote `rank` on every edge; the radius run wrote geodesic `distanceM`.

## 7. Ask a question that needs three hops

Which CX-zoned building has the most CX-zoned touching neighbours within 200 m of Pioneer
Square?

```cypher
MATCH (ps:Place {name: 'Pioneer Square'})
MATCH (b:Building)-[:WITHIN]->(:Zoning {zone: 'CX'})
MATCH (b)-[t:TOUCHES]-(other:Building)-[:WITHIN]->(:Zoning {zone: 'CX'})
WHERE point.distance(ps.loc, b.loc) < 200
RETURN b.key, count(other) AS neighbours, min(t.sharedBoundaryM) AS shared
ORDER BY neighbours DESC
```

No spatial predicate runs at query time: `geo-import` and `geo-enrich` precomputed every
geometry question this query asks, which is the whole point of the toolchain.

## Re-running and resuming

Every command is idempotent (`MERGE` on `key`). For sources bigger than one session's byte
budget, the summary prints the continuation command (`--offset N`); two windowed runs equal
one full run, and each run leaves a `(:GeoImportRun)` record. See
[the convention](../conventions.md#windows-and-the-byte-budget).
