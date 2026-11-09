# AGENTS.md

Spatial extensions for Relate on the shipped T3 command-extension mechanism. Read
`relate-spatial-t3-implementation-plan.md` before changing anything structural — it is the
binding design document (§3 decisions are constraints, not suggestions).

## Build and test

- `cargo test --workspace` — unit and contract tests (hermetic; no relate binary needed).
- `cargo build -p geo-import -p geo-enrich` — the extension executables.
- `cargo test -p e2e` — end-to-end against the real `relate` binary. Needs `RELATE_BIN`
  (path to a relate binary) or a release build at
  `/Users/lyonwj/github/relatedb/relate/target/release/relate`. Without it the e2e tests
  skip cleanly.
- `relate extension check ./dist/<name>` must pass before any release (§7.2 mount layer).
- `cargo fmt --all` and `cargo clippy --workspace --all-targets -- -D warnings` are the CI bar.

## Hard rules

- **The convention is the contract** (`docs/conventions.md`): `loc`/`geom`/`geomType`/`bbox`/
  measures, WGS 84 only, WKT only, 7-decimal coordinates. Every package writes and reads it.
  Changing it is a major version (plan §7.5).
- All writes `MERGE` on a stable `key`; all packages accept `--bbox`/`--limit`/`--offset`
  windows and stop cleanly at the stream budget with a `GeoImportRun` record (§3.3).
- Commit policy is `per-batch` everywhere; never `whole-import` (§1, §9).
- Cypher lives only in `crates/relate-geo-child/src/statements.rs`; user identifiers go
  through `ident()` (backtick-quoted), values always travel as `$rows` parameters.
- The child never sees a store path; file paths come from flags/positional relative to the
  inherited CWD.
- No new dependency without checking it is pure Rust (native children tolerate a bundled C
  SQLite for GeoPackage in M2; nothing else).

## Dependency pins

- `relate-wire` by git rev `43a395c` (relate v0.16.1; upstream has no tags yet — switch to
  `tag = "v0.16.1"` when published). Manifest `protocol` stays `2025-06-18`.
- The relate checkout at `/Users/lyonwj/github/relatedb/relate` is the reference host for e2e.

## Milestones

M0 spike: done (`docs/spike.md`). M1 (geo-import + geo-enrich) and M2/M3 (network importers,
routing, export) are shipped; per-package READMEs carry the flag tables. Deliberately
deferred, with the deferral noted in the relevant package docs: Overture remote reads
(`object_store` tree), contraction hierarchies (`fast_paths`; switch on for many-query runs),
OSM boundary relations (ring assembly), cross-way chain merging, `geo-enrich-py`
(docs/geo-enrich-py.md is the design), GeoParquet/FlatGeobuf *writers* (arrow chunk),
segment-geometry path stitching in `geo-route` (junction chains are exact at junction
resolution). M4 release automation exists but is untested until the first tag.
