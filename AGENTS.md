# AGENTS.md

Spatial extensions for Relate on the shipped T3 command-extension mechanism.

Three documents bind the work, in this order when they disagree:

1. `docs/conventions.md` — the contract users write Cypher against (the 0.4 convention).
2. `relate-spatial-remediation-plan.md` — the plan that followed the adversarial review
   (`relate-spatial-adversarial-review.md`); its §3 decisions are settled and recorded as
   ADRs 0002 to 0009.
3. `relate-spatial-t3-implementation-plan.md` — the original design. Its §3.3 (the session
   byte budget) is superseded: see the amendment note at its top.

## Decisions

Read the [decision index](docs/adr/README.md) before proposing a design change.
The [numbered notes](docs/adr/ADR/) are the source of truth for the decisions. Check
the linked code and tests for current behavior. Review status and implementation are
independent. A record with `status: proposed` and `availability: implemented` still
needs a maintainer decision.

With the reference Relate CLI, query the [Markdown vault](docs/adr/ontology.yaml)
from the repository root. These examples find the decisions governing a file and
trace incoming links to the directed network convention.

```sh
relate query --database docs/adr --snapshot-format markdown --read-only --mode jsonl \
  --param 'file="crates/relate-geo-child/src/session.rs"' \
  'MATCH (a:ADR) WHERE $file IN a.governs RETURN a.name, a.title, a.status ORDER BY a.name'
relate query --database docs/adr --snapshot-format markdown --read-only --mode jsonl \
  'MATCH (a:ADR)-[r]->(:ADR {name: "0004"}) RETURN a.name, a.title, type(r) ORDER BY a.name'
```

**Write a new ADR before merging** a change that alters the convention, adds, removes or
relaxes a hard rule below, adds a dependency that is not pure Rust or a new network or
file-system capability, or changes a default that alters what an import writes or what a
route means. Preserve accepted decisions and supersede them with a new record when
needed. Follow the [template and review process](docs/adr/README.md#add-a-record).
Use the next four-digit ID in `docs/adr/ADR/NNNN.md`, link the evidence, update the
index and run `python3 tests/check_adr.py`.

## Build and test

- `cargo test --workspace --exclude e2e` — unit and contract tests (hermetic; no relate
  binary needed).
- `cargo build --workspace` — the extension executables.
- `cargo test -p e2e` — end-to-end against a real `relate` binary: `RELATE_BIN` when set,
  else `relate` on `PATH`. It must be relate >= 1.2.0; otherwise the e2e tests skip with a
  note. CI sets `SPATIALLY_RELATE_REQUIRE_HOST=1` to make an absent or incompatible
  host a failure. MCP tests also need Python 3.10 or newer. The harness runs the built executables, so build the packages first.
- `relate extension check ./dist/<name>` must pass before any release. With the eleven release
  executables built, `python3 tests/release/rehearse.py VERSION TARGET BINARIES OUTPUT` runs
  `tests/release/install.sh` against a staged release (docs/native-releases.md).
- `cargo build --target wasm32-unknown-unknown -p relate-geo-web` — the browser bridge;
  `wasm-pack test --node` in `crates/relate-geo-web` (after `npm install` there) runs its
  wasm-bindgen suite against `@relate/relate-wasm`.
- In [browser/](browser/README.md), `npm ci && npm test` runs the public API against
  the compiled bridge. With `npm ci` also run in `web/`, `npm run test:browser` checks
  the packed module with TypeScript, Vite and Chrome.
- `cargo fmt --all` and `cargo clippy --workspace --all-targets -- -D warnings` are the CI
  bar.
- Docs: the site follows Diátaxis. Each page is a tutorial, a how-to guide, reference or
  explanation, and `examples/site/_diataxis.py` places it in one section. A new `docs/*.md`
  guide joins `CONCEPTS` in `examples/site/_reference.py` and a section there. Run
  `python3 examples/site/_notebooks.py`, commit `examples/site/_sidebar.yml`, then
  `python3 tests/check_diataxis.py`. Every
  manifest flag needs a meaning in `skills/spatially-relate/flags.md` or the site build
  fails. `examples/site/_llms.py` publishes `llms.txt` and Markdown twins after a render.

## Hard rules

- **The convention is the contract** (`docs/conventions.md`): `loc`/`geom`/`geomType`/`bbox`/
  measures, WGS 84 or one local frame per label (never mixed in a spatial operation), WKT
  only, 7-decimal degrees or millimetres in a frame, RFC 7946 ring orientation, the
  network and transit shapes, the run record. Every package writes and reads it. Changing it
  is a major version and needs an ADR.
- **Summaries are the host's counts.** Every write goes through `Session::write`, whose
  `WriteReport` is `#[must_use]`; every package crate is `#![deny(unused_must_use)]`. A
  number in a summary comes from a `WriteReport` or the run's phase tally, never from what
  the package meant to write. A run ends through `Session::finish` and nowhere else, so the
  prose, the `--json` summary and the stored `GeoImportRun` are one record.
- **Commit policy is `per-batch` everywhere; never `whole-import`.** A per-batch session has
  no whole-run byte cap (relate >= 1.2.0), so there is no byte budget. The session stops
  cleanly when the store runs out of capacity and reports status `capacity`.
- All writes `MERGE` on a stable `key`, with two exceptions. `geo-import --attach` matches
  stored nodes by `key` and sets properties without creating anything
  ([ADR 0074](docs/adr/ADR/0074.md)). `parcel-to-graph --owners` also deletes the `OWNED_BY`
  links from the parcels it imports to owners that the file no longer names, and never a
  node ([ADR 0083](docs/adr/ADR/0083.md)). A package that windows its input (`--limit`,
  `--offset`, `--max-*`, `--from-cursor`) uses one cursor unit, ends a partial run with
  `Session::continue_from`, and a windowed sequence must equal one full run. Exceptions to
  "every package accepts `--bbox`/`--limit`/`--offset`": `geo-enrich` windows its from-side
  with `--from-cursor`/`--from-limit` (and not at all for lattice and mesh modes, which are
  properties of the whole set); `gtfs-to-graph` windows only its time-expanded timetable
  (`--max-trips`/`--offset`, in trips), because the rest is aggregated over the service
  day; `osm-to-graph` windows ways (`--max-ways`/`--offset`) against junctions computed
  over the whole file; `geo-route`, `geo-analyze`, `geo-export`, `geo-inspect` and `geo-describe` read the
  store or a file and have no source window. The `feature-page` operation
  uses the last target key. Import planning and row or byte budgets are
  execution controls. A budget refusal never advances a source cursor.
  Read-only commands set `read_only` before validation, including failed
  requests. See [ADR 0046](docs/adr/ADR/0046.md).
- **Cypher lives only in `crates/relate-geo-child/src/statements.rs` and its submodules**
  (`statements/network.rs` shared by the network importers; one submodule per package for
  the rest). User identifiers go through `ident()` (backtick-quoted); values always travel
  as parameters. The one exception is a raw `--where`-style predicate, which cannot be
  parameterised: it must pass `check_fragment()` (no separators, comments, unbalanced
  brackets or writing keywords) before it is spliced into a read statement.
- Every manifest flag does something, and every envelope field is a manifest flag
  (`testing::assert_manifest_matches_envelope` in each package's tests). Booleans are bare
  flags: a boolean that should default to on is declared as its negative (`--no-write`).
- A source record that cannot be read or encoded is skipped, counted and named in the run's
  warnings; `--strict` makes it fatal where a package offers it.
- The child never sees a store path; file paths come from flags/positional relative to the
  inherited CWD.
- No new dependency without checking it is pure Rust. Named exceptions: a bundled C
  SQLite for GeoPackage (including read-only WASM uploads, ADR 0033), (behind the `remote` cargo feature of `relate-geo-io`) the TLS
  stack remote reads need, which builds on `ring`, and `zstd-sys` behind GeoParquet —
  which on wasm32 builds its bundled C through its own wasm shim (ADR 0014).

## Dependency pins

- The reference host is the released Relate **1.7.0** binary. Keep the `relate-wire`
  tag `v1.7.0`, Cargo lockfile and CLI versions in `ci.yml`, `site.yml` and
  `release.yml` in sync. The workspace follows upstream's Rust 1.99 baseline.
  Manifest `protocol` stays `2025-06-18`. The nightly e2e job checks newer host tags.
- Keep `@relate/relate-wasm` aligned in `browser/`, `web/`, `crates/relate-geo-web/` and
  `examples/site/live/live.js`. Use the matching `relate-db` wheel for the example
  stores. The CLI and Python open the same on-disk data.

## Layout

```
crates/relate-geo         the geometry kernel: convention encoder, measures, predicates,
                          indexes, CRS, simplification, H3, travel profiles, arc builder,
                          routing graph
crates/relate-geo-io      format readers and writers behind one FeatureSource trait
crates/relate-geo-child   the session layer: the `Session` trait (counted writes,
                          the capacity guard, paged reads, the run record, the
                          statements); `McpSession` implements it over relate-wire
crates/relate-geo-web     the browser bridge: the packages' inspect/import/export
                          pipelines over the byte sources, remote reads (Overture
                          and URLs over fetch range requests), and enrich, route
                          and describe over the stored graph, compiled to wasm32,
                          with statements executed through a JS `@relate/relate-wasm`
                          RelateDb (build/test in crates/relate-geo-web/README.md)
browser/                  browser-only npm package, TypeScript declarations, two-store
                          example and ontology profiles shared with the app and CLI
vendor/proj4wkt           proj4wkt 0.2.0 patched in via [patch.crates-io], minus its
                          wasm32 entry point (see its README)
examples/                 the showcase: dataset build scripts, the Python helper
                          package and its notebooks, the Quarto site (deployed), and
                          a spatial question benchmark for agents (examples/bench;
                          see examples/README.md)
web/                      the one browser app (Vite + MapLibre, static, no backend):
                          curated stores loaded from packs into OPFS with guided
                          stories (one a floor plan in a local frame, one the world
                          on a globe), and imports of your own data through the
                          bridge; layers and a schema graph, one selection across
                          the map, a graph view and the result table, routing and
                          what-if in the tab, a timetable view, a Cypher console,
                          export (dev/test in web/README.md)
parcels/                  public parcel data: the contract of a normalised parcel file and
                          of a release (parcels/schema), and the Python pipeline that
                          writes both, to a bucket if asked (parcels/pipeline). No
                          package, bridge or Cargo crate depends on it
                          (test: python3 -m pytest parcels/tests -q)
extensions/<package>      one executable + package/extension.json each
tests/e2e                 drives the real relate binary
fixtures/                 small, original or synthetic test data
```

## Status

Shipped: `geo-import`, `geo-enrich`, `geo-inspect`, `geo-describe`, `osm-to-graph`,
`gtfs-to-graph`, `overture-to-graph`, `parcel-to-graph` (normalised parcel files; the
first public release covers Wisconsin), `geo-route`, `geo-export`, and the browser app
(`web/` over the `crates/relate-geo-web` bridge, which also imports parcels from a release, runs enrich, route and describe
and holds an in-memory router; ADR 0015). Curated stores reach the browser as packs
(ADR 0016). Deliberately deferred, with the deferral noted in the relevant package docs:
contraction hierarchies (`fast_paths`), OSM boundary relations (ring assembly) and
multipolygon relations, turn restrictions in routing (stored, not honoured),
`geo-enrich-py` (docs/geo-enrich-py.md is the design), a FlatGeobuf *writer* (`geo-export` writes GeoParquet natively; the browser export is text only).
The eleven extensions share one version and one `vX.Y.Z` tag (ADR 0075, ADR 0083). `prepare-release.yml`
opens the version PR, and merging it runs `release.yml`, which waits for approval. Never
edit a version by hand: `python3 tests/release/version.py check` compares every copy.
Neither workflow has published yet.

`relate-spatial-experience-plan.md` has a progress table for the browser, notebook, agent
and robotics work, and says what of it is not built. Two things to know before relying on
it: local coordinate frames (ADR 0019, the 0.3 convention) are implemented in the kernel
and in every package that reads or writes features (`geo-import`, `geo-inspect`,
`geo-enrich`, `geo-route`, `geo-analyze`, `geo-export`, `geo-describe`); the dataset importers only write
WGS 84, and the browser app draws a framed store as a floor plan.
