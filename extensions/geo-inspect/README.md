# geo-inspect

[Checked format outcomes, geometry losses and conversion examples](../../docs/source-matrix.md)

What is in a file, before importing it: format and layers, the CRS and whether the
coordinates agree with it, how many features and where, the columns with their types and
null rates, which column can key the features, how large the rows are, and the `geo-import`
command to run. It reads the file through the same reader `geo-import` uses, with the same
reader flags, so the inspection matches the import.

Read-only: it never reads or writes the store and records no run. `-d` is accepted like on
any `relate run` command and is not used.

```
relate run geo-inspect <FILE> [flags]
```

`FILE` is what `geo-import` takes: a file, a directory or a quoted glob of same-format
files, or a remote path where the reader supports it.

```console
$ relate run geo-inspect buildings.parquet
GeoParquet, 13,043 features (exact), EPSG:4326, 24 columns, extent [-122.7,45.5,-122.63961,45.54052]
  format: GeoParquet
  CRS: EPSG:4326 — no reprojection (declared by the file's geo metadata)
  CRS check: the first 10,000 features land inside lon ±180 / lat ±90 once read as EPSG:4326
  features: 13,043 (exact: declared by the file; 10,000 scanned)
  extent (WGS 84): [-122.7,45.5,-122.63961,45.54052] — declared by the file
  geometry types (in the first 10,000 features): 9,992 Polygon, 8 MultiPolygon
  columns: 24 (null rates and examples from the first 10,000 features)
  column id: string, 0% null, e.g. fea13cfb-47bd-4f6e-8b47-df203b8f7d05; unique
  column names: nested, 86% null, e.g. {"primary":"Food & Cigs Express"}; nested: geo-import stores it as a JSON string, or lifts its fields to <column>_<field> properties with --flatten
  column height: float, 17% null, e.g. 2.8
  …
  key: the format's own feature id — on every feature and unique in the first 10,000 features; geo-import uses it without --key; other unique columns in the first 10,000 features: id
  size: 7.8 vertices per feature on average, at most 103; about 951 bytes per row as geo-import sends it (measured on 10,000 rows); about 11.8 MiB on the wire for the 13,043 features; how much the store grows is not estimated
  import with: relate run geo-import buildings.parquet --label Buildings -d <store>
```

## Flags

| Flag | Kind | Default | Meaning |
| --- | --- | --- | --- |
| `FILE` | positional | required | The file, directory, glob or remote path to inspect |
| `--sample` | integer | `10000` | How many features to scan for geometry types, null rates, examples, uniqueness and row sizes |
| `--full` | boolean | off | Scan every feature: the count and the extent are then exact for any format. Row sizes are still measured on the first `--sample` features |
| `--layer` | string | the first layer | The layer of a GeoPackage to inspect |
| `--srid` | integer | — | Read the coordinates as this EPSG code instead of what the file declares, as `geo-import --srid` would |
| `--frame` | string | — | Read the coordinates as metres in the local frame of this key, as `geo-import --frame` would: no reprojection, no range check, the extent in metres. Not with `--srid` |
| `--bbox` | string | — | `minLon,minLat,maxLon,maxLat` in WGS 84: inspect only the features inside it. Tested after reprojection, as in `geo-import` |
| `--wkt-column`, `--lon-column`, `--lat-column` | string | sniffed | CSV: the geometry column(s), as in `geo-import` |
| `--types` | string | — | Column type overrides (`zip:string,pop:int`), as in `geo-import` |
| `--key` | string | — | Check the intended key property for missing or empty values |
| `--validate` | boolean | off | Check 2D topology before simplification. Invalid features go to the [rejection report](../../docs/rejections.md) |
| `--report-limit` | integer | 20 | Retain 1–100 structured rejection entries |
| `--report-offset` | integer | 0 | Skip this many rejection entries in the report, independent of the input cursor |
| `--json` | boolean | off | Print one JSON object and nothing else; the facts are under `details` |

How flags are written: a boolean is a bare flag (`--full`, never `--full true`); a value
follows its flag after a space (`--sample 500`, never `--sample=500`); a value that starts
with `-`, such as `--bbox -122.70,45.50,-122.64,45.54`, is fine after the space.

## What it reports

Each fact says where it comes from: what the file **declares** (read from headers and
metadata, no scan) or what the **scan** of its first features showed.

- **Format, files, layers.** For a directory or glob, how many files and the first few
  names. For a GeoPackage, every layer and which one was inspected.
- **CRS.** What the file declares and what happens to the coordinates:
  `EPSG:4326 — no reprojection`, `EPSG:26910 — reprojected to WGS 84`, or
  `undeclared — assumed WGS 84; pass --srid if it is not`. A declaration the reader cannot
  understand (a `.prj` that names no known system) is an error naming `--srid`, exactly as
  in `geo-import`.
- **CRS check.** The scanned features, after reprojection, must lie inside lon ±180 /
  lat ±90. When they do not — projected metres in a CSV with no CRS, the wrong `--srid` —
  the report says so in a `CRS check FAILED` line and a warning, and gives no extent.
  The check cannot catch a wrong CRS whose coordinates still happen to fall in range.
  When a file that is WGS 84 by declaration or by default fails it, the advice names both
  ways out: `--srid`, or `--frame <key>` for metres from a local origin (a floor plan, a
  robot's map). With `--frame` there is no range to check: the report says so, gives the
  extent in the frame's metres with its width and height, and repeats `--frame` in the
  import command.
- **Feature count**, with how sure it is: `exact` when every feature was read or the file
  declares its count (shapefile, GeoParquet, FlatGeobuf, GeoPackage); `at least N` when the
  scan stopped at `--sample` and the format does not say (GeoJSON, CSV, GPX). `--full`
  always makes it exact. A declared count includes rows that have no geometry or cannot be
  decoded; `geo-import` skips those, and the scan reports any it met.
- **Extent** in WGS 84: of every feature after a complete scan, else the file's declared
  extent reprojected, else of the scanned features only (and the line says which).
- **Geometry types** with counts, from the scan.
- **Columns**: name; type (the declared one, else inferred from the scanned values:
  `string`, `int`, `float`, `bool`, `list`, `nested`, `mixed`, or `unknown` when every
  scanned value was null); the share of scanned features where it is null or absent; an
  example value; `unique` when it is unique and never missing in the scan. Also:
  - a **nested** column (an object, a list of objects, a mixed list) is one `geo-import`
    stores as a JSON string; an object can instead be lifted to `<column>_<field>`
    properties with `--flatten`. A flat list of strings or numbers is a `list` and is
    stored as a list.
  - a column with a **convention name** (`key`, `geom`, `bbox`, …) will be stored as
    `src_<name>`.
  - a CSV column holding both text and numbers (ZIP codes: `02134` is text, `97204` a
    number) is shown as `string`, and `--types <column>:string` is added to the suggested
    command so every value stays text.
- **Key.** Whether the format has feature ids of its own, which columns are unique and
  never missing, and one recommendation: the format's own id when every feature has a
  distinct one; else a unique column named like an id (`id` first, then `*_id`, `gid`,
  `fid`, `key`, `objectid`, `uuid`, `*_code`, …); else a unique text column whose values
  read like identifiers; else none, and `geo-import` keys each feature by a hash of its
  geometry and properties. Uniqueness is established on the scanned features only; use
  `--full` to check the whole file.
- **Size.** Average and largest vertex count (a warning when any feature exceeds
  `geo-import`'s default `--max-vertices` of 50,000); bytes per row as `geo-import` would
  send it, measured by encoding the scanned features the way it does; and that figure times
  the feature count as the total sent over the wire. How much the store grows is not
  estimated: it depends on the store's encoding and indexes, which this package does not
  see.
- **The command.** `relate run geo-import <FILE> --label <Label> … -d <store>` with a label
  guessed from the file name (`downtown-buildings.geojson` → `DowntownBuildings`; from the
  layer name when the file has several), the recommended `--key`, and every reader flag
  that was given here (`--srid`, `--layer`, `--bbox`, the CSV columns, `--types`). Replace
  `<store>` and run it; the imported count equals the reported one (pinned by the e2e
  suite), less any records the report listed as unreadable.

## JSON

`--json` prints the run summary as a single JSON object. The inspection is under `details`:

| Field | Content |
| --- | --- |
| `format`, `files` | The format name; `{count, first}` for the files behind the path |
| `layers` | `{all, selected}` |
| `crs` | `{declared, used, epsg, source, handling, reprojected, plausible, note}`; `source` is `file`, `flag` or `assumed`, `plausible` is the CRS check |
| `features` | `{count, exact, basis, declared, scanned, scanComplete, badRecords, withoutGeometry, outsideBbox, unencodable}`; `basis` is `scan`, `metadata` or `sample` |
| `extent`, `extentBasis` | `[west, south, east, north]` in WGS 84, or `null` when the CRS check failed |
| `geometryTypes` | `[{geomType, features}]` |
| `columns` | `[{name, type, declaredType, present, nullRate, example, nested, flattenable, reserved, storedAs, unique, typesHint}]` |
| `key` | `{nativeId, nativeIdUnique, candidates, use, recommended, reason, uniquenessCheckedOn}`; `use` is `native`, `column` or `hash` |
| `size` | `{avgVertices, maxVertices, overVertexCap, vertexCap, bytesPerRow, rowsMeasured, estimatedWireBytes, estimatedWireBytesIsFloor, storeGrowth}`; `storeGrowth` is always `null` |
| `suggestedCommand`, `suggestedLabel` | The import command and the guessed label |
| `reader` | What the reader read: `files`, `rowsScanned`, `rowsWithoutGeometry`, `rowsClipped`, and for GeoParquet `rowGroups` / `rowGroupsRead` |

The summary's `warnings` carry what must not be missed: a failed CRS check, convention
names, unreadable records, repeated native ids, features above the vertex cap.

## Examples

```console
$ relate run geo-inspect parcels.shp
$ relate run geo-inspect sites.gpkg --layer sites_utm
$ relate run geo-inspect stations.csv --lon-column x --lat-column y --srid 2913
$ relate run geo-inspect ./transportation --bbox -122.70,45.50,-122.64,45.54
$ relate run geo-inspect roads.geojson --full --json
```

## Cost

The default reads the file's metadata and at most 10,000 features, however large the file
is: 0.2 s on a 13,043-building GeoParquet extract on a laptop. GPX is the exception (its
document is parsed whole). `--full` reads every feature once.
