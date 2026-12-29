# geo-import

[Checked format outcomes, geometry losses and conversion examples](../../docs/source-matrix.md)

Use [`--plan --json`](../../docs/native-imports.md) for a read-only preflight.
Apply `--max-transfer-bytes`, `--max-decoded-bytes` and `--max-features`
on the actual import. See [progress and cancellation](../../docs/native-imports.md#observe-and-cancel-a-native-operation).

Any supported file → labelled nodes in the geometry-as-properties convention
([docs/conventions.md](../../docs/conventions.md)).

```
relate run geo-import <FILE> [flags] -d <store>
```

`FILE` is a file, a directory (walked recursively; every supported file of one format,
in sorted path order — `_SUCCESS`-style and dot files are skipped), a quoted glob
(`'parts/part-*.parquet'`, `*` and `?`), or a remote URL. A directory or glob is read as one
source: one window, one summary.

## Remote GeoParquet

`FILE` may be a URL. Nothing is downloaded beforehand and nothing is written to disk:

| URL | Read as |
| --- | --- |
| `https://host/path/file.parquet` (or `http://`) | one object |
| `s3://bucket/key.parquet` | one object of a public bucket |
| `s3://bucket/prefix/` | every `.parquet` object under the prefix, in key order, as one source — the remote form of a directory. A key that does not end in `.parquet` is taken as a prefix |

- **GeoParquet only.** Other formats are refused with a message; download the file and
  import it locally.
- **`--bbox` is required**, and is what makes this cheap. The reader fetches each object's
  footer, then the covering-bbox columns of the row groups whose statistics touch the box,
  then the data columns of the row groups that really hold a row in it — as HTTP range
  requests, a few merged requests per row group. For public Overture release
  prefixes, [the STAC index](../../docs/native-imports.md#overture-release-index)
  prunes known disjoint files before schema discovery. Other prefixes and
  fallback listings require every footer. Without `--bbox` the run is
  refused before any request; `--allow-full-remote` reads everything instead (an Overture
  theme is 12 to 278 GB). A file with no covering `bbox` column cannot be pruned and needs
  the flag too. The rule has no size exception: it applies to a small object as well.
- **Public data only.** `s3://` requests are anonymous and unsigned; no AWS credentials are
  read, so a private bucket answers `access denied`. For private data use a presigned
  `https://` URL. The bucket's region is taken from S3 itself (its `x-amz-bucket-region`
  reply header); `AWS_REGION` / `AWS_DEFAULT_REGION` is the fallback when S3 does not say.
  `az://`, `gs://` and other schemes are refused.
- **Failures.** A connection error, a `5xx` or a `429` is retried (three attempts, with
  backoff). A `403` or `404` fails at once and names the URL. A server that ignores `Range`
  requests is refused rather than downloaded whole.
- **The summary's `reader` detail** carries the cost: `requests`, `bytesFetched`,
  `footerRequests` / `footerBytes`, `files` (footers read) against `filesRead`, and
  `rowGroups` / `rowGroupsRead` / `rowGroupsMatched`.
- `--offset`/`--limit` windows work as for a file. Each window is a new run and reads the
  footers again, so prefer one run with `--bbox` over many small windows.

Before index pruning, downtown Portland from Overture release `2026-11-18.0`, measured on a 75 ms link to
`us-west-2` (reader only; add the store write):

| Type | Part files | Theme size | Features | Requests | Fetched | Time |
| --- | --- | --- | --- | --- | --- | --- |
| places / place | 16 | 12.0 GB | 19,690 | 28 | 58 MB | 4.4 s |
| transportation / connector | 32 | 25.0 GB | 21,565 | 38 | 24 MB | 2.7 s |
| transportation / segment | 128 | 72.8 GB | 13,268 | 137 | 295 MB | 7.6 s |
| buildings / building | 512 | 277.6 GB | 13,150 | 665 | 453 MB | 16 s |

For the same places box the indexed [live reader test](../../crates/relate-geo-io/tests/remote.rs)
selected one file, skipped 15 footers and fetched 12.5 MB in 11 requests.
The exact result stayed at 19,690 places. Use `details.reader.indexes`
to distinguish an indexed selection from a fallback listing.

## Formats

| Format | Extensions | Native feature id | CRS comes from | Layers |
| --- | --- | --- | --- | --- |
| GeoJSON | `.geojson`, `.json` | the feature `id` | RFC 7946: WGS 84. A legacy `crs` member that precedes `features` is honoured | no |
| GBFS | `.json` | `station_id`, `bike_id` or `vehicle_id` | always WGS 84 | no |
| CSV | `.csv` | none | undeclared (WGS 84 is assumed; pass `--srid`) | no |
| Shapefile | `.shp` (+ `.dbf`, `.shx`, `.prj`) | none | the `.prj` sidecar; undeclared without one | no |
| FlatGeobuf | `.fgb` | none | the header CRS; undeclared without one | no |
| GeoParquet | `.parquet`, `.geoparquet` | an `id` (else `fid`) column | the `geo` metadata (no `crs` key means OGC:CRS84) | no |
| GeoPackage | `.gpkg` | the integer primary key | `gpkg_spatial_ref_sys` | yes (`--layer`) |
| GPX | `.gpx` | none | always WGS 84 | no |

**GBFS.** A bike or scooter share feed is recognised by its content: a `.json` file with no
top-level `type` and a `data.stations`, `data.bikes` or `data.vehicles` list. Each entry
with `lat` and `lon` becomes a point keyed on its id, and its other members become
properties. `geo-import station_information.json --label Station` imports the stations.
An entry with no position is not a feature. Download the feed first: live polling and
`station_status` counts are not read. `geo-inspect` reports the file as GeoJSON.

Every format streams: memory is one record (one record batch for GeoParquet, one page of
1,000 rows for GeoPackage), not the file. GPX and GBFS are the exceptions: their documents are parsed
whole.

Format notes:

- **CSV**: one WKT column (`wkt`, `geom`, `geometry`, `the_geom`) or a lon/lat pair (`lon`,
  `lng`, `longitude`, `x` + `lat`, `latitude`, `y`), sniffed from the header or named with
  `--wkt-column` / `--lon-column` / `--lat-column`. The geometry columns are not stored as
  properties. A cell is a number only if its text round-trips exactly: `7` and `-3.5` are
  numbers; `02134`, `1e3`, `+5` and `1.50` stay text. `--types` forces a column.
- **Shapefile**: each hole is assigned to the exterior ring that contains it. A `Numeric`
  field declared without decimals is an integer. A shapefile without a `.dbf` imports with
  no properties.
- **GeoParquet**: with `--bbox`, row groups whose covering-bbox statistics miss the box are
  not read, and only the columns `--key`/`--props` need are decoded; the summary reports
  `rowGroupsRead` of `rowGroups`. The covering `bbox` struct is geometry metadata, not a
  property. The same holds over HTTP (see *Remote GeoParquet*): what is not read is not
  fetched.
- **GPX**: a track is one feature — a `MultiLineString` when it has several segments, so a
  pause in recording stays a gap. Routes are lines, waypoints are points; `kind` says which.

[Try the coordinate fixtures](../../examples/site/predicates.qmd#coordinates-and-precision)
for longitude and latitude, a projected CSV, a named local frame and
rejected inputs. The examples compare rounded locations at a 100 m cutoff.

## What happens to each feature

The same policy for every format, in this order:

1. **Reproject** to WGS 84 from the source CRS: `--srid` if given, else what the file
   declares, else WGS 84 is assumed. A declared CRS that cannot be understood is an error
   that names `--srid`; it is never read as lon/lat. The summary's `sourceCrs` and
   `crsSource` (`flag`, `file` or `assumed`) say which applied.
2. **Clip** to `--bbox minLon,minLat,maxLon,maxLat`. The box is always WGS 84 lon/lat and is
   tested against the reprojected geometry's bounding box, so it works on a projected file.
3. **Window**: `--offset` and `--limit` count the features that passed the clip.
4. **Key**: the property named by `--key`; else the format's own feature id (table above);
   else a SHA-256 of the geometry and all the properties. The key is taken before `--props`
   filters, so the key column need not be among the props. Two features with identical
   content hashes in one run are both kept, the later ones under `<hash>#2`, `<hash>#3`,
   with a warning.
5. **Properties**: all of them, or only those named by `--props`. A nested value (an object,
   a list of objects, a mixed list) is stored as a JSON string, and the summary lists those
   properties under `jsonProps`; a flat list of strings, numbers or booleans stays a list.
   `--flatten` instead lifts one level of an object to `parent_child` properties
   (`names.primary` → `names_primary`), and `--props` may then name either the parent or a
   lifted property. A property with a convention name (`key`, `geom`, `bbox`, …) is stored
   as `src_<name>`, with a warning.
6. **Simplify and cap** (`--simplify-m`, `--max-vertices`), then write the convention's
   property set.

A feature that cannot be read, reprojected, keyed or encoded is skipped, counted in
`skipped` and named in the warnings; the rest import. `--strict` fails the run at the first
such feature instead. A failure of the file itself (truncated, unreadable) always fails the
run; what was written before it stays written and a re-run is safe.

## Flags

Booleans are bare flags (`--strict`, never `--strict true`). Values follow their flag after
a space: `--flag value`, never `--flag=value`. A value that starts with `-` is fine after
the space (`--bbox -122.70,45.50,-122.64,45.54`). Repeatable flags are given once per value
(`--props name --props kind`).

| Flag | Kind | Default | Meaning |
| --- | --- | --- | --- |
| `FILE` | positional | — | A file, a directory, a quoted glob, or an `https://` / `s3://` URL (see above) |
| `--label` | string | `Feature` | The node label |
| `--layer` | string | first layer | The GeoPackage layer. An error for a format without layers |
| `--key` | string | — | The property to use as the merge key (else the native id, else a content hash). An error if the source declares its columns and has none by that name |
| `--attach` | flag | off | FILE is a CSV table with no geometry. Set each row's values on the stored `--label` node whose key is the row's `--key` cell. See [Attach a table](#attach-a-table) |
| `--srid` | integer | — | The source CRS as an EPSG code; overrides what the file declares |
| `--frame` | string | — | Import into the local frame of this key (see below). Not with `--srid` or `--h3` |
| `--floor` | string | — | With `--frame`: the storey (a whole number) of every feature of the file |
| `--frame-origin`, `--frame-bearing` | string | — | With `--frame`: where the frame's origin is on the globe (`lon,lat`) and the direction of its +y axis in degrees clockwise from north |
| `--wkt-column`, `--lon-column`, `--lat-column` | string | sniffed | CSV geometry columns |
| `--types` | string | — | Column types as one comma list: `zip:string,pop:int,ratio:float,open:bool`. CSV cells are read as that type from their text; other formats convert the typed value. A value that cannot be the type skips the feature |
| `--simplify-m` | integer | `0` | Simplification tolerance in metres |
| `--max-vertices` | integer | `50000` | Per-feature vertex cap (escalates the tolerance, then skips the feature by name) |
| `--h3` | repeatable | — | H3 resolutions to store as `h3r<res>` |
| `--bbox` | string | — | Clip, `minLon,minLat,maxLon,maxLat` in WGS 84 |
| `--limit`, `--offset` | integer | `0` | Window, counted over features that pass the clip. A run that fills its `--limit` reports `status: window` and prints the command that continues |
| `--no-point-index` | boolean | off | Do not create the `POINT INDEX` on `loc` (it is created by default) |
| `--props` | repeatable | all | Keep only these properties |
| `--flatten` | boolean | off | Lift one level of nested objects to `parent_child` properties |
| `--strict` | boolean | off | Fail at the first feature that cannot be imported instead of skipping it |
| `--allow-full-remote` | boolean | off | Read a remote `FILE` without `--bbox` (or one with no covering `bbox` column): all of it is downloaded. No effect on a local file |
| `--validate` | boolean | off | Check 2D topology before simplification. Invalid features go to the [rejection report](../../docs/rejections.md) |
| `--report-limit` | integer | 20 | Retain 1–100 structured rejection entries |
| `--report-offset` | integer | 0 | Skip this many rejection entries in the report, independent of the input cursor |
| `--json` | boolean | off | Print the run summary as one JSON object |

## Attach a table

Statistics often arrive apart from the boundaries they describe. `--attach`
joins them inside the store:

```console
$ relate run geo-import tract-population.csv --label Tract --attach --key GEOID -d ./city
set 9 properties on 3 :Tract nodes from tract-population.csv (matched on GEOID); …
```

- Each row sets its non-empty cells on the `:Tract` whose `key` equals the
  row's `GEOID`. Nothing is created. Geometry and measures are untouched.
- The key column is matched as text, so `06001` keeps its zero. Other columns
  are typed like CSV properties. `--types` forces one and `--props` keeps
  only the named columns.
- A row with no key, or whose key names no node, is skipped, counted and
  named. `--strict` stops the run instead.
- A later row for the same key overwrites the earlier one, with a warning.
- `--limit` and `--offset` count rows of the table.
- A column named like a convention property is stored as `src_<name>`.
- Flags about geometry or space (`--srid`, `--bbox`, `--frame`, `--h3` and
  the rest) are refused. The table is a local `.csv` file.

`--json` adds `details.attached`, `details.unmatched`, `details.unreadable`,
`details.propertiesSet` and `details.columns`. The
[attributes recipe](../../docs/recipes/attributes.md) is a recorded run.
See [ADR 0074](../../docs/adr/ADR/0074.md).

## Local frames

Indoor and robotics data is in metres from an origin of its own, not in longitude and
latitude. `--frame <key>` imports such a file as it is (`docs/conventions.md`, "Local
frames"): nothing is reprojected, `loc` is a Cartesian point, `geom` and `bbox` are in the
frame's metres at millimetre precision, the measures are planar, and every feature carries
`frame: <key>`. A `(:Frame {key, unit: 'm'})` node records the frame.

```console
$ relate run geo-import rooms.geojson --label Room --frame warehouse --floor 0 -d ./store
$ relate run geo-import shelves.csv --label Shelf --key key --frame warehouse --floor 0 -d ./store
```

A label is in one space throughout: an import that would put WGS 84 features and framed
ones under one label, or two frames, is refused. `--bbox` and `--simplify-m` are read in
the frame's metres (a tolerance of 1 is one metre of floor, under the same guards). A
file that declares a CRS is still stored as it is, with a warning that says so.
`--frame-origin` and `--frame-bearing` record where the frame sits on the globe. They
change nothing about what is stored for the features; `geo-export` needs them to write the
frame as GeoJSON, and `geo-route` uses them to catch a longitude and latitude given where
the frame's metres were meant.

## The summary

Besides the fields every package reports (`status`, `rowsSent`, `nodesCreated`, `skipped`,
`warnings`, `nextOffset`, `continuation`, …), `details` carries:

| Detail | Meaning |
| --- | --- |
| `format`, `layer` | Which reader ran, and the layer it read |
| `sourceCrs`, `crsSource` | The CRS the source was read in, and where it came from: `flag`, `file` or `assumed` |
| `sourceFeatures`, `sourceExtent` | What the file's own header says, when it says it (the extent is in the source CRS) |
| `extent` | `[minLon, minLat, maxLon, maxLat]` of what this run imported |
| `outsideBbox` | Features read and found outside `--bbox` |
| `reader` | `files`, `rowsScanned`, `rowsWithoutGeometry`, `rowsClipped` (dropped by the reader's cheap bbox pre-filter) and, for GeoParquet, `rowGroups` / `rowGroupsRead`. A remote read adds `requests`, `bytesFetched`, `footerRequests`, `footerBytes`, `filesRead` (files with rows in the box; `files` is footers read) and `rowGroupsMatched` (row groups whose data columns were fetched) |
| `jsonProps` | Properties stored as JSON strings |
| `duplicateFeatures` | Exact duplicates kept under `#n` keys |

## Examples

```console
# GeoJSON with the default label; keys are feature ids, else content hashes
$ relate run geo-import parcels.geojson -d ./store

# CSV of points: key on a column, keep two properties, index H3 cells
$ relate run geo-import pois.csv --label Place --key poi_id --props name --props kind --h3 8 --h3 9 -d ./store

# ZIP codes are text, not numbers
$ relate run geo-import zips.csv --label Zip --key zip --types zip:string -d ./store

# A State Plane shapefile, clipped to a lon/lat box (the .prj supplies the CRS)
$ relate run geo-import taxlots.shp --label Taxlot --key TLID --bbox -122.70,45.50,-122.64,45.54 -d ./store

# A shapefile whose .prj nothing recognises: say what it is
$ relate run geo-import survey.shp --srid 2269 -d ./store

# An Overture extract: names as real properties, only the row groups that touch the box
$ relate run geo-import places.parquet --label Place --flatten --props names_primary --props basic_category --props confidence --bbox -122.70,45.50,-122.64,45.54 -d ./store

# A directory of part files as one source
$ relate run geo-import ./theme=places/type=place --label Place -d ./store

# The same theme straight from the public Overture bucket: only the box is fetched
$ relate run geo-import s3://overturemaps-us-west-2/release/2026-11-18.0/theme=places/type=place/ --label Place --bbox -122.70,45.50,-122.64,45.54 -d ./store

# One remote object over https
$ relate run geo-import https://example.org/data/parcels.parquet --label Parcel --bbox -122.70,45.50,-122.64,45.54 -d ./store

# Windowed import of a big file: each summary prints the command that continues
$ relate run geo-import buildings.geojson --limit 50000 -d ./store
$ relate run geo-import buildings.geojson --limit 50000 --offset 50000 -d ./store
```
