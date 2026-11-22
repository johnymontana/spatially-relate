# 0002. The reference host is the released relate binary

- **Status:** Accepted (plan decision D1)
- **Date:** 2026-11-21
- **Implemented:** yes. The CI workflows have not yet run on GitHub

## Context

The e2e suite drives a real `relate` binary. It used to find one at a hardcoded path into a
developer's source checkout, at whatever commit that checkout was on. Upstream had no
release tags then; since v1.2.0 it publishes per-platform binaries.

The alternatives were a source checkout built in CI (slow, and a moving target) or the
released binary.

## Decision

The reference host is the released relate binary of the version `relate-wire` is pinned to.
Locally the suite uses `RELATE_BIN` when set, otherwise `relate` on `PATH`. CI installs the
binary named by `RELATE_VERSION` and verifies its SHA-256.

## Consequences

- `relate-wire`'s git tag in `Cargo.toml` and `RELATE_VERSION` in
  `.github/workflows/ci.yml` are bumped together.
- The suite needs relate >= 1.2.0. With no suitable host every e2e test skips with a note
  rather than failing, so a green local run without a host proves nothing about e2e.
- A nightly job runs the suite against the newest relate release, to show drift before a
  pin bump.
- Behaviour that only exists on upstream `main` cannot be relied on until it is released.
