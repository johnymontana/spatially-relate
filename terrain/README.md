# Public survey preparation

Use Python 3.11+ from the repository root with OGR 3.10+ on PATH.
Run `python3 -m unittest discover -s terrain -t .` for offline fixtures.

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
