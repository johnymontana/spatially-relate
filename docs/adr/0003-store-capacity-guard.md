# 0003. A store-capacity guard replaces the byte budget

- **Status:** Accepted (plan decision D2). Supersedes [0001](0001-session-byte-budget.md)
- **Date:** 2026-11-21
- **Implemented:** yes

## Context

Since relate v1.2.0 a `per-batch` session has no whole-run stream cap (upstream ADR-0598).
Every package here is `per-batch`, so the child-side byte budget of 0001 was stopping runs
at a limit the host no longer enforced. With the budget lifted in a trial, a proximity join
that used to stop near 545,000 relationships wrote 958,486 in one session.

What can still run out is the store itself, when it was opened with a logical graph size
limit. Each `write_cypher` result now reports `storeRemainingBytes`.

## Decision

There is no byte budget. `Session::write` tracks `storeRemainingBytes` and stops at a chunk
boundary when it falls under a headroom of one sixteenth of the store's limit, at most
64 MiB. It also treats the host's `capacity exceeded` refusal as the same clean stop. The
run ends with status `capacity`. Commit policy is `per-batch` everywhere; `whole-import` is
refused by the session layer.

## Consequences

- One run is one session of any size. Windows are a user's choice.
- The headroom exists so the run record and the summary still fit after a stop.
- A store with no limit has no headroom and no guard; memory and disk are the bounds.
- `WriteReport` is `#[must_use]` and every package denies `unused_must_use`, so a stop
  cannot be ignored (the failure behind review findings F-06 and F-08).
- `relate_geo::budget` keeps only `row_bytes` and the `Pager`, which sizes chunks to the
  per-call caps (1000 rows, 8 MiB).
- Readers must stream, since memory is now the binding limit on a large import.
