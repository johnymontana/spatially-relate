# 0008. The convention change ships as 0.2.0, before the first tag

- **Status:** Accepted (plan decision D7)
- **Date:** 2026-11-21
- **Implemented:** yes. Nothing has been tagged or released yet

## Context

The remediation changes what is stored: ring orientation is normalised (which changes
`geom` and fixes `areaM2`), reserved property names are renamed `src_<name>`, network
relationship keys follow 0004, and routing results follow 0005. `AGENTS.md` says changing
the convention is a major version.

No version had been tagged or published, so nobody outside the repository holds a 0.1
store.

## Decision

All of it lands before the first release tag and ships as 0.2.0, with a note that stores
written by 0.1 need a re-import. The convention document is versioned 0.2.

## Consequences

- No migration tooling is written.
- From the first tag on, the rule applies as written: a convention change is a major
  version and needs an ADR.
- Every package and the workspace are at 0.2.0, and each run record carries `toolVersion`,
  so a store shows which version wrote it.
