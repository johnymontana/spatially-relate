# Preparing a LANDFIRE window

Install NumPy, Pillow, pyproj and Shapely 2.1+ for the preparation environment. Use Python 3.11 or newer from this checkout. The test fixture is synthetic and needs no network.

```sh
python3 -B -m unittest terrain.test_imageserver
```

## LF2025 CONUS

`terrain.fuels.landfire(product, bounds)` obtains a native single-band signed 16-bit raster, service metadata, the LF2025 legend CSV and the FGDC rights record. Use FBFM40, EVT, EVH, EVC, CC, CH, CBH or CBD. Bounds are west, south, east, north pixel edges on the EPSG:5070 source lattice. The upper left edge of CONUS is −2362395, 3267405. Both increments are 30 m. The function rejects unregistered windows, mismatched metadata, an unrecognized legend and changed use constraints. The product and extent determine all requests. Reads are bounded, require HTTPS and reject redirects. Use the optional `fetch(url)` callback to replay local byte fixtures.

```python
from terrain.fuels import landfire, nearest_index

bounds = [-1435425, 2727345, -1421505, 2741265]
native, record = landfire("FBFM40", bounds)
utm = [676945, 5128085, 688465, 5139605]
fuel = native[nearest_index(bounds, utm, 26911)]
valid = fuel != -9999
```

The arrays run east then south. Apply the recorded scale to valid values only. Vegetation type, height and cover products are legend classes. Preserve nominal cover or height ranges even if a layer uses a midpoint. A valid zero canopy value identifies a nonforested pixel. Retain each source URL, publication date, native grid and SHA-256. Add an acquisition time in the calling recipe.

The [official product service](https://lfps.usgs.gov/arcgis/rest/services/Landfire_LF2025) publishes the grids. Read the [scale guidance](https://landfire.gov/node/49) before interpreting a single pixel. Product editions and retrieval dates can differ from field observation dates.

## Supported operations

* `terrain.imageserver.image_window(url, bounds, fetch)` obtains a native signed 16-bit TIFF from service metadata. The caller supplies a provider-restricted fetch policy. GeoTIFF shape, georeferencing and pixel format must agree with the request.
* `nearest_index` transforms target pixel centres to source indices. A target centre outside the source fails the window. A missing source pixel stays missing. Larger derivatives can be read by tiles using consistent outer edges.
* `aggregate_terrain` accepts a north-first metre DEM with NaN gaps in the target CRS. It takes the median of all fine pixel centres within each target footprint. One extra cell on each side feeds the terrain derivatives. Missing support invalidates the relevant heights or gradients. Slope is in degrees from horizontal and downslope aspect clockwise from grid north.
* `water_centres` marks projected polygons at target centres. Unknown coverage stays −9999. Within coverage, 0 means no polygon overlap, 1 means other water and 2 means verified perennial water. Keep this evidence separate from classified fuels.
