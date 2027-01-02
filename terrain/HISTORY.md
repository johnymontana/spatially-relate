# Reported fires and burn severity

[Decision](../docs/adr/ADR/0112.md) · [Code](history.py) · [Fixtures](test_history.py)

Use the [survey environment](README.md) with Pillow, NumPy and pyproj. From
the repository root the first command runs synthetic fixtures offline.
The remaining two are independent live probes. They write no files.

```sh
python3 -B -m unittest terrain.test_history
python3 -B -m terrain.probe_history --live fpa
python3 -B -m terrain.probe_history --live mtbs
```

## Collect and replay

```python
from terrain import history

bounds = [680000, 5130000, 690000, 5140000]  # west, south, east, north
epsg = 26911
year, step_m = 2021, 250

# Live. Save both dictionaries as JSON and the TIFF as bytes.
reports = history.capture_fpa(bounds, epsg)
receipt, image = history.capture_mtbs(bounds, epsg, year, step_m)

# Offline. Verify external pins before passing saved evidence here.
points = history.occurrences(reports, bounds, epsg)
classes = history.severity(receipt, image, bounds, epsg, year, step_m)
```

* [USFS FPA FOD 7](https://doi.org/10.2737/RDS-2013-0009.7) is the reviewed
  1992–2024 release. The live EDW endpoint can change edition. Freeze the
  ArcGIS IDs and schema and retain the native NAD83 observations. Select only
  the service key, FOD_ID, discovery date, fire year, general cause and
  optional MTBS_ID. Clip projected metres to a half-open window including
  west and south. Output IDs are FOD_ID strings. Dates use UTC. Multiple
  reports can share a published MTBS link. Precision varies down to a
  one-square-mile section. Discovery can follow ignition.
* [MTBS annual CONUS mosaics](https://www.mtbs.gov/product-descriptions)
  use the observed legend order of codes 1–6. Verify the product and one
  named annual raster before and after export. Lock that raster and request
  unrendered U8 nearest-neighbour classes. Retain the export URL and digest.
  The reader accepts uncompressed tiled GeoTIFF with explicit projected area
  registration. Sparse tiles and zero bytes mean unmapped. Code 6 is masked.
  Only codes 1–5 enter `cells` as [east, north, class] at pixel centres,
  west to east and north to south. A coarse sample can miss narrow areas.
* Windows are bounded at 10,000 reports or 1,048,576 cells. Network,
  permission, edition and integrity errors invalidate a capture. A completed
  empty read gives zero observations in this window. It cannot establish
  absence of fire. MTBS mainly maps large fires, including prescribed burns.
  Suitable imagery can be missing. Never associate a sample with an event
  by simple proximity.

Check use terms and give credit for each publication. See the
[USFS constraints](https://apps.fs.usda.gov/arcx/rest/services/EDW/EDW_FireOccurrenceCurrentEdition_01/MapServer/0/metadata?format=fgdc&output=html),
[2021 release](https://doi.org/10.5066/P9NETC0T) and
[USGS credit policy](https://www.usgs.gov/information-policies-and-instructions/copyrights-and-credits).
Treat a changed product as a new review.
