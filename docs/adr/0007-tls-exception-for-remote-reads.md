# 0007. `ring` is allowed for remote reads, behind the `remote` feature

- **Status:** Accepted (plan decision D6)
- **Date:** 2026-11-21
- **Implemented:** yes, with a different HTTP client than the decision assumed; see
  [0010](0010-synchronous-range-reader.md)

## Context

The dependency policy allows only pure Rust, with one named exception (a bundled C SQLite
for GeoPackage). Reading Overture from its public bucket needs HTTPS, and the practical
Rust TLS stack, `rustls`, builds on `ring`, which is C and assembly.

The alternatives were plain HTTP to S3 (no integrity or privacy on the wire) or no remote
reads at all, which was the review's most visible gap: every documented Overture path was
refused.

## Decision

`ring` is a second named exception, confined to the `remote` cargo feature of
`relate-geo-io`.

## Consequences

- Remote GeoParquet reads work over HTTPS, with certificate verification.
- A build with `remote` off has no TLS stack and refuses remote paths with a message.
- `remote` is in `relate-geo-io`'s default features, so the released packages include it.
- `AGENTS.md` names both exceptions; any further non-pure-Rust dependency needs its own
  ADR.
