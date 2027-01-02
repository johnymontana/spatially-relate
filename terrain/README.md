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
