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

The [circumpolar fixture](../../fixtures/circumpolar.csv) includes regions
that span every longitude. The replay joins the entire fixture to itself
and compares the endpoint keys of every `within` and `touches` pair, plus
`sharedBoundaryM` for `touches`. A point touching a region has no shared
length. The [MCP test](../e2e/tests/spatial_mcp.rs) compares the same
unfiltered joins with the CLI on a second store.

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

## Copyable examples in the archive gate

Both release workflows for npm set `SPATIAL_PARITY=1`. Rehearse from
`browser` with the command above. The exact packed consumer supplies
JavaScript, workers, exports, the Relate runtime and WASM. The checkout
supplies Markdown and fixture inputs. Chromium blocks outbound requests
and answers Overture listings and ranges from local files. The script
closes the browser and the parent deletes the temporary installation on
success or failure. Real downloads run in the separate network job.
Hosted model calls are excluded from release checks.

The routing tutorial passes its feed from the data tutorial into the
next module. Expect a 312.52 m walk, a 534.80 m detour, an unrecorded
preview, and arrival at 08:02 after 180 s. The separate crew example
expects 1,000 and 1,600 m, plus an unreachable leg. Its multi-stop leg
index 2 belongs to the tutorial fixture. The dated shift in the field
experiment uses its own leg index. The isolated native and npm runs
also compare the exact seam keys, gate inclusion, exclusion of a hole,
filtered source ownership and write counts. The generated Portland
tests check timetable scope in the application, and the worker example
exercises resumption after cancellation.

From `web`, `SPATIAL_TEST_WRONG_PAIR=1 node scripts/test-guide-snippets.mjs`
must fail with `javascript-data.qmd`, Chromium, the package version,
`wrong-zone` and `z-cx`. This control corrupts one observed pair in
memory without changing the count or editing the source. The published
runtime check verifies six sample SHA-256 digests against the checkout.
If a sample changes, verify the new Pages deployment before promotion.
