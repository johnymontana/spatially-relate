# Offline native and browser comparisons

Build the native workspace, put Relate 1.7.0 on PATH and run
`SPATIAL_PARITY=1 npm run test:browser` from `browser/` after installing
the locked dependencies there and in `web/`. The test installs the tarball in
an isolated project. A Node worker with fetch disabled and two fresh native
databases execute the same imports, geometry join and route. Each repeats
with three-feature windows. Installations, telemetry configuration and
databases stay inside the temporary consumer directory. Set
`SPATIAL_BIN_DIR` to use a directory of built command executables other
than `target/debug`.

## Read-only analyses

The replay installs `geo-analyze` with the other native commands. The
[geometry examples](../../examples/geometry) supply identical corridor,
substring and projection requests to the CLI and the packed API. The
[encounter fixtures](../../fixtures/terrain) test overlays, one-segment
windows, interior coverage and crossing evidence. The join is read in
one feature page and again in single-building pages. Comparisons include
the continuation key, polygon holes, coordinates, attribute values and
validity masks, and the ordered association vectors. The browser's typed
arrays become JSON arrays and missing distances become nulls.

The replay also runs the [terrain comparison](../../examples/terrain/native/compare.mjs)
once using the checkout's separately built raster module. It checks the
full JSON results of all five native terrain operations, including sampling
quality and limits, against the same grids in WASM.

## Equality and fixtures

Object key order, host-local paths, run IDs and times are immaterial.
Array order, WKT, endpoint direction and units must match exactly.
The tolerance on measured numbers is 1e-8 times the larger of 1 and the
absolute reference value. Run `node --test tests/parity/compare.test.mjs`
to see the sensitivity checks.

The [OSM network](../../fixtures/osm/README.md), crossing lines and
[buildings](../../examples/roadside/make_fixture.py) are synthetic.
Real street linework comes from [portland.json](../../web/src/guide/portland.json),
Overture Maps Foundation transportation 2026-11-18.0, ©
[OpenStreetMap contributors](https://www.openstreetmap.org/copyright),
[ODbL 1.0](https://opendatacommons.org/licenses/odbl/1-0/).
[Regeneration](../../web/scripts/portland.py) pins the source checksum,
bounds and exclusions. Replay verifies the derived file SHA-256, keeps only
ordered coordinates for the first twelve lines with a vertex within 0.003°
of (-122.68,45.52) on each axis and assigns ordinal keys. To refresh, review
the source licence, geometry and changed rows, then update both pinned
checksums and the release reported here and in the harness.
