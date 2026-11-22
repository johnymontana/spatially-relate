# 0010. Remote reads use a synchronous HTTP range reader, not `object_store`

- **Status:** Proposed
- **Date:** 2026-11-21
- **Implemented:** yes. The owner accepted the TLS exception (0007) on the assumption of
  `object_store`; this record is the choice actually made, for the owner to confirm

## Context

The plan assumed `object_store` for remote GeoParquet. `object_store` is async and brings
`tokio`, `reqwest` and `hyper`. Everything else in these packages is synchronous: the
readers, the `FeatureSource` trait and the session over stdio.

The parquet crate's synchronous reader needs only a `ChunkReader`: something that returns a
byte range.

## Decision

`relate-geo-io` implements `ChunkReader` over HTTP range requests with `ureq` 3 (rustls and
`ring`), in `src/remote.rs`. It reads the footer, prunes row groups on the covering bbox
statistics, merges neighbouring column-chunk ranges into one request and runs up to eight
requests at a time on plain threads, each retried up to three times. S3 is reached through
its public HTTPS endpoint, with `ListObjectsV2` for prefixes.

## Consequences

- No async runtime in any package. Disabling `flatgeobuf`'s default `http` feature removed
  the `reqwest`, `tokio` and `native-tls` that had been linked without being used.
- Measured against DuckDB on the Portland box: places in 3.4 to 4.4 s (DuckDB 3.9 s),
  buildings in 16 to 18 s (DuckDB 30 s). See `docs/benchmarks.md`.
- **Anonymous access only.** No credentials are read and no request is signed, so private
  buckets do not work. `object_store` would have given signing for S3, and Azure and GCS.
  Those schemes (`az://`, `gs://`) are refused.
- The listing, region lookup, retries and range planning are this project's code to
  maintain: about 2,650 lines in `src/remote.rs` and `src/remote/`, tests and the test
  server included.
- A remote read without a clip is refused unless the caller opts in
  (`geo-import --allow-full-remote`).

To reject: replace `remote.rs` with `object_store` behind the same `FeatureSource`, and
accept the async runtime.
