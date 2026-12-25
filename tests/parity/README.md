# Offline road and building comparison

Build the native workspace, put Relate 1.7.0 on PATH and run
`SPATIAL_PARITY=1 npm run test:browser` from `browser/` after installing
the locked dependencies there and in `web/`. The test installs the tarball in
an isolated project. A Node worker with fetch disabled and two fresh native
databases execute the same imports, geometry join and route. Each repeats
with three-feature windows. Key order, host-local paths, run IDs and times
are immaterial. WKT, endpoint direction and units must match exactly.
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
