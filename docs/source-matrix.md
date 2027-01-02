# Which sources can I load?

This guide covers the current 0.4 checkout with Relate 1.7. The examples
use [original, synthetic fixtures](../fixtures/README.md). The tests
exercise the CLI and browser package in Node using their real engines.
The [browser runtime guide](browser-imports.md) explains transfer budgets,
cancellation and cache behavior. Server support still depends on CORS.
Recheck the packaged version before relying on unreleased features.

## Pick a source

| Source | Identity and coordinates | CLI access | Browser access | Updates and usage rights |
| --- | --- | --- | --- | --- |
| GeoJSON | Feature id or explicit property. Prefer RFC 7946 longitude, latitude | Local streaming | Local file or full HTTP(S) object | Reconcile snapshots by ID. Check publisher terms |
| CSV | Require stable key for updates. Longitude and latitude columns or WKT with source EPSG or a named metre frame | Local streaming | Local file or full HTTP(S) object | Preserve codes as text. Obtain permission for surveys |
| Shapefile | Attribute key, .shp with matching .dbf, .shx and .prj | Local sidecars | Supply the files together | Replace all sidecars at one revision. Check redistribution rights |
| FlatGeobuf | Explicit field, header CRS | Local, spatial index where available | Local file or full HTTP(S) object | Publish a new file and revision. Check the layer licence |
| GeoPackage | Primary key per table, layer CRS | Select one local layer, 1,000-row pages | Select a layer from local file or full HTTP(S) object | Namespace keys per table. Check each layer's terms |
| GeoParquet | id or fid, geo metadata. Missing crs key defaults to CRS84 | Record batches, local or ranged remote | File or ranged public objects | Pin schema and objects. Check source attribution |
| GPX | Explicit track or observation ID, WGS 84 | Entire XML document | Local file or full HTTP(S) object | Keep pauses. Get consent before sharing traces |
| Overture | Theme ID, WGS 84 | Local Parquet or bounded public release | Local files or public release ranges | Pin release and theme. Follow [per-theme attribution and licences](https://docs.overturemaps.org/attribution/) |
| OpenStreetMap | OSM object ID plus direction and segment occurrence, WGS 84 | Local PBF, graph building needs working sets | One uploaded PBF | Use a dated extract. Follow [ODbL and attribution](https://www.openstreetmap.org/copyright) |
| GTFS Schedule | Namespace IDs by feed, stop longitude and latitude, date in agency time | Local feed directory or ZIP | Text files or ZIP | Replace the dated graph and recompute transfers. Check the agency's terms |
| Land parcels | `<country>/<jurisdiction>/<parcel number>`, WGS 84, in the [parcel schema](../parcels/schema/parcel.md) | Local [normalised files](parcels.md), or a [release](../extensions/parcel-to-graph/README.md#reading-a-release) from this project or an address you give | Native import only. [Try a synthetic city pack](../web/README.md#synthetic-parcel-city) | The [parcel catalogue](parcel-catalogue.md) has no public release yet. Each file names its sources, licence class and attribution. See [what may be published](parcel-data-policy.md) |
| KML and Esri JSON | See [offline conversion](#offline-conversion) | Convert a local copy | Upload converted GeoJSON | Keep original IDs, source revision and rights |

A format gives no right to distribute its contents. Verify attribution,
modification, offline storage, redistribution and retention rights before
caching a real extract. Save a licence snapshot alongside the source digest.
The [data adapters](../extensions) have their own schemas. A PBF, tiled
basemap or a live feature service is not a generic GeoJSON input.

- **Before loading** run [geo-inspect](../extensions/geo-inspect/README.md)
  and check layer, axes, extent and nulls. Sampling can miss rare types.
  Verify a known point. Choose explicit IDs over fallback hashes if features
  will change. Distinct sources can reuse local IDs.
- **Remote objects** need anonymous access. Range reads require HTTP 206
  and accurate Content-Range, exposed to browser clients. Generic native
  remote imports support GeoParquet. Browser full-object downloads require
  memory for encoded, decoded and graph data. Use a bounding box and
  [plan the transfer](native-imports.md). Transportation and divisions
  have a separate 192 MiB compressed-range safeguard in the browser.
  No general-purpose OGC or ArcGIS pagination is implied here.
- **Privacy** use local copies with neutral basenames or public credential-free
  URLs. Treat source paths, flags, history and error logs as retained data.
  Keep signed requests outside the import process. The conversion checks
  verify the recorded source is just a basename.
- **Recovery** an ordinary import merges by key. It neither infers deletion
  nor invalidates derived links. Batches commit independently. Record the
  revision and window, check status, counts, warnings and continuation, and
  resume only on the same snapshot. A window is incomplete. After a source
  replacement, rebuild in a clean store or explicitly reconcile a complete
  [derived partition](recipes/derived-evidence.md). Never interpret a
  missing region as an empty result.

## Checked geometry outcomes

Paths are relative to [fixtures](../fixtures). Output is a count of imported
features, predicate pairs, exported features or the named adapter entities.
The rows cover individual examples, not arbitrary variants of a format.

<!-- generated -->
| Family | Fixture or operation | Output | Observed on CLI and WASM |
| --- | --- | ---: | --- |
| GeoJSON | adversarial/square-with-hole.geojson | 1 | Supported · hole subtracts from area |
| CSV | adversarial/leading-zero-ids.csv | 4 | Supported · leading zeros preserved |
| Shapefile | adversarial/utm10n-esri-prj.shp | 5 | Transformed · ESRI WKT to WGS 84 |
| FlatGeobuf | adversarial/sites.fgb | 5 | Supported · explicit code |
| GeoPackage | adversarial/sites.gpkg | 5 | Transformed · projected layer 32610 |
| GeoParquet | adversarial/places.parquet | 2 | Supported · first two IDs only |
| GPX | adversarial/paused-track.gpx | 4 | Supported · track pause retained as two parts |
| GeoJSON | adversarial/one-bad-feature.geojson | 3 | Skipped · one malformed geometry |
| WKT CSV | geometry/dimensions.csv | 6 | Lossy · Z/M removed, empty skipped, self-crossing polygon accepted |
| GeoJSON | geometry/nulls.geojson | 2 | Lossy · multipart kept, null geometry omitted, third ordinate lost |
| Shapefile | adversarial/utm10n-unknown-prj.shp | 0 | Rejected · verify CRS before setting srid |
| Analysis | Projected points after import | 5 | Exact equals · both layers have identical stored coordinates |
| Export geojson | Parts → features | 2 | Supported · absent null property, numeric zero kept |
| Export geojsonl | Parts → features | 2 | Supported · absent null property, numeric zero kept |
| Export csv | Parts → WKT | 2 | Lossy · null and empty fields indistinguishable |
| GTFS | geometry/timetable | 2 | Supported · stop IDs and WGS 84 positions on 2026-01-12 |
| OSM PBF | osm/contract.osm.pbf | 27 | Transformed · directed segments with distinct keys |
| Export edges | SEGMENT → GeoJSON | 27 | Supported · keyed endpoints with lines |
| Overture | overture/buildings.parquet | 6 | Supported · synthetic building IDs and polygons |
<!-- end -->

Both runtimes preserve the checked keys and stored 2D WKT, including the
five reprojected sites. The harness compares lengths within 0.01 m and
areas within 0.01 m² for these inputs. This tests numerical reproducibility,
not survey accuracy. Stored positions are rounded to seven decimals in
degrees or one millimetre in a local frame.

- The yard's hole leaves 104,199.10 m². The paused GPX track measures
  222.50 m across two parts. For contact, coverage and distance on valid
  features see [the predicate guide](https://johnymontana.github.io/spatially-relate/predicates.html).
  Test null, empty and invalid geometry before analysis. Collection storage
  does not guarantee support by polygon operations.
- A failed CRS import can leave a failed run record. Verify the CRS with
  the source owner, then specify `--srid 32610` for the known UTM fixture.
  Inspect `details.reader.rowsWithoutGeometry` separately from `skipped`.
  Preserve rows without a location in a separate keyed table.
- The bow tie is **still invalid** even if a numeric area was produced.
  Quarantine it. Use `shapely.is_valid_reason` to record the cause. Run
  `shapely.make_valid` only on a review copy and inspect collapsed parts,
  type changes, area and affected relationships before accepting a repair.
  Keep Z, measures and timestamps in a separate keyed observation table.
- The harness reimports each output and checks IDs, stored coordinates,
  CRS, numeric zero and area. Turn GeoJSON Lines into a FeatureCollection
  before importing here. For CSV use `--key key --wkt-column geom` and
  supply the correct coordinate space. Preserve a null mask separately
  if an empty string differs from an absent field. Local frames require
  CSV or a verified transformation to WGS 84 before geographic exchange.
- The native exporter writes a file. The browser returns the document in
  `out`, so bound large outputs. Both leave run history untouched. Exports
  are feature layers. Archive the graph separately to keep run records,
  ontology, index definitions and arbitrary relationships. For edges use
  the relationship type and check `from` and `to`. A straight fallback
  line cannot reproduce travel geometry.

## Offline conversion

Use Python 3.13 in a clean environment with the current extensions installed.
Both examples are synthetic revision v1. They use only local files, no service
queries, credentials, pagination, rate limits or download permissions.

```sh
python -m pip install -r examples/conversions/requirements.txt
python examples/conversions/convert.py converted-v1
```

The [script](../examples/conversions/convert.py) uses GDAL via Pyogrio.
It accepts these two checked inputs up to 64 KiB each, verifies the CRS,
converts to 2D WGS 84, and checks the GeoJSON and a disposable native
import against both input rows. The destination must be new. Inspect
`*.loss.json` alongside the output. Remove no original fields from your
archive. If verification fails, keep the original and retry in a fresh
destination after checking driver support and schema.

| Input | IDs and fields carried forward | Explicit loss |
| --- | --- | --- |
| KML Point placemarks | K-01, K-02 from Name, descriptions mapped to purpose | Elevations 12.5 and 7, altitude mode and presentation metadata |
| Esri JSON point feature set in EPSG:3857 | A-01, A-02 from asset, purpose, source revision | Inspection column with one null omitted. Planar coordinates transformed |

This is a field mapping for two specific schemas. Do not apply it blindly to
linked KML documents, curves, attachments, related tables or partial service
responses. Reconcile IDs and geometry against a complete snapshot first.

## When to add a reader

Prefer an offline recipe when an established driver preserves the required
semantics and conversion fits the deployment budget. Propose a native
reader if repeated demand, fidelity or measured transfer, memory or CPU
savings justify maintaining a parser. Include a redistributable failing
fixture, boundary and invalid cases, stable keys, CRS, limits, attribution,
recovery, browser constraints and a maintainer. For services specify bounded
pagination, rate limits, resumable snapshots, credentials and redaction.
Review new file and network capabilities through the [ADR process](adr/README.md).

## Reproduce the table

The [source contract test](../browser/test/sources.test.js) runs in native
CI with installed extensions and in the browser package suite, including
its release rehearsal. Both compare against this table and fail on drift.

```sh
RELATE_FORMAT_RUNTIME=native node --test browser/test/sources.test.js
(cd browser && npm ci && npm test)
```

After reviewing a deliberate behavior change, set `WRITE_SOURCE_MATRIX=1`
on the native test, inspect the Markdown diff and rerun both suites.
Update the explicit expectations and migration guidance at the same time.
