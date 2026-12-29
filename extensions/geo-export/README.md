# geo-export

[Checked format outcomes, geometry losses and conversion examples](../../docs/source-matrix.md)

For a bounded Python GeoParquet export with directed links, or a portable
QGIS project and GeoPackage edit round trip, follow the
[offline GIS exchange](../../examples/interop/gis/README.md).

The nodes of a label, or the relationships of a type, back to a file with their properties:
GeoJSON, newline-delimited GeoJSON, CSV with a WKT column, or GeoParquet. Read-only: it writes nothing
to the store and records no run.

```
relate run geo-export (--label <Label> | --rel-type <TYPE>) --out <FILE> [flags] -d <store>
```

```console
$ relate run geo-export --label Buildings --out buildings.geojson -d ./pdx
exported 13043 features from :Buildings to buildings.geojson (GeoJSON, 12342103 bytes)
```

## Flags

| Flag | Kind | Default | Meaning |
| --- | --- | --- | --- |
| `--label` | string | — | Export the nodes of this label. Exactly one of `--label` and `--rel-type` is required |
| `--rel-type` | string | — | Export the relationships of this type that carry a `geom` (street `SEGMENT` arcs), as lines |
| `--out` | string | required | The file to write. An existing file is refused unless `--overwrite` |
| `--overwrite` | boolean | off | Replace `--out` if it exists |
| `--format` | string | from the `--out` extension | `geojson` (`.geojson`, `.json`), `geojsonl` (`.geojsonl`, `.ndjson`, `.jsonl`) `csv` (`.csv`) or `geoparquet` (`.parquet`). The flag wins over the extension |
| `--props` | repeatable | all | Export only these properties (and `key`): `--props name --props floors` |
| `--no-props` | boolean | off | Export the geometry and `key` only |
| `--where` | string | — | A Cypher predicate over `n` (nodes) or `r` (relationships; the endpoints are `a` and `b`): `--where "n.floors > 10"` |
| `--bbox` | string | — | `minLon,minLat,maxLon,maxLat` in WGS 84 (`minX,minY,maxX,maxY` in metres for a label in a local frame). Nodes are selected by `loc`, their representative point; relationships by their own `bbox` |
| `--limit` | integer | `0` (all) | Stop after this many features |
| `--rels-as-lines` | boolean | off | With `--rel-type`: a relationship without a `geom` is drawn as a straight line between its endpoints' `loc`s (for `NEAR`, `NEXT_STOP`, …) |
| `--json` | boolean | off | Print the run summary as one JSON object |

How flags are written: a boolean is a bare flag (`--overwrite`, never `--overwrite true`);
a value follows its flag after a space (`--format csv`, never `--format=csv`); a value that
starts with `-`, such as `--bbox -122.70,45.50,-122.64,45.54`, is fine after the space.

## What is exported

**Geometry.** A node's `geom` (WKT) when it has one, otherwise a Point from its `loc`, so a
label that carries only locations (`Junction`, `Connector`, `Stop`) exports as points. A
node with neither is left out and counted in a warning. A relationship exports its own
`geom`; without one it is left out and counted, unless `--rels-as-lines` is set.

**Properties.** Every property of the node or relationship, with its type: numbers as
numbers, booleans as booleans, lists as arrays. The convention's geometry columns are not
repeated as properties (`loc` and `geom` are the feature's geometry; `bbox`, `srid` and
`geomType` describe its stored form), while `key`, the measures (`areaM2`, `lengthM`,
`perimeterM`), `sourceSrid` and `h3r<res>` cells are kept. `--props` narrows this to the
named properties plus `key`, and may name `bbox`, `srid` or `geomType` to get them back. A
relationship feature also carries `from` and `to`, the keys of its endpoint nodes. A point
property other than `loc` is written as WKT; a date or datetime as its ISO 8601 text.

**The key.** `key` is the feature `id` in GeoJSON and the first column in CSV, and also a
property, so any reader finds it.

**Counts.** The headline counts the features that are in the file. `--json` adds
`details.features`, `details.bytes`, `details.format`, `details.out`, `details.rowsRead`,
`details.withoutGeometry` and `details.limitReached`.

The file is written as `<out>.partial` and renamed once complete, so an interrupted or
failed export never leaves half a document under the name you asked for. Memory is one page
of the read (at most 4,096 rows) whatever the size of the export.

## Local frames

A label in a local frame (`docs/conventions.md`, "Local frames") holds metres from the
frame's origin, not longitude and latitude. What the file holds depends on the format:

| Format | A framed label |
| --- | --- |
| CSV | Written as stored: the `geom` column is WKT in the frame's metres, and `frame` is a column. `geo-import <file> --frame <key> --wkt-column geom` reads it back unchanged |
| GeoParquet | Written as stored, like CSV. The file declares `"crs": null`, GeoParquet's undefined CRS, so a reader does not mistake metres for degrees. Re-import with `--frame <key>` |
| GeoJSON, GeoJSON Lines | Converted to WGS 84 when the frame is georeferenced (its `(:Frame)` has `origin` and `bearingDeg`, set with `geo-import --frame-origin --frame-bearing`). Refused otherwise: GeoJSON is longitude and latitude by RFC 7946, and metres from an unplaced origin are not |

The headline says which happened, and `--json` adds `details.frame` and
`details.coordinates` (`frame` or `wgs84`). A node whose `frame` differs from the rest of
its label is left out and named in the warnings.

## Formats

- **GeoJSON** (`geojson`): one RFC 7946 `FeatureCollection`, one feature per line of the
  file. Coordinates are WGS 84 lon/lat at the stored precision (7 decimals); polygon rings
  are already wound the way RFC 7946 asks.
- **Newline-delimited GeoJSON** (`geojsonl`): one `Feature` object per line and no enclosing
  collection. For large exports and for tools that stream: `ogr2ogr` (the `GeoJSONSeq`
  driver), `tippecanoe`, DuckDB's `read_json`. `geo-import` does not read this format.
- **CSV** (`csv`): `key`, `geom` (WKT), then one column per property in alphabetical order.
  The header is exact: before any row is written the store is asked for every property name
  the selected nodes carry (one extra read), so a property that only the last node has
  still gets its column. Lists are written as JSON text; an absent property is an empty
  cell.
- **GeoParquet** (`geoparquet`): `key`, a WKB `geometry` column, then one typed column
  per property, with GeoParquet 1.1 `geo` metadata (geometry types and bounding box) and
  zstd compression. For DuckDB, GeoPandas, QGIS and other columnar tools. Columns are
  named up front as for CSV. A column's type comes from the first 8,192 rows: boolean,
  integer, number, else text. Lists and nested values are JSON text. A later value that
  does not fit its column is written as null, counted and named in a warning. The CLI
  writes this format. The browser export returns text and refuses it.

## Examples

Look at a result on a map: export to GeoJSON and drag the file onto
[geojson.io](https://geojson.io), or add it to QGIS (Layer → Add Layer → Add Vector Layer).

```console
$ relate run geo-export --label Isochrone --out walkshed.geojson -d ./pdx
$ relate run geo-export --label Building --where "n.floors >= 10" \
    --bbox -122.70,45.50,-122.64,45.54 --props name --props floors \
    --out tall.geojson -d ./pdx
```

A street network as lines, with the drivable arcs only:

```console
$ relate run geo-export --rel-type SEGMENT --where "r.car = true" --out drive.geojsonl -d ./pdx
```

Materialised relationships as lines between their endpoints:

```console
$ relate run geo-export --rel-type NEAR --rels-as-lines --out near.geojson -d ./pdx
```

A table for a spreadsheet or for QGIS's delimited-text layer (geometry field `geom`, WKT):

```console
$ relate run geo-export --label Place --format csv --out places.csv -d ./pdx
```

## Round trip

Exporting a label and importing the file into a fresh store gives back the same keys, the
same `geom` strings and the same property values:

```console
$ relate run geo-export --label Building --out buildings.geojson -d ./pdx
$ relate run geo-import buildings.geojson --label Building --key key -d ./copy
```

What does not come back identical, and why:

- **Antimeridian.** GeoJSON and GeoJSON Lines cut narrow WGS 84 lines
  and polygons crossing ±180° into multipart features under the same key.
  Reimport preserves containment on both sides. Extra vertices and cut
  edges can change the representative point, geodesic measures and
  geometry type. Export CSV to preserve the original WKT.
- **Convention names in the file.** The exported `key`, the measures and any `h3r<res>`
  property are convention names, so `geo-import` stores them as `src_key`, `src_areaM2`, …
  beside the values it computes itself (which match for an unchanged geometry), and warns once per
  name. Export with `--props` naming only your own properties to keep the measures out; a
  `src_key` copy of the key remains either way.
- **JSON strings stay strings.** A nested source value that `geo-import` stored as a JSON
  string is exported, and re-imported, as that string.
- **CSV has no types.** On re-import a cell is a number when its text reads as one, so a
  string property holding `42` comes back as the number 42 (text such as `02134` is safe;
  `--types zip:string` forces a column). Booleans come back as the text `true`/`false`
  unless `--types flag:bool` is given, lists as their JSON text, and a property holding an
  empty string as no property at all. GeoJSON keeps all of these.
- **GeoParquet keeps scalar types.** Numbers, booleans and strings such as `02134` come
  back as they were with `geo-import <file> --key key`. Lists come back as JSON text.
- **Relationships do not round-trip.** A relationship export is a set of line features;
  importing it creates nodes with a `LineString` geometry, not relationships.
- **Hand-written geometry.** A `geom` written outside the importers with more than 7
  decimals is exported as it is and stored rounded on re-import.
