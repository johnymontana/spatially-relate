# 0017. A Python helper reads the convention with Cypher of its own

- **Status:** Proposed
- **Date:** 2026-11-23
- **Implemented:** yes (`examples/py/spatially_relate/`; notebooks 09 to 11 use it)

## Context

`AGENTS.md` says Cypher lives only in `crates/relate-geo-child/src/statements.rs`. The rule
exists so that what the packages *write* is defined in one audited place. Every notebook,
meanwhile, opened with the same dozen lines turning `geom` WKT and `loc` points into a
GeoDataFrame, and each wrote its own variant of the paging read.

The alternatives were to leave each notebook to repeat it, to generate Python from the Rust
statements, or to expose the reads through a compiled binding.

## Decision

`examples/py/spatially_relate/` is a small Python package of **read** helpers over a store
opened with `relate-db`: `layer`, `relationships`, `features`, `to_networkx`, `trips`,
`labels`. It carries its own read statements. The rule in `AGENTS.md` is read as governing
the packages' writes; it does not extend to this helper.

- Labels and relationship types are checked against a plain-identifier pattern before they
  are spliced in (neither can be a parameter); values travel as parameters.
- The helper writes nothing. Its one way to change a store is `run`, which invokes a CLI
  package as a subprocess and returns that package's run record, so every write still goes
  through `Session::write` and ends in `Session::finish`.
- It lives under `examples/`, is not published, and is not the deferred `geo-enrich-py`
  package.

## Consequences

- A notebook reads a layer in one call; the convention's column handling is in one place on
  the Python side.
- The convention now has a second reader that must follow it. A change to `loc`, `geom`,
  the network shape or the transit shape has to be made here too; the notebooks, executed
  in the deploy workflow, are what would notice.
- The browser app is in the same position (`web/src/store/queries.ts` holds its reads), for
  the same reason.
