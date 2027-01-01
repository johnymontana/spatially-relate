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
- A stored `bbox` no longer leaves out part of a feature that circles the globe. Such a feature gets the longitudes `[-180, 180]`, and a box that wraps leaves out only [longitudes the feature does not cover](docs/conventions.md#the-longitudes-a-box-covers). Its `loc` is corrected too. Import affected layers again. The extents that `geo-import` and `geo-describe` report, and `geo-export --rel-type --bbox`, now handle boxes that cross the antimeridian (#284).
- `--validate` accepts regions with sides along ±180° or a pole, regions cut in two at the antimeridian and belts round the globe. Errors and report hints [name the broken rule](docs/rejections.md). A ring that only circles a pole, without sides along ±180° and the pole, passed before and is now rejected as ambiguous: an import with `--strict --validate` stops on it. Without `--validate` it is stored with the longitudes `[-180, 180]` and latitudes up to the pole, where its `bbox` used to end at its vertices (#285).
- `geo-analyze` zones take `"weights": "area"` to [weight each cell by its area](docs/terrain.md#weight-cells-by-area), which a mean over a longitude and latitude grid needs. Coverage, mean, median and percentiles then follow area. The result adds `includedAreaM2`, a standard deviation and the area integral `integralM2`, or the area per code of a class grid. Results without the option are unchanged (#264).
- `geo-analyze` bands take [`axes`](docs/terrain.md#stack-slices-along-time-and-level) for stacks of grids, such as time and pressure level, and `select` names the slice to read. The new operations `point-series` and `zone-series` [read a run of slices](docs/terrain.md#follow-points-and-zones-along-an-axis) and can add the mean, minimum, maximum, sum or least squares trend over it. Requests without axes are unchanged (#262).
