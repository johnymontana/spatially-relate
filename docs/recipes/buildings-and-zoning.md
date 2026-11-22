# Recipe: buildings, zoning and proximity in downtown Portland

*The smallest end-to-end example: four buildings, two zones, four points of interest. The
same sequence is an e2e test (`tests/e2e/tests/import_enrich.rs`), checked in CI against a
real `relate` binary.*

Prerequisites: `relate` 1.2.0 or newer, this repository built, and the packages installed:

```console
$ cargo build --release -p geo-import -p geo-enrich -p geo-inspect
$ for p in geo-import geo-enrich geo-inspect; do
    mkdir -p dist/$p
    cp extensions/$p/package/extension.json target/release/$p dist/$p/
    relate extension install $p --from ./dist/$p
  done
```

## 1. Look at the file, then import the building footprints

```console
$ relate run geo-inspect fixtures/downtown-buildings.geojson
GeoJSON, 4 features (exact), EPSG:4326, 2 columns, extent [-122.679,45.517,-122.676,45.52]
  format: GeoJSON
  CRS: EPSG:4326 — no reprojection (declared by RFC 7946, or a legacy crs member)
  …

$ relate run geo-import fixtures/downtown-buildings.geojson --label Building -d ./pdx-store
merged 4 features into :Building (4 created) from fixtures/downtown-buildings.geojson; run: aa17a0fe26b3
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
merged 2 features into :Zoning (2 created) from fixtures/downtown-zoning.geojson; run: d891657d2ad8
```

Each zoning node now carries `h3r9` — the H3 cell of its representative point.

## 3. Import the POIs from CSV

```console
$ relate run geo-import fixtures/downtown-pois.csv --label Place --key name -d ./pdx-store
merged 4 features into :Place (4 created) from fixtures/downtown-pois.csv; run: 02a5b67b8b3d
```

The CSV had no WKT column; the reader found `lon`/`lat` and made points. A CSV has no
feature ids of its own, so `--key name` makes the name the stable key (without it the key
is a content hash).

## 4. Materialise the adjacency dual graph

```console
$ relate run geo-enrich --from Building --predicate touches --props sharedBoundaryM -d ./pdx-store
merged 3 :TOUCHES relationships (3 created) from 4 :Building nodes (:Building — :Building); run: 9169253cb075
```

Three of the four blocks touch a neighbour (`b4` stands apart). `touches` is symmetric, so
each pair is stored once (match it without an arrow), and the shared-boundary measure
distinguishes a full shared edge from a corner contact:

```console
$ relate query -d ./pdx-store --mode jsonl \
    'MATCH (a:Building)-[r:TOUCHES]-(b:Building) WHERE a.key < b.key
     RETURN a.key AS a, b.key AS b, round(r.sharedBoundaryM) AS m ORDER BY a, b'
{"a":"b1","b":"b2","m":111.0}
{"a":"b1","b":"b3","m":78.0}
{"a":"b2","b":"b3","m":0.0}
```

This is the GerryChain dual graph of the blocks — one `TOUCHES` hop is one adjacency.

## 5. Containment

```console
$ relate run geo-enrich --from Building --to Zoning --predicate within -d ./pdx-store
merged 4 :WITHIN relationships (4 created) from 4 :Building nodes (:Building → :Zoning); run: 564a7b0b5ae0
```

```console
$ relate query -d ./pdx-store --mode jsonl \
    'MATCH (b:Building)-[:WITHIN]->(z:Zoning) RETURN z.zone AS zone, count(*) AS n ORDER BY zone'
{"n":3,"zone":"CX"}
{"n":1,"zone":"RX"}
```

## 6. Proximity

```console
$ relate run geo-enrich --from Place --predicate knn --k 2 --props distanceM -d ./pdx-store
merged 8 :NEAR relationships (8 created) from 4 :Place nodes (:Place → :Place, 2 nearest); run: 99b948ce5fe1

$ relate run geo-enrich --from Place --predicate dwithin --distance-m 500 --props distanceM \
    --type WITHIN_500M -d ./pdx-store
merged 3 :WITHIN_500M relationships (3 created) from 4 :Place nodes (:Place — :Place, within 500 m); run: 78e049fbff16
```

Nearest-neighbour is not symmetric, so every place gets its own two `NEAR` relationships
with `rank` 1 and 2 (eight in all). The radius join is symmetric: three pairs, each stored
once, with geodesic `distanceM`. `--type` keeps the two results apart.

## 7. Ask a question that needs three hops

Which CX-zoned building has the most CX-zoned touching neighbours within 200 m of Pioneer
Square?

```cypher
MATCH (ps:Place {key: 'Pioneer Square'})
MATCH (b:Building)-[:WITHIN]->(:Zoning {zone: 'CX'})
MATCH (b)-[t:TOUCHES]-(other:Building)-[:WITHIN]->(:Zoning {zone: 'CX'})
WHERE point.distance(ps.loc, b.loc) < 200
RETURN b.key AS building, count(other) AS neighbours, round(min(t.sharedBoundaryM)) AS shared
ORDER BY neighbours DESC
```

| building | neighbours | shared |
| --- | --- | --- |
| b1 | 2 | 78 |
| b2 | 2 | 0 |
| b3 | 2 | 0 |

No spatial predicate runs at query time: `geo-import` and `geo-enrich` precomputed every
geometry question this query asks, which is the whole point of the toolchain.

## Re-running and resuming

Every command is idempotent (`MERGE` on `key`): run one again and it reports the same rows
merged and `0 created`. A run is one session of any size. To bound one on purpose, use
`--limit`; the summary then prints the complete command that continues, and a windowed
sequence equals one full run. Each run leaves a `(:GeoImportRun)` record, which
`relate run geo-describe -d ./pdx-store` lists. See
[the convention](../conventions.md#runs-windows-and-capacity).
