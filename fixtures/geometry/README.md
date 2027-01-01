# Geometry and conversion samples

All inputs are original synthetic examples, revision v1. No third-party
data or network access is required. The timetable is the two-stop example
from the browser tests in text-file form. The mixed-dimensional CSV
deliberately contains an empty point and a self-crossing polygon. The
GeoJSON distinguishes absent geometry, null attributes and numeric zero.

`global-regions.geojson` has ten invented regions that reach the
antimeridian, a pole or every longitude, written the ways global region
sets write them. All are valid.

See [tested outcomes and conversion losses](../../docs/source-matrix.md)
and [the executable contract](../../browser/test/sources.test.js).
