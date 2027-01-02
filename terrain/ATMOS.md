# NOAA atmospheric windows

These optional Python preparation tools read NOAA Open Data Dissemination [HRRR CONUS](https://registry.opendata.aws/noaa-hrrr-pds/) and [GOES GLM](https://registry.opendata.aws/noaa-goes/). The browser and native extensions do not acquire any new network dependency. Install NumPy and pyproj for the fixtures. Add Python eccodes with its native library and netCDF4 to decode real messages and run both synthetic container tests. Run from the repository root.

```sh
python3 -B -m unittest terrain.test_atmos
```

## Prepare a slab

Only the two functions named `fetch_*` use the network. Time arguments must specify a UTC offset. The HRRR reader constructs the surface key from the cycle and forecast hour. It requires the expected field, level, index order and forecast interval, verifies each byte range against a shared object validator and records the index and message digests. Each message is bounded to 16 MiB. Save the receipts and cache bytes privately for repeatable preparation.

```python
from terrain import atmos

instant = "2024-07-25T02:00:00Z"
analysis, fields = atmos.fetch_hrrr(instant, 0, ["TMP", "RH", "GUST", "UGRD", "VGRD"])
forecast, totals = atmos.fetch_hrrr(atmos.cycle_for_rain(instant), 1, ["APCP"])
plane = atmos.surface(instant, fields | totals, epsg=26911,
                      nw=[680000, 5132000], shape=[3, 3], cell_m=3000)
```

The northwest point is the first pixel centre. Flatten in row-major order, eastward then southward. This is a nearest-cell sample of the native 3 km Lambert grid. The reader checks GRIB discipline, parameter, level, units, flags, layout, cycle, start and end steps and valid time. It evaluates the source convergence at the selected native centre and rotates the grid vector to true east and north. Then it subtracts target convergence at the requested centre. Both component pairs describe where air moves. See [NOAA vector convention](https://www.cpc.ncep.noaa.gov/products/tools/wgrib2/new_grid_winds.html).

| Field | Unit and frame |
|---|---|
| tempC, rhPct | 2 m air temperature in Celsius and relative humidity in percent |
| gustMs | Surface gust in metres per second |
| eastMs, northMs | 10 m wind components toward true east and north in metres per second |
| uMs, vMs | 10 m wind toward the target projected east and north axes in metres per second |
| rainMm | Hour 1 forecast accumulation for the preceding hour, in mm of liquid water |

A missing hour 1 message can be represented by omitting APCP from the input to `surface`. Affected entries become null and the interval is marked incomplete. An analysis reset, a multihour total, or a mismatched message raises an error. Keep null masks when constructing the [time series](../browser/raster.d.ts) with one row-major slab per valid instant and centre affine `[cell_m, 0, west, 0, -cell_m, north]`.

## Read one GLM granule

Pass a full unsigned NOAA L2 LCFA object key to `fetch_glm(key)`. It selects the matching NOAA satellite bucket. For saved bytes call `glm(blob, key, epsg=26911, centre=[east, north], radius_m=30000)`. A complete 20-second granule supplies product-unique flash IDs, quality, energy-weighted centroids, first and last constituent event offsets. Preserve dates in UTC, including valid negative offsets at granule boundaries. Archive keys scope IDs across platforms. Only quality-zero records in the projected circle with valid CF values and ordered times are retained. The centroids describe total lightning. They cannot establish ground contacts or ignitions.

Preserve NOAA attribution and identify derived outputs. The [NCEI GLM dataset record](https://www.ncei.noaa.gov/metadata/geoportal/rest/metadata/item/gov.noaa.ncdc%3AC01527/html) includes a requested citation and limitations.
