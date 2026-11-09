# geo-import

Any supported file → labelled nodes in the geometry-as-properties convention
([docs/conventions.md](../../docs/conventions.md)).

```
relate run geo-import <FILE> [flags]
```

Flags (from `package/extension.json`):

| Flag | Kind | Default | Meaning |
| --- | --- | --- | --- |
| `FILE` | positional | — | The file to import (GeoJSON or CSV in this release) |
| `--label` | string | `Feature` | The node label |
| `--layer` | string | — | Layer selection for multi-layer sources (M2 formats) |
| `--key` | string | — | Property to use as the merge key (default: feature id, then content hash) |
| `--srid` | integer | — | Override the source CRS (EPSG code) |
| `--wkt-column`, `--lon-column`, `--lat-column` | string | sniffed | CSV geometry columns |
| `--simplify-m` | integer | `0` | Visvalingam tolerance in metres |
| `--max-vertices` | integer | `50000` | Per-feature vertex cap (escalates tolerance, then refuses by name) |
| `--h3` | repeatable | — | H3 resolutions to store as `h3r<res>` |
| `--bbox` | string | — | Clip: `minLon,minLat,maxLon,maxLat` |
| `--limit`, `--offset` | integer | — | Window (resume large imports) |
| `--point-index` | boolean | `true` | Create the `POINT INDEX` on `loc` |
| `--props` | repeatable | all | Property allow-list |
| `--layer-node` | boolean | `false` | Also write a `(:GeoLayer)` node |

Supported formats in this release: **GeoJSON** (`.geojson`, `.json`) and **CSV** (`.csv`,
WKT column or lon/lat columns). Shapefile, FlatGeobuf, GeoParquet, GeoPackage and GPX land
with the next milestone.

Examples:

```console
# GeoJSON with the default label and content-hash keys
$ relate run geo-import parcels.geojson -d ./store

# CSV of points, explicit label, keep only some properties, index H3 cells
$ relate run geo-import pois.csv --label Place --key poi_id --props name kind --h3 8 --h3 9 -d ./store

# Windowed import of a big file (the summary prints the continuation)
$ relate run geo-import buildings.geojson --limit 50000 -d ./store
$ relate run geo-import buildings.geojson --limit 50000 --offset 50000 -d ./store
```
