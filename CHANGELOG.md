# Changelog

Releases of the eleven Relate extensions, which share one version and one tag.
The [browser package](browser/CHANGELOG.md) and the
[Python helper](examples/py/CHANGELOG.md) have their own versions.

## Unreleased

- First prebuilt packages, for macOS and Linux on amd64 and arm64. One [install script](docs/native-releases.md#install-a-release) installs or upgrades all eleven extensions or the ones you name. No Rust toolchain is needed.
- Linux builds run on glibc 2.34 or newer, the same floor as Relate itself.
- The read-only [MCP adapter](mcp/README.md) is packaged as `spatially-relate-mcp`, so it no longer needs a checkout.
- `geo-analyze` accepts [global WGS 84 grids](docs/terrain.md#use-a-global-grid): 0–360° longitudes, a full circle of columns and rows on the poles. Sampling wraps at the seam of a full circle, and zones in −180..180 match a grid in either convention. On a −180..180 global grid, bilinear samples within half a cell of ±180° now blend the two edge columns (#260).
- New extension `parcel-to-graph` imports [normalised parcel files](docs/parcels.md) as `Parcel` nodes, selected by area code, box or polygon. `--owners`, `--history` and `--sales` add `Owner`, `Assessment` and `Sale` nodes. No public parcel release exists yet.
- New Python [parcel pipeline](parcels/pipeline/README.md) turns an agency's file into normalised parcel files: fetch, map, join, stamp with census areas, suppress and check. Further stages assemble a release, catalogue its stores, publish it to an S3-compatible bucket and take a parcel down. It runs from a checkout and needs Python and GDAL.
- `geo-analyze` zones take `"weights": "area"` to [weight each cell by its area](docs/terrain.md#weight-cells-by-area), which a mean over a longitude and latitude grid needs. Coverage, mean, median and percentiles then follow area. The result adds `includedAreaM2`, a standard deviation and the area integral `integralM2`, or the area per code of a class grid. Results without the option are unchanged (#264).
