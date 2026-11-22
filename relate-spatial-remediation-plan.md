# spatially-relate: remediation plan

*2026-11-21. Addresses `relate-spatial-adversarial-review.md` (finding ids `F-nn` below refer to
it). Written against commit `d76f9ac8`. Nothing in this plan has been applied to the repository;
Phase 0 was trialled in a scratch copy and its results are quoted.*

## 1. Shape of the plan

Eight phases. Each has a goal, numbered work items (`W<phase>.<n>`), the tests that prove
them, and an exit gate. Phases 0 and 1 are strictly first; after that 2 and 3 can run in
parallel, 4 needs both, and 5 to 7 build on 4.

| Phase | Goal | Closes | Size |
| --- | --- | --- | --- |
| 0 | Move to relate v1.2.0 and adopt its session semantics | e2e/CI drift; F-36; the trigger for F-06 and F-30 | S |
| 1 | Every run reports what it actually did | F-06, F-07, F-08, F-31, F-34, F-50 (part) | M |
| 2 | Kernel and import correctness | F-01 to F-05, F-14 to F-16, F-20 to F-23, F-40, F-54 (part) | L |
| 3 | Scale: streaming readers, global windows, real resume | F-17, F-30, F-32, F-33, F-35 | L |
| 4 | One network contract across OSM, Overture, GTFS and routing | F-09 to F-13, F-18, F-19, F-24, F-25, F-38, F-39, F-51, F-53, F-55, F-57 | XL |
| 5 | Agent surface: inspect, describe, JSON, flags, skill | §6 of the review; F-37, F-50, F-56, F-58, F-59 | M |
| 6 | Remote GeoParquet and Overture | §4 of the review; F-52 | L |
| 7 | Showcase examples as tested recipes | §8 of the review | M |

Sizes are one-engineer estimates: S up to half a day, M one to two days, L three to five
days, XL more than a week. They are estimates from reading the code, not measurements.

The complete finding-to-work-item map is in §11.

## 2. What v1.2.0 changes (verified)

The repository pins `relate-wire` at rev `43a395c` (v0.16.1). The latest release is v1.2.0
(2026-11-20, tag commit `e0ea5364`). I diffed the wire kit and the extension spec between the
two, then trialled the upgrade in a scratch copy against the installed v1.2.0 binary.

| Change in v1.2.0 | Effect here |
| --- | --- |
| **A `per-batch` session has no whole-run stream cap** (ADR-0598). The 128 MiB cap now applies to `whole-import` only. A per-batch session is bounded by the per-call caps (1000 rows, 8 MiB) and the store's live-graph limit | The largest single change to this plan. Every package here is `per-batch`, so the "multi-session city-scale job" (F-36) disappears, and the budget stop that triggered F-06 and F-30 no longer fires. See below for what does not go away |
| `McpChild::stdio()` and `McpChild::new()` are gone. `McpChild::start(input, out, name, version)` is now the only constructor and returns `(child, facts, envelope)` | Two call sites in `crates/relate-geo-child/src/session.rs` (lines 57 and 395). Nothing else fails to compile |
| `write_cypher` results carry `counts` (`nodes_created`, …) and `storeRemainingBytes`. The kit's `write_rows` discards both | Phase 1 calls `write_cypher` directly so summaries come from the host's counters, not from the child's plan |
| `relate query --mode json` prints `{"data":[…],"planCache":…,"timings":…}`. `jsonl` prints one row object per line; `envelope` adds `columns` and `columnTypes`. The telemetry notice goes to stderr | The e2e harness slices from the first `[` and fails on all 10 tests. One function to fix |
| Release binaries are published per platform (`relate-linux-amd64`, `relate-darwin-arm64`, …) and tags exist | CI can install a pinned host in seconds. The "upstream has no tags yet" note in `Cargo.toml` and `AGENTS.md` is obsolete |
| Manifest schema, the five tools, protocol revision `2025-06-18` | Unchanged. All seven manifests pass `relate extension check` on v1.2.0 as they are |
| Flag grammar: booleans are bare flags; `--flag=value` is not accepted | Unchanged. F-37 and F-56 still reproduce on v1.2.0 and are fixed on this side (Phase 5) |
| Store sidecar directory renamed `.cypherlite/` to `.relate/` | No effect. The child never sees a store path |
| Workspace `rust-version` is 1.88 | Declare the same in this workspace |

### The budget, precisely

`Session` builds its own byte budget from `facts.caps.max_stream_bytes` regardless of commit
policy (`session.rs:59,74`). On a v1.2.0 host that cap is not enforced for these packages, so
the child is stopping itself at a limit that no longer exists.

I confirmed this with the Portland places extract on v1.2.0, with the child budget lifted in
the scratch copy:

| Run | Before | After lifting the child budget |
| --- | --- | --- |
| `geo-enrich --from Place --predicate dwithin --distance-m 100 --props distanceM` | Would stop at roughly 545,000 relationships (the 300 m run in the review did) | 958,486 relationships in one session, 90 s, 509 MB peak RSS |

What this does **not** fix:

- The summary still printed "wrote 1916972" for 958,486 relationships (F-07).
- Statuses are still discarded in a dozen places. They will now only matter when the store's
  capacity runs out or a write fails, which makes the bug rarer and worse (F-06, F-08).
- Readers still materialise whole sources (F-35). With no stream cap, memory is the binding
  limit, so Phase 3 matters more, not less.
- Explicit windows (`--limit`, `--offset`, `--max-rows`) are still how a user bounds a run,
  and their continuation logic is still wrong (F-31, F-32, F-33).

## 3. Decisions for the owner

These change the design. Each has a recommendation; the plan assumes it.

> **Recorded as ADRs, 2026-11-21.** The owner accepted all eight recommendations. D1 to D8
> are [ADR 0002](docs/adr/0002-released-binary-as-reference-host.md) to
> [ADR 0009](docs/adr/0009-validated-where-fragments.md), in order; the ADRs are the
> record from here on. See [docs/adr](docs/adr/README.md).

| # | Decision | Recommendation |
| --- | --- | --- |
| D1 | Reference host for e2e: the released binary or a source checkout? | The released v1.2.0 binary, pinned by one variable in CI and resolved from `RELATE_BIN` or `PATH` locally. Drop the hardcoded `/Users/lyonwj/…` path |
| D2 | Byte budget: keep, or replace with a store-capacity guard? | Replace. Delete `relate_geo::budget::Budget`; stop cleanly when `storeRemainingBytes` falls under a headroom. This amends plan §3.3 and the `AGENTS.md` rule "stop cleanly at the stream budget" |
| D3 | `SEGMENT` direction contract | One relationship per traversable direction, with per-mode flags on each. `(a)-[:SEGMENT]->(b)` then means "you can travel a to b", which keeps plain Cypher traversals correct. Details in W4.1 |
| D4 | Label collision: `Route` is both a GTFS route and a computed path | Keep `Route` for GTFS. Rename the `geo-route` output to `RoutePath` |
| D5 | Overture connectors: `Connector` only, or also `Junction`? | Write both labels, so every routing default and recipe works on either source |
| D6 | TLS for remote reads. `object_store` over HTTPS pulls in `rustls` with `ring`, which is C and assembly. `AGENTS.md` allows only pure Rust plus bundled SQLite | Allow it as a second named exception, behind a `remote` cargo feature. The alternatives are plain HTTP to S3 (no integrity) or no remote reads |
| D7 | Versioning. Winding normalisation changes stored `geom` and `areaM2`; the network contract changes relationship keys | Nothing is tagged yet. Land Phases 1 to 4 before the first release tag and ship it as 0.2.0 with a "re-import" note, rather than calling it a convention major |
| D8 | Raw `--where` fragments are spliced into read statements, against the "values travel as parameters" rule | Keep the feature (it is the only way to filter), reject fragments containing `;`, comments or write keywords, and say so in `AGENTS.md`. The host's `read_cypher` guard already refuses non-reads |

## 4. Phase 0: move to relate v1.2.0

**Goal:** the workspace builds against the v1.2.0 wire kit, CI runs a pinned v1.2.0 host, the
e2e suite is green, and the session layer stops enforcing a cap the host no longer has.

| ID | Change | Where | Size |
| --- | --- | --- | --- |
| W0.1 | Pin `relate-wire = { git = "…/relate.git", tag = "v1.2.0" }`; `cargo update -p relate-wire`. The lockfile changes two lines (0.16.1 → 1.2.0, `e0ea5364`). Add `rust-version = "1.88"` to `[workspace.package]` | `Cargo.toml`, `Cargo.lock` | S |
| W0.2 | Replace `McpChild::stdio()` + `child.start()` and `McpChild::new()` + `child.start()` with `McpChild::start(input, out, name, version)` | `crates/relate-geo-child/src/session.rs:57-58`, `:395-396` | S |
| W0.3 | Parse the JSON object and return its `data` array; fail with the raw output in the message if the shape differs. Run `relate telemetry off` once in `Env::new` so test runs send nothing | `tests/e2e/src/lib.rs:108-125` | S |
| W0.4 | Resolve the host from `RELATE_BIN`, then `relate` on `PATH`. Read `relate --version` and skip with a clear message below 1.2.0. Remove the hardcoded checkout path (D1) | `tests/e2e/src/lib.rs:4-11` | S |
| W0.5 | Frame the write limit from the commit policy: none under `per-batch`. Then replace the byte budget with a capacity guard (D2): read `storeRemainingBytes` from each write result and stop cleanly under a 64 MiB headroom. Rename `WriteStatus::BudgetExhausted` to `CapacityExhausted`. Refuse to start under `whole-import`, which `AGENTS.md` forbids anyway | `session.rs`, `crates/relate-geo/src/budget.rs` (keep `Pager`, `row_bytes`; delete `Budget`, `HEADROOM_BYTES`, `call_cost`) | M |
| W0.6 | CI: one `RELATE_VERSION: v1.2.0` variable. Both `extension-check` and `e2e` download the matching release binary, `chmod +x`, put it on `PATH` and print `relate --version`. Stop cloning and building relate from `HEAD`. Add the same install step to the `smoke` job in `release.yml`, which currently calls `relate` without installing it | `.github/workflows/ci.yml`, `release.yml` | S |
| W0.7 | A scheduled, non-blocking job that runs the e2e suite against the latest relate release, so the next drift is seen the day it happens | `.github/workflows/ci.yml` | S |
| W0.8 | Docs: the pins section of `AGENTS.md`, the comment above the pin in `Cargo.toml`, `README.md:98`, "v0.16.1+" in `docs/recipes/buildings-and-zoning.md`, the `serverInfo` version in the session test fixture. Add a dated amendment note at the top of `relate-spatial-t3-implementation-plan.md` for §3.3 instead of rewriting it | as listed | S |

**Verified in the scratch trial (W0.1 to W0.3 applied):**

- `cargo check --workspace --all-targets`: clean. `cargo clippy … -D warnings`: clean.
  `cargo fmt --check`: clean.
- `cargo test --workspace --exclude e2e`: 124 passed.
- `relate extension check` on v1.2.0: 7 of 7 pass (`initialize: ok (MCP 2025-06-18, server
  relate 1.2.0)`).
- `RELATE_BIN=~/.local/bin/relate cargo test -p e2e`: 10 passed, 1 ignored (the
  network-gated OSM test).

With the first half of W0.5 added (limit framed from the policy), one unit test fails as it
should: `session::tests::write_budgeted_stops_cleanly_at_the_cap` asserts the old stop.
Replace it with two tests: a per-batch session writes past `maxStreamBytes`, and a session
stops with `CapacityExhausted` when a write result reports `storeRemainingBytes` under the
headroom.

The trialled diff (W0.1 to W0.3 and the first half of W0.5) is saved at
`/private/tmp/claude-502/-Users-lyonwj-github-johnymontana-spatially-relate/cd8f7413-fd40-4108-af1a-f2c6c83b963c/scratchpad/phase0-upgrade-v1.2.0.patch`.
`git apply --check` accepts it against `d76f9ac8`. That directory is temporary; the diff is
small enough to retype from the table above.

**To confirm while doing W0.6:** whether the CI runner can fetch `relatedb/relate` release
assets and the git dependency without a token. Both worked from this machine, which has
GitHub credentials configured.

**Exit gate:** CI green on a pinned v1.2.0 host in all four jobs; the 100 m proximity join on
the Portland places extract writes all 958,486 relationships in one session.

## 5. Phase 1: every run reports what it actually did

**Goal:** no package can print a number it did not get from the host, discard a write status,
or point at something that does not exist.

### 5.1 Session layer

| ID | Change | Where | Closes |
| --- | --- | --- | --- |
| W1.1 | `Session::write` calls `write_cypher` per chunk itself and returns `WriteReport { rows_sent, counts, status }`, summing the host's `counts` across chunks. Mark `WriteReport` and `WriteStatus` `#[must_use]`, and add `#![deny(unused_must_use)]` to every package crate, so a discarded status does not compile | `relate-geo-child/src/session.rs` | F-06, F-08 |
| W1.2 | A `Run` accumulator owned by the session: named phases (`nodes`, `edges`, `transfers`, …), each with rows sent, nodes and relationships created, properties set; warnings; elapsed time; final status `complete`, `window`, `capacity` or `failed` | new `relate-geo-child/src/run.rs` | F-07 |
| W1.3 | `Run::finish` is the only way to end a run. It writes the `GeoImportRun` node and calls `report_output` from the same struct, so the prose, the JSON and the stored record cannot disagree | `run.rs`; every package's tail | F-07 |
| W1.4 | `GeoImportRun` gains `key` (a run id), `status`, `args` (the full envelope as a JSON string), `toolVersion`, `hostVersion`, `startedAt`, `elapsedMs`, per-phase counts and `warnings`. Additive, so a minor convention change. Write it on failure too, while the session is still alive | `statements.rs` (`record_run`), `docs/conventions.md` | §6.3 item 4 |
| W1.5 | `--json` on every package: `report_output.text` becomes the single-line JSON summary. Without the flag the prose is rendered from the same struct and ends with `run: <key>` | all manifests and envelopes | §6.3 item 1 |
| W1.6 | One `continuation(name, envelope, next_offset)` helper that re-serialises every non-default flag and the positional, shell-quoted. Replace the three hand-written format strings | `relate-geo-child`; `geo-import/src/lib.rs:334-338`, `gtfs-to-graph/src/lib.rs:846-850`, `osm-to-graph` | F-31 |

Summary wording distinguishes rows merged from rows created, since a re-run legitimately
creates nothing: `merged 19,689 rows into :Place (19,689 created)`.

### 5.2 Per-package fixes that fall out

| ID | Change | Where | Closes |
| --- | --- | --- | --- |
| W1.7 | Delete `stop_status`; report from `WriteReport`. Transportation reports segments and connectors separately | `overture-to-graph/src/lib.rs:176-181`, `theme/transportation.rs` | F-07 |
| W1.8 | Count an undirected pair once in `pairs_outcome` and in the dry run | `geo-enrich/src/lib.rs` | F-07 |
| W1.9 | Check the status of every write in `run_dwithin`, `run_knn`, `run_h3`; on a non-`Done` status stop and report the rows actually written | `geo-enrich/src/lib.rs:446,511,607,627` | F-06 |
| W1.10 | Check the status of the `TRANSFER`, `WALK`, `StopTime` and `AT` writes | `gtfs-to-graph/src/lib.rs:709-750` | F-08 |
| W1.11 | Feature-level error policy. Default: skip the feature, count it, list the first five in `warnings`, finish with status `complete` and a non-zero `skipped`. `--strict` aborts on the first. Either way the run record is written | `geo-import/src/lib.rs:215-249`, all readers | F-34 |
| W1.12 | Write `docs/recipes/overture.md` (the DuckDB remote-extract route from §4.3 of the review) so the refusal message stops pointing at a missing file. Correct the "row-group skipping" claim in the `overture-to-graph` README until Phase 3 makes it true | docs | §4.1 |
| W1.13 | Remove or implement each declared-but-inert flag. Remove now: `geo-import --layer-node`, `osm-to-graph --tags`. Keep and implement later, but refuse with "not implemented yet" until then: `overture-to-graph --release` (Phase 6) and `--connect-places` (Phase 4), `geo-export --props` (Phase 4) | manifests, envelopes | F-50 |

### 5.3 Tests

- **Summary equals store.** One e2e helper, `assert_summary_matches_store(env, store,
  summary_json)`, which compares every phase count with `MATCH … RETURN count(*)`. Call it
  after every run in every e2e test.
- **Small-capacity run for every package.** Trip the guard mid-run; assert status
  `capacity`, a true count, and that a second run with more room completes to the same store
  as an uninterrupted run. v1.2.0 accepts the global `--logical-graph-size-limit` before
  `run`; confirm it reaches the handshake's `storeLimitBytes`. If it does not, script
  `storeRemainingBytes` through the fake-host seam in the session tests instead.
- **Manifest and envelope agree.** A unit test per package that loads
  `package/extension.json` and checks every flag name maps to an envelope field
  (`#[serde(deny_unknown_fields)]` on the envelope), and the reverse.
- **Continuation round trip.** Run with `--limit`, paste the printed command until
  `nextOffset` is null, and compare the store with a single unwindowed run. Use non-default
  `--key`, `--srid` and `--bbox` so a dropped flag changes the result.

**Exit gate:** on the Portland extracts and the TriMet feed, every number in every summary
matches the store. The review's F-06, F-07 and F-08 reproductions print correct counts.

## 6. Phase 2: kernel and import correctness

**Goal:** the P0 findings in the kernel, CRS handling and `geo-import` are fixed, each behind
a test that fails on the current code.

| ID | Change | Where | Closes |
| --- | --- | --- | --- |
| W2.1 | A symmetry table for predicates. Symmetric (`intersects`, `touches`, `overlaps`, `crosses`, `equals`, `dwithin`): on a self-join evaluate each unordered pair once and write one relationship, low key to high key. Asymmetric (`within`, `contains`, `covers`, `knn`): evaluate both orders and write each true direction. `--directed` only affects the symmetric set | `geo-enrich/src/lib.rs:383-397`, `relate-geo/src/predicate.rs` | F-01 |
| W2.2 | Reserved property names: `key`, `loc`, `geom`, `geomType`, `bbox`, `lengthM`, `areaM2`, `perimeterM`, `sourceSrid`, and `h3r*`. A source column with one of these names is renamed `src_<name>` and noted in `warnings`. Independently, reorder the statement so reserved properties are set after `n += row.props` | `relate-geo-child/src/statements.rs:34-35`, a shared `sanitize_props` in `relate-geo` | F-02 |
| W2.3 | Index points on the unit sphere: a 3-D R-tree over ECEF coordinates. Chord distance is monotone in great-circle distance, so nearest-neighbour order is exact at any latitude and across the antimeridian. `dwithin` uses the chord for `d`. Geodesic distance is computed only for the value written | `relate-geo/src/index.rs:70-76` | F-03, F-54 (part) |
| W2.4 | Normalise ring orientation on ingest (exterior counter-clockwise, holes clockwise, per RFC 7946) with `geo::Orient`, before measuring and before writing `geom`. Measure each ring's unsigned geodesic area with the smaller-of-the-two rule and subtract holes. Refuse non-finite coordinates and latitudes outside ±90 as feature errors (W1.11) | `relate-geo/src/measure.rs:44-49`, `model.rs` | F-04 |
| W2.5 | Replace the Visvalingam call with Douglas-Peucker on coordinates projected to a local metric frame, so the tolerance is a length in metres. Guards: keep the original if the result has fewer than four ring points, is invalid, or changes area by more than 5%. `--max-vertices` escalates the tolerance by doubling under the same guards and records a warning when it gives up | `relate-geo/src/simplify.rs:23-29` | F-05 |
| W2.6 | Convert degrees to radians before `proj4rs` for geographic sources and back after. Add EPSG 4269 and 4267 round-trip tests | `relate-geo/src/crs.rs:35-43` | F-14 |
| W2.7 | Parse `.prj` structurally: use an `AUTHORITY` code when present; otherwise read the top-level keyword (`PROJCS` before `GEOGCS`) and convert WKT1 to a proj string. Evaluate the pure-Rust `proj4wkt` crate for this. An unrecognised `.prj` is an error that tells the user to pass `--srid`; it is never treated as lon/lat | `crs.rs:148-169`, `relate-geo-io/src/shapefile.rs:40` | F-15 |
| W2.8 | Reproject first, clip second. For a cheap pre-filter, transform the densified bbox into the source CRS and test that; the exact test runs on reprojected coordinates | `geo-import/src/lib.rs:209-220` | F-16 |
| W2.9 | One `ReadOptions { key, props, layer, columns… }` passed to every reader. Key extraction and the `--props` filter move out of the readers into `geo-import`, in that order, so the key column is never filtered away first | `geo-import/src/lib.rs:164-178`, all of `relate-geo-io` | F-20 |
| W2.10 | Content-hash key over label, canonical geometry (after W2.4, rotated to start at the smallest vertex) and sorted properties. On a collision inside one run append an ordinal and warn | `relate-geo/src/model.rs:36-45` | F-21 |
| W2.11 | CSV typing: the key column is always a string; a column is numeric only if every value round-trips (`"02134"` does not). `--types col:string,col:int` overrides | `relate-geo-io/src/csv_wkt.rs:216-229` | F-22 |
| W2.12 | `sharedBoundaryM` from an overlay of the two boundaries in a local metric frame, with one `--tolerance-m` (default 0.05) used for both `touches` and the shared length. Needs a half-day spike first: confirm `geo`'s line overlay copes with unmatched vertices along a shared edge | `relate-geo/src/predicate.rs:217-218` | F-23 |
| W2.13 | WKB hardening: check each count against the remaining bytes before allocating; cap GeometryCollection depth at 32; accept EWKB (SRID flag); turn the GeoPackage `unwrap` into a feature error | `relate-geo-io/src/wkb.rs:84-170`, `geopackage.rs:122` | F-40 |
| W2.14 | Antimeridian: split a bbox that crosses ±180 into two for index queries; compute centroids on the sphere. Replace the O(n²) path in the mesh builder and keep duplicate points as coincident nodes | `relate-geo/src/index.rs`, `model.rs`, `mesh.rs:30-32` | F-54 |

**New fixtures** (`fixtures/adversarial/`): a clockwise square; a counter-clockwise square
with a clockwise hole; nested squares in one layer; three points at 60°N; a file with a `key`
column; a UTM shapefile and a State Plane shapefile with `.prj`; a NAD83 lon/lat CSV; a CSV
with leading-zero ids; truncated and oversized-count WKB; a polygon crossing the antimeridian.

**Property tests** (`proptest`, dev-dependency only, pure Rust): area is invariant under ring
reversal and rotation; kNN from the index equals brute-force geodesic kNN for random points
at random latitudes; simplification never changes area by more than the guard; WKB decoding
never panics on arbitrary bytes.

**Exit gate:** every F-01 to F-05 and F-14 reproduction in §9 of the review gives the right
answer. Total building area on the Portland extract changes by less than 1% under
`--simplify-m 1`.

## 7. Phase 3: scale

**Goal:** memory is bounded by the batch, not the source; windows are global; an interrupted
run resumes where it stopped.

| ID | Change | Where | Closes |
| --- | --- | --- | --- |
| W3.1 | `FeatureSource` becomes a true iterator for every reader. GeoParquet yields batch by batch; shapefile, FlatGeobuf, GeoPackage and GPX read record by record | `relate-geo-io` | F-35 |
| W3.2 | GeoParquet: prune row groups on the covering `bbox` column statistics, project only the needed columns with a `ProjectionMask`, accept `float` and `double` covering fields, and report row groups read against total in the summary. Pure `parquet` crate, no new dependency. This is also the prerequisite for Phase 6 | `relate-geo-io/src/geoparquet.rs:194-352` | F-35, §4.1 |
| W3.3 | Overture windows are global across part files: one running row offset, one `nextOffset`. Accept a directory or a glob | `overture-to-graph/src/theme.rs:22-48` | F-32 |
| W3.4 | Overture transportation honours `--bbox`, `--max-rows` and `--offset`, streams segments, and passes WKB as bytes | `theme/transportation.rs:102-225` | F-35, F-50 |
| W3.5 | OSM in two passes. Pass 1 counts node references over all selected ways and fixes the junction set globally. Pass 2 emits windows against that set. `nextOffset` is a way ordinal and nothing else | `osm-to-graph/src/build.rs:213-230`, `lib.rs:337-365` | F-17, F-33 |
| W3.6 | GTFS streams `stop_times.txt` grouped by trip. If the file is not grouped, fall back to an on-disk sort in a temp directory rather than holding every row | `gtfs-to-graph/src/lib.rs` | F-35 |
| W3.7 | `geo-enrich` cursor: `--from-offset` and `--from-limit` over the from-side ordered by node id, with `nextOffset` in the run record. A plain re-run is already correct after Phase 0 (MERGE is idempotent); the cursor is what makes a bounded window or a capacity stop resumable without redoing work. Add `--bbox` on the from-side to satisfy the `AGENTS.md` rule | `geo-enrich/src/lib.rs`, manifest | F-30 |
| W3.8 | Address relationship endpoints by node id (already read while paging) instead of by 36- to 64-character key. Spike first: confirm with `PROFILE` on v1.2.0 that `WHERE id(a) = row.a` is a direct lookup | `statements.rs`, `geo-enrich` | F-36 (bytes, speed) |

**Benchmarks, recorded in `docs/benchmarks.md` and re-run before each release:**

| Workload | Today | Target |
| --- | --- | --- |
| TriMet GTFS, full import, one session | 221 s, 2.68 GB RSS, 55% of `NEXT_STOP` written | Complete, under 500 MB RSS |
| Portland places, `dwithin` 100 m (958,486 relationships) | 90 s, 509 MB (trial build) | Under 45 s |
| Overture division file, clipped scan of 4.7 M rows | 2.9 s, 65 MB | Under 1 s with pruning |
| Portland buildings, 13,043 polygons | 1 to 3 s | No regression |

**Exit gate:** the benchmarks meet their targets; an OSM import split into four `--max-ways`
windows produces the same graph as one run (same node, relationship and junction counts).

## 8. Phase 4: one network contract

**Goal:** OSM, Overture and GTFS write the same shapes, and `geo-route` reads exactly those.

### 8.1 The contract (W4.1)

Add a "Network" section to `docs/conventions.md`:

- **Nodes:** `:Junction` with `key` and `loc`. Overture connectors are `:Connector:Junction`
  (D5).
- **Arcs:** `(a:Junction)-[:SEGMENT]->(b:Junction)` exists for each direction of travel that
  any mode may use (D3). Key `<source id>/<piece>/f` or `/r`.
- **Arc properties:** `lengthM`; `class`; `subtype` (`road`, `rail`, `water`); `foot`, `bike`
  and `car` booleans for that direction; `maxspeedKph` when known; `name`; `sourceKey`.
  A one-way street has a reverse arc with `car: false, foot: true`.
- **Profiles:** `walk`, `bike`, `drive` are filters over those booleans plus default speeds
  by `class`. They live in one table in `relate-geo`, used by every importer and the router.
- **Results:** every route, isochrone and cost carries `profile`, `weight` (`distance` or
  `time`) and `unit` (`m` or `s`).

### 8.2 Work items

| ID | Change | Where | Closes |
| --- | --- | --- | --- |
| W4.2 | Overture transportation writes both arcs per the contract, derives mode flags from `access_restrictions` and `class`, keeps `subtype` and filters to `road` by default (`--subtypes`), and keeps `names.primary`, `speed_limits`, `road_surface` | `theme/transportation.rs` | F-09 |
| W4.3 | OSM writes the same properties; `oneway=-1` swaps endpoints as well as geometry; access tags (`access`, `foot`, `bicycle`, `motor_vehicle`, `private`) and all `maxspeed` forms go through the shared profile table | `osm-to-graph/src/lib.rs:386-419` | F-18, F-55 |
| W4.4 | `--weight time`: seconds from `lengthM` and the profile speed, capped by `maxspeedKph`. An unknown weight property is an error, not an empty graph. A* uses haversine divided by the profile's top speed for time, and 0.995 × haversine for distance; fall back to Dijkstra for a custom weight | `geo-route/src/lib.rs:197-215`, `relate-geo/src/network.rs` | F-10, F-25 |
| W4.5 | Nearest-facility searches on the reversed graph from the facilities, so the cost is place to facility, the direction of the edge written | `relate-geo/src/network.rs:150-153` | F-25 |
| W4.6 | Every statement takes the node label as a parameter to `ident()`. `REACHABLE` points at the band's `:Isochrone` node | `geo-route/src/cypher.rs:24-48`, `lib.rs:492-501` | F-13 |
| W4.7 | Result keys carry origin, destination, profile, weight and band. `--replace` deletes earlier results for the same origin and profile. Nearest-node and nearest-facility edges are deleted for the affected from-nodes before the new ones are written. Rename the output label to `RoutePath` (D4) | `geo-route` | F-38, F-57 |
| W4.8 | Snapping through the Phase 2 index: nearest segment, not nearest node; `--max-snap-m` (default 250) with unsnapped features counted in `warnings`; by default only the largest connected component is a snap target. Implements `overture-to-graph --connect-places` on the same code | `geo-route`, `relate-geo` | F-53, F-50 |
| W4.9 | Isochrone origins from a label (`--origins-from Place --origins-where …`), one band set per origin, so the scorecard showcase is one invocation | `geo-route` | §8.2 of the review |
| W4.10 | Turn restrictions, step 1: store `NO_*` and `ONLY_*` as distinct types with `via`, skip conditional restrictions with a warning, default `--turn-restrictions` off and label it experimental. Step 2 (separate, L): edge-based search in the router that honours them | `osm-to-graph`, `geo-route` | F-19 |
| W4.11 | The GeoParquet reader keeps nested columns: structs, lists and maps become JSON values instead of being dropped | `relate-geo-io/src/geoparquet.rs:194-229` | F-11 |
| W4.12 | Overture places: flatten `names.primary` to `name`, `categories.primary`, `basic_category`, first address (`freeform`, `locality`, `region`, `postcode`, `country`), `brand.names.primary`, first website and phone, `confidence`, first `sources.dataset`. `--raw-props` keeps the rest as JSON strings. Same treatment for buildings (`names`, `height`, `num_floors`, `class`, `subtype`) | `overture-to-graph/src/theme.rs` | F-11 |
| W4.13 | Overture divisions: read `type=division_area` for polygons (it carries `division_id`, `subtype`, `class`, `country`, `region`, `names`; schema checked on the 2026-11-18.0 extract) and attach them to `:Division` nodes; write `PART_OF` from `parent_division_id`. For a parent outside the window, create a stub node flagged `stub: true`. Check whether the division `hierarchies` column can name those stubs | `theme.rs` | F-12 |
| W4.14 | GTFS correctness: blank `arrival_time`/`departure_time` are interpolated between timed stops; blank coordinates are allowed for non-stop `location_type`s; read `transfers.txt`, `frequencies.txt`, `parent_station` (`PART_OF`) and keep `service_id` | `gtfs-to-graph/src/lib.rs:199-273` | F-39, F-51 |
| W4.15 | GTFS shape: `NEXT_STOP` becomes one relationship per route, direction and stop pair with `trips`, `minSeconds`, `medianSeconds` and `headwaySeconds`. Per-trip detail moves to `--time-expanded`, which now writes a connected graph: `RIDE` along a trip, `WAIT` between consecutive departures at a stop, `TRANSFER` with a minimum transfer time | `gtfs-to-graph` | F-51 |
| W4.16 | `geo-route --mode transit`: earliest arrival by connection scan over the time-expanded graph, with walking legs from `WALK` edges | `geo-route` | F-51, §8.10 |
| W4.17 | `geo-export` writes all scalar properties (or the `--props` subset), exports `loc`-only labels as points, and can export relationships with geometry as lines | `geo-export/src/lib.rs:130-146` | F-24 |
| W4.18 | OSM and GTFS nodes go through the shared feature-row builder so they carry the full convention; `sourceSrid` is written only when the source was not 4326 | `osm-to-graph`, `gtfs-to-graph` | F-57 |

W4.10 step 2 and W4.16 are the two large items. Both are separable; the phase's exit gate
does not depend on them.

### 8.3 Tests

- A 12-node hand-built network fixture with a one-way street, a footpath, a private road and
  a rail line, written in both OSM PBF and Overture GeoParquet form. The two imports must
  produce isomorphic `SEGMENT` graphs, and each profile must reach exactly the expected set.
- Finish `tests/e2e/tests/osm_real.rs` (its routing assertion is currently `let _ = rows;`).
- A small OSM extract committed under `fixtures/` with ODbL attribution, so the network test
  does not depend on a download. The Geofabrik server refused this review's automated client;
  CI should not rely on it.
- A synthetic GTFS feed with blank times, a frequency-based trip, a transfer and a parent
  station; assert one known earliest-arrival answer.
- Export round trip with properties: import, export, re-import, compare property maps.

**Exit gate:** §8.1 of the review runs as written with no reverse-edge workaround and no
`--node-label`; places have names; an isochrone from Pioneer Courthouse Square reaches the
same 3,061 junctions at 800 m that the workaround produced.

## 9. Phases 5 to 7

### 9.1 Phase 5: agent surface

| ID | Change | Closes |
| --- | --- | --- |
| W5.1 | New package `geo-inspect <file-or-url>`: format, layers, CRS and how it was detected, feature count, extent, columns with types and null rates, geometry types, an estimate of rows and bytes to import. Read-only; `--json` | §6.3 item 2 |
| W5.2 | New package `geo-describe`: labels that follow the convention with counts and extents, relationship types with the run that wrote each, index status, the last runs and any with status other than `complete` | §6.3 item 3 |
| W5.3 | Negative bare flags for default-true booleans: `geo-route --no-write`, `osm-to-graph --no-simplify`, `geo-import --no-point-index`. The positive flags stay declared and harmless | F-37 |
| W5.4 | A "flags" note in every README: booleans are bare; `--flag value`, never `--flag=value`; a value starting with `-` is fine after a space. File two upstream requests (`=` form; negatable booleans). Neither blocks anything here | F-56 |
| W5.5 | Bring `AGENTS.md` and the code back into agreement: move the three `cypher.rs` files' statements into `statements.rs` submodules; validate `--where` fragments (D8); every package either accepts `--bbox`/`--limit`/`--offset` or is listed as an exception with the reason | F-58 |
| W5.6 | A skill at `skills/spatially-relate/SKILL.md`: the convention in one page, a table from question type to package and predicate, the inspect → import → dry-run → enrich → query loop, the Overture recipe, how to read a JSON summary and a run record, and known limits. Install instructions in the README | §6.3 item 5 |
| W5.7 | Docs pass: root README layout, the `geo-import` format list, a `gtfs-to-graph` README, the multimodal recipe rewritten from a real TriMet run | F-59 |

The review also proposed a session driver that re-invokes a package until `nextOffset` is
null. Phase 0 removes the reason for it; a three-line shell loop in the skill covers the
remaining case of explicit windows.

**Exit gate:** an agent given only the skill and the CLI completes the §8.1 walk-shed task on
a city it has not seen, with no human correction, and its reported numbers match the store.

### 9.2 Phase 6: remote GeoParquet and Overture

| ID | Change |
| --- | --- |
| W6.1 | A `remote` cargo feature in `relate-geo-io`: `object_store` (S3 anonymous, HTTPS, Azure) with the `parquet` async reader on a current-thread runtime. Depends on D6 |
| W6.2 | `Source::{Local, Remote}` behind the W3.1 iterator. Remote reads fetch the footer, prune row groups with W3.2, then issue range requests for the projected columns of the surviving groups, a few at a time |
| W6.3 | `overture-to-graph --release <id or latest> --theme … --bbox …` with no path: list the bucket to resolve the release and the part files. A remote read without `--bbox` is refused unless `--all` is passed |
| W6.4 | `geo-import` and `geo-inspect` accept `s3://`, `https://`, a directory or a glob |
| W6.5 | The summary reports bytes fetched, requests made and row groups read against total |
| W6.6 | True geometry distance for `dwithin` and `knn` between non-point geometries (point to line, line to polygon), using the W2.3 index for candidates and exact distance for the answer. Listed here because it is the other missing capability, not because it depends on remote reads |

Targets, from the DuckDB timings in the review: Portland places in under 10 s (DuckDB 3.9 s),
buildings in under 60 s (30 s), segments in under 30 s (12 s). Tests: pruning and projection
are unit-tested on local files in W3.2; one network-gated e2e reads a real Overture bbox.

**Exit gate:** `relate run overture-to-graph --theme places --bbox <Portland> -d ./pdx`, with
nothing downloaded beforehand, imports 19,689 named places inside the target time.

### 9.3 Phase 7: showcases as tested recipes

Each showcase from §8 of the review becomes a recipe under `docs/recipes/` plus a script
under `examples/` that a network-gated CI job runs and checks against recorded numbers.

| Showcase | Ready after | Recipe |
| --- | --- | --- |
| 8.8 H3 fusion lattice | Phase 1 | `h3-fusion.md` |
| 8.4 Redistricting dual graph from Census TIGER | Phase 2 | `redistricting.md` |
| 8.3 Single-egress neighbourhoods | Phase 3 | `single-egress.md` |
| 8.1 Walk-shed profile from Overture | Phase 4 | `walkshed.md` |
| 8.5 Administrative containment | Phase 4 | `containment.md` |
| 8.7 POI conflation | Phase 4 | `conflation.md` |
| 8.2 Fifteen-minute-city scorecard | Phase 4 (W4.9) | `fifteen-minute-city.md` |
| 8.9 GPS traces on the street network | Phase 4 (W4.8), plus keeping GPX track segments separate | `gps-traces.md` |
| 8.10 Earliest arrival, walking plus transit | Phase 4 (W4.16) | `multimodal.md`, rewritten |
| 8.11 Agent transcript: "where should the next clinic go?" | Phase 5 | `agent-clinic-siting.md`, with the recorded transcript |
| 8.6 Overture release diff by GERS id | Phase 6 | `release-diff.md` |

## 10. Tests and CI across all phases

| Layer | What changes | When |
| --- | --- | --- |
| Host pin | One `RELATE_VERSION`; release binary in every job that calls `relate`; scheduled run against the latest release | Phase 0 |
| e2e harness | Correct JSON parse; host from `RELATE_BIN` or `PATH`; version gate; telemetry off | Phase 0 |
| Summary equals store | Helper called after every run in every e2e test | Phase 1 |
| Capacity stop | One test per package with a small store limit | Phase 1 |
| Manifest equals envelope | One unit test per package | Phase 1 |
| Adversarial fixtures and property tests | The §6 list | Phase 2 |
| Window equivalence | Windowed import equals single run, for every importer | Phase 3 |
| Cross-source network isomorphism | The 12-node fixture in OSM and Overture form | Phase 4 |
| Network-gated suite | Overture extract, TriMet feed, the recipes. Scheduled weekly and on demand, never blocking a pull request | Phases 4 to 7 |
| Benchmarks | `docs/benchmarks.md`, re-run before each release | Phase 3 onward |

Data licences to respect when committing fixtures: Overture places are CDLA-Permissive 2.0;
Overture buildings and transportation derive from OpenStreetMap and are ODbL, as is any OSM
extract. Keep committed extracts small and add an attribution file beside them.

## 11. Finding to work-item map

| Finding | Work item | Finding | Work item |
| --- | --- | --- | --- |
| F-01 | W2.1 | F-30 | W0.5, W3.7 |
| F-02 | W2.2 | F-31 | W1.6 |
| F-03 | W2.3 | F-32 | W3.3 |
| F-04 | W2.4 | F-33 | W3.5 |
| F-05 | W2.5 | F-34 | W1.11 |
| F-06 | W0.5, W1.1, W1.9 | F-35 | W3.1, W3.2, W3.4, W3.6 |
| F-07 | W1.2, W1.3, W1.7, W1.8 | F-36 | W0.5, W3.8 |
| F-08 | W1.1, W1.10 | F-37 | W5.3 |
| F-09 | W4.1, W4.2 | F-38 | W4.7 |
| F-10 | W4.4 | F-39 | W4.14 |
| F-11 | W4.11, W4.12 | F-40 | W2.13 |
| F-12 | W4.13 | F-50 | W1.13, W3.4, W4.8, W4.17, W6.3 |
| F-13 | W4.6 | F-51 | W4.14, W4.15, W4.16 |
| F-14 | W2.6 | F-52 | W6.6 |
| F-15 | W2.7 | F-53 | W4.8 |
| F-16 | W2.8 | F-54 | W2.3, W2.14 |
| F-17 | W3.5 | F-55 | W4.3 |
| F-18 | W4.3 | F-56 | W5.4 |
| F-19 | W4.10 | F-57 | W4.7, W4.18 |
| F-20 | W2.9 | F-58 | W5.5 |
| F-21 | W2.10 | F-59 | W5.7, W1.12 |
| F-22 | W2.11 | e2e and CI drift | W0.3, W0.4, W0.6, W0.7 |
| F-23 | W2.12 | Remote GeoParquet (§4) | W1.12, W3.2, W6.1 to W6.5 |
| F-24 | W4.17 | Agent recommendations (§6.3) | W1.4, W1.5, W5.1, W5.2, W5.6 |
| F-25 | W4.4, W4.5 | Showcases (§8) | Phase 7 |

## 12. Order of work and pull requests

```
Phase 0 ──► Phase 1 ──┬─► Phase 2 ──┬─► Phase 4 ──┬─► Phase 5 ──► Phase 7
                      └─► Phase 3 ──┘             └─► Phase 6 ──┘
```

Suggested pull requests, each green on its own:

1. **Upgrade to v1.2.0** (W0.1 to W0.4, W0.6 to W0.8). No behaviour change.
2. **Capacity guard replaces the byte budget** (W0.5). The one deliberate behaviour change of
   Phase 0, kept separate so it can be reverted alone.
3. **Run accounting** (W1.1 to W1.6) with the summary-equals-store helper.
4. **Per-package truthfulness** (W1.7 to W1.13), one commit per package.
5. **Kernel geometry** (W2.3 to W2.5, W2.14) with fixtures and property tests.
6. **CRS** (W2.6 to W2.8).
7. **Import correctness** (W2.1, W2.2, W2.9 to W2.13).
8. **Streaming readers and GeoParquet pruning** (W3.1, W3.2).
9. **Global windows and resume** (W3.3 to W3.8).
10. **Network contract and importers** (W4.1 to W4.3, W4.18).
11. **Router** (W4.4 to W4.9).
12. **Overture attributes and divisions** (W4.11 to W4.13).
13. **GTFS** (W4.14, W4.15), then the transit router (W4.16) on its own.
14. **Export** (W4.17).
15. **Agent surface** (W5.1 to W5.7).
16. **Remote reads** (W6.1 to W6.5), then geometry distance (W6.6).
17. Recipes land with the pull request that unblocks each.

Pull requests 5 to 9 touch disjoint crates (`relate-geo`, `relate-geo-io`, the importers) and
can be worked in parallel once 3 and 4 are in.

## 13. Risks

| Risk | Mitigation |
| --- | --- |
| Lifting the byte budget lets one run fill memory or the store | The capacity guard (W0.5) stops cleanly on the store side; streaming readers (Phase 3) bound the child side. Until Phase 3, the GTFS and OSM READMEs state the memory cost |
| Winding normalisation and the network contract change stored values | Do it before the first tag (D7). `geo-describe` reports `toolVersion` per run so a store written by 0.1 is identifiable |
| The next relate release moves the wire kit again | Tag pin, plus the scheduled job against the latest release (W0.7) |
| `sharedBoundaryM` overlay and id-addressed endpoints may not behave as hoped | Both are gated on a spike (W2.12, W3.8) with the current behaviour as the fallback |
| Remote reads are blocked by the dependency rule | Decide D6 early; W3.2 delivers pruning and projection for local files regardless |
| Phase 4 is large and sequential | Its exit gate excludes the two biggest items (turn-restriction routing, transit router), which can follow |

## 14. Implementation status (2026-11-21)

All eight phases were implemented in one pass, with the §3 recommendations taken as
decided. Verification at the end of that pass, against relate v1.2.0: `cargo fmt --check`
and `cargo clippy --workspace --all-targets -- -D warnings` clean; 471 unit, property and
integration tests and 78 e2e tests passing; `relate extension check` passing for all nine
packages; the two network-gated remote tests passing. Nothing has been committed or tagged.

| Phase | Status | Not done, or done differently |
| --- | --- | --- |
| 0 | Done | The reference host is the released binary (D1). CI has not run on GitHub yet: the workflow was validated locally only (YAML parse, and the install step executed by hand) |
| 1 | Done | — |
| 2 | Done | W2.12 uses segment-pair overlap in a metric frame rather than `geo`'s overlay. NAD27 and other grid-shift datums remain approximate |
| 3 | Done | W3.8 (endpoints by node id) is used by `geo-enrich` only. The `dwithin` benchmark is 52 s against a 45 s target; host writes dominate. `enforce_vertex_cap` is slow on country-sized multipolygons, so `overture-to-graph` defaults to no cap |
| 4 | Done, except W4.10 step 2 | Turn restrictions are stored and not honoured in routing. Overture hgv/bus/motorcycle-only access rules are counted, not applied. Isochrone polygons are hulls of reached junctions |
| 5 | Done | The session driver was dropped as planned. Upstream requests (`--flag=value`, negatable booleans, flag descriptions in `--help`) have not been filed |
| 6 | Done | Implemented as a synchronous HTTP range reader on `ureq` + `rustls` + `ring`, not `object_store` (no async runtime). Anonymous access only. All four time targets met |
| 7 | Six recipes recorded on real data | Not recorded: redistricting (needs a TIGER download), single-egress (needs an OSM extract), POI conflation (needs a second source), GPS traces (needs a GPX file), Overture release diff (needs a release property on nodes). The network-gated CI job runs the remote tests, not the recipe scripts |

Things found along the way that the plan did not anticipate:

- `relate query` caps output at 100 rows under a detected agent harness; the e2e harness
  now disables that, or tests silently pass on truncated data.
- `flatgeobuf`'s default `http` feature had been pulling `reqwest`, `tokio` and `native-tls`
  into every package; it is now off.
- The review's connector count for the Portland box (31,289) does not reproduce with its
  stated predicate (21,563).
- `osm-to-graph` has still only been run on synthetic PBF files.
