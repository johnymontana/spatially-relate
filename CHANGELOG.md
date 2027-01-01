# Changelog

Releases of the ten Relate extensions, which share one version and one tag.
The [browser package](browser/CHANGELOG.md) and the
[Python helper](examples/py/CHANGELOG.md) have their own versions.

## Unreleased

- First prebuilt packages, for macOS and Linux on amd64 and arm64. One [install script](docs/native-releases.md#install-a-release) installs or upgrades all ten extensions or the ones you name. No Rust toolchain is needed.
- Linux builds run on glibc 2.34 or newer, the same floor as Relate itself.
- The read-only [MCP adapter](mcp/README.md) is packaged as `spatially-relate-mcp`, so it no longer needs a checkout.
- `geo-analyze` accepts [global WGS 84 grids](docs/terrain.md#use-a-global-grid): 0–360° longitudes, a full circle of columns and rows on the poles. Sampling wraps at the seam of a full circle, and zones in −180..180 match a grid in either convention. On a −180..180 global grid, bilinear samples within half a cell of ±180° now blend the two edge columns (#260).
- A stored `bbox` no longer leaves out part of a feature that circles the globe. Such a feature gets the longitudes `[-180, 180]`, and a box that wraps leaves out only [longitudes the feature does not cover](docs/conventions.md#the-longitudes-a-box-covers). Its `loc` is corrected too. Import affected layers again. The extents that `geo-import` and `geo-describe` report, and `geo-export --rel-type --bbox`, now handle boxes that cross the antimeridian (#284).
- `--validate` accepts regions with sides along ±180° or a pole, regions cut in two at the antimeridian and belts round the globe. Errors and report hints [name the broken rule](docs/rejections.md). A ring that only circles a pole, without sides along ±180° and the pole, passed before and is now rejected as ambiguous: an import with `--strict --validate` stops on it. Without `--validate` it is stored with the longitudes `[-180, 180]` and latitudes up to the pole, where its `bbox` used to end at its vertices (#285).
- `geo-analyze` zones take `"weights": "area"` to [weight each cell by its area](docs/terrain.md#weight-cells-by-area), which a mean over a longitude and latitude grid needs. Coverage, mean, median and percentiles then follow area. The result adds `includedAreaM2`, a standard deviation and the area integral `integralM2`, or the area per code of a class grid. Results without the option are unchanged (#264).
- `geo-enrich` predicates accept [features 180° wide or more](extensions/geo-enrich/README.md#wide-and-polar-features), including regions around a pole. They used to stop the whole join. Edges along a pole and cuts, at ±180° or on another meridian where a region around the globe closes, are not boundaries. Results for narrower features are unchanged. A box drawn with one edge from −180° to 180°, or a line of only such an edge, is now refused by name unless the edge follows a pole. It used to be read as lying on the antimeridian (#271).
