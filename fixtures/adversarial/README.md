# Adversarial fixtures

Tiny, hand-made inputs that each used to give a wrong answer (the finding numbers are from
`relate-spatial-adversarial-review.md`). All original data, no licence restrictions. The
text files are written by hand; the binary ones are regenerated with

```sh
cargo run -p relate-geo-io --example make_fixtures -- fixtures/adversarial
```

| File | What it is for |
| --- | --- |
| `square-clockwise.geojson` | One 0.001° square wound clockwise (against RFC 7946). Must be stored counter-clockwise with an area of about 8,683 m², not the area of the rest of the planet (F-01, F-05) |
| `square-with-hole.geojson` | A counter-clockwise 0.004° square with a clockwise 0.002° hole: the already-correct winding. Its stored rings must be unchanged and its area (about 104,200 m²) must subtract the hole |
| `nested-squares.geojson` | Two squares in one layer, one inside the other, as separate features (not a hole): `within`/`contains` hold one way only, and they do not `touch` |
| `key-property.geojson` | Properties named `key`, `geom` and `srid`, with a repeated `key` value. The properties are stored as `src_key`, `src_geom`, `src_srid`; the merge key stays the content hash, so a second import creates nothing (F-02) |
| `antimeridian.geojson` | The same 0.2° × 0.1° area across 180° twice: `taveuni-split` as two polygons either side of the antimeridian, as RFC 7946 §3.1.9 asks, and `taveuni-unsplit` drawn straight across (179.9 → -179.9). Both measure about 236 km². As imported today the unsplit one gets a bbox 359.8° wide and a `loc` at longitude 0, on the other side of the world: the case F-54 is about |
| `one-bad-feature.geojson` | Four features, the second with a geometry that cannot be decoded: the other three import, the run reports `skipped: 1`, and `--strict` fails instead (F-34) |
| `leading-zero-ids.csv` | ZIP-like ids with leading zeros (`02134`, `00501`, `007`). They must survive as text, both as the key (`--key zip`) and as a property (F-22) |
| `nad83.csv` | Portland points to be read with `--srid 4269` (NAD83 lon/lat, a geographic CRS in degrees). They must land within 1e-4° of the input, not at latitude 2608 (F-14) |
| `utm10n-esri-prj.{shp,shx,dbf,prj}` | Five Portland points in UTM zone 10N metres with the `.prj` ArcGIS writes: no `AUTHORITY`, and `WGS_1984` in the datum name. The `lon`/`lat` attributes hold where each point really is (computed outside this repository), so an import can be checked against them; `site_id` is a Numeric field without decimals and must read as an integer. Four of the five lie inside `--bbox -122.70,45.50,-122.66,45.54` (F-15, F-16) |
| `utm10n-unknown-prj.{shp,shx,dbf,prj}` | The same points with a `.prj` nothing can place on the earth (`LOCAL_CS`). The import must fail with a message naming `--srid`, and work with `--srid 32610` |
| `sites.gpkg` | The same five points as a GeoPackage with two layers: `sites` (WGS 84) and `sites_utm` (EPSG:32610), integer primary keys 10..50, a `BOOLEAN` column. For `--layer`, a per-layer CRS, and `--key`/`--props` on GeoPackage (F-20) |
| `sites.fgb` | The same five points as an indexed FlatGeobuf with the CRS in its header. For `--key`/`--props` and the indexed bbox read (F-20) |
| `paused-track.gpx` | Two waypoints, a route, and a track with two `<trkseg>`s 340 m apart. The track must import as a `MultiLineString` of about 221 m, not one line bridging the pause (review §8.9) |
| `places.parquet` | 200 synthetic Overture-like places (row `i` at lon `-123 + i × 0.001`, lat 45) in four row groups of 50, with a `float` covering `bbox` struct, a nested `names` struct (with a map inside), list, list-of-struct, dictionary, decimal, timestamp and binary columns. For `--key`/`--props` on GeoParquet, nested values, and row-group pruning (F-11, F-20, F-35) |

The WKB blobs (truncated, and with counts far larger than the input) live as hex in
`crates/relate-geo-io/tests/wkb_fuzz.rs` and `crates/relate-geo-io/src/wkb.rs` (F-40):

| Hex | Why it is hostile |
| --- | --- |
| `01 02000000 FFFFFFFF` | A 9-byte LineString claiming 4,294,967,295 points |
| `01 03000000 FFFFFFFF` | A Polygon claiming four billion rings |
| `01 07000000 FFFFFFFF` | A GeometryCollection claiming four billion members |
| `01 03000000 01000000 FFFFFFFF 0000000000000000` | A ring whose point count outruns the input |
| `01 01000000 000000000000F03F 00000000000000` | A Point missing its last byte |
| 200,000 × `01 07000000 01000000` | Collections nested far past the depth cap of 32 |
