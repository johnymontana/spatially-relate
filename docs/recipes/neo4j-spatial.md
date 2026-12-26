# Move a small Neo4j Spatial layer into an offline graph

[Neo4j Spatial](https://neo4j-contrib.github.io/spatial/) has long
provided spatial layers, indexing and procedures for graph applications.
Here a dispatcher needs the morning hub of every asset inside a service
area. A browser can traverse a previously computed relationship while
offline. It needs the source links and shapes, without the original server
or its index internals.

## Run the two local checks

Start with the [synthetic export](../../examples/interop/neo4j/export.json)
and [reference answers](../../examples/interop/neo4j/reference.json).
All places and assignments are invented. No server data was copied.
The tests use a fresh store and rerun the same migration to catch
duplicated links. From the repository root with the three native
extensions installed in Relate 1.7 and the checkout browser package built,
run each host separately. Node 22 or newer supplies `File`.

```sh
RELATE_FORMAT_RUNTIME=native node --test --test-name-pattern="migrate Neo4j" browser/test/sources.test.js
node --test --test-name-pattern="migrate Neo4j" browser/test/sources.test.js
```

For a browser caller use [the converter](../../examples/interop/neo4j/migrate.mjs)
and an empty open `store`. Supply the parsed JSON as `data`. The example
uses `geo-import`, `geo-enrich` and parameterized Cypher.

```js
import { migrate } from "./migrate.mjs";
const answer = await migrate(data, {
  reload: (flags, name, text) => store.run("geo-import", flags, new File([text], name)),
  rows: async (query, params = {}) => (await store.query(query, params)).rows,
  run: (name, flags) => store.run(name, flags)
});
console.table(answer.traversal);
```

## Map the source

| Source contract | Local representation |
| --- | --- |
| Named database and layer | Set `namespace` once. A key joins the separately escaped namespace, layer and string ID with slashes. Retain the namespace across revisions. |
| `Asset` and `Hub` with point property `location` | Export 2D WGS 84 GeoJSON points in longitude, latitude order. Import creates `loc`, WKT `geom`, `srid` and bounds. |
| `Region` with prepared polygon | Export a GeoJSON Polygon with closed rings. Preserve the full shape. A centroid cannot answer containment. |
| `sourceId` and `name` | Preserve strings including `007`, `9007199254740993` and accents. Keep `sourceLayer` and `revision` on nodes. |
| `(Asset)-[SERVED_BY]->(Hub)` | Preserve direction, relationship ID, revision and shift. The namespace is part of the relationship key. |
| Layer indexes and spatial procedure calls | Leave implementation nodes behind. Recompute `INCLUDES` with `covers` and `NEAR` with point `dwithin` at 100 m. Keep these derived links separate from the authoritative assignments. |

For the **source** side only, this read illustrates the declared example
schema on Neo4j 2025.06+ with Cypher 25. It has not been executed on a live
server. Check property names, available procedures and the query plan in
your deployment. The first page uses a stable application-owned relationship
ID, `$after` initially the empty string.

```cypher
CYPHER 25
MATCH (a:Asset)-[s:SERVED_BY]->(h:Hub)
WHERE s.sourceId > $after
RETURN a.sourceId AS asset, h.sourceId AS hub, s.sourceId AS assignment,
       s.shift AS shift, point.distance(a.location, h.location) AS metres
ORDER BY assignment
LIMIT 25
```

Export isolated features too. Decode the installed layer's geometry
representation before building the feature array. Prepare a validated
single CRS externally, with explicit axis conversion. The converter
rejects unknown CRS, axis order, layers, duplicate source keys within a
layer, missing endpoints and malformed point or ring structure. It does
not repair invalid topology, import Z or M, or reproduce arbitrary labels,
plugin procedures or nested properties. Keep IDs as strings from the
start. Database-internal node IDs can change during migration.

## Verify the answer

The region and the school both have source ID `007` and retain different
keys. École is inside and about 39 m from Dépôt. Entrepôt lies outside,
about 1,563 m away. These reference distances use WGS 84 ellipsoidal
inverse distance, rounded to metres. The test checks the first distance
and excludes the second. Both assignments remain in the graph.

```cypher
MATCH (z:Region)-[:INCLUDES]->(a:Asset)-[s:SERVED_BY]->(b:Hub)
RETURN z.key AS region, a.name AS asset, s.shift AS shift,
       b.name AS hub, s.revision AS revision
ORDER BY region, asset
```

Expect one row, `civic-demo/Region/007 · École · AM · Dépôt · 2027-01`.
This traversal reads stored relationships without invoking geometry.
For new editions, stage in another store and compare keys and direction
before publishing. A retry of this fixed input is idempotent. It cannot
remove deleted source rows. Rebuild dependent facts after geometry edits
as described in [derived evidence](derived-evidence.md).
