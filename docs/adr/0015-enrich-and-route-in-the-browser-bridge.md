# 0015. `geo-enrich`, `geo-route` and `geo-describe` run in the browser bridge

- **Status:** Proposed
- **Date:** 2026-11-23
- **Implemented:** yes (`relate-geo-web` exports `enrich`, `route` and `describe`; `wasm-pack test --node` covers each against an in-memory store)

## Context

The browser bridge shipped with inspect, import and export only. Enrichment and routing were
recorded as out of scope for `spatial-web-import`, and the showcase design then treated their
results as something a browser could only receive precomputed. That leaves the step that
turns imported features into relationships on the command line, which is the step the
project exists for.

Two things stood in the way. The three packages took the concrete MCP session
(`RealSession`), not the `Session` trait the importers already run against. And `geo-route`
used two things a wasm32 build has no answer for: `std::time::Instant`, and files on disk for
`--pairs` and `--out`.

The alternatives were to leave the three on the CLI and keep shipping precomputed results, or
to reimplement routing and predicates in TypeScript. The second would put a second
implementation of the convention beside the first.

## Decision

The three packages are generic over `Session` and the bridge calls them as libraries, the way
it already calls the importers. Nothing is reimplemented.

- `Session` gains `exec` (one writing statement with its own parameters, tallied under a
  phase: the deletes that make a re-run replace) and `stopped` (default `false`: a surface
  with no capacity guard never stops). Both existed on the MCP session; they are now part of
  the contract every session implements.
- `geo-route` reads `--pairs` and writes `--out` through `Opts::files`: `Files::Disk` on the
  CLI, `Files::Memory` in the bridge. In memory, the pairs arrive as CSV text and the
  `--out` FeatureCollection is returned in the summary's `out` member. `no-write` alone is
  enough to ask for it.
- Elapsed-time details use `relate_geo_child::run::now_ms`, which already answers from
  `Date.now()` on wasm32.
- `geo-route` depends on `relate-geo-io` without its default features (it needs only the
  GeoJSON writer), so the wasm build does not pull in the format readers.

## Consequences

- A browser store can be enriched and routed with no server. A `no-write` route is a pure
  computation that returns geometry, which is what an interactive isochrone needs.
- The hard rules hold without new work: the statements are the packages' own, every count is
  the engine's, every run ends through `Session::finish` and stores its run record, and a
  `no-write` or `dry-run` run stores none.
- The CLI's behaviour is unchanged: the e2e suite passes against relate 1.2.0 with the
  generalised packages.
- The bridge's wasm binary grows by three packages. `h3o` and the routing graph are pure
  Rust, so no new exception to the dependency rule is needed.
- The engine is single-threaded in the tab, so a long enrichment blocks queries on the same
  worker until it returns. Windowing (`from-limit`, `origins-limit`) is the tool for that
  today; a separate compute worker for routing is planned in
  `relate-spatial-experience-plan.md`.
- This supersedes the "in-browser `geo-enrich`/`geo-route`" line under *Out of scope* in
  `docs/design/spatial-showcase/design.md`.
