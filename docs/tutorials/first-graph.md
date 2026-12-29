# Tutorial: build your first spatial graph

In this lesson you load three small files, compute two spatial relationships
and answer a question by following them. It takes about ten minutes and uses
only the files in this repository.

You will finish with a store that knows which zone each building is in and
which places are near each building.

## Before you start

You need the `relate` command and the extensions installed. Follow
[install all ten extensions](../../README.md#install-all-ten-extensions), then
run every command below from the repository root.

The output shown here was recorded with the 0.4.0 packages and Relate 1.7.0.
Run ids at the end of a line differ on your machine.

## 1. Look at a file before importing it

```console
$ relate run geo-inspect fixtures/downtown-buildings.geojson
GeoJSON, 4 features (exact), EPSG:4326, 2 columns, extent [-122.679,45.517,-122.676,45.52]
  ...
  geometry types (in all 4 features): 4 Polygon
```

The file holds four polygons in longitude and latitude. Nothing was written.

## 2. Import three layers

Each import turns the features of one file into nodes with one label.

```console
$ relate run geo-import fixtures/downtown-buildings.geojson --label Building -d ./town
merged 4 features into :Building (4 created) from fixtures/downtown-buildings.geojson; run: …
$ relate run geo-import fixtures/downtown-zoning.geojson --label Zone -d ./town
merged 2 features into :Zone (2 created) from fixtures/downtown-zoning.geojson; run: …
$ relate run geo-import fixtures/downtown-pois.csv --label Place --key name -d ./town
merged 4 features into :Place (4 created) from fixtures/downtown-pois.csv; run: …
```

`-d ./town` names the store. It is created on the first run. The CSV has no
ids, so `--key name` says which column identifies a place.

## 3. Query what you imported

```console
$ relate query -d ./town --markdown "MATCH (b:Building)
    RETURN b.key AS key, b.name AS name, b.geomType AS type, round(b.areaM2) AS areaM2 ORDER BY key"
```

| key | name | type | areaM2 |
| --- | --- | --- | --- |
| b1 | Pioneer Tower | Polygon | 8684 |
| b2 | Morrison Block | Polygon | 8684 |
| b3 | Alder House | Polygon | 8684 |
| b4 | Yamhill Lofts | Polygon | 2171 |

The import stored each shape and measured its area. The buildings are not
yet connected to anything.

## 4. Compute the relationships

Ask which buildings lie within which zone:

```console
$ relate run geo-enrich --from Building --to Zone --predicate within -d ./town
merged 4 :WITHIN relationships (4 created) from 4 :Building nodes (:Building → :Zone); run: …
```

Then link each place to the buildings within 150 metres, and keep the distance:

```console
$ relate run geo-enrich --from Place --to Building --predicate dwithin --distance-m 150 \
    --props distanceM -d ./town
merged 7 :NEAR relationships (7 created) from 4 :Place nodes (:Place → :Building, within 150 m); run: …
```

The geometry work is now done. Its results are stored as `WITHIN` and `NEAR`
relationships.

## 5. Answer a question by traversal

Which buildings are in each zone?

```console
$ relate query -d ./town --markdown "MATCH (z:Zone)<-[:WITHIN]-(b:Building)
    RETURN z.zone AS zone, z.desc AS description, collect(b.name) AS buildings ORDER BY zone"
```

| zone | description | buildings |
| --- | --- | --- |
| CX | Central Commercial | Alder House, Morrison Block, Pioneer Tower |
| RX | Central Residential | Yamhill Lofts |

Now combine both relationships. Which places are near a building, and what
zone is that building in?

```console
$ relate query -d ./town --markdown "MATCH (p:Place)-[n:NEAR]->(b:Building)-[:WITHIN]->(z:Zone)
    RETURN p.name AS place, b.name AS building, round(n.distanceM) AS metres, z.zone AS zone
    ORDER BY metres LIMIT 3"
```

| place | building | metres | zone |
| --- | --- | --- | --- |
| Pioneer Courthouse | Pioneer Tower | 33 | CX |
| Pioneer Square | Pioneer Tower | 44 | CX |
| Pioneer Square | Alder House | 67 | CX |

This query did no geometry. It followed two stored relationships.

## 6. Run an import again

```console
$ relate run geo-import fixtures/downtown-buildings.geojson --label Building -d ./town
merged 4 features into :Building (0 created) from fixtures/downtown-buildings.geojson; run: …
```

Four features merged and none created. Each feature has a stable key, so a
repeat updates in place and never duplicates.

Every run also left a record in the store:

```console
$ relate query -d ./town --markdown "MATCH (r:GeoImportRun)
    RETURN r.tool AS tool, r.status AS status, r.source AS source ORDER BY r.startedAt"
```

You should see six rows, all with status `complete`.

## 7. Export a layer

```console
$ relate run geo-export --label Building --out buildings.geojson -d ./town
exported 4 features from :Building to buildings.geojson (GeoJSON, 1192 bytes)
```

Open `buildings.geojson` in any map tool.

## What you did

You inspected a file, imported three layers, computed containment and
proximity once, and answered two questions with plain Cypher.

Next: [route across a street network](first-route.md), or read
[why relationships are stored](../why-relationships.md). When you have a task
of your own, start from the [recipes](../recipes/README.md).
