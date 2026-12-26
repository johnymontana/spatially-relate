# Take a building survey into QGIS and bring one edit back

A fictional school has two desk assignments in the west district. A
reviewer moves its footprint east. The location changes, but the two
assignments still belong to the desk. This example keeps source evidence
and derived spatial relationships separate. All features are synthetic.

## Run the exercise

Install the matching `geo-import` and `geo-enrich` extensions in Relate
1.7.0. From the repository root, choose a new output directory each time.
The default replay uses GDAL without opening a desktop. The second command
uses your installed QGIS Python bindings and an already installed DuckDB
Spatial extension. Set `QGIS_PREFIX_PATH` if QGIS is outside `/usr`.

```sh
python -m pip install -e 'examples/py[exchange]'
python examples/interop/gis/replay.py /tmp/city-gdal
python -m pip install -r examples/performance/requirements.txt
python examples/interop/gis/replay.py /tmp/city-review --qgis-python /usr/bin/python3 --duckdb
```

For the second replay install the extension once with `INSTALL spatial`
in DuckDB 2.0.1 before going offline. Tested using Python 3.12,
GeoPandas 1.2.1, Shapely 2.2.0, pyproj 3.8.0, PyArrow 27.0.0, pyogrio
0.13.0 and the system QGIS 3.40.6 Python interpreter. The optional
QGIS process uses the offscreen Qt platform. It checks a relocated copy
and commits a real edit with the QGIS API. Normal CI uses the GDAL path
and separate Python package tests.

1. Copy the complete `baseline/review` folder, including the GeoPackage,
   project and any attachments. Open `review.qgs` offline. The project
   references relative paths and has no online basemap.
2. Identify the orange school in `Building`. Inspect its related records
   using **Directed links for Building** in the feature form. Two
   `ASSIGNED` rows have keys `001` and `002`. A third, `IN_ZONE`, is derived.
   Open the District form to trace incoming links. Relationships are a
   nonspatial attribute table in the same GeoPackage.
3. Compare the replay's `edited` folder and `next/change.json`. It moves
   the school 0.01° east and changes its name. Buildings `008` and `009`
   were omitted from the returned layer. Only `009` is on the explicit
   deletion list. The rebuilt edition keeps `008`. Its school joins
   the east district and keeps both original west assignments.
4. Compare `baseline/exchange` with `next/exchange`. The reader rejects
   changed evidence, district edits, changed heights, invalid geometry,
   wrong CRS, repeated keys, unrecognized keys and wrong editions. It
   rejects an attempted deletion that strands a manual assignment. It
   regenerates the small derived table in a fresh graph. The simulated
   interruption after reimport leaves the baseline and no published
   next edition. Retry publishes the checked copy.

For your own copy of this fixture, run this from `examples/interop/gis`.
The example assumes a trusted, closed GeoPackage. Validate ownership and
the proposed deletion list separately. The baseline manifest and edition
must come from the original handoff.

```python
from pathlib import Path
from project import receive

root = Path("/tmp/city-review")
change = receive(root/"baseline/exchange", root/"edited/review.gpkg",
                 root/"another-edition", base="city-1", edition="city-3",
                 deleted=["009"])
print(change)
```

Close all writers and checkpoint the database first. Copying only the
main file of a live WAL database can omit edits. The producer checkpoints
and uses DELETE journaling. Reimport refuses open journal sidecars.
Only `Building`, `District` and `relationships` participate. Enumerate
other layers with `pyogrio.list_layers`. Do not expect unrelated tables,
triggers, raster tiles, styles or vendor extensions to survive rebuilding.
Mixed polygon layers promote single shapes to MultiPolygon. Reimport
restores a single polygon for an original singleton when possible.

## Stream a separate graph

The opt-in [Python exporter](../../py/spatially_relate/exchange.py)
leaves the CLI and JavaScript GeoJSON and CSV contracts unchanged. Use a
frozen, read-only store with one label per selected endpoint and stable
keys on every selected edge. The fixture assigns deterministic keys to
derived zone links before export. Reuse the schema in `project.py` for
the complete review. This smaller selection illustrates the general API.

```python
from contextlib import closing
import relate
from spatially_relate.exchange import export_snapshot

with closing(relate.connect("/tmp/city-review/baseline/graph", read_only=True)) as db:
    report = export_snapshot(db, "/tmp/city-extract", edition="city-1",
        layers={"Building":{"height":"number"}, "District":{"name":"text"}},
        relationships=["ASSIGNED"], edge_fields={"shift":"text"},
        page=512, buffer_bytes=1048576)
    print(report["files"])
```

- Each layer is GeoParquet 1.0.0, WKB, OGC:CRS84 longitude then latitude.
  GeoParquet metadata declares geometry types unknown for one-pass output.
  Reproject other frames first. Invalid, empty or higher-dimensional
  features are refused. Source WKT is unchanged. Geometry may be
  reconstructed from `loc` on point-only nodes.
- `relationships.parquet` contains `sourceLabel`, `sourceKey`,
  `targetLabel`, `targetKey`, `type`, `direction`, `key` and selected
  properties. Preserve all seven identity columns when joining. The
  direction is forward from source to target. Reverse and parallel
  relationships survive. Duplicate identities or missing selected
  endpoints stop publication. Output identifiers are strings, including
  leading zeros and integers beyond JavaScript's safe range.
- Use `text`, `integer` (signed 64-bit), `number` (double) and `boolean`.
  Real zero is distinct from null. Integer-to-text coercions, omitted
  attributes and incompatible values written as null are counted per
  field in the versioned `manifest.json`. Keep identifiers out of
  floating-point columns. The manifest includes edition, byte counts,
  schema, row counts, maximum batch sizes and SHA-256 file digests.
- The exporter checks `cancelled()` between rows, before flushing and
  before publication. It closes and removes the temporary directory on
  handled errors or cancellation. Publication is a local directory rename
  to a new name. Reserve space for a disk-backed identity index and old
  and new versions. A process crash can leave an unpublished `.exchange-`
  folder. Inspect it after stopping the writer. Never activate it as a
  completed edition.

### Resource observations

`python examples/interop/gis/scale.py` created 100,000 synthetic points
and launched a fresh reader on Linux x86-64. A run took 20.843 s for
export. Baseline RSS was 137,433,088 bytes. Peak process RSS was
201,056,256 bytes including the engine, Python, Arrow and index. The
largest Arrow batch used 23,040 bytes of the 1 MiB configured ceiling.
The station file occupied 680,046 bytes. The page limit was 512 rows.
Memory for the open graph, the property page, individual features,
compression and Parquet row-group metadata is outside the Arrow limit.
A single oversized record stops publication. This is one host measurement.

For four buildings, two districts and six links, one seven-reopen run
gave these figures. These are warm median times to open and count
buildings. Different readers do different work. The graph also contains
run records. The GeoPackage figure excludes project styling and attachments.

| Format | Bytes | Median ms |
| --- | ---: | ---: |
| Relate store | 16,634 | 1.388 |
| Two GeoJSON layers and JSON links | 2,637 | 0.026 |
| GeoPackage | 122,880 | 1.778 |

### Desktop and FlatGeobuf conversion

DuckDB Spatial reopened the CRS, hole and two-part geometry and joined
both assignments by endpoint. GeoPandas read every feature. The installed
QGIS GDAL build lacks a Parquet driver, so QGIS verified the converted
GeoPackage. GDAL can also write one FlatGeobuf per spatial layer from this
copy. Keep the relationship table and manifest beside the result.

```sh
ogr2ogr -f FlatGeobuf school.fgb /tmp/city-review/baseline/review/review.gpkg Building
ogrinfo -so school.fgb Building
```

The [decision record](../../../docs/adr/ADR/0060.md) explains this split.
The desktop conversion and edit exercise materialize small, trusted layers.
Do not assume the streaming writer's resource bounds apply to them.
