# Public survey preparation

Use Python 3.11+ from the repository root with OGR 3.10+ on PATH.
Run `python3 -m unittest discover -s terrain -t .` for offline fixtures.
See [fire history](HISTORY.md) for FPA FOD reports and MTBS annual grids.

Call `terrain.catalog.plan(spec, cache, live=True)` for an opt-in metadata
dry run. Pass a local JSON filename as cache. Omit live for offline replay.
See [the fixture](test_catalog.py) for the recipe. Supply a single USGS spatial
metadata sheet, WGS84 west/south/east/north bounds, UTM zone, nominal USGS
10 km column and north-edge row pairs, preferred project names in order and
STAC searches with collection, bounding box and ISO date interval. Use
`naip` or `sentinel-2-l2a`. Known bytes refer to whole objects. Gaps denote
missing catalogue entries or assets. Pixel masks require window inspection.

Use `terrain.transfer.fetch_range(url, path, start=0, length=4096, etag=revision)`
to verify a bounded slice. Use one writer per output path. The reader signs
approved Planetary Computer assets in memory. Never print signed links.
Inspect or discard quarantined state after an object changes. The caller
reviews redistribution terms. No browser or extension depends on these tools.

## Projected windows

Install NumPy and GDAL 3.11+ with PROJ and HTTPS support. Run
`terrain.projected.inspect` against registered 3DEP objects and XML digests
then `window` with west, south, east, north pixel edges and a metre step.
Window order is last-valid-wins inside a project. Keep the overlap through
resampling. Use `mosaic` on co-registered arrays in priority order (first
valid wins), retaining its one-based source mask. Zero means a gap. Reserve
a one-cell halo when calling `derivatives`. Use nearest for class codes.
Call `terrain.ortho.crop` with exact native edges and ground sampling distance
for unmasked RGB assets. Output cell centres start half a pixel inward.

For geodetic controls install pyproj. Use `terrain.frame.Frame(epsg)` with
a projected metre CRS. Geographic pairs are longitude then latitude. Use
`inverse` and `forward` for WGS84 bearings and metres. A grid bearing plus
the observer's convergence gives a local true tangent. Use the inverse
geodesic for long distances.

## Sightlines and area

Use the [Rust horizon example](../crates/relate-geo-raster/examples/horizon.rs)
to query specific rays across a local Float32 grid. See the
[native reference](../docs/native-terrain.md) for units and paging. For an
entire square-cell grid use `terrain.viewshed.bake` with a path, a dedicated
scratch directory, grid shape, cell size and one or more `Observer` objects.
Eye elevations are absolute. A finite `max_batches` pauses after that many
strips. Call again with the same inputs and directory to resume. Read
`overlaps` only after completion. This uses one Float64 per cell and observer
on disk plus an active strip. [Fixtures](test_viewshed.py) demonstrate
missing samples, checkpoint checks and multi-observer resumption.

## Public vector surveys

Call `terrain.vectors.arcgis("nfs-trails", bounds, 4326, ["trail_cn", "bmp", "emp"])`
or use `"id-plss-first"` with fields such as `["FRSTDIVID"]`. Bounds are
west, south, east, north in the requested EPSG frame. Geometry stays in
the native CRS declared by `nativeEPSG`. Retain the frozen ID manifest,
revision fields and digests with the native records. Call
`terrain.vectors.gnis("ID", bounds)` with NAD83 longitude and latitude
bounds to select primary points from a USGS state download.

These calls perform live queries by default. For offline tests supply
`fetch(url)` returning bytes. Empty feature lists are valid. Fail preparation
on `OSError` (unavailable), `Inconsistent` (incomplete or changed response)
or `Unsupported` (unknown schema or shape). Check `unsupported` for
individual object IDs with absent geometry or true curves. Never treat
them as clear coverage. A second scan on unversioned layers detects
observed changes without guaranteeing an atomic snapshot.

For clipping install pyproj and Shapely 2.1+ separately. Use
`native_geometry` on straight Esri XY paths and rings, then
`projector(source_epsg, target_epsg)(geometry)` and
`display_geometry(projected, bounds, tolerance)`. Units and simplification
tolerance follow the target frame. Default display precision is 0.001.
The result is a geometry mapping in the target CRS. Keep authoritative
source positions, multipart topology and extra measures separately.

## Immutable regions

Use `terrain.atlas.Region` with an empty staging directory. Add the source
and graph partitions first. List each immediate prerequisite in `depends`.
Use `first=True` for the first view and its full dependency closure.
`pyramid` calls a sampler on projected east and north arrays, with NaN for
unavailable heights. Each group of four by four tiles replaces the central
two by two of the preceding level. Sample spacing halves toward the centre.
There are `(cells + 3)²` vertices including both borders and a one-cell halo.
Use the bitmap even when a height code is zero. Distribute the SHA-256
returned by `finish()` separately and check every file before use. See
[test_atlas.py](test_atlas.py) for a tilted plane and rejection cases.

For an interior control, pass a list of `(target_xy, level, radius, spacing)`
tuples to `pyramid`. Choose a retained tile with enough room for the radius
in lattice intervals. Apply `focus_grid` to vertex locations from a focused
page before rendering. The inner 35 percent uses the finer spacing and the
outer annulus expands back to regular vertices. The reported half-step
residual uses this same transformation.

[Forest class, true-colour and trail windows](NORTH.md)
