# Recipe: join a statistics table to boundaries

*Which zone houses the most residents? The footprints are in one file and
the counts are in a table keyed on the building id. Import the geometry,
attach the table by key, then relate and aggregate.*

This is the pattern for census data: tract boundaries from one download and
population or income tables from another, joined on `GEOID`.

The recipe runs offline on the [fixtures](../../fixtures/README.md) with the
0.4.0 packages and Relate 1.7.0. The output below was recorded from those
commands.

## 1. Import the geometry

```console
$ relate run geo-import fixtures/downtown-buildings.geojson --label Building -d ./town
merged 4 features into :Building (4 created) from fixtures/downtown-buildings.geojson; run: …
$ relate run geo-import fixtures/downtown-zoning.geojson --label Zone -d ./town
merged 2 features into :Zone (2 created) from fixtures/downtown-zoning.geojson; run: …
```

## 2. Attach the table

`downtown-building-stats.csv` has no geometry. Its `building_id` column
holds the key of the building each row describes.

```console
$ relate run geo-import fixtures/downtown-building-stats.csv --label Building \
    --attach --key building_id --types zip:string -d ./town
set 11 properties on 3 :Building nodes from fixtures/downtown-building-stats.csv (matched on building_id);
skipped 2 source records; warning: line 6: no value in the key column 'building_id';
warning: line 5: no :Building node has the key 'b9'; run: …
```

Three rows matched. One row names `b9`, which is not a building, and one has
no key. Both are skipped and named. Building `b4` has no row, so it gains no
properties. An empty cell sets nothing: `b2` has no `median_rent`.

| key | name | residents | median_rent | zip | built |
| --- | --- | --- | --- | --- | --- |
| `b1` | Pioneer Tower | 310 | 2450 | `97204` | 1998 |
| `b2` | Morrison Block | 0 | none | `97204` | 1924 |
| `b3` | Alder House | 96 | 1675.5 | `97205` | 1961 |
| `b4` | Yamhill Lofts | none | none | none | none |

`--types zip:string` keeps a column of digits as text. The key column is
always matched as text, so a `GEOID` such as `06001` keeps its leading zero.

## 3. Relate and aggregate

```console
$ relate run geo-enrich --from Building --to Zone --predicate within -d ./town
merged 4 :WITHIN relationships (4 created) from 4 :Building nodes (:Building → :Zone); run: …
```

```cypher
MATCH (b:Building)-[:WITHIN]->(z:Zone)
RETURN z.zone AS zone, count(b) AS buildings,
       sum(b.residents) AS residents, round(avg(b.median_rent)) AS meanRent
ORDER BY zone
```

| zone | buildings | residents | meanRent |
| --- | --- | --- | --- |
| CX | 3 | 406 | 2063 |
| RX | 1 | 0 | none |

The one building in RX is `b4`, which had no row in the table. Its sum is 0
and its average is absent. Check `count(b.residents)` before reading a zero
as a measurement.

## Limits

- **One row per feature.** A later row for the same key overwrites the
  earlier one, with a warning. Reshape a long table to one row per key first.
- **CSV only, and local.** Convert Parquet or an API response to CSV.
- **No aggregation.** The command copies values. Sums and averages are Cypher.
- **Keys must match exactly.** A prefix such as `1400000US06001…` in the
  table and `06001…` in the store matches nothing. The run then says so.
- **CLI only.** The browser import refuses `--attach`.

See [ADR 0074](../adr/ADR/0074.md) for the decision.
