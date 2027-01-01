# Changelog

Releases of the ten Relate extensions, which share one version and one tag.
The [browser package](browser/CHANGELOG.md) and the
[Python helper](examples/py/CHANGELOG.md) have their own versions.

## Unreleased

- First prebuilt packages, for macOS and Linux on amd64 and arm64. One [install script](docs/native-releases.md#install-a-release) installs or upgrades all ten extensions or the ones you name. No Rust toolchain is needed.
- Linux builds run on glibc 2.34 or newer, the same floor as Relate itself.
- The read-only [MCP adapter](mcp/README.md) is packaged as `spatially-relate-mcp`, so it no longer needs a checkout.
- `geo-analyze` accepts [global WGS 84 grids](docs/terrain.md#use-a-global-grid): 0–360° longitudes, a full circle of columns and rows on the poles. Sampling wraps at the seam of a full circle, and zones in −180..180 match a grid in either convention. On a −180..180 global grid, bilinear samples within half a cell of ±180° now blend the two edge columns (#260).
- `geo-analyze` zones take `"weights": "area"` to [weight each cell by its area](docs/terrain.md#weight-cells-by-area), which a mean over a longitude and latitude grid needs. Coverage, mean, median and percentiles then follow area. The result adds `includedAreaM2`, a standard deviation and the area integral `integralM2`, or the area per code of a class grid. Results without the option are unchanged (#264).
- `geo-analyze` zones measure a WGS 84 cell [exactly between its parallels and meridians](docs/terrain.md#weight-cells-by-area), where they used a polygon with geodesic sides. `validAreaM2` changes by up to 0.005% at 1° and 0.13% at 5°, and area-weighted statistics follow. Grids with very wide columns, such as a zonal mean with one 360° column, now have correct areas and weights. Their area-weighted mean was `null` or several kelvin off.
- `geo-analyze` zones count centres on a pole or the ±180° meridian as outside when the grid has no row or column there, so `coverage` no longer overstates a zone that runs along either. A stored pole row is no longer lost when its step is rounded. A centre where two polygons of a zone meet end to end on the meridian or a pole is boundary. A regional grid in 0–360° longitudes is charged once per candidate centre against `maxCells`.
- `geo-analyze` nearest samples at 180° read the column at −180° for every width of a full circle. A position one rounding error from the edge of a single column or row no longer reads the next row or panics, and positions between the last row's edge and a pole are inside the grid.
