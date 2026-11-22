# 0014. The browser reads remote GeoParquet over `fetch`, and decodes zstd through zstd-sys's wasm shim

- **Status:** Proposed
- **Date:** 2026-11-22
- **Implemented:** yes (the browser bridge `crates/relate-geo-web` reads remote GeoParquet this way)

## Context

The wasm build has no sockets and no TLS stack, so 0010's reader (`ureq` on `ring`) cannot
compile there. The only transport a browser has is `fetch` — and CORS: the server decides
whether the page may read it. Parquet's `ChunkReader` is synchronous while `fetch` is async,
so the native reader's fetch-as-you-decode loop cannot be ported as is.

Meanwhile the one dataset remote reads exist for is Overture, whose part files are
zstd-compressed — and the workspace had kept `zstd` (C, via `zstd-sys`) out of the wasm build
for purity.

## Decision

The browser bridge (`relate-geo-web`) reads remote GeoParquet in two phases:

1. **Fetch.** The tail of every part file (its footer), then — from those footers, with the
   clip and the projection set — the byte ranges the decode will ask for
   (`GeoparquetSource::data_ranges`, exposed for this), merged into few requests and fetched a
   few at a time. Overture part files are listed against the public bucket's `ListObjectsV2`
   REST interface, and `latest` resolves the same way.
2. **Stream.** The sync decode runs over a sparse cache (`FetchReader`, a `ChunkReader`) that
   answers every read from fetched ranges and refuses a miss. Nothing else is requested; an
   object is never downloaded whole.

The full-read guard is the CLI's own, stated by the same code: the Overture envelope's
`--release needs --bbox` and geo-import's `a remote read needs --bbox` refuse a remote read
without an area in one sentence, and `--allow-full-remote` lifts them. Arbitrary
`http(s)://` GeoParquet URLs import through `geo-import`'s own pipeline; GeoJSON URLs are
fetched whole (there is nothing to range over) and import the same way.

The pure machinery both transports share — URL forms, the listing reply parsing, the range
merge plan, the Overture bucket constants — compiles wherever GeoParquet does, without the
`remote` feature; only the `ureq` transport stays feature-gated native.

`zstd` re-enters the wasm build for every GeoParquet reader: Overture cannot be read without
it. `zstd-sys` 2.1 builds its bundled C for `wasm32-unknown-unknown` through its own wasm
shim (a `stdlib.h` stub plus `clang --target=wasm32`), so the C does not link against a libc
that does not exist. On native targets nothing changes.

## Consequences

- The browser reaches public buckets anonymously over CORS. A bucket that does not send
  `Access-Control-Allow-Origin` (and expose `Content-Range`) cannot be read from a page —
  the public Overture bucket does. No credentials, no signing, exactly as 0010.
- No async runtime and no threads in the wasm build: fetches run a few promises at a time
  (`futures_util`), and the whole read's ranges live in memory at once — the CLI's per-batch
  release of column chunks is not reproduced. A bbox is therefore not optional advice in the
  browser; it is what keeps the read small.
- The C-on-wasm exception joins the two in `AGENTS.md`: bundled SQLite, `ring` behind the
  `remote` feature, and now `zstd-sys` behind GeoParquet, wasm included.
- `wasm-pack build` on macOS needs a wasm-capable archiver for the zstd C objects
  (`AR=<llvm-ar>`); Apple's `ar`/`ranlib` mangle the archive.

To reject: keep zstd out of the wasm build and the browser cannot import Overture at all —
remote reads would be a CLI-only capability and the bridge would take GeoParquet uploads
recompressed without zstd.
