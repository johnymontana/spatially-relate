# Architecture decision records

One short record per decision that shapes this project: what was decided, why, and what
follows from it. The convention (`docs/conventions.md`) says what the contract *is*; these
records say why it is that way.

## When to write one

A new ADR is required before merging a change that:

- changes the convention (`docs/conventions.md`) in any way a stored graph or a user's
  Cypher could notice;
- adds, removes or relaxes a hard rule in `AGENTS.md`;
- adds a dependency that is not pure Rust, or a new network or file-system capability;
- changes a default that alters what an import writes or what a route means.

A bug fix that restores documented behaviour needs none.

## How

1. Copy [`template.md`](template.md) to `NNNN-short-title.md`, taking the next number.
2. Keep it to a page: context, decision, consequences. Link the code and the convention
   section instead of repeating them.
3. Add it to the index below.
4. Never rewrite an accepted record. To change a decision, write a new ADR and set the old
   one's status to `Superseded by NNNN`.

## Status

| Status | Meaning |
| --- | --- |
| `Proposed` | Open for the owner's decision. If the record says "Implemented: yes", the code already behaves this way and the owner has not yet ruled on it; rejecting it means changing the code |
| `Accepted` | Decided by the owner. The code and docs follow it |
| `Superseded by NNNN` | No longer in force; kept for the history |
| `Rejected` | Considered and turned down; kept so it is not proposed again unknowingly |

## Index

| # | Decision | Status |
| --- | --- | --- |
| [0001](0001-session-byte-budget.md) | Every run measures and stops at a session byte budget | Superseded by 0003 |
| [0002](0002-released-binary-as-reference-host.md) | The reference host is the released relate binary | Accepted |
| [0003](0003-store-capacity-guard.md) | A store-capacity guard replaces the byte budget | Accepted |
| [0004](0004-one-segment-per-direction.md) | One `SEGMENT` per traversable direction, with per-mode flags | Accepted |
| [0005](0005-routepath-label.md) | Computed routes are `RoutePath`; `Route` stays with GTFS | Accepted |
| [0006](0006-overture-connectors-are-junctions.md) | Overture connectors are `:Connector:Junction` | Accepted |
| [0007](0007-tls-exception-for-remote-reads.md) | `ring` is allowed for remote reads, behind the `remote` feature | Accepted |
| [0008](0008-ship-as-0.2.0.md) | The convention change ships as 0.2.0, before the first tag | Accepted |
| [0009](0009-validated-where-fragments.md) | Raw `--where` fragments stay, and are validated | Accepted |
| [0010](0010-synchronous-range-reader.md) | Remote reads use a synchronous HTTP range reader, not `object_store` | Proposed (implemented) |
| [0011](0011-osm-network-defaults-to-all.md) | `osm-to-graph --network` defaults to `all` | Proposed (implemented) |
| [0012](0012-overture-other-vehicle-rules.md) | Overture access rules for other vehicle classes are counted, not applied | Proposed (implemented) |
| [0013](0013-overture-no-default-vertex-cap.md) | `overture-to-graph` has no default vertex cap | Proposed (implemented) |
| [0014](0014-browser-remote-reads.md) | The browser reads remote GeoParquet over `fetch`; zstd builds for wasm through zstd-sys's shim | Proposed (implemented) |
| [0015](0015-enrich-and-route-in-the-browser-bridge.md) | `geo-enrich`, `geo-route` and `geo-describe` run in the browser bridge | Proposed (implemented) |
| [0016](0016-browser-stores-ship-as-packs.md) | Curated browser stores ship as packs, loaded part by part | Proposed (implemented) |
| [0017](0017-python-helper-reads-the-convention.md) | A Python helper reads the convention with Cypher of its own | Proposed (implemented) |
| [0018](0018-the-agent-runs-on-an-in-browser-model.md) | The agent runs on a model inside the browser tab | Proposed (implemented) |
| [0019](0019-local-coordinate-frames.md) | Features may live in a local coordinate frame (the 0.3 convention) | Proposed (implemented: the kernel and every feature package) |
| [0020](0020-examples-may-call-a-hosted-model-with-the-readers-key.md) | Examples may call a hosted model with the reader's own key (never the app or a package) | Proposed (implemented; no model call made yet) |

Records 0002 to 0009 are decisions D1 to D8 of `relate-spatial-remediation-plan.md` §3,
accepted by the owner on 2026-11-21. Records 0010 to 0013 are choices made while
implementing that plan which the owner has not yet ruled on.
